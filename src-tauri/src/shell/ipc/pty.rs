//! The renderer's terminals (`shell::pty`).

use std::collections::HashMap;

use crate::shell::desktop_host::TauriHost;
use crate::shell::pty;

// ── PTY ──────────────────────────────────────────────────────────
#[tauri::command]
pub async fn pty_spawn(
    app: tauri::AppHandle,
    shell: Option<String>,
    cwd: Option<String>,
    env: Option<HashMap<String, String>>,
    cols: Option<u16>,
    rows: Option<u16>,
) -> serde_json::Value {
    match pty::spawn(TauriHost::events(app), shell, cwd, env, cols, rows) {
        Ok(id) => serde_json::json!({ "ok": true, "id": id }),
        Err(e) => serde_json::json!({ "error": e }),
    }
}

#[tauri::command]
pub async fn pty_write(id: String, data: String) -> serde_json::Value {
    match pty::write(&id, &data) {
        Ok(_) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "error": e }),
    }
}

#[tauri::command]
pub async fn pty_resize(id: String, cols: u16, rows: u16) -> serde_json::Value {
    match pty::resize(&id, cols, rows) {
        Ok(_) => serde_json::json!({ "ok": true }),
        Err(e) => serde_json::json!({ "ok": false, "error": e }),
    }
}

#[tauri::command]
pub async fn pty_kill(id: String) -> serde_json::Value {
    let _ = pty::kill(&id);
    serde_json::json!({ "ok": true })
}

/// All output a PTY has emitted so far. The in-chat login card polls this to
/// recover the device-OAuth URL/code that a child prints in the first few ms —
/// before an async `pty:data:<id>` listener has finished registering, so those
/// events would otherwise be dropped. `ok:false` once the child has exited;
/// for a while after it exited on its own, `exited` + `exitCode` and its last
/// output still come back (a sign-in reads why it failed from them).
#[tauri::command]
pub async fn pty_buffer(id: String) -> serde_json::Value {
    match pty::snapshot(&id) {
        Some(pty::Output::Running(data)) => serde_json::json!({ "ok": true, "data": data }),
        Some(pty::Output::Exited { output, code }) => serde_json::json!({
            "ok": false,
            "data": output,
            "exited": true,
            "exitCode": code,
        }),
        None => serde_json::json!({ "ok": false, "data": "" }),
    }
}
