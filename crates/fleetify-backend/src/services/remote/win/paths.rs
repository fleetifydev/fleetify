//! Paths on a Windows server: drive-letter paths, shown with backslashes.
//! Fleetify resolves them before they reach a script, so every path a
//! Windows script meets is absolute.

/// Whether `p` is a drive-letter path: `X:\…` or `X:/…`.
pub fn is_drive_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

/// `p` with backslashes, its drive letter uppercased, and no trailing
/// backslash but a drive's own (`X:\`).
pub fn normalize_dir(p: &str) -> String {
    let mut out = p.replace('/', "\\");
    if is_drive_path(&out) {
        out[..1].make_ascii_uppercase();
    }
    while out.len() > 3 && out.ends_with('\\') {
        out.pop();
    }
    out
}

/// `name` (a relative path, either slash) inside `dir`, with one backslash
/// between them.
pub fn join(dir: &str, name: &str) -> String {
    let name = name.replace('/', "\\");
    let name = name.trim_start_matches('\\');
    if name.is_empty() {
        return dir.to_owned();
    }
    format!("{}\\{name}", dir.trim_end_matches(['\\', '/']))
}
