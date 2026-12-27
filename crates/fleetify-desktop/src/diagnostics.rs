//! The diagnostics zip a user attaches to a bug report, and the log folder.

use std::path::{Path, PathBuf};

use crate::logging;

/// The user's Downloads folder, where the zip is saved unless they pick
/// another.
pub fn default_downloads_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)?;
    let downloads = home.join("Downloads");
    downloads.is_dir().then_some(downloads)
}

/// Where the zip goes unless the user picks another place: a folder, and a
/// name with the time in it.
pub fn suggested_zip() -> (PathBuf, String) {
    let folder = default_downloads_dir().unwrap_or_else(fleetify_core::user_home);
    let now = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    (folder, format!("fleetify-diagnostics-{now}.zip"))
}

/// The folder with the logs to save.
///
/// # Errors
///
/// When there is none, in words for the user.
pub fn logs_to_save() -> Result<&'static Path, String> {
    logging::logs_dir().ok_or_else(|| "logging not initialised".to_owned())
}

/// Saves the logs and what this computer is to a zip at `out`, for the app's
/// `version`. It says that it did, and where.
///
/// # Errors
///
/// When it can't be written, in words for the user.
pub fn save_zip(logs: &Path, out: &Path, version: &str) -> Result<String, String> {
    let bytes = write_diagnostics_zip(logs, out, build_system_info(version))?;
    #[expect(clippy::cast_precision_loss, reason = "shown with two decimals")]
    let size = bytes as f64 / (1024.0 * 1024.0);
    let out = out.display();
    Ok(format!("Saved diagnostics bundle ({size:.2} MB) — {out}"))
}

/// Opens the log folder in the file manager.
pub fn open_logs_folder() -> serde_json::Value {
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

pub fn build_system_info(version: &str) -> serde_json::Value {
    serde_json::json!({
        "app_version": version,
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "family": std::env::consts::FAMILY,
        "captured_at": chrono::Utc::now().to_rfc3339(),
    })
}

/// What this computer is, for the user to paste somewhere. `language` is the
/// one that the app shows itself in.
pub fn info_to_copy(version: &str, language: Option<String>) -> String {
    let mut info = build_system_info(version);
    info["language"] = language.into();
    format!("{info:#}")
}

/// Walk the log dir, copy every `fleetify.log.*` file into the zip
/// alongside `system-info.json`. Returns the final byte size of the
/// zip so the renderer can show "X MB" in the toast / UI hint.
pub fn write_diagnostics_zip(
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
