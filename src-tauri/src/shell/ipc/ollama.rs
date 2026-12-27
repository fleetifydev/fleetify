//! Ollama: the server the app talks to, its models, pulls and deletes.

use crate::shell::desktop_host::TauriHost;
use crate::shell::ollama;

#[tauri::command]
pub async fn providers_ollama_probe(
    app: tauri::AppHandle,
    base_url: Option<String>,
) -> serde_json::Value {
    ollama::probe(&TauriHost::new(app), base_url).await
}

#[tauri::command]
pub async fn providers_ollama_ps(
    app: tauri::AppHandle,
    base_url: Option<String>,
) -> serde_json::Value {
    ollama::ps(&TauriHost::new(app), base_url).await
}

#[tauri::command]
pub async fn providers_ollama_pull(
    app: tauri::AppHandle,
    model: String,
    base_url: Option<String>,
) -> serde_json::Value {
    ollama::pull(&TauriHost::new(app), model, base_url).await
}

#[tauri::command]
pub async fn providers_ollama_pull_cancel(model: String) -> serde_json::Value {
    ollama::pull_cancel(model).await
}

#[tauri::command]
pub async fn providers_ollama_delete(
    app: tauri::AppHandle,
    model: String,
    base_url: Option<String>,
) -> serde_json::Value {
    ollama::delete(&TauriHost::new(app), model, base_url).await
}

#[tauri::command]
pub async fn providers_set_ollama_base_url(
    app: tauri::AppHandle,
    base_url: String,
) -> serde_json::Value {
    ollama::set_base_url(&TauriHost::new(app), base_url).await
}

#[tauri::command]
pub async fn providers_set_ollama_cloud_base_url(
    app: tauri::AppHandle,
    base_url: String,
) -> serde_json::Value {
    ollama::set_cloud_base_url(&TauriHost::new(app), base_url).await
}
