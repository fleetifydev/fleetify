//! The GitHub link (Fleetify cloud OAuth) and `gh auth login`.

use fleetify_desktop::host::DesktopHost;

use crate::shell::desktop_host::TauriHost;
use crate::shell::{gh_login, github_link};

// ── GitHub link (Fleetify cloud OAuth fallback) ──────────────────
#[tauri::command]
pub async fn github_get_link() -> serde_json::Value {
    match github_link::get_link().await {
        Some(l) => serde_json::json!({ "ok": true, "link": github_link::public_link(&l) }),
        None => serde_json::json!({ "ok": true, "link": null }),
    }
}

#[tauri::command]
pub async fn github_begin_oauth(app: tauri::AppHandle, mode: Option<String>) -> serde_json::Value {
    // "connect" (default) → link identity / instant relink.
    // "install" → add another org/account via the install picker.
    let mode = mode.unwrap_or_else(|| "connect".to_string());
    let host = TauriHost::new(app);
    // Without a data folder, the working directory keeps the device id.
    let dir = host.data_dir().unwrap_or_else(|| ".".into());
    let r = github_link::begin_oauth(&host, &dir, &mode).await;
    // Refresh the backend clone token now that a link may exist.
    github_link::push_clone_token().await;
    // A link may now exist → the auto-detected PR-auth backend can change.
    crate::shell::integrations_cache::invalidate_auth_method();
    r
}

#[tauri::command]
pub async fn github_cancel_oauth() -> serde_json::Value {
    github_link::cancel_oauth().await
}

#[tauri::command]
pub async fn github_refresh_link(app: tauri::AppHandle) -> serde_json::Value {
    let r = github_link::refresh_link(&TauriHost::new(app)).await;
    github_link::push_clone_token().await;
    // Token rotated — re-resolve the PR-auth backend on the next op.
    crate::shell::integrations_cache::invalidate_auth_method();
    r
}

#[tauri::command]
pub async fn github_disconnect(app: tauri::AppHandle) -> serde_json::Value {
    github_link::disconnect(&TauriHost::new(app)).await;
    // Clear the backend clone token — no link anymore.
    github_link::push_clone_token().await;
    // Link gone → drop the cached auth method so PR ops re-resolve.
    crate::shell::integrations_cache::invalidate_auth_method();
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn github_open_installation() -> serde_json::Value {
    github_link::open_installation().await
}

#[tauri::command]
pub async fn github_list_repos(app: tauri::AppHandle) -> serde_json::Value {
    github_link::list_repos(&TauriHost::new(app)).await
}

#[tauri::command]
pub async fn github_list_installations(app: tauri::AppHandle) -> serde_json::Value {
    github_link::list_installations(&TauriHost::new(app)).await
}

// ── gh auth login + GitHub auth check ─────────────────────────────
#[tauri::command]
pub async fn gh_auth_login_launch() -> serde_json::Value {
    gh_login::login_launch().await
}

#[tauri::command]
pub async fn gh_auth_login_capture(app: tauri::AppHandle) -> serde_json::Value {
    gh_login::login_capture(TauriHost::events(app)).await
}

#[tauri::command]
pub async fn gh_auth_login_cancel() -> serde_json::Value {
    gh_login::login_cancel().await
}

// `window.electronAPI.checkGithubAuth()` → `{ ok, login? , error? }`.
#[tauri::command]
pub async fn shell_check_github_auth() -> serde_json::Value {
    gh_login::check_auth().await
}
