//! Folders and files only the user may open.
//!
//! Fleetify's data folder holds every transcript (`fleet.db`), clones with
//! their remotes, the CLI account homes and the logs. Created with the
//! default umask they are readable by every local user who can reach them,
//! and on macOS and many Linux systems home folders can be listed by others.
//! So on Unix these helpers give folders mode 0700 and files 0600, and
//! tighten existing ones that are wider.
//!
//! Tightening is best-effort: a filesystem that refuses the mode change
//! (one mounted without Unix permissions, say) is left as it is. What is
//! refused is a folder or file that belongs to another user: Fleetify won't
//! keep its data there. A path that is a symlink is followed only where the
//! caller says so ([`Links`]): a user may keep the data folder, the database
//! or the logs elsewhere on purpose, but a link inside the data folder is
//! left alone rather than having its target's mode changed.
//!
//! On Windows they create what is missing and change no permissions: the
//! folders live under the user's profile, whose ACL already keeps other
//! users out, and files inherit it.

use std::io;
use std::path::Path;

/// What to do with a path that is a symlink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Links {
    /// Tighten what it points at: for a place the user may have moved
    /// elsewhere on purpose (the data folder, the database, the logs).
    Follow,
    /// Leave it, and its target, as they are, and say so with an error.
    Skip,
}

/// Create `dir` and any missing parents, then make `dir` private, through a
/// symlink ([`restrict_dir`] with [`Links::Follow`]). The parents keep the
/// mode they're created with. An error only when `dir` can't be created, is
/// not a folder, or belongs to another user.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    restrict_dir(dir, Links::Follow)
}

/// Make the folder `dir` private: drop every group and other permission
/// (0755 becomes 0700). Nothing to do when it's missing or already private,
/// or when the filesystem refuses the change. An error when `dir` is not a
/// folder, belongs to another user, or is a symlink and `links` is
/// [`Links::Skip`].
pub fn restrict_dir(dir: &Path, links: Links) -> io::Result<()> {
    restrict(dir, true, links, current_user())
}

/// Make the file `file` private: drop every group and other permission
/// (0644 becomes 0600). Nothing to do when it's missing or already private,
/// or when the filesystem refuses the change. An error when `file` is not a
/// regular file, belongs to another user, or is a symlink and `links` is
/// [`Links::Skip`].
pub fn restrict_file(file: &Path, links: Links) -> io::Result<()> {
    restrict(file, false, links, current_user())
}

/// Create `file` empty with mode 0600 when it's missing, and make it private
/// ([`restrict_file`]) when it isn't. For a file another program creates
/// with the umask's mode if it's missing, SQLite's database for one (SQLite
/// gives its `-wal` and `-shm` files the database file's mode).
pub fn prepare_private_file(file: &Path, links: Links) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // `create_new` doesn't follow a symlink: one there is "already there".
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)
        {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => restrict_file(file, links),
            Err(e) => Err(e),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (file, links);
        Ok(())
    }
}

