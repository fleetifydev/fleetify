//! Logs, the diagnostics zip and feedback.

use std::path::PathBuf;

use crate::shell::{diagnostics, feedback, logging};

// ── Logging IPC ──────────────────────────────────────────────────────
// Three commands:
//   • `app_log`         — renderer routes structured events into the
//                         backend's tracing pipeline. Both stderr and
//                         the on-disk file pick them up.
//   • `logs_export`     — bundle the last N days of logs + a system
//                         info JSON + a sanitized config snapshot into
//                         a single .zip the user can attach to a bug
//                         report. Returns the absolute path.
//   • `logs_open_folder` — reveal the log directory in Explorer /
//                          Finder / xdg-open. Power-user shortcut.

#[tauri::command]
pub fn app_log(
    level: String,
    target: String,
    message: String,
    fields: Option<serde_json::Value>,
) -> serde_json::Value {
    logging::write_renderer_event(&level, &target, &message, fields);
    serde_json::json!({ "ok": true })
}

#[tauri::command]
pub async fn logs_export(app: tauri::AppHandle) -> serde_json::Value {
    use tauri_plugin_dialog::DialogExt;

    let Some(log_dir) = logging::logs_dir() else {
        return serde_json::json!({
            "ok": false,
            "error": "logging not initialised"
        });
    };

    // Default the dialog to ~/Downloads with a stamped filename. The user
    // can navigate elsewhere — the dialog also remembers their last
    // location for next time. Falls back to no preset dir if neither
    // USERPROFILE nor HOME resolves a Downloads folder (uncommon — Tauri
    // dialog still opens at the OS default in that case).
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S").to_string();
    let suggested_name = format!("fleetify-diagnostics-{stamp}.zip");
    let default_dir = diagnostics::default_downloads_dir();

    let (tx, rx) = tokio::sync::oneshot::channel::<Option<tauri_plugin_dialog::FilePath>>();
    {
        let mut builder = app
            .dialog()
            .file()
            .set_title("Save diagnostics bundle")
            .set_file_name(&suggested_name)
            .add_filter("Zip archive", &["zip"]);
        if let Some(dir) = default_dir.as_ref() {
            builder = builder.set_directory(dir);
        }
        builder.save_file(move |fp| {
            let _ = tx.send(fp);
        });
    }

    let chosen: PathBuf = match rx.await {
        Ok(Some(fp)) => match fp.into_path() {
            Ok(p) => p,
            Err(e) => {
                return serde_json::json!({
                    "ok": false,
                    "error": format!("invalid save target: {e}")
                })
            }
        },
        // Two cancel paths: the user closed the dialog (`Ok(None)`) or
        // the channel dropped before a callback fired (shouldn't happen,
        // but treat it the same — no error toast for either).
        _ => {
            return serde_json::json!({
                "ok": false,
                "cancelled": true,
            })
        }
    };

    let log_dir_owned = log_dir.to_path_buf();
    let out_path_clone = chosen.clone();
    let version = app
        .config()
        .version
        .clone()
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    let sys_info = diagnostics::build_system_info(&version);

    // zip / fs work happens on a blocking thread so the IPC future
    // doesn't stall the tokio runtime on a slow disk.
    let result = tokio::task::spawn_blocking(move || -> Result<u64, String> {
        diagnostics::write_diagnostics_zip(&log_dir_owned, &out_path_clone, sys_info)
    })
    .await;

    match result {
        Ok(Ok(bytes)) => serde_json::json!({
            "ok": true,
            "path": chosen.to_string_lossy(),
            "bytes": bytes,
        }),
        Ok(Err(e)) => serde_json::json!({ "ok": false, "error": e }),
        Err(e) => serde_json::json!({ "ok": false, "error": format!("join: {e}") }),
    }
}

/// `window.fleetify.sendFeedback({ comment, email?, attachments? })`.
/// Wire format: comment + optional
/// email + repeated `{ name, data_url }` image attachments. The Rust
/// side decodes, validates, multiparts, and POSTs to `<issuer>/api/feedback`.
#[tauri::command]
pub async fn feedback_send(body: serde_json::Value) -> serde_json::Value {
    let parsed: feedback::FeedbackBody = match serde_json::from_value(body) {
        Ok(b) => b,
        Err(e) => {
            return serde_json::json!({
                "ok": false,
                "error": format!("Invalid feedback payload: {e}"),
                "code": "VALIDATION",
                "status": -1,
            });
        }
    };
    feedback::send_feedback(parsed).await
}

#[tauri::command]
pub fn logs_open_folder() -> serde_json::Value {
    diagnostics::open_logs_folder()
}
