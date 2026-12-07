//! Settings → Account → Devices: the account's devices and sign-ins, and
//! signing them out (`shell::account_devices`). Tokens never cross IPC.

use crate::shell::account_devices;

#[tauri::command]
pub async fn account_devices_list() -> serde_json::Value {
    account_devices::list().await
}

#[tauri::command]
pub async fn account_device_rename(id: String, name: String) -> serde_json::Value {
    account_devices::rename(&id, &name).await
}

#[tauri::command]
pub async fn account_device_hide(id: String) -> serde_json::Value {
    account_devices::hide(&id).await
}

#[tauri::command]
pub async fn account_device_sign_out(id: String) -> serde_json::Value {
    account_devices::sign_out_device(&id).await
}

#[tauri::command]
pub async fn account_session_sign_out(id: String) -> serde_json::Value {
    account_devices::sign_out_browser(&id).await
}

#[tauri::command]
pub async fn account_sign_out_all() -> serde_json::Value {
    account_devices::sign_out_all().await
}
