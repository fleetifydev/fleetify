//! Logs, the diagnostics zip and feedback.

use std::path::PathBuf;

use crate::shell::{feedback, logging};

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
    let default_dir = default_downloads_dir();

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
    let sys_info = build_system_info(&version);

    // zip / fs work happens on a blocking thread so the IPC future
    // doesn't stall the tokio runtime on a slow disk.
    let result = tokio::task::spawn_blocking(move || -> Result<u64, String> {
        write_diagnostics_zip(&log_dir_owned, &out_path_clone, sys_info)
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

fn default_downloads_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    let downloads = home.join("Downloads");
    downloads.is_dir().then_some(downloads)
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
    let Some(log_dir) = logging::logs_dir() else {
        return serde_json::json!({
            "ok": false,
            "error": "logging not initialised"
        });
    };
    // Reuse the same OS-correct opener `shell_show_item_in_folder`
    // uses for files: passing the directory reveals it.
    let path_str = log_dir.to_string_lossy().to_string();
    if let Err(e) = fleetify_backend::open_external::open_path(log_dir) {
        return serde_json::json!({
            "ok": false,
            "error": format!("open log folder: {e}")
        });
    }
    serde_json::json!({ "ok": true, "path": path_str })
}

fn build_system_info(version: &str) -> serde_json::Value {
    serde_json::json!({
        "app_version": version,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "family": std::env::consts::FAMILY,
        "captured_at": chrono::Utc::now().to_rfc3339(),
    })
}

/// Walk the log dir, copy every `fleetify.log.*` file into the zip
/// alongside `system-info.json`. Returns the final byte size of the
/// zip so the renderer can show "X MB" in the toast / UI hint.
fn write_diagnostics_zip(
    log_dir: &std::path::Path,
    out_path: &std::path::Path,
    sys_info: serde_json::Value,
) -> Result<u64, String> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let f = std::fs::File::create(out_path).map_err(|e| format!("create zip: {e}"))?;
    let mut zip = zip::ZipWriter::new(f);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    // 1. system-info.json — first entry so a tail-only viewer still
    //    sees build context.
    zip.start_file("system-info.json", opts)
        .map_err(|e| format!("zip start_file: {e}"))?;
    let info_bytes =
        serde_json::to_vec_pretty(&sys_info).map_err(|e| format!("system-info serialize: {e}"))?;
    zip.write_all(&info_bytes)
        .map_err(|e| format!("zip write: {e}"))?;

    // 2. Every log file under the log dir. Skip the crash flag and
    //    anything that doesn't look like a log rotation — the dir
    //    might pick up unrelated junk over time (manual exports the
    //    user dropped in there, etc.) which we don't want to ship.
    let entries = std::fs::read_dir(log_dir).map_err(|e| format!("read_dir {log_dir:?}: {e}"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = match path.file_name().and_then(|n| n.to_str()) {
            Some(n) => n,
            None => continue,
        };
        if !name.starts_with("fleetify.log") {
            continue;
        }
        let archive_name = format!("logs/{name}");
        zip.start_file(&archive_name, opts)
            .map_err(|e| format!("zip start_file {archive_name}: {e}"))?;
        let mut src = std::fs::File::open(&path).map_err(|e| format!("open {path:?}: {e}"))?;
        std::io::copy(&mut src, &mut zip).map_err(|e| format!("copy {path:?}: {e}"))?;
    }

    zip.finish().map_err(|e| format!("zip finish: {e}"))?;
    let bytes = std::fs::metadata(out_path).map(|m| m.len()).unwrap_or(0);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The diagnostics bundle a user attaches to a bug report: system info
    /// first, then the rotated log files and nothing else from the log folder.
    /// Entry names come from `name_raw`, whose signature zip 2 and zip 9 share
    /// (`name` changed), so the same test checked the move between them.
    #[test]
    fn write_diagnostics_zip_keeps_system_info_first_and_only_log_files() {
        use std::io::Read;

        let logs = tempfile::tempdir().unwrap();
        let log_text = "first line\nsecond line\n";
        std::fs::write(logs.path().join("fleetify.log.2026-11-20"), log_text).unwrap();
        std::fs::write(logs.path().join("crash.flag"), "").unwrap();
        std::fs::write(logs.path().join("notes.txt"), "not a log").unwrap();
        let out_dir = tempfile::tempdir().unwrap();
        let out = out_dir.path().join("diagnostics.zip");

        let bytes =
            write_diagnostics_zip(logs.path(), &out, build_system_info("9.9.9-test")).unwrap();

        assert_eq!(bytes, std::fs::metadata(&out).unwrap().len());
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| String::from_utf8(archive.by_index(i).unwrap().name_raw().to_vec()).unwrap())
            .collect();
        assert_eq!(names, ["system-info.json", "logs/fleetify.log.2026-11-20"]);
        for i in 0..archive.len() {
            assert_eq!(
                archive.by_index(i).unwrap().compression(),
                zip::CompressionMethod::Deflated
            );
        }

        let mut info = String::new();
        archive
            .by_index(0)
            .unwrap()
            .read_to_string(&mut info)
            .unwrap();
        let info: serde_json::Value = serde_json::from_str(&info).unwrap();
        assert_eq!(info["app_version"], "9.9.9-test");

        let mut log = String::new();
        archive
            .by_index(1)
            .unwrap()
            .read_to_string(&mut log)
            .unwrap();
        assert_eq!(log, log_text);
    }
}
