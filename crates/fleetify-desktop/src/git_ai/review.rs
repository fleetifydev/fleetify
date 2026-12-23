//! The pre-PR review.

use super::*;

// ── reviewDiff ──────────────────────────────────────────────────
pub async fn review_diff(
    folder: String,
    base_branch: Option<String>,
    tool: Option<String>,
) -> Value {
    let base = base_branch.unwrap_or_else(|| "main".to_string());
    if let Some(bad) = git::bad_branch_name(&base) {
        return bad;
    }
    let path = PathBuf::from(&folder);
    let range = format!("{base}...HEAD");

    let (cf_ok, cf_out) = git_out(
        &path,
        &["diff", "--name-status", "--end-of-options", &range, "--"],
        Duration::from_secs(5),
    )
    .await;
    let (cd_ok, cd_out) = git_out(
        &path,
        &["diff", "--unified=3", "--end-of-options", &range, "--"],
        Duration::from_secs(8),
    )
    .await;
    let (wd_ok, wd_out) = git_out(&path, &["diff", "--unified=3"], Duration::from_secs(8)).await;
    let (st_ok, st_out) = git_out(
        &path,
        &["diff", "--shortstat", "--end-of-options", &range, "--"],
        Duration::from_secs(5),
    )
    .await;

    let committed = if cd_ok { cd_out } else { String::new() };
    let working = if wd_ok { wd_out } else { String::new() };
    let trunc_committed = cap_diff(committed, 50_000);
    let trunc_working = cap_diff(working, 20_000);

    if trunc_committed.is_empty() && trunc_working.is_empty() {
        return json!({ "ok": false, "error": format!("No diff to review against {base}.") });
    }

    let prompt = format!(
        "You are doing a code review for a Fleetify session before the user opens a pull request. Read the diff below and produce a focused review in Markdown.\n\n\
Structure:\n\
- Lead with a 1–2 sentence summary of what changed.\n\
- \"## Findings\" — bullet list grouped as **Must fix** / **Should consider** / **Looks good**. Cite file paths + line numbers when relevant. Skip categories that are empty (don't write \"Must fix: none\").\n\
- \"## Tests\" — 1–2 sentences on test coverage and what remains untested.\n\
- Keep it under 400 words total. Be direct; no filler.\n\n\
Do NOT wrap the output in code fences. Output Markdown directly.\n\n\
# Shortstat\n{}\n\n\
# Files\n{}\n\n\
# Committed diff (since {base})\n{}\n\n\
# Working-tree diff (uncommitted)\n{}\n",
        if st_ok { st_out } else { String::new() },
        if cf_ok { cf_out } else { String::new() },
        if trunc_committed.is_empty() { "(no committed changes)".to_string() } else { trunc_committed },
        if trunc_working.is_empty() { "(none)".to_string() } else { trunc_working },
    );

    let (ok, cli, out, err) = run_session_cli(tool.as_deref(), &prompt, AI_REVIEW_TIMEOUT).await;
    if !ok {
        return json!({ "ok": false, "error": err });
    }
    json!({ "ok": true, "review": out, "cli": cli })
}
