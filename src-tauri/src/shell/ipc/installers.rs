//! Installers for the agent CLIs, Ollama and the Python runtime.

use crate::shell::installers;

#[tauri::command]
pub async fn shell_install_provider(tool_key: String) -> serde_json::Value {
    installers::install_provider(tool_key).await
}

#[tauri::command]
pub async fn shell_install_ollama() -> serde_json::Value {
    installers::install_ollama().await
}

#[tauri::command]
pub async fn shell_check_python_runtime() -> serde_json::Value {
    installers::check_python_runtime().await
}
