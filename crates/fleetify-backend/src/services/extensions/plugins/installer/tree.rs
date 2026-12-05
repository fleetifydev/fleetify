//! The plugin folder inside a clone, and the checks it passes before it is
//! copied.

use super::*;

/// Resolve a plugin's directory inside a freshly-cloned repo. An empty
/// `plugin_path` is the repo root (single-plugin repo); otherwise it's a
/// subdir within a marketplace source. Rejects traversal / absolute paths
/// so a hostile catalog entry can't point the install outside the clone.
pub(super) fn plugin_subdir(
    clone: &std::path::Path,
    plugin_path: &str,
) -> Result<PathBuf, InstallError> {
    let trimmed = plugin_path.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(clone.to_path_buf());
    }
    // Plain folder names only, read the same on every platform: no `..`, no
    // root, no `\` (a separator on Windows), and no `:`, which on Windows
    // names a drive (`C:x` is relative to that drive's folder, and joining
    // it replaces the clone path) or a stream. A `.` part is skipped, as in
    // the `./plugins/x` sources marketplaces write.
    let escapes =
        trimmed.contains("..") || plugin_path.starts_with('/') || plugin_path.contains(['\\', ':']);
    if escapes {
        return Err(InstallError::PathEscape(plugin_path.into()));
    }
    let mut out = clone.to_path_buf();
    for part in std::path::Path::new(trimmed).components() {
        match part {
            std::path::Component::Normal(name) => out.push(name),
            std::path::Component::CurDir => {}
            _ => return Err(InstallError::PathEscape(plugin_path.into())),
        }
    }
    Ok(out)
}

/// Refuse a plugin whose folder leaves the clone, or whose files include a
/// symlink: the files are copied into the agents' homes, and a symlink would
/// copy whatever it points at (a key, a credentials file). The clone's own
/// `.git` is skipped; nothing is installed from it.
pub(super) fn ensure_plain_tree(
    clone: &std::path::Path,
    root: &std::path::Path,
) -> Result<(), InstallError> {
    let root_real = match root.canonicalize() {
        Ok(p) => p,
        // No such folder: the manifest parse reports it.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if !root_real.starts_with(clone.canonicalize()?) {
        return Err(InstallError::Symlink(root.to_string_lossy().into_owned()));
    }
    let walk = walkdir::WalkDir::new(&root_real)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !(e.depth() == 1 && e.file_name() == ".git"));
    for ent in walk {
        let ent = ent.map_err(std::io::Error::other)?;
        if ent.depth() > 0 && ent.path_is_symlink() {
            let rel = ent.path().strip_prefix(&root_real).unwrap_or(ent.path());
            return Err(InstallError::Symlink(rel.to_string_lossy().into_owned()));
        }
    }
    Ok(())
}

/// True iff joining `name` onto `parent` yields a direct child of `parent`
/// — i.e. `name` introduced no path separator or `..`. The kebab-case name
/// validation in `parse_plugin` already guarantees this; this is the
/// defense-in-depth confirmation, deliberately avoiding `fs::canonicalize`
/// (whose Windows `\\?\` verbatim prefix made the old `starts_with` check
/// reject every install).
pub(super) fn name_stays_in_dir(parent: &std::path::Path, name: &str) -> bool {
    parent.join(name).parent() == Some(parent)
}
