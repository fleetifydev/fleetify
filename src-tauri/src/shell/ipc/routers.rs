//! Settings → Routers.

use crate::shell::desktop_host::TauriHost;
use crate::shell::routers;

#[tauri::command]
pub async fn routers_list_routers(app: tauri::AppHandle) -> serde_json::Value {
    routers::list_routers(&TauriHost::new(app)).await
}

#[tauri::command]
pub async fn routers_connect(
    app: tauri::AppHandle,
    id: String,
    secret: String,
    metadata: serde_json::Value,
) -> serde_json::Value {
    routers::connect(&TauriHost::new(app), id, secret, metadata).await
}

#[tauri::command]
pub async fn routers_disconnect(app: tauri::AppHandle, id: String) -> serde_json::Value {
    routers::disconnect(&TauriHost::new(app), id).await
}

#[tauri::command]
pub async fn routers_set_active(
    app: tauri::AppHandle,
    category: String,
    id: String,
) -> serde_json::Value {
    routers::set_active(&TauriHost::new(app), category, id).await
}

#[tauri::command]
pub async fn routers_set_master_toggle(app: tauri::AppHandle, enabled: bool) -> serde_json::Value {
    routers::set_master_toggle(&TauriHost::new(app), enabled).await
}

#[tauri::command]
pub async fn routers_get_key_preview(id: String) -> serde_json::Value {
    routers::get_key_preview(id).await
}

#[tauri::command]
pub async fn routers_test_router(app: tauri::AppHandle, id: String) -> serde_json::Value {
    routers::test_router(&TauriHost::new(app), id).await
}
