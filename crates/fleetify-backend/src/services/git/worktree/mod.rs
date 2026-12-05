//! Faithful port of `app/services/worktree.py`. Per-session git
//! worktree/branch helper used by `session_manager::attach_git_setup`.
//! Auto-init for non-repo folders, language-aware `.gitignore`,
//! `fleet/<slug>-<short-id>` branch convention.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

mod branch_name;
mod branches;
mod gitignore;
mod repo;
mod rounds;

pub use branch_name::*;
pub use branches::*;
pub use gitignore::*;
pub use repo::*;
pub use rounds::*;

pub const WORKTREES_DIRNAME: &str = ".fleetify-worktrees";

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct WorktreeError(pub String);

/// Tear down a session's git worktree at `<source>/.fleetify-worktrees/<id>/`.
/// `--force` because the user is explicitly deleting the session — any
/// uncommitted state in the worktree is going away with the session, and
/// without `--force` the call fails on a dirty checkout. Idempotent:
/// missing source repo / missing worktree both noop to `true`.
pub async fn remove_worktree(source_path: &str, worktree_path: &str) -> bool {
    if source_path.is_empty() || worktree_path.is_empty() {
        return true;
    }
    if !is_git_repo(source_path).await {
        // Source repo gone — nothing to ask git to clean up; the user
        // may have deleted the project folder manually.
        let _ = std::fs::remove_dir_all(worktree_path);
        return true;
    }
    let (rc, _, _) = git(
        &["worktree", "remove", "--force", worktree_path],
        source_path,
    )
    .await;
    if rc != 0 {
        // `git worktree remove` failed (worktree directory missing,
        // already pruned, locked, …). Fall back to a manual rm so the
        // session's bytes don't linger on disk, then ask git to clean
        // its own bookkeeping.
        let _ = std::fs::remove_dir_all(worktree_path);
        let _ = git(&["worktree", "prune"], source_path).await;
    }
    true
}

/// [`remove_worktree`], only when the worktree holds no uncommitted work: no
/// change to a tracked file and no untracked file git doesn't ignore (a
/// nested repository counts). Deleting a session stashes that work first,
/// which leaves the worktree clean, so work still there means the stash
/// wasn't made, and the worktree is kept rather than lost. One that can't
/// be read is kept too. A worktree folder already gone is cleaned out of
/// git's bookkeeping as before. Returns whether it was removed.
pub async fn remove_clean_worktree(source_path: &str, worktree_path: &str) -> bool {
    if worktree_path.is_empty() || !Path::new(worktree_path).exists() {
        return remove_worktree(source_path, worktree_path).await;
    }
    let (rc, status, err) = git(
        &["status", "--porcelain", "--untracked-files=all"],
        worktree_path,
    )
    .await;
    if rc != 0 || !status.trim().is_empty() {
        tracing::warn!(
            target: "worktree",
            worktree = worktree_path,
            err = %err.trim(),
            "kept a worktree that still holds uncommitted work"
        );
        return false;
    }
    remove_worktree(source_path, worktree_path).await
}

