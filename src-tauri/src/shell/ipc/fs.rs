//! The plugin scaffold and the project root.

use std::collections::HashMap;

use crate::shell::plugin_scaffold::scaffold_plugin_impl;

#[tauri::command]
pub async fn fs_scaffold_plugin(
    parent_folder: String,
    plugin_slug: String,
    files: HashMap<String, String>,
) -> serde_json::Value {
    scaffold_plugin_impl(&parent_folder, &plugin_slug, &files)
}

#[tauri::command]
pub async fn fs_get_project_root() -> String {
    std::env::current_dir()
        .ok()
        .and_then(|p| p.to_str().map(String::from))
        .unwrap_or_default()
}
