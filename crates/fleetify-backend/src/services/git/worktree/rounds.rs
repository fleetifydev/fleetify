//! The worktree of a session's next round.

use super::*;

/// Carve the NEXT round's worktree: a fresh, pristine checkout at
/// `<repo_root>/.fleetify-worktrees/<session_id>-r<N>` on a new branch
/// `fleet/<slug>-<sid8>-r<N>`, off the freshest `origin/<base>` (local
/// `<base>` fallback when offline). Create-before-remove — the caller
/// removes the old worktree AFTER repointing the session. Pristine, so the
/// untracked-file collision that aborts an in-place `checkout -b` cannot
/// happen.
pub async fn carve_next_round_worktree(
    project_path: &str,
    session_id: &str,
    label: Option<&str>,
    current_branch: Option<&str>,
    base_branch: Option<&str>,
) -> Result<(String, String), WorktreeError> {
    if let Some(b) = base_branch {
        check_base_name(b)?;
    }
    ensure_git_repo(project_path).await;
    if !is_git_repo(project_path).await {
        return Err(WorktreeError(format!(
            "{project_path:?} is not a git repository"
        )));
    }
    let (rc, root_out, err) = git(&["rev-parse", "--show-toplevel"], project_path).await;
    if rc != 0 {
        return Err(WorktreeError(format!("git rev-parse failed: {err}")));
    }
    let repo_root = PathBuf::from(&root_out);
    let cwd = repo_root.to_string_lossy().to_string();
    ensure_worktrees_ignored(&repo_root);

    let base = match base_branch {
        Some(b) => b.to_string(),
        None => resolve_base(project_path).await?,
    };
    // Refresh origin/<base> so the new round starts current; failure is
    // non-fatal (offline / no remote) — we fall back to the local base. In a
    // clone Fleetify manages, the fetch takes the linked GitHub token.
    let auth = crate::services::git::clone::clone_auth(&repo_root).await;
    let auth = auth.ok().flatten();
    let _ = git_with(
        &["fetch", "--end-of-options", "origin", &base],
        &cwd,
        auth.as_ref(),
    )
    .await;
    let from = {
        let (rc_ref, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/remotes/origin/{base}"),
            ],
            project_path,
        )
        .await;
        if rc_ref == 0 {
            format!("origin/{base}")
        } else {
            base.clone()
        }
    };

    let cur_round = current_branch.map(parse_round).unwrap_or(1);
    let mut n = cur_round + 1;
    let ceiling = cur_round + 100;
    loop {
        if n > ceiling {
            return Err(WorktreeError("could not find a free round slot".into()));
        }
        let new_dir = repo_root
            .join(WORKTREES_DIRNAME)
            .join(format!("{session_id}-r{n}"));
        let new_branch = compute_round_branch(label, session_id, n);
        let dir_taken = new_dir.exists();
        let (rc_b, _, _) = git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{new_branch}"),
            ],
            project_path,
        )
        .await;
        if dir_taken || rc_b == 0 {
            n += 1;
            continue;
        }
        if let Some(parent) = new_dir.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let wt_str = new_dir.to_string_lossy().to_string();
        let (rc_add, _, err_add) = git(
            &[
                "worktree",
                "add",
                "--no-track",
                "-b",
                &new_branch,
                "--end-of-options",
                &wt_str,
                &from,
            ],
            &cwd,
        )
        .await;
        if rc_add != 0 {
            return Err(WorktreeError(format!("git worktree add failed: {err_add}")));
        }
        return Ok((wt_str, new_branch));
    }
}
