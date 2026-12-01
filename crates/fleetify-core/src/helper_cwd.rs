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

/// That `home`, where it leads when it is a link, is a folder, and on Unix
/// the user's own, which no one else may write to: a home others may write
/// to is closed to their writes. A link is followed rather than refused, so
/// a home kept on another disk keeps working, and checked where it leads.
fn check_home(home: &Path) -> io::Result<()> {
    let meta = std::fs::metadata(home)?;
    if !meta.is_dir() {
        return Err(refused(home, "the home", "it is not a folder"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if meta.uid() != effective_uid() {
            return Err(refused(home, "the home", "another user owns it"));
        }
        if meta.mode() & 0o022 != 0 {
            // Follows a link, as `metadata` did: the folder it leads to.
            std::fs::set_permissions(home, std::fs::Permissions::from_mode(meta.mode() & 0o7755))?;
        }
    }
    Ok(())
}

/// That `dir` is a folder, not a link, and on Unix the user's own, closed
/// to everyone else.
fn check_private(dir: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() {
        return Err(refused(dir, "the helper folder", "it is a link"));
    }
    if !meta.is_dir() {
        return Err(refused(dir, "the helper folder", "it is not a folder"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if meta.uid() != effective_uid() {
            return Err(refused(dir, "the helper folder", "another user owns it"));
        }
        if meta.mode() & 0o077 != 0 {
            // Not a link (checked above), so this changes the folder itself.
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// The user this process runs as.
#[cfg(unix)]
fn effective_uid() -> u32 {
    // SAFETY: `geteuid` takes no arguments, touches none of our memory and
    // always succeeds.
    unsafe { libc::geteuid() }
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
