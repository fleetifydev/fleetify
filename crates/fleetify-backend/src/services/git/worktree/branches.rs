//! A session's own branch in the project, and deleting a local branch.

use super::*;

pub async fn ensure_session_branch(
    project_path: &str,
    session_id: &str,
    label: Option<&str>,
    base_branch: Option<&str>,
) -> Result<String, WorktreeError> {
    if let Some(b) = base_branch {
        check_base_name(b)?;
    }
    ensure_git_repo(project_path).await;
    if !is_git_repo(project_path).await {
        return Err(WorktreeError(format!(
            "{project_path:?} is not a git repository (auto-init failed)"
        )));
    }

    // Reuse user's current non-default branch (no explicit base).
    if base_branch.is_none() {
        let current = current_branch(project_path).await;
        let default = detect_default_branch(project_path).await;
        if let (Some(c), Some(d)) = (current, default) {
            if c != d {
                return Ok(c);
            }
        }
    }

    let branch = compute_branch_name(label, session_id);
    let (rc, _, _) = git(
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
        project_path,
    )
    .await;
    if rc == 0 {
        let (rc_c, _, err) = git(
            &["checkout", "--end-of-options", &branch, "--"],
            project_path,
        )
        .await;
        if rc_c != 0 {
            return Err(WorktreeError(format!(
                "branch '{branch}' exists but checkout failed: {err}"
            )));
        }
        return Ok(branch);
    }

    let base = match base_branch {
        Some(b) => b.to_string(),
        None => {
            let (rc_h, head, err) = git(&["rev-parse", "--abbrev-ref", "HEAD"], project_path).await;
            if rc_h != 0 {
                return Err(WorktreeError(format!("could not resolve HEAD: {err}")));
            }
            if head.is_empty() {
                "HEAD".into()
            } else {
                head
            }
        }
    };

    let (rc, _, err) = git(
        &["checkout", "-b", &branch, "--end-of-options", &base, "--"],
        project_path,
    )
    .await;
    if rc != 0 {
        return Err(WorktreeError(format!(
            "git checkout -b {branch} {base} failed: {err}"
        )));
    }
    Ok(branch)
}

/// Delete a local branch (`git branch -D`). Idempotent at the call site:
/// returns true on success; a missing branch returns false but is harmless
/// to the caller (best-effort teardown).
pub async fn delete_local_branch(repo_root: &str, branch: &str) -> bool {
    if branch.is_empty() {
        return true;
    }
    if check_branch_name(branch).is_err() {
        return false;
    }
    let (rc, _, _) = git(&["branch", "-D", "--end-of-options", branch], repo_root).await;
    rc == 0
}