/// `checkout`: Git-mode branch pick. `Some(B)` → the worktree checks out B
/// itself (a local tracking branch is materialised from `origin/B` when the
/// pick is remote-only). When git refuses because B is already checked out in
/// the main clone (double-checkout), fall back to carving the auto `fleet/…`
/// branch BASED on B — same shape the no-pick path produces.
pub async fn ensure_worktree(
    project_path: &str,
    session_id: &str,
    label: Option<&str>,
    base_branch: Option<&str>,
    checkout: Option<&str>,
) -> Result<(String, String), WorktreeError> {
    let checkout = checkout.map(str::trim).filter(|b| !b.is_empty());
    if let Some(b) = base_branch {
        check_base_name(b)?;
    }
    if let Some(b) = checkout {
        check_branch_name(b)?;
    }
    ensure_git_repo(project_path).await;
    if !is_git_repo(project_path).await {
        return Err(WorktreeError(format!(
            "{project_path:?} is not a git repository (auto-init failed)"
        )));
    }

    let (rc, root_out, err) = git(&["rev-parse", "--show-toplevel"], project_path).await;
    if rc != 0 {
        return Err(WorktreeError(format!("git rev-parse failed: {err}")));
    }
    let repo_root = PathBuf::from(&root_out);

    // Refuse worktree off a $HOME-rooted repo when project_path is inside it
    // (mirrors the dotfiles-in-$HOME guard).
    if let (Ok(project), Ok(repo), Some(home)) = (
        std::fs::canonicalize(project_path),
        std::fs::canonicalize(&repo_root),
        crate::services::fs::home_dir(),
    ) {
        if let Ok(home_c) = std::fs::canonicalize(&home) {
            if repo == home_c && project != home_c {
                return Err(WorktreeError(format!(
                    "Refusing worktree: {project_path:?} is inside the $HOME git repo. \
                     Pick a folder that is its own git repo to get isolated worktrees."
                )));
            }
        }
    }

    ensure_worktrees_ignored(&repo_root);

    let wt_dir = repo_root.join(WORKTREES_DIRNAME).join(session_id);
    let branch = compute_branch_name(label, session_id);

    if wt_dir.is_dir() {
        let (rc_l, list_out, _) = git(
            &["worktree", "list", "--porcelain"],
            repo_root.to_str().unwrap_or("."),
        )
        .await;
        if rc_l == 0 && list_out.contains(wt_dir.to_string_lossy().as_ref()) {
            return Ok((wt_dir.to_string_lossy().to_string(), branch));
        }
    }

    if let Some(p) = wt_dir.parent() {
        let _ = std::fs::create_dir_all(p);
    }

    let wt_str = wt_dir.to_string_lossy().to_string();
    let cwd = repo_root.to_string_lossy().to_string();

    // Git-mode direct checkout (see doc comment).
    if let Some(b) = checkout {
        let (rc_show, _, _) =
            git(&["show-ref", "--verify", &format!("refs/heads/{b}")], &cwd).await;
        if rc_show != 0 {
            // Remote-only pick — materialise the local tracking branch.
            let upstream = format!("origin/{b}");
            let _ = git(
                &["branch", "--track", "--end-of-options", b, &upstream],
                &cwd,
            )
            .await;
        }
        let (rc_add, _, err_add) =
            git(&["worktree", "add", "--end-of-options", &wt_str, b], &cwd).await;
        if rc_add == 0 {
            return Ok((wt_str, b.to_string()));
        }
        let lerr = err_add.to_lowercase();
        if !(lerr.contains("already checked out") || lerr.contains("already used")) {
            return Err(WorktreeError(format!("git worktree add failed: {err_add}")));
        }
        tracing::info!(
            branch = b,
            fallback = %branch,
            "worktree.checkout_branch busy — carving fleet branch based on it"
        );
        let (rc_fb, _, err_fb) = git(
            &[
                "worktree",
                "add",
                "-b",
                &branch,
                "--end-of-options",
                &wt_str,
                b,
            ],
            &cwd,
        )
        .await;
        if rc_fb != 0 {
            return Err(WorktreeError(format!("git worktree add failed: {err_fb}")));
        }
        return Ok((wt_str, branch));
    }

    let base = match base_branch {
        Some(b) => b.to_string(),
        None => resolve_base(project_path).await?,
    };

    let (rc, _, err) = git(
        &[
            "worktree",
            "add",
            "-b",
            &branch,
            "--end-of-options",
            &wt_str,
            &base,
        ],
        &cwd,
    )
    .await;
    if rc != 0 {
        let lerr = err.to_lowercase();
        if lerr.contains("already exists") || lerr.contains("already used") {
            let (rc2, _, err2) = git(
                &["worktree", "add", "--end-of-options", &wt_str, &branch],
                &cwd,
            )
            .await;
            if rc2 != 0 {
                return Err(WorktreeError(format!(
                    "git worktree add failed: {}",
                    if err2.is_empty() { err } else { err2 }
                )));
            }
        } else {
            return Err(WorktreeError(format!("git worktree add failed: {err}")));
        }
    }

    Ok((wt_str, branch))
}

#[cfg(test)]
mod tests;
