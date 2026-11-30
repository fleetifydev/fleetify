//! The folder Fleetify runs its helper CLIs in: the one-shot model calls
//! behind summaries, commit messages and reviews, and the Python probes.
//!
//! A CLI reads configuration from the folder it starts in, and from the
//! folders above it: Claude Code its `.claude/` settings and `CLAUDE.md`,
//! Codex its `AGENTS.md`, Python run with `-c` its modules. A helper run
//! starts in a folder of the user's own under Fleetify's home, which only the
//! user can enter. So whatever it reads there is the user's own, never a
//! project's and never a shared folder's, such as the system temp folder.

use std::io;
use std::path::{Path, PathBuf};

/// The folder's name under [`crate::fleetify_home`].
pub const DIR_NAME: &str = "helper-cwd";

/// The folder helper CLI runs start in, `<fleetify home>/helper-cwd`, made
/// when missing ([`in_home`]).
pub fn helper_cwd() -> io::Result<PathBuf> {
    in_home(&crate::fleetify_home())
}

/// `<home>/helper-cwd`, made when missing, with mode 0700 on Unix.
///
/// It is refused when a link or anything but a folder is in its place, and
/// on Unix when another user owns it. A folder of the user's own that others
/// may enter is closed to them.
pub fn in_home(home: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(home)?;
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

/// That `dir` is a folder, not a link, and on Unix the user's own, closed
/// to everyone else.
fn check_private(dir: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() {
        return Err(refused(dir, "it is a link"));
    }
    if !meta.is_dir() {
        return Err(refused(dir, "it is not a folder"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: `geteuid` takes no arguments, touches none of our memory
        // and always succeeds.
        let me = unsafe { libc::geteuid() };
        if meta.uid() != me {
            return Err(refused(dir, "another user owns it"));
        }
        if meta.mode() & 0o077 != 0 {
            // Not a link (checked above), so this changes the folder itself.
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

fn refused(dir: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("refusing {} as the helper folder: {why}", dir.display()),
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

    #[test]
    fn a_file_in_its_place_is_refused() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(DIR_NAME), "").unwrap();

        let err = in_home(home.path()).expect_err("a file is refused");

        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
    }
}
