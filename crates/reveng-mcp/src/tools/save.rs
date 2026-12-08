//! `save_asset`: write a discovered asset under
//! `<project>/.fleetify/reveng-assets/`.

use std::io::Write as _;
use std::path::PathBuf;

use serde_json::{json, Value};

pub(crate) async fn save_asset(args: Value) -> Result<Value, String> {
    use base64::Engine;
    let filename = args
        .get("filename")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        // Only leading blanks go: a trailing space must reach the name check,
        // or `logo.png ` would be saved over `logo.png`.
        .trim_start()
        .to_string();
    if let Some(why) = bad_asset_name(&filename) {
        return Err(why.into());
    }
    let content = args
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let encoding = args
        .get("encoding")
        .and_then(|v| v.as_str())
        .unwrap_or("utf-8")
        .to_string();
    let project = std::env::var("FLEETIFY_PROJECT_PATH")
        .map_err(|_| "FLEETIFY_PROJECT_PATH env var missing".to_string())?;
    let bytes: Vec<u8> = match encoding.as_str() {
        "utf-8" => content.into_bytes(),
        "base64" => base64::engine::general_purpose::STANDARD
            .decode(content.trim())
            .map_err(|e| format!("base64 decode: {e}"))?,
        other => return Err(format!("unsupported encoding: {other}")),
    };
    let path = write_asset(std::path::Path::new(&project), &filename, &bytes)?;
    Ok(json!({
        "path": path.to_string_lossy(),
        "bytes": std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
    }))
}

/// Why [`write_asset`] refuses a file name, or `None` for a plain file
/// name: no separators, no `..`, no `:` (on Windows `C:x` names a file
/// relative to another drive, and `x:y` a stream of `x`), no control
/// characters, no trailing dot or whitespace (Windows drops them, so `a.js.`
/// would replace `a.js`), and not a Windows device name (`CON`, `NUL`,
/// `COM1`, …).
fn bad_asset_name(name: &str) -> Option<&'static str> {
    if name.is_empty() || name == "." || name.contains("..") {
        return Some("filename must be a leaf name (no separators or '..')");
    }
    // Any trailing whitespace, not only ASCII space: the tool used to trim
    // it, so a repeated request must not now make a second asset.
    if name.ends_with(|c: char| c == '.' || c.is_whitespace()) {
        return Some("filename must not end with a dot or space");
    }
    if name.contains(['/', '\\', ':']) {
        return Some("filename must be a leaf name (no separators or ':')");
    }
    if name.chars().any(char::is_control) {
        return Some("filename must not contain control characters");
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|n| {
                // Windows reserves the superscript forms too (`COM¹`).
                let mut chars = n.chars();
                chars
                    .next()
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
                    && chars.next().is_none()
            });
    if device {
        return Some("filename must not be a device name");
    }
    None
}

/// `dir`, made sure to be a real folder: created when missing, and refused
/// when it is a symlink or not a folder.
fn real_dir(dir: &std::path::Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => Err(format!(
            "{} is a symlink; nothing is saved through it",
            dir.display()
        )),
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(format!("{} is not a folder", dir.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(dir).map_err(|e| format!("create {}: {e}", dir.display()))
        }
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}

/// Write `bytes` as `filename` under `<project>/.fleetify/reveng-assets/`.
/// The project is resolved first, and both folders below it must be real
/// folders, so nothing lands outside the project. The file is written to a
/// fresh temporary file in that folder and then renamed over the name: an
/// asset that is a symlink is replaced, never written through.
pub(crate) fn write_asset(
    project: &std::path::Path,
    filename: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    if let Some(why) = bad_asset_name(filename) {
        return Err(why.into());
    }
    let project = std::fs::canonicalize(project)
        .map_err(|e| format!("project folder {}: {e}", project.display()))?;
    if !project.is_dir() {
        return Err(format!("project {} is not a folder", project.display()));
    }
    let base = project.join(".fleetify");
    real_dir(&base)?;
    let dir = base.join("reveng-assets");
    real_dir(&dir)?;
    let path = dir.join(filename);

    let mut tmp = None;
    for attempt in 0..16u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let candidate = dir.join(format!(
            ".save-asset.{}.{nanos}.{attempt}.tmp",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                tmp = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("write {filename}: {e}")),
        }
    }
    let Some((tmp_path, mut file)) = tmp else {
        return Err(format!("write {filename}: no free temporary name"));
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp_path, &path)) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("write {filename}: {e}"));
    }
    Ok(shown_path(path))
}

/// `path` as it goes back to the agent: without the `\\?\` prefix Windows'
/// canonicalize adds, which tools the agent hands the path to may not take.
/// The file itself is written through the canonical path. The prefix stays
/// when a part of the path ends in a dot or a space: without it, Windows
/// drops that character and the path would name another file.
fn shown_path(path: PathBuf) -> PathBuf {
    let changes_meaning = path.components().any(|c| match c {
        std::path::Component::Normal(part) => part.to_string_lossy().ends_with(['.', ' ']),
        _ => false,
    });
    if changes_meaning {
        path
    } else {
        fleetify_core::strip_verbatim_prefix(&path)
    }
}

// (base64 is a direct dep — pinned in Cargo.toml. No marker needed.)
