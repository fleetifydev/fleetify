//! Settings → Models and Agents: provider keys, accounts, agent logins and
//! the connection test.

use crate::shell::desktop_host::TauriHost;
use crate::shell::providers;

#[tauri::command]
pub async fn providers_list_catalog(app: tauri::AppHandle) -> serde_json::Value {
    providers::list_catalog(&TauriHost::new(app)).await
}

#[tauri::command]
pub async fn providers_set_key(
    app: tauri::AppHandle,
    id: String,
    key: String,
) -> serde_json::Value {
    providers::set_key(&TauriHost::new(app), id, key).await
}

#[tauri::command]
pub async fn providers_get_key_preview(id: String) -> serde_json::Value {
    providers::get_key_preview(id).await
}

#[tauri::command]
pub async fn providers_delete_key(app: tauri::AppHandle, id: String) -> serde_json::Value {
    providers::delete_key(&TauriHost::new(app), id).await
}

#[tauri::command]
pub async fn providers_set_account_key(
    app: tauri::AppHandle,
    id: String,
    account_id: String,
    key: String,
) -> serde_json::Value {
    providers::set_account_key(&TauriHost::new(app), id, account_id, key).await
}

#[tauri::command]
pub async fn providers_get_account_key_preview(
    id: String,
    account_id: String,
) -> serde_json::Value {
    providers::get_account_key_preview(id, account_id).await
}

#[tauri::command]
pub async fn providers_delete_account_key(
    app: tauri::AppHandle,
    id: String,
    account_id: String,
) -> serde_json::Value {
    providers::delete_account_key(&TauriHost::new(app), id, account_id).await
}

#[tauri::command]
pub async fn agent_login_default(
    app: tauri::AppHandle,
    id: String,
    account_id: Option<String>,
) -> serde_json::Value {
    providers::agent_login_default(TauriHost::events(app), id, account_id).await
}

#[tauri::command]
pub async fn agent_login_submit(pty_id: String, text: String) -> serde_json::Value {
    providers::agent_login_submit(pty_id, text).await
}

#[tauri::command]
pub async fn agent_add_provider_key(
    id: String,
    provider: String,
    key: String,
    account_id: Option<String>,
) -> serde_json::Value {
    providers::agent_add_provider_key(id, provider, key, account_id).await
}

#[tauri::command]
pub async fn providers_set_enabled(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
) -> serde_json::Value {
    providers::set_enabled(&TauriHost::new(app), id, enabled).await
}

#[tauri::command]
pub async fn providers_set_connected_bulk(
    app: tauri::AppHandle,
    connected: std::collections::HashMap<String, bool>,
    enabled_agents: Option<Vec<String>>,
) -> serde_json::Value {
    providers::set_connected_bulk(&TauriHost::new(app), connected, enabled_agents).await
}

#[tauri::command]
pub async fn providers_set_default(
    app: tauri::AppHandle,
    id: String,
    model: Option<String>,
) -> serde_json::Value {
    providers::set_default(&TauriHost::new(app), id, model).await
}

#[tauri::command]
pub async fn providers_test_connection(
    app: tauri::AppHandle,
    id: String,
    key: String,
) -> serde_json::Value {
    providers::test_connection(&TauriHost::new(app), id, key).await
}

#[tauri::command]
pub async fn providers_set_enabled_models(
    app: tauri::AppHandle,
    id: String,
    models: Vec<String>,
) -> serde_json::Value {
    providers::set_enabled_models(&TauriHost::new(app), id, models).await
}

#[tauri::command]
pub async fn providers_set_cloudflare_account_id(
    app: tauri::AppHandle,
    account_id: String,
) -> serde_json::Value {
    providers::set_cloudflare_account_id(&TauriHost::new(app), account_id).await
}
