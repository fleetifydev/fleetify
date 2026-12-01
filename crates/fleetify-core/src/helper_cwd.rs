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
mod tests {
    use super::*;

    #[cfg(unix)]
    thread_local! {
        /// The user [`effective_uid`] says this thread runs as, when set.
        pub(super) static STAND_IN_UID: std::cell::Cell<Option<u32>> =
            const { std::cell::Cell::new(None) };
    }

    /// Run `f` as if this process ran as user `uid`.
    #[cfg(unix)]
    pub(super) fn as_user<T>(uid: u32, f: impl FnOnce() -> T) -> T {
        STAND_IN_UID.with(|cell| cell.set(Some(uid)));
        let out = f();
        STAND_IN_UID.with(|cell| cell.set(None));
        out
    }

    /// What `f` logs, as text.
    #[cfg(unix)]
    fn logged(f: impl FnOnce()) -> String {
        use std::sync::{Arc, Mutex};
        let lines = Arc::new(Mutex::new(Vec::<u8>::new()));
        let sink = Arc::clone(&lines);
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || Writer(Arc::clone(&sink)))
            .finish();
        tracing::subscriber::with_default(subscriber, f);
        let text = String::from_utf8_lossy(&lines.lock().unwrap()).into_owned();
        text
    }

    #[cfg(unix)]
    struct Writer(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    #[cfg(unix)]
    impl std::io::Write for Writer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A home reached through a link is followed only when the link is the
    /// user's own too. Here the process stands in as another user, so
    /// neither the link nor the folder is its own, and the link is what is
    /// refused first.
    #[cfg(unix)]
    #[test]
    fn a_link_to_the_home_must_be_the_users_own() {
        use std::os::unix::fs::MetadataExt;
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        let home = tmp.path().join("home");
        std::os::unix::fs::symlink(&target, &home).unwrap();
        let other = std::fs::symlink_metadata(&home).unwrap().uid() + 1;

        let err = as_user(other, || in_home(&home)).expect_err("another user's link");

        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
        assert!(err.to_string().contains("link"), "{err}");
        assert!(!target.join(DIR_NAME).exists());
    }

    /// Closing a home to others' writes is logged, with the folder and the
    /// mode it was given.
    #[cfg(unix)]
    #[test]
    fn closing_the_home_is_logged() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o777)).unwrap();

        let log = logged(|| {
            in_home(&home).expect("the helper folder");
        });

        assert!(log.contains(&home.display().to_string()), "{log}");
        assert!(log.contains("755"), "{log}");
    }

    /// A folder whose mode can't be changed, as on a file system that keeps
    /// no POSIX modes, is used as it is, with a warning, rather than failing
    /// the run. `/` stands in: another user's, so its mode can't be changed
    /// by this one (asked for the mode it has, so nothing changes as root).
    #[cfg(unix)]
    #[test]
    fn a_mode_that_cant_be_changed_is_a_warning() {
        use std::os::unix::fs::MetadataExt;
        let root = std::fs::File::open("/").unwrap();
        let mode = root.metadata().unwrap().mode() & 0o7777;
        let as_root = root.metadata().unwrap().uid() == effective_uid();

        let mut result = None;
        let log = logged(|| result = Some(tighten(&root, mode, Path::new("/"), "the home")));

        assert!(result.unwrap().is_ok());
        if !as_root {
            assert!(log.contains("WARN"), "{log}");
        }
    }

    #[test]
    fn the_folder_is_made_in_the_home_given() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("not-yet").join("home");

        let dir = in_home(&home).expect("the helper folder");

        assert_eq!(dir, home.join(DIR_NAME));
        assert!(std::fs::symlink_metadata(&dir).unwrap().is_dir());
    }

    /// Only the user can enter it.
    #[cfg(unix)]
    #[test]
    fn the_folder_is_the_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();

        let dir = in_home(home.path()).expect("the helper folder");

        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    }

    /// A folder of the user's own that others may enter, made by an older
    /// build or by hand, is closed to them.
    #[cfg(unix)]
    #[test]
    fn a_folder_others_may_enter_is_closed_to_them() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let existing = home.path().join(DIR_NAME);
        std::fs::create_dir(&existing).unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o777)).unwrap();

        let dir = in_home(home.path()).expect("the helper folder");

        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    }

    /// A link in its place is refused, not followed: the run would start
    /// wherever it points.
    #[cfg(unix)]
    #[test]
    fn a_link_in_its_place_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::set_permissions(elsewhere.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), home.path().join(DIR_NAME)).unwrap();

        let err = in_home(home.path()).expect_err("a link is refused");

        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
        // What it points to is left as it was.
        let mode = std::fs::metadata(elsewhere.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755, "{mode:o}");
    }

    /// A home others may write to is closed to their writes.
    #[cfg(unix)]
    #[test]
    fn a_home_others_may_write_to_is_closed_to_them() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir(&home).unwrap();
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o777)).unwrap();

        in_home(&home).expect("the helper folder");

        let mode = std::fs::metadata(&home).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755, "{mode:o}");
    }

    /// A home reached through a link is checked, and closed, where the
    /// link leads: a user may keep Fleetify's home on another disk.
    #[cfg(unix)]
    #[test]
    fn a_linked_home_is_checked_where_it_leads() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("elsewhere");
        std::fs::create_dir(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o777)).unwrap();
        let home = tmp.path().join("home");
        std::os::unix::fs::symlink(&target, &home).unwrap();

        let dir = in_home(&home).expect("the helper folder");

        assert!(target.join(DIR_NAME).is_dir(), "{}", dir.display());
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755, "{mode:o}");
    }

    /// When the mode can't be changed and others may still write to the
    /// folder, it isn't used. `/tmp` stands in: another user's, and anyone's
    /// to write to (asked for the mode it has, so nothing changes as root).
    #[cfg(unix)]
    #[test]
    fn a_folder_others_may_still_write_to_is_refused() {
        use std::os::unix::fs::MetadataExt;
        let tmp = std::fs::File::open("/tmp").unwrap();
        let meta = tmp.metadata().unwrap();
        if meta.uid() == effective_uid() || meta.mode() & 0o002 == 0 {
            return; // running as root, or a /tmp no one else may write to
        }

        let err = tighten(&tmp, meta.mode() & 0o7777, Path::new("/tmp"), "the home")
            .expect_err("a folder others may still write to");

        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
        assert!(err.to_string().contains("/tmp"), "{err}");
    }

    #[test]
    fn a_file_as_the_home_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::write(&home, "").unwrap();

        assert!(in_home(&home).is_err());
    }

    #[test]
    fn a_file_in_its_place_is_refused() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(DIR_NAME), "").unwrap();

        let err = in_home(home.path()).expect_err("a file is refused");

        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
    }
}
