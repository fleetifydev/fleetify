//! Diagnosing a git / GitHub failure, and the recovery it suggests.

use super::*;

// ── diagnoseFailure ──────────────────────────────────────────────
// Recovery verbs the agent is allowed to suggest. Anything outside
// this set is coerced to "manual" downstream. Whitelist applies to
// applyRecovery too (kept in shell::ipc::git_ai::git_apply_recovery).
pub const RECOVERY_ACTIONS: &[&str] = &[
    "pull-rebase",
    "force-with-lease",
    "set-upstream",
    "custom-command",
    "manual",
];
pub const RECOVERY_BINARIES: &[&str] = &["git", "gh"];

/// Tokens that disqualify a `custom-command` string from auto-apply.
/// We never spawn through a shell, so these can't be interpreted as
/// shell ops at the spawn site — the regex check is here so the user
/// sees a clean rejection upstream of execFile.
pub fn has_shell_meta(s: &str) -> bool {
    // |, ;, &, <, >, `, $, (, ), \, and multi-char compounds.
    if s.contains('|')
        || s.contains(';')
        || s.contains('&')
        || s.contains('<')
        || s.contains('>')
        || s.contains('`')
        || s.contains('$')
        || s.contains('(')
        || s.contains(')')
        || s.contains('\\')
    {
        return true;
    }
    s.contains("&&") || s.contains("||") || s.contains(">>") || s.contains("<<")
}

/// `git remote -v` for `diagnose_failure`'s prompt, without the credentials
/// a remote URL can hold (`https://user:token@…`): the prompt goes to the
/// user's AI provider. `None` when git can't list the remotes.
pub(super) async fn remotes_for_prompt(folder: &Path) -> Option<String> {
    let (ok, out) = git_out(folder, &["remote", "-v"], Duration::from_secs(5)).await;
    ok.then(|| git::redact_url_credentials(&out))
}

/// The error `diagnose_failure` asks about, as its prompt carries it: without
/// the credentials a URL quoted in it can hold, as the prompt goes to the
/// user's AI provider.
pub(super) fn error_for_prompt(message: &str) -> String {
    git::redact_url_credentials(message)
}

pub async fn diagnose_failure(
    folder: String,
    error_message: String,
    tool: Option<String>,
    context: Option<String>,
    base_branch: Option<String>,
) -> Value {
    if error_message.trim().is_empty() {
        return json!({ "ok": false, "error": "no error message to diagnose" });
    }
    let base = base_branch.unwrap_or_else(|| "main".to_string());
    let path = PathBuf::from(&folder);
    let (br_ok, br_out) = git_out(
        &path,
        &["rev-parse", "--abbrev-ref", "HEAD"],
        Duration::from_secs(5),
    )
    .await;
    let (st_ok, st_out) = git_out(
        &path,
        &["status", "--porcelain", "-b"],
        Duration::from_secs(5),
    )
    .await;
    let (lg_ok, lg_out) = git_out(
        &path,
        &["log", "--oneline", "--no-decorate", "-n", "5"],
        Duration::from_secs(5),
    )
    .await;
    let remotes = remotes_for_prompt(&path).await;
    let raw_error = error_for_prompt(&error_message);
    let forms = recovery_forms_for_prompt();

    let prompt = format!(
        "You are diagnosing a Git / GitHub failure inside a Fleetify session. Read the error message and the repository state below, then emit STRICT JSON with these keys:\n\n\
- \"summary\":    1-2 sentence diagnosis of what went wrong.\n\
- \"action\":     ONE of: \"pull-rebase\" | \"force-with-lease\" | \"set-upstream\" | \"custom-command\" | \"manual\"\n\
- \"rationale\":  1-2 sentences explaining why the chosen action is the right one.\n\
- \"command\":    The single command the action runs (REQUIRED for \"custom-command\", null for \"manual\"). MUST start with \"git \" or \"gh \" — no other binaries. NO shell pipes, redirects, &&, ||, ;, backticks, $(…). One process invocation only.\n\
- \"risk\":       ONE of: \"low\" | \"medium\" | \"high\"  — your honest estimate of blast radius. Force-pushing is at least \"medium\". History rewrites are \"high\". Pull-rebase on a clean tree is \"low\".\n\n\
Rules:\n\
- Prefer the named verbs when they fit:\n\
  - \"pull-rebase\" → assumes base \"{base}\".\n\
  - \"force-with-lease\" → only when the user clearly intended to overwrite (rebased locally, remote has the pre-rebase commits).\n\
  - \"set-upstream\" → \"no upstream branch\" / \"no remote tracking\" errors.\n\
- \"custom-command\" is the escape hatch when none of the named verbs fit but a single `git` or `gh` invocation would resolve it. Examples: `gh auth refresh`, `git rebase --abort`, `git fetch origin`, `git lfs install`. Always pair it with rationale + an honest risk rating. The app runs only these commands, with remotes from the list below, plain branch names, `gh auth refresh` scopes from repo, workflow and read:org, and no global options such as `-c` or `-C`: {forms}. Anything else is shown as \"manual\".\n\
- \"manual\" is for cases that need user judgement, multiple steps, or non-git tooling (install a binary, edit a config, contact admin). Set command to null.\n\
- Be honest about risk. Conservative is better. The user sees the EXACT command before approving — no surprises.\n\n\
Output ONLY the JSON object, no prose around it, no code fence.\n\n\
# Context\n{}\n\n\
# Raw error\n{raw_error}\n\n\
# Repo state\n\
current branch: {}\n\n\
## git status -sb\n{}\n\n\
## last 5 commits\n{}\n\n\
## remotes\n{}\n",
        context.as_deref().filter(|s| !s.is_empty()).unwrap_or("Create PR failed"),
        if br_ok && !br_out.is_empty() { br_out.clone() } else { "(unknown)".to_string() },
        if st_ok { st_out } else { "(unavailable)".to_string() },
        if lg_ok { lg_out } else { "(unavailable)".to_string() },
        remotes.unwrap_or_else(|| "(unavailable)".to_string()),
    );

    let (ok, cli, raw, err) =
        run_session_cli(tool.as_deref(), &prompt, Duration::from_secs(25)).await;
    if !ok {
        return json!({ "ok": false, "error": err });
    }

    let ctx = recovery_context(&path, &base).await;
    diagnosis_from_output(&raw, &cli, &base, &ctx)
}

