//! The commit message for Quick Commit and Create PR.

use super::*;

// ── generateCommitMessage ───────────────────────────────────────
pub async fn generate_commit_message(
    folder: String,
    tool: Option<String>,
    is_initial: bool,
) -> Value {
    let path = PathBuf::from(&folder);
    let context = if is_initial {
        let (ls_ok, ls_out) =
            git_out(&path, &["ls-files", "--cached"], Duration::from_secs(5)).await;
        let (st_ok, st_out) = git_out(
            &path,
            &["diff", "--cached", "--shortstat"],
            Duration::from_secs(5),
        )
        .await;
        let files = if ls_ok {
            ls_out.lines().take(80).collect::<Vec<_>>().join("\n")
        } else {
            String::new()
        };
        let files_block = if files.is_empty() {
            "(empty)".to_string()
        } else {
            files
        };
        format!(
            "# Files in initial commit\n{files_block}\n\n# Shortstat\n{}",
            if st_ok { st_out } else { String::new() }
        )
    } else {
        // The auto-commit step stages everything (`git add -A`) BEFORE calling
        // this, so read the STAGED diff — the plain unstaged `git diff` is empty
        // by then (and untracked work never shows up in it at all).
        let (st_ok, st_out) = git_out(
            &path,
            &["diff", "--cached", "--shortstat"],
            Duration::from_secs(5),
        )
        .await;
        let (fl_ok, fl_out) = git_out(
            &path,
            &["diff", "--cached", "--name-status"],
            Duration::from_secs(5),
        )
        .await;
        let (df_ok, df_out) = git_out(
            &path,
            &["diff", "--cached", "--unified=2"],
            Duration::from_secs(8),
        )
        .await;
        let truncated = if df_ok {
            cap_diff(df_out, 30_000)
        } else {
            String::new()
        };
        format!(
            "# Shortstat\n{}\n\n# Files\n{}\n\n# Diff\n{truncated}",
            if st_ok { st_out } else { String::new() },
            if fl_ok { fl_out } else { String::new() },
        )
    };

    let prompt = format!(
        "You are writing a git commit message in the Conventional Commits format. Emit a SINGLE LINE shaped as `<type>(<scope>): <description>` (omit the `(<scope>)` part when the scope is unclear). `type` MUST be one of: feat, fix, docs, style, refactor, perf, test, build, ci, chore. The description is imperative and lowercase; the whole line is ≤72 characters, with no trailing period, no quotes, and no Markdown. Focus on WHAT changed and WHY. Output ONLY the commit message line — no preamble, no body, no explanation.\n\n{context}\n"
    );

    let (ok, cli, out, err) = run_session_cli(tool.as_deref(), &prompt, AI_COMMIT_TIMEOUT).await;
    if !ok {
        return json!({ "ok": false, "error": err });
    }
    let message = clean_commit_message(&out);
    if message.is_empty() {
        return json!({ "ok": false, "error": format!("{cli} returned an empty message") });
    }
    json!({ "ok": true, "message": message })
}

/// Turn the CLI's raw output into a commit subject: the first non-empty
/// trimmed line, wrapping quotes stripped, at most 72 characters. The limit
/// counts characters, not bytes, and never splits one: the subject is often
/// Turkish.
pub(super) fn clean_commit_message(out: &str) -> String {
    let mut message: String = out
        .split('\n')
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    while message.starts_with('"') || message.starts_with('\'') || message.starts_with('`') {
        message.remove(0);
    }
    while message.ends_with('"') || message.ends_with('\'') || message.ends_with('`') {
        message.pop();
    }
    truncate_chars(&mut message, 72);
    message
}
