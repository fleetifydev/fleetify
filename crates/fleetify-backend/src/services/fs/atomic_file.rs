//! Replace a file's contents in one step: write a uniquely named temporary
//! file next to it, then rename that over the target. A reader (an agent CLI
//! loading its `settings.json`, another Fleetify write) sees the old file or
//! the new one, never a half-written one, and a crash or a full disk mid-write
//! leaves the old file as it was.
//!
//! Used for the files Fleetify shares with the user's agents (`CLAUDE.md`,
//! `settings.json`, Kimi's `config.toml`, …) and for its own JSON stores.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Who may read the written file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// A file the user and their agents also own: it keeps the mode it has,
    /// and a new one gets the process default, as `std::fs::write` gives.
    Inherit,
    /// A file that holds secrets: this user only (0600 on Unix), from before
    /// its first byte rather than after the rename. On Windows the profile
    /// directory is private already.
    Private,
}

/// Write `contents` to `path`, replacing what is there. The parent directory
/// must exist. On an error, `path` is untouched and no temporary file stays.
pub fn write(path: &Path, contents: &[u8], access: Access) -> std::io::Result<()> {
    let target = resolve_symlink(path);
    let existing = std::fs::metadata(&target).ok();
    let (file, tmp) = create_temp(&target, access, existing.as_ref())?;
    let placed = fill(file, &tmp, contents, access, existing.as_ref())
        .and_then(|()| std::fs::rename(&tmp, &target));
    if placed.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    placed
}

/// A file Fleetify is about to rewrite, read in full: `Ok(None)` when it
/// doesn't exist yet, an error when it exists but can't be read as text (a
/// UTF-16 `CLAUDE.md`, a permission problem). Callers must not write over a
/// file this refused: treating "unreadable" as "empty" replaced the user's
/// whole file with Fleetify's block.
pub fn read_existing(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Write and close the temporary file: Windows can't rename one that is open.
fn fill(
    mut file: std::fs::File,
    tmp: &Path,
    contents: &[u8],
    access: Access,
    existing: Option<&std::fs::Metadata>,
) -> std::io::Result<()> {
    file.write_all(contents)?;
    // On disk before it takes the target's name, so a power cut can't leave
    // the name pointing at an empty file.
    file.sync_all()?;
    keep_mode(tmp, access, existing)
}

/// The file a write to `path` lands in. A config that is a symlink (a
/// dotfiles checkout) stays one: the file it points at is replaced, not the
/// link. A dangling link has no file to keep, so it is replaced itself.
fn resolve_symlink(path: &Path) -> PathBuf {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        }
        _ => path.to_path_buf(),
    }
}

/// Create the temporary file for `target`, in the same directory so the
/// rename never crosses a filesystem. Its name is unique per write, so two
/// writers never share one, and it is never created wider than the file it
/// will replace.
fn create_temp(
    target: &Path,
    access: Access,
    existing: Option<&std::fs::Metadata>,
) -> std::io::Result<(std::fs::File, PathBuf)> {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = target.with_file_name(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    // A new file only: never one that exists, nor one a link points at.
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(match (access, existing) {
            (Access::Private, _) => 0o600,
            (Access::Inherit, Some(meta)) => meta.permissions().mode() & 0o777,
            (Access::Inherit, None) => 0o666,
        });
    }
    #[cfg(not(unix))]
    let _ = (access, existing);
    let file = options.open(&tmp)?;
    Ok((file, tmp))
}

/// Give the temporary file the exact mode of the file it replaces. The mode
/// passed at creation went through the umask, which may have narrowed it.
fn keep_mode(
    tmp: &Path,
    access: Access,
    existing: Option<&std::fs::Metadata>,
) -> std::io::Result<()> {
    #[cfg(unix)]
    if let (Access::Inherit, Some(meta)) = (access, existing) {
        return std::fs::set_permissions(tmp, meta.permissions());
    }
    let _ = (tmp, access, existing);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn write_replaces_contents_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        write(&file, b"one", Access::Inherit).unwrap();
        write(&file, b"two", Access::Inherit).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        assert_eq!(names_in(dir.path()), vec!["settings.json"]);
    }

    #[test]
    fn failed_write_keeps_the_target_and_removes_the_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        // A directory can't be replaced by a file, so the rename fails.
        let target = dir.path().join("taken");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep.txt"), "kept").unwrap();
        assert!(write(&target, b"x", Access::Inherit).is_err());
        assert_eq!(
            std::fs::read_to_string(target.join("keep.txt")).unwrap(),
            "kept"
        );
        assert_eq!(names_in(dir.path()), vec!["taken"]);
    }

    #[cfg(unix)]
    #[test]
    fn private_temp_file_is_0600_from_creation() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("secrets.json");
        // Checked on the temporary file, before any byte or rename: the
        // window the old "write, rename, then chmod" order left open.
        let (_file, tmp) = create_temp(&target, Access::Private, None).unwrap();
        let mode = std::fs::metadata(&tmp).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_ne!(tmp, dir.path().join("secrets.tmp"), "unique per write");

        write(&target, b"{}", Access::Private).unwrap();
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn private_write_narrows_a_file_that_was_readable_by_others() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("mcp_servers.json");
        std::fs::write(&target, "{}").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        write(&target, b"{}", Access::Private).unwrap();
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn inherit_keeps_the_mode_the_file_had() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("settings.json");
        std::fs::write(&target, "{}").unwrap();
        for mode in [0o600, 0o664] {
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode)).unwrap();
            write(&target, b"{\"a\":1}", Access::Inherit).unwrap();
            let got = std::fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(got & 0o777, mode);
        }
    }

    #[cfg(unix)]
    #[test]
    fn write_through_a_symlink_replaces_the_file_it_points_at() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles").join("CLAUDE.md");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "old").unwrap();
        let link = dir.path().join("CLAUDE.md");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        write(&link, b"new", Access::Inherit).unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new");
    }
}