/// The user this process runs as, or `None` where ownership isn't checked.
fn current_user() -> Option<u32> {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions and can't fail.
        Some(unsafe { libc::geteuid() })
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// [`restrict_dir`] / [`restrict_file`], with the user who must own the
/// path given (tests pass another one).
fn restrict(path: &Path, want_dir: bool, links: Links, me: Option<u32>) -> io::Result<()> {
    let meta = match links {
        Links::Follow => std::fs::metadata(path),
        Links::Skip => std::fs::symlink_metadata(path),
    };
    let meta = match meta {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} is a symlink; left as it is", path.display()),
        ));
    }
    let right_kind = if want_dir {
        kind.is_dir()
    } else {
        kind.is_file()
    };
    if !right_kind {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} is not a {}",
                path.display(),
                if want_dir { "folder" } else { "file" }
            ),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if me.is_some_and(|me| meta.uid() != me) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} belongs to another user", path.display()),
            ));
        }
        let mode = meta.permissions().mode() & 0o7777;
        if mode & 0o077 != 0 {
            // Best-effort: a filesystem without Unix permissions refuses it.
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o700));
        }
    }
    #[cfg(not(unix))]
    let _ = me;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;

    /// A fresh folder under the system temp folder, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "fleetify-private-fs-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    fn set_mode(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_new_private_folder_is_0700() {
        let s = Scratch::new();
        let dir = s.0.join("a").join("home");
        ensure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
        // Already there: fine, and still private.
        ensure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn an_open_folder_or_file_is_tightened() {
        let s = Scratch::new();
        let dir = s.0.join("home");
        std::fs::create_dir(&dir).unwrap();
        set_mode(&dir, 0o755);
        let file = dir.join("fleet.db");
        std::fs::write(&file, "x").unwrap();
        set_mode(&file, 0o644);

        restrict_dir(&dir, Links::Skip).unwrap();
        restrict_file(&file, Links::Skip).unwrap();

        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&file), 0o600);
    }

    #[test]
    fn tightening_never_widens_and_keeps_the_owner_bits() {
        let s = Scratch::new();
        let file = s.0.join("ro");
        std::fs::write(&file, "x").unwrap();
        set_mode(&file, 0o444);
        restrict_file(&file, Links::Skip).unwrap();
        assert_eq!(mode(&file), 0o400);
        let dir = s.0.join("d");
        std::fs::create_dir(&dir).unwrap();
        set_mode(&dir, 0o500);
        restrict_dir(&dir, Links::Skip).unwrap();
        assert_eq!(mode(&dir), 0o500);
        set_mode(&dir, 0o700);
    }

    #[test]
    fn a_missing_path_is_left_alone() {
        let s = Scratch::new();
        restrict_dir(&s.0.join("nope"), Links::Skip).unwrap();
        restrict_file(&s.0.join("nope"), Links::Follow).unwrap();
        assert!(!s.0.join("nope").exists());
    }

    /// A link the caller follows is tightened where it points: the user may
    /// keep the data folder, the database or the logs elsewhere.
    #[test]
    fn a_followed_link_is_tightened_where_it_points() {
        let s = Scratch::new();
        let target = s.0.join("target");
        std::fs::create_dir(&target).unwrap();
        set_mode(&target, 0o755);
        let link = s.0.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        ensure_private_dir(&link).unwrap();
        assert_eq!(mode(&target), 0o700);
        let db = s.0.join("real.db");
        std::fs::write(&db, "rows").unwrap();
        set_mode(&db, 0o644);
        let db_link = s.0.join("fleet.db");
        std::os::unix::fs::symlink(&db, &db_link).unwrap();
        prepare_private_file(&db_link, Links::Follow).unwrap();
        assert_eq!(mode(&db), 0o600);
    }

    /// A link the caller skips is refused, and its target keeps its mode.
    #[test]
    fn a_skipped_link_is_refused_and_its_target_left_alone() {
        let s = Scratch::new();
        let target = s.0.join("target");
        std::fs::create_dir(&target).unwrap();
        set_mode(&target, 0o755);
        let link = s.0.join("clones");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let err = restrict_dir(&link, Links::Skip).unwrap_err();
        assert!(err.to_string().contains("symlink"), "{err}");
        assert_eq!(mode(&target), 0o755);
        let file = s.0.join("real.db-wal");
        std::fs::write(&file, "x").unwrap();
        set_mode(&file, 0o644);
        let file_link = s.0.join("fleet.db-wal");
        std::os::unix::fs::symlink(&file, &file_link).unwrap();
        assert!(restrict_file(&file_link, Links::Skip).is_err());
        assert!(prepare_private_file(&file_link, Links::Skip).is_err());
        assert_eq!(mode(&file), 0o644);
    }

    /// A folder or file that belongs to another user is refused, and left
    /// as it is.
    #[test]
    fn another_users_folder_is_refused_and_left_alone() {
        let s = Scratch::new();
        let dir = s.0.join("theirs");
        std::fs::create_dir(&dir).unwrap();
        set_mode(&dir, 0o755);
        let someone_else = Some(std::fs::metadata(&dir).unwrap().uid() + 1);
        let err = restrict(&dir, true, Links::Follow, someone_else).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
        assert_eq!(mode(&dir), 0o755);
        // Its owner gets it tightened.
        let owner = Some(std::fs::metadata(&dir).unwrap().uid());
        restrict(&dir, true, Links::Follow, owner).unwrap();
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn the_wrong_kind_is_refused_and_left_alone() {
        let s = Scratch::new();
        let dir = s.0.join("dir");
        std::fs::create_dir(&dir).unwrap();
        set_mode(&dir, 0o755);
        let file = s.0.join("file");
        std::fs::write(&file, "x").unwrap();
        set_mode(&file, 0o644);
        assert!(restrict_dir(&file, Links::Skip).is_err());
        assert!(restrict_file(&dir, Links::Skip).is_err());
        assert_eq!(mode(&dir), 0o755);
        assert_eq!(mode(&file), 0o644);
    }

    #[test]
    fn a_prepared_file_is_created_0600_or_tightened() {
        let s = Scratch::new();
        let new = s.0.join("new.db");
        prepare_private_file(&new, Links::Skip).unwrap();
        assert_eq!(mode(&new), 0o600);
        assert_eq!(std::fs::read(&new).unwrap(), b"");

        let old = s.0.join("old.db");
        std::fs::write(&old, "rows").unwrap();
        set_mode(&old, 0o644);
        prepare_private_file(&old, Links::Skip).unwrap();
        assert_eq!(mode(&old), 0o600);
        assert_eq!(
            std::fs::read(&old).unwrap(),
            b"rows",
            "the file was changed"
        );
    }
}
