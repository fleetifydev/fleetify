//! The folder Fleetify runs its helper CLIs in: the one-shot model calls
//! behind summaries, commit messages and reviews, and the Python probes.
//!
//! A CLI reads configuration from the folder it starts in, and from the
//! folders above it: Claude Code its `.claude/` settings and `CLAUDE.md`,
//! Codex its `AGENTS.md`, Python run with `-c` its modules. A helper run
//! starts in a folder of the user's own under Fleetify's home, which only the
//! user can enter, so the configuration it reads is the user's own.

use std::io;
use std::path::{Path, PathBuf};

/// The folder's name under [`crate::fleetify_home`].
pub const DIR_NAME: &str = "helper-cwd";

/// The folder helper CLI runs start in, `<fleetify home>/helper-cwd`, made
/// when missing ([`in_home`]).
///
/// With the `test-pinned-home` feature, which only the tests of the crates
/// that use this one turn on, it refuses to run while `FLEETIFY_HOME` is
/// unset or empty: a test never makes the folder in the developer's home.
pub fn helper_cwd() -> io::Result<PathBuf> {
    #[cfg(feature = "test-pinned-home")]
    if std::env::var_os("FLEETIFY_HOME").is_none_or(|home| home.is_empty()) {
        return Err(io::Error::other(
            "helper_cwd in a test build without FLEETIFY_HOME: pin it to a temp folder",
        ));
    }
    in_home(&crate::fleetify_home())
}

/// `<home>/helper-cwd`, made when missing, with mode 0700 on Unix.
///
/// It is refused when a link or anything but a folder is in its place, and
/// on Unix when another user owns it. A folder of the user's own that others
/// may enter is closed to them. `home` is checked too ([`check_home`]).
pub fn in_home(home: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(home)?;
    check_home(home)?;
    let dir = home.join(DIR_NAME);
    // Only Unix sets a mode on it.
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&dir) {
        // A link in its place, even one to nothing, is "already there" too,
        // and is refused below.
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    check_private(&dir)?;
    Ok(dir)
}

/// That `home` is a folder, and on Unix the user's own, which no one else
/// may write to: a home others may write to is closed to their writes. A
/// home that is a link is followed rather than refused, so a home kept on
/// another disk keeps working, but the link itself must be the user's own,
/// and the folder it leads to is opened once and checked and changed
/// through that handle, never looked up by its path again.
fn check_home(home: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let entry = std::fs::symlink_metadata(home)?;
        if entry.file_type().is_symlink() && entry.uid() != effective_uid() {
            return Err(refused(
                home,
                "the home",
                "another user owns the link to it",
            ));
        }
        let dir = open_folder(home, false).map_err(|e| not_a_folder(e, home, "the home"))?;
        let meta = dir.metadata()?;
        if meta.uid() != effective_uid() {
            return Err(refused(home, "the home", "another user owns it"));
        }
        if meta.mode() & 0o022 != 0 {
            tighten(&dir, meta.mode() & 0o7755, home, "the home")?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        if !std::fs::metadata(home)?.is_dir() {
            return Err(refused(home, "the home", "it is not a folder"));
        }
        Ok(())
    }
}

/// That `dir` is a folder, not a link, and on Unix the user's own, closed
/// to everyone else. On Unix it is opened once, without following a link,
/// and checked and changed through that handle.
fn check_private(dir: &Path) -> io::Result<()> {
    let entry = std::fs::symlink_metadata(dir)?;
    if entry.file_type().is_symlink() {
        return Err(refused(dir, "the helper folder", "it is a link"));
    }
    if !entry.is_dir() {
        return Err(refused(dir, "the helper folder", "it is not a folder"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let handle =
            open_folder(dir, true).map_err(|e| not_a_folder(e, dir, "the helper folder"))?;
        let meta = handle.metadata()?;
        if meta.uid() != effective_uid() {
            return Err(refused(dir, "the helper folder", "another user owns it"));
        }
        if meta.mode() & 0o077 != 0 {
            tighten(&handle, 0o700, dir, "the helper folder")?;
        }
    }
    Ok(())
}

/// `path` opened as a folder (`O_DIRECTORY`), not following a link at its
/// end when `no_follow` (`O_NOFOLLOW`).
#[cfg(unix)]
fn open_folder(path: &Path, no_follow: bool) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut flags = libc::O_DIRECTORY;
    if no_follow {
        flags |= libc::O_NOFOLLOW;
    }
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)
}

/// The refusal for a folder [`open_folder`] couldn't open as one.
#[cfg(unix)]
fn not_a_folder(e: io::Error, path: &Path, what: &str) -> io::Error {
    match e.raw_os_error() {
        Some(libc::ENOTDIR) => refused(path, what, "it is not a folder"),
        Some(libc::ELOOP) => refused(path, what, "it is a link"),
        _ => e,
    }
}

/// The user this process runs as. A test of this module may stand another
/// in ([`tests::as_user`]).
#[cfg(unix)]
fn effective_uid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = tests::STAND_IN_UID.with(std::cell::Cell::get) {
        return uid;
    }
    // SAFETY: `geteuid` takes no arguments, touches none of our memory and
    // always succeeds.
    unsafe { libc::geteuid() }
}

/// Change `dir`'s mode to `mode` through its handle (`fchmod`), and say so in
/// the log. When the change is refused, as a file system that keeps no POSIX
/// modes may, the folder is used as it is, with a warning in the log, unless
/// others may still write to it: then it is refused.
#[cfg(unix)]
fn tighten(dir: &std::fs::File, mode: u32, path: &Path, what: &str) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    match dir.set_permissions(std::fs::Permissions::from_mode(mode)) {
        Ok(()) => {
            tracing::info!(
                "closed {what} {} to other users (mode {:o})",
                path.display(),
                mode & 0o7777
            );
            Ok(())
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
            ) || e.raw_os_error() == Some(libc::EROFS) =>
        {
            if dir.metadata()?.mode() & 0o022 != 0 {
                return Err(refused(
                    path,
                    what,
                    &format!("others may write to it, and its mode can't be changed ({e})"),
                ));
            }
            tracing::warn!(
                "could not change the mode of {what} {}, kept as it is: {e}; its file system may keep no POSIX modes",
                path.display()
            );
            Ok(())
        }
        Err(e) => Err(e),
    }
}

fn refused(path: &Path, what: &str, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("refusing {} as {what}: {why}", path.display()),
    )
}

#[cfg(test)]
mod tests;
