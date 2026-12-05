use super::*;
use tempfile::tempdir;

#[cfg(unix)]
#[test]
fn copy_dir_recursive_refuses_symlinks() {
    let tmp = tempdir().unwrap();
    let a = tmp.path().join("a");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(tmp.path().join("secret"), "S").unwrap();
    std::os::unix::fs::symlink(tmp.path().join("secret"), a.join("link")).unwrap();
    let err = copy_dir_recursive(&a, &tmp.path().join("b")).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert!(!tmp.path().join("b/link").exists());
}

#[test]
fn copy_dir_recursive_round_trip() {
    let tmp = tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    std::fs::create_dir_all(a.join("nested")).unwrap();
    std::fs::write(a.join("top.txt"), "T").unwrap();
    std::fs::write(a.join("nested/inner.txt"), "I").unwrap();
    copy_dir_recursive(&a, &b).unwrap();
    assert!(b.join("top.txt").is_file());
    assert!(b.join("nested/inner.txt").is_file());
    assert_eq!(std::fs::read_to_string(b.join("top.txt")).unwrap(), "T");
    assert_eq!(
        std::fs::read_to_string(b.join("nested/inner.txt")).unwrap(),
        "I"
    );
}

#[test]
fn the_home_dir_is_userprofile_then_home_and_none_without_either() {
    let _lock = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _restore = crate::test_support::RestoreEnv::saving(&["USERPROFILE", "HOME"]);
    std::env::set_var("USERPROFILE", "/profile");
    std::env::set_var("HOME", "/home");
    assert_eq!(home_dir(), Some(PathBuf::from("/profile")));
    std::env::remove_var("USERPROFILE");
    assert_eq!(home_dir(), Some(PathBuf::from("/home")));
    std::env::remove_var("HOME");
    assert_eq!(home_dir(), None);
}
