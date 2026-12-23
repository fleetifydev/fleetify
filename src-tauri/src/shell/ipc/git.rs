//! Git commands: thin wrappers around `shell::git`, and the `.git/HEAD`
//! watcher.

use std::path::PathBuf;

use tauri::Manager;

use crate::shell::desktop_host::TauriHost;
use crate::shell::{config, git, head_watcher};

// ── git ──────────────────────────────────────────────────────────
#[tauri::command]
pub async fn git_get_context(folder: String) -> serde_json::Value {
    git::get_context(&PathBuf::from(folder)).await
}
/// Cheap, pollable working-tree diff (branch + uncommitted +/-) for the
/// sidebar hover preview. Two git calls vs `git_get_context`'s five-plus.
#[tauri::command]
pub async fn git_working_diff(folder: String) -> serde_json::Value {
    git::working_diff(&PathBuf::from(folder)).await
}
/// gh CLI status probe. Reads from the integrations cache primed by
/// `warm_at_boot`; falls back to a live probe (three subprocesses) when
/// the cache is cold, then stores the fresh snapshot so subsequent
/// reads from Settings → Integrations return without the spinner.
/// Passing `refresh: true` skips the cache and re-probes — used by the
/// post-auth refresh path in the renderer.
#[tauri::command]
pub async fn git_has_gh_cli(refresh: Option<bool>) -> serde_json::Value {
    if !refresh.unwrap_or(false) {
        if let Some(cached) = crate::shell::integrations_cache::get_gh_cli() {
            return cached;
        }
    }
    let fresh = git::has_gh_cli().await;
    crate::shell::integrations_cache::set_gh_cli(fresh.clone());
    fresh
}
#[tauri::command]
pub async fn git_has_git() -> serde_json::Value {
    git::has_git().await
}
#[tauri::command]
pub async fn git_list_branches(folder: String) -> serde_json::Value {
    git::list_branches(&PathBuf::from(folder)).await
}
#[tauri::command]
pub async fn git_set_base_branch(folder: String, branch: String) -> serde_json::Value {
    git::set_base_branch(&PathBuf::from(folder), &branch).await
}
#[tauri::command]
pub async fn git_checkout(
    folder: String,
    branch: String,
    force: Option<bool>,
) -> serde_json::Value {
    git::checkout(&PathBuf::from(folder), &branch, force.unwrap_or(false)).await
}
#[tauri::command]
pub async fn git_commit(folder: String, message: String) -> serde_json::Value {
    git::commit(&PathBuf::from(folder), &message).await
}
/// What the sidebar saves before it deletes a session (`git::snapshot`): a
/// named stash of the session's own worktree. None in a main checkout or in
/// the folder of a session that runs in a terminal. A commit the user asks
/// for goes through `git_commit`.
#[tauri::command]
pub async fn git_snapshot(folder: String, message: String) -> serde_json::Value {
    git::snapshot(&PathBuf::from(folder), &message).await
}
#[tauri::command]
pub async fn git_push(folder: String) -> serde_json::Value {
    git::push(&PathBuf::from(folder)).await
}
#[tauri::command]
pub async fn git_ensure_repo(
    folder: String,
    name: Option<String>,
    email: Option<String>,
) -> serde_json::Value {
    git::ensure_repo(&PathBuf::from(folder), name.as_deref(), email.as_deref()).await
}
#[tauri::command]
pub async fn git_pull_latest(folder: String, base_branch: String) -> serde_json::Value {
    git::pull_latest(&PathBuf::from(folder), &base_branch).await
}
#[tauri::command]
pub async fn git_diff_summary(folder: String, base_branch: String) -> serde_json::Value {
    git::diff_summary(&PathBuf::from(folder), &base_branch).await
}
#[tauri::command]
pub async fn git_open_pr(folder: String, pr_number: Option<i64>) -> serde_json::Value {
    git::open_pr(&PathBuf::from(folder), pr_number).await
}
/// IPC: create a pull request. `method` selects the auth path:
/// "gh" | "cli" → GitHub CLI only, "oauth" | "link" → Fleetify OAuth
/// link only, omitted → legacy gh-first / link-fallback. Renderer
/// pulls the value from `localStorage["fleet:github-auth-method"]`
/// so the onboarding choice is honoured exactly.
// 9 args is two over the default 7; refactor to a struct is out of scope for this cleanup.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn git_create_pr(
    app: tauri::AppHandle,
    folder: String,
    title: String,
    body: Option<String>,
    base: Option<String>,
    draft: Option<bool>,
    #[allow(non_snake_case)] featureBranch: Option<String>,
    tool: Option<String>,
    method: Option<String>,
    user_initiated: Option<bool>,
) -> serde_json::Value {
    // Settings → General → Attribution, read fresh for every PR so a change
    // applies without a restart. No data dir → the default (on).
    let attribution = app
        .path()
        .app_data_dir()
        .map(|dir| config::git_attribution_from(&config::load_config_from(&dir)))
        .unwrap_or(true);
    git::create_pr(
        &PathBuf::from(folder),
        &title,
        body.as_deref(),
        base.as_deref(),
        draft.unwrap_or(false),
        featureBranch.as_deref(),
        tool.as_deref(),
        method.as_deref(),
        attribution,
        // Set by the Create PR button and the PR dialog only; the PR the
        // strip opens on its own, and a caller that doesn't say, run as
        // Fleetify's own.
        user_initiated == Some(true),
    )
    .await
}
// PR list/status/ready/merge route through `git_host`, which picks the gh or
// REST backend from the user's auth method. `auth_method` is the renderer's
// explicit choice ("gh"|"oauth"); `auth_stored` is the remembered choice. Both
// optional — absent → probe-based routing (OAuth link over gh). Renderer wires
// them in Plan B; existing callers keep working as None.
#[tauri::command]
pub async fn git_get_pr_status(
    folder: String,
    pr_number: Option<u64>,
    auth_method: Option<String>,
    auth_stored: Option<String>,
) -> serde_json::Value {
    crate::shell::git_host::host_get_pr_status(
        &PathBuf::from(folder),
        auth_method.as_deref(),
        auth_stored.as_deref(),
        pr_number,
    )
    .await
}

