//! The PR title and body for Create PR.

use super::*;

// ── generatePRSummary ───────────────────────────────────────────
/// Diff context for the PR summary prompt. `uncommitted` marks the fallback
/// case: the branch has no commits against the base yet, so the context came
/// from the working tree instead of the commit range.
#[derive(Debug, Default, PartialEq)]
pub struct PrSummaryContext {
    pub log: String,
    pub stat: String,
    pub files: String,
    pub diff: String,
    pub uncommitted: bool,
}

/// Build the diff context for {@link generate_pr_summary}.
///
/// The commit range is empty whenever the branch has no commits yet — the
/// normal state when the PR dialog is opened BEFORE `create_pr_via_gh` runs its
/// `git add -A` + auto-commit. Handing the CLI `(no commits)` plus an empty
/// diff doesn't make it fast: it makes it go read the repo itself to work out
/// what changed, which blew past the timeout every time (measured against
/// `claude --print`: 5.7 s with a real diff, 36.5 s with an empty one, on a
/// 25 s budget). So fall back to the working-tree diff — the same context
/// `review_diff` already uses — and the model answers from what it was given.
///
/// `None` means the range couldn't be read at all (not a repo / bad base).
pub async fn pr_summary_context(path: &Path, base: &str) -> Option<PrSummaryContext> {
    // The base comes from the renderer: git takes `--output=…` for an option.
    if !fleetify_core::git::is_valid_branch_name(base) {
        return None;
    }
    let range_dot3 = format!("{base}...HEAD");
    let range_dot2 = format!("{base}..HEAD");

    let (files_ok, files_out) = git_out(
        path,
        &[
            "diff",
            "--name-status",
            "--end-of-options",
            &range_dot3,
            "--",
        ],
        Duration::from_secs(5),
    )
    .await;
    let (log_ok, log_out) = git_out(
        path,
        &[
            "log",
            "--oneline",
            "--no-decorate",
            "--end-of-options",
            &range_dot2,
            "--",
        ],
        Duration::from_secs(5),
    )
    .await;
    let (stat_ok, stat_out) = git_out(
        path,
        &["diff", "--shortstat", "--end-of-options", &range_dot3, "--"],
        Duration::from_secs(5),
    )
    .await;
    let (diff_ok, diff_out) = git_out(
        path,
        &["diff", "--unified=2", "--end-of-options", &range_dot3, "--"],
        Duration::from_secs(8),
    )
    .await;
    if !files_ok || !log_ok {
        return None;
    }

    let mut ctx = PrSummaryContext {
        log: log_out,
        stat: if stat_ok { stat_out } else { String::new() },
        files: files_out,
        diff: if diff_ok { diff_out } else { String::new() },
        uncommitted: false,
    };
    if ctx.diff.trim().is_empty() {
        let (wd_ok, wd_out) = git_out(
            path,
            &["diff", "--unified=2", "HEAD"],
            Duration::from_secs(8),
        )
        .await;
        if wd_ok && !wd_out.trim().is_empty() {
            ctx.uncommitted = true;
            ctx.diff = wd_out;
            let (wf_ok, wf_out) = git_out(
                path,
                &["diff", "--name-status", "HEAD"],
                Duration::from_secs(5),
            )
            .await;
            if wf_ok && !wf_out.trim().is_empty() {
                ctx.files = wf_out;
            }
            let (ws_ok, ws_out) = git_out(
                path,
                &["diff", "--shortstat", "HEAD"],
                Duration::from_secs(5),
            )
            .await;
            if ws_ok {
                ctx.stat = ws_out;
            }
        }
    }
    Some(ctx)
}

pub async fn generate_pr_summary(
    folder: String,
    base_branch: Option<String>,
    tool: Option<String>,
) -> Value {
    let base = base_branch.unwrap_or_else(|| "main".to_string());
    let path = PathBuf::from(&folder);

    let Some(ctx) = pr_summary_context(&path, &base).await else {
        return json!({ "ok": false, "error": "couldn't read diff" });
    };
    let PrSummaryContext {
        log: log_out,
        stat: stat_out,
        files: files_out,
        diff,
        uncommitted,
    } = ctx;
    let truncated = cap_diff(diff, 60_000);

    let prompt = format!(
        "You are drafting a GitHub pull request. Read the diff below and emit STRICT JSON with two keys:\n\
- \"title\": ≤72 characters, imperative voice, no trailing period\n\
- \"body\":  Markdown. Lead with a 1-2 sentence summary of what changed and why. Then a \"## Changes\" section with 3–6 bullet points grouping related edits. Do not list every file. End with \"## Test plan\" listing what should be verified, as a bulleted checklist of TODOs.\n\n\
Output ONLY the JSON object, no prose around it, no code fence.\n\n\
# Commits since {base}\n{}\n\n\
# Shortstat\n{}\n\n\
# Files\n{}\n\n\
# {}\n{truncated}\n",
        if log_out.is_empty() { "(no commits)".to_string() } else { log_out },
        stat_out,
        if files_out.is_empty() { "(no files)".to_string() } else { files_out },
        if uncommitted { "Diff (uncommitted working tree — this is what the PR will contain)" } else { "Diff" },
    );

    let (ok, cli, raw, err) = run_session_cli(tool.as_deref(), &prompt, AI_SUMMARY_TIMEOUT).await;
    if !ok {
        return json!({ "ok": false, "error": err });
    }

    // Strip ```json ... ``` fence if present, then extract the first
    // balanced {...} block in case the model wrapped chatter around it.
    let mut s = raw;
    if let Some(start) = s.find("```") {
        if let Some(rel_end) = s[start + 3..].find("```") {
            let mut inner = &s[start + 3..start + 3 + rel_end];
            // Drop a leading "json\n" tag if present.
            if let Some(stripped) = inner.strip_prefix("json") {
                inner = stripped.trim_start_matches(['\n', '\r', ' ']);
            } else if let Some(stripped) = inner.strip_prefix("JSON") {
                inner = stripped.trim_start_matches(['\n', '\r', ' ']);
            }
            s = inner.trim().to_string();
        }
    }
    if let (Some(obj_start), Some(obj_end)) = (s.find('{'), s.rfind('}')) {
        if obj_end > obj_start {
            s = s[obj_start..=obj_end].to_string();
        }
    }
    let parsed: Result<Value, _> = serde_json::from_str(&s);
    if let Ok(v) = parsed {
        let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
        let body = v.get("body").and_then(|x| x.as_str()).unwrap_or("");
        if !title.is_empty() && !body.is_empty() {
            let t = if title.chars().count() > 72 {
                title.chars().take(72).collect::<String>()
            } else {
                title.to_string()
            };
            return json!({ "ok": true, "title": t, "body": body });
        }
    }
    json!({ "ok": false, "error": format!("{cli} output wasn't valid JSON") })
}