/// The diagnosis the renderer gets from the CLI's raw answer `raw`: its
/// JSON, with the action coerced to one of [`RECOVERY_ACTIONS`] and planned
/// by [`plan_recovery`] (else "manual"), the command it will run as
/// `command`, and the risk from [`recovery_risk`]. `base` is the branch a
/// pull-rebase pulls, and `ctx` what the checks know of the repository.
pub(super) fn diagnosis_from_output(
    raw: &str,
    cli: &str,
    base: &str,
    ctx: &RecoveryContext,
) -> Value {
    // Same JSON extraction as generate_pr_summary.
    let mut s = raw.to_string();
    if let Some(start) = s.find("```") {
        if let Some(rel_end) = s[start + 3..].find("```") {
            let mut inner = &s[start + 3..start + 3 + rel_end];
            for tag in ["json", "JSON"] {
                if let Some(stripped) = inner.strip_prefix(tag) {
                    inner = stripped.trim_start_matches(['\n', '\r', ' ']);
                    break;
                }
            }
            s = inner.trim().to_string();
        }
    }
    if let (Some(obj_start), Some(obj_end)) = (s.find('{'), s.rfind('}')) {
        if obj_end > obj_start {
            s = s[obj_start..=obj_end].to_string();
        }
    }
    let parsed: Value = match serde_json::from_str(&s) {
        Ok(v) => v,
        Err(_) => return json!({ "ok": false, "error": format!("{cli} output wasn't valid JSON") }),
    };
    let summary = match parsed.get("summary").and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => s.chars().take(500).collect::<String>(),
        _ => return json!({ "ok": false, "error": format!("{cli} response missing 'summary'") }),
    };
    let requested = parsed
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("manual");
    let mut action = if RECOVERY_ACTIONS.contains(&requested) {
        requested.to_string()
    } else {
        "manual".to_string()
    };
    let suggested = parsed
        .get("command")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // What the action will run. The dialog shows that, never the model's
    // own text: for a named action the app's command, for a custom one the
    // arguments it vetted.
    let planned = if action == "manual" {
        None
    } else {
        match plan_recovery(&action, base, suggested, ctx) {
            Ok(planned) => Some(planned),
            Err(_) => {
                action = "manual".to_string();
                None
            }
        }
    };
    let command = planned.as_ref().map(RecoveryCommand::display);
    let risk = recovery_risk(
        planned.as_ref(),
        parsed.get("risk").and_then(|v| v.as_str()),
    );
    let rationale = parsed
        .get("rationale")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(500).collect::<String>())
        .unwrap_or_default();
    json!({
        "ok": true,
        "summary": summary,
        "action": action,
        "rationale": rationale,
        "command": command,
        "risk": risk.as_str(),
        "cli": cli,
    })
}