#[tauri::command]
pub async fn git_list_prs(
    folder: String,
    limit: Option<u32>,
    auth_method: Option<String>,
    auth_stored: Option<String>,
) -> serde_json::Value {
    crate::shell::git_host::host_list_prs(
        &PathBuf::from(folder),
        auth_method.as_deref(),
        auth_stored.as_deref(),
        limit.unwrap_or(50),
    )
    .await
}
#[tauri::command]
pub async fn git_merge_pr(
    folder: String,
    pr_number: u64,
    method: Option<String>,
    auth_method: Option<String>,
    auth_stored: Option<String>,
) -> serde_json::Value {
    crate::shell::git_host::host_merge_pr(
        &PathBuf::from(folder),
        auth_method.as_deref(),
        auth_stored.as_deref(),
        pr_number,
        method.as_deref().unwrap_or("merge"),
    )
    .await
}

#[tauri::command]
pub async fn git_delete_remote_branch(
    folder: String,
    branch: String,
    auth_method: Option<String>,
    auth_stored: Option<String>,
) -> serde_json::Value {
    crate::shell::git_host::host_delete_remote_branch(
        &PathBuf::from(folder),
        auth_method.as_deref(),
        auth_stored.as_deref(),
        &branch,
    )
    .await
}

#[tauri::command]
pub async fn git_pr_ready(
    folder: String,
    pr_number: u64,
    auth_method: Option<String>,
    auth_stored: Option<String>,
) -> serde_json::Value {
    crate::shell::git_host::host_pr_ready(
        &PathBuf::from(folder),
        auth_method.as_deref(),
        auth_stored.as_deref(),
        pr_number,
    )
    .await
}
#[tauri::command]
pub async fn git_rerun_check_job(
    folder: String,
    job_id: u64,
    auth_method: Option<String>,
    auth_stored: Option<String>,
) -> serde_json::Value {
    crate::shell::git_host::host_rerun_check_job(
        &PathBuf::from(folder),
        auth_method.as_deref(),
        auth_stored.as_deref(),
        job_id,
    )
    .await
}

#[tauri::command]
pub async fn git_rerun_failed_checks(
    folder: String,
    run_ids: Vec<u64>,
    auth_method: Option<String>,
    auth_stored: Option<String>,
) -> serde_json::Value {
    crate::shell::git_host::host_rerun_failed_checks(
        &PathBuf::from(folder),
        auth_method.as_deref(),
        auth_stored.as_deref(),
        &run_ids,
    )
    .await
}

#[tauri::command]
pub async fn git_sync_main(folder: String, base_branch: String) -> serde_json::Value {
    git::sync_main(&PathBuf::from(folder), &base_branch).await
}
#[tauri::command]
pub async fn git_fetch_base(folder: String, base_branch: String) -> serde_json::Value {
    git::fetch_base(&PathBuf::from(folder), &base_branch).await
}
#[tauri::command]
pub async fn git_carve_next_round(
    folder: String,
    branch: String,
    base_branch: String,
) -> serde_json::Value {
    git::carve_next_round(&PathBuf::from(folder), &branch, &base_branch).await
}
#[tauri::command]
pub async fn git_preflight_check(folder: String) -> serde_json::Value {
    git::preflight_check(&PathBuf::from(folder)).await
}

// ── .git/HEAD watcher (renderer branch strip) ────────────────────
#[tauri::command]
pub async fn git_watch_head(
    app: tauri::AppHandle,
    folder: String,
    key: String,
) -> serde_json::Value {
    head_watcher::watch(std::sync::Arc::new(TauriHost::new(app)), &folder, &key).await
}

#[tauri::command]
pub async fn git_unwatch_head(key: String) -> serde_json::Value {
    head_watcher::unwatch(&key)
}
