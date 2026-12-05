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
