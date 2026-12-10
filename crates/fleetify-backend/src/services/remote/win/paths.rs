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

/// `path` as an absolute path inside `workdir` (a drive path), or none
/// when it isn't inside. A drive path must be `workdir` or below it,
/// compared segment by segment with ASCII case folded (any other
/// character compared exactly, which refuses rather than aliases); a
/// relative one is taken from `workdir`. Either slash separates; empty and
/// `.` segments go. Refused: a NUL; a path that starts with a slash (UNC,
/// `\\?\`, `\\.\`, or the current drive's root); a bare `X:`; and any
/// segment that is `..`, holds `:` (a stream, or a drive-relative path),
/// `*`, `?`, `"`, `<`, `>` or `|`, ends with `.` or a space, or names a
/// device. The result is `workdir`'s own text, then the rest of the
/// path's segments, joined with `\`.
pub fn inside(workdir: &str, path: &str) -> Option<String> {
    if !is_drive_path(workdir) || workdir.contains('\0') || path.contains('\0') {
        return None;
    }
    if path.starts_with(['\\', '/']) || is_bare_drive(path) {
        return None;
    }
    let base = segments(&workdir[3..])?;
    let rest = if is_drive_path(path) {
        let full = segments(&path[3..])?;
        let same = path[..1].eq_ignore_ascii_case(&workdir[..1])
            && full.len() >= base.len()
            && base
                .iter()
                .zip(&full)
                .all(|(a, b)| a.eq_ignore_ascii_case(b));
        if !same {
            return None;
        }
        full[base.len()..].to_vec()
    } else {
        segments(path)?
    };
    if rest.is_empty() {
        return Some(workdir.to_owned());
    }
    Some(format!(
        "{}\\{}",
        workdir.trim_end_matches(['\\', '/']),
        rest.join("\\")
    ))
}

/// `abs` (inside `dir`) relative to `dir`, with `/` between segments, as
/// git takes a pathspec; `.` for `dir` itself.
pub fn relative_to(dir: &str, abs: &str) -> String {
    let dir = dir.trim_end_matches(['\\', '/']);
    let rest = match abs.get(..dir.len()) {
        Some(head)
            if head.eq_ignore_ascii_case(dir)
                && (abs.len() == dir.len() || abs[dir.len()..].starts_with(['\\', '/'])) =>
        {
            &abs[dir.len()..]
        }
        _ => abs,
    };
    let rel = rest.trim_start_matches(['\\', '/']).replace('\\', "/");
    if rel.is_empty() {
        ".".into()
    } else {
        rel
    }
}

/// Whether `p` is `X:` alone: the current folder of drive X, wherever
/// that is.
fn is_bare_drive(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// The segments of `path` (either slash) without empty and `.` ones; none
/// when one is refused (see [`inside`]).
fn segments(path: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    for segment in path.split(['\\', '/']) {
        match segment {
            "" | "." => {}
            segment if refused_segment(segment) => return None,
            segment => out.push(segment),
        }
    }
    Some(out)
}

/// Whether Windows would read `segment` as something other than a plain
/// name in its folder.
fn refused_segment(segment: &str) -> bool {
    segment == ".."
        || segment.contains([':', '*', '?', '"', '<', '>', '|'])
        || segment.ends_with(['.', ' '])
        || is_device_name(segment)
}

/// Whether `segment` names a device (`CON`, `PRN`, `AUX`, `NUL`,
/// `COM1`–`COM9`, `LPT1`–`LPT9`, and the console's and the superscript
/// ports' names), with or without an extension, in any case.
fn is_device_name(segment: &str) -> bool {
    let stem = segment.split('.').next().unwrap_or(segment).trim_end();
    let upper = stem.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => ["COM", "LPT"].iter().any(|prefix| {
            upper.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        }),
    }
}
