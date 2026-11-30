//! Folders and files only the user may open.
//!
//! Fleetify's data folder holds every transcript (`fleet.db`), clones with
//! their remotes, the CLI account homes and the logs. Created with the
//! default umask they are readable by every local user who can reach them,
//! and on macOS and many Linux systems home folders can be listed by others.
//! So on Unix these helpers give folders mode 0700 and files 0600, and
//! tighten existing ones that are wider.
//!
//! A path that is a symlink is tightened where it points: a user may keep
//! the data folder, a database or the logs elsewhere. Only the owner can
//! change a mode, so a folder that belongs to another user can't be made
//! private, and the helpers say so.
//!
//! On Windows they create what is missing and change no permissions: the
//! folders live under the user's profile, whose ACL already keeps other
//! users out, and files inherit it.

use std::io;
use std::path::Path;

/// Create `dir` and any missing parents, then make `dir` private
/// ([`restrict_dir`]). The parents keep the mode they're created with.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    restrict_dir(dir)
}

/// Make the folder `dir` private: drop every group and other permission
/// (0755 becomes 0700). Nothing to do when it's missing or already private.
/// An error when `dir` is not a folder, or when its mode can't be changed
/// (it belongs to another user, for one).
pub fn restrict_dir(dir: &Path) -> io::Result<()> {
    restrict(dir, true)
}

/// Make the file `file` private: drop every group and other permission
/// (0644 becomes 0600). Nothing to do when it's missing or already private.
/// An error when `file` is not a regular file, or when its mode can't be
/// changed.
pub fn restrict_file(file: &Path) -> io::Result<()> {
    restrict(file, false)
}

/// Create `file` empty with mode 0600 when it's missing, and make it private
/// ([`restrict_file`]) when it isn't. For a file another program creates
/// with the umask's mode if it's missing, SQLite's database for one (SQLite
/// gives its `-wal` and `-shm` files the database file's mode).
pub fn prepare_private_file(file: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)
        {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => restrict_file(file),
            Err(e) => Err(e),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(())
    }
}

fn restrict(path: &Path, want_dir: bool) -> io::Result<()> {
    // Through a symlink, as `set_permissions` goes.
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let kind = meta.file_type();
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
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o7777;
        if mode & 0o077 != 0 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o700))?;
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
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

        restrict_dir(&dir).unwrap();
        restrict_file(&file).unwrap();

        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&file), 0o600);
    }

    #[test]
    fn tightening_never_widens_and_keeps_the_owner_bits() {
        let s = Scratch::new();
        let file = s.0.join("ro");
        std::fs::write(&file, "x").unwrap();
        set_mode(&file, 0o444);
        restrict_file(&file).unwrap();
        assert_eq!(mode(&file), 0o400);
        let dir = s.0.join("d");
        std::fs::create_dir(&dir).unwrap();
        set_mode(&dir, 0o500);
        restrict_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o500);
        set_mode(&dir, 0o700);
    }

    #[test]
    fn a_missing_path_is_left_alone() {
        let s = Scratch::new();
        restrict_dir(&s.0.join("nope")).unwrap();
        restrict_file(&s.0.join("nope")).unwrap();
        assert!(!s.0.join("nope").exists());
    }

    /// A user may keep a folder or a database elsewhere behind a symlink:
    /// it is tightened where it is.
    #[test]
    fn a_symlink_is_tightened_where_it_points() {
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
        prepare_private_file(&db_link).unwrap();
        assert_eq!(mode(&db), 0o600);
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
        assert!(restrict_dir(&file).is_err());
        assert!(restrict_file(&dir).is_err());
        assert_eq!(mode(&dir), 0o755);
        assert_eq!(mode(&file), 0o644);
    }

    #[test]
    fn a_prepared_file_is_created_0600_or_tightened() {
        let s = Scratch::new();
        let new = s.0.join("new.db");
        prepare_private_file(&new).unwrap();
        assert_eq!(mode(&new), 0o600);
        assert_eq!(std::fs::read(&new).unwrap(), b"");

        let old = s.0.join("old.db");
        std::fs::write(&old, "rows").unwrap();
        set_mode(&old, 0o644);
        prepare_private_file(&old).unwrap();
        assert_eq!(mode(&old), 0o600);
        assert_eq!(
            std::fs::read(&old).unwrap(),
            b"rows",
            "the file was changed"
        );
    }
}
