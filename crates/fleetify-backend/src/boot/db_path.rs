//! Where the sessions DB lives.

use std::path::{Path, PathBuf};

use crate::auth;

/// Resolve the file-backed sessions DB path. Delegates the policy to
/// [`noauth_on_shared_home`] and [`resolve_db_path_in`] so it's unit-testable
/// without touching the process environment.
pub(super) fn resolve_db_path(configured: &str) -> PathBuf {
    let fleetify_home_var = std::env::var("FLEETIFY_HOME").ok();
    resolve_db_path_in(
        configured,
        &fleetify_core::fleetify_home(),
        noauth_on_shared_home(auth::is_no_auth(), fleetify_home_var.as_deref()),
    )
}

/// Whether a no-auth run (`FLEETIFY_NOAUTH=1`, debug-only) is on the shared
/// home: `FLEETIFY_HOME` is unset or empty, as [`fleetify_core::fleetify_home`]
/// reads it. A `dev:tauri:wt` instance is no-auth by default but sets
/// `FLEETIFY_HOME`, so its home, and the `fleet.db` in it, are its own.
fn noauth_on_shared_home(no_auth: bool, fleetify_home_var: Option<&str>) -> bool {
    no_auth && fleetify_home_var.is_none_or(str::is_empty)
}

/// Pure resolution: an absolute configured path is used verbatim; a relative
/// one goes under `home`, never the working directory. With
/// `noauth_on_shared_home` the file name becomes `<stem>-noauth.<ext>`
/// (`fleet.db` → `fleet-noauth.db`), which keeps the no-auth "John Doe" stub
/// user's sessions out of the signed-in user's DB. Sharing one DB broke
/// cross-session dispatch: a dispatch target owned by one identity is
/// invisible to a caller scoped to the other.
fn resolve_db_path_in(configured: &str, home: &Path, noauth_on_shared_home: bool) -> PathBuf {
    let configured = Path::new(configured);
    if configured.is_absolute() {
        return configured.to_path_buf();
    }
    let path = home.join(configured);
    if !noauth_on_shared_home {
        return path;
    }
    let Some(stem) = path.file_stem() else {
        return path;
    };
    let mut name = stem.to_os_string();
    name.push("-noauth");
    if let Some(ext) = path.extension() {
        name.push(".");
        name.push(ext);
    }
    path.with_file_name(name)
}

#[cfg(test)]
mod db_path_tests {
    use super::{noauth_on_shared_home, resolve_db_path_in};
    use std::path::{Path, PathBuf};

    #[test]
    fn no_auth_is_on_the_shared_home_unless_fleetify_home_is_set() {
        // A `dev:tauri:wt` instance is no-auth by default but sets
        // FLEETIFY_HOME, so it keeps `fleet.db` in a home of its own.
        for (no_auth, fleetify_home_var, want) in [
            (true, None, true),
            (true, Some(""), true),
            (true, Some("/x/.fleetify-wt-07"), false),
            (false, None, false),
        ] {
            assert_eq!(
                noauth_on_shared_home(no_auth, fleetify_home_var),
                want,
                "no_auth = {no_auth}, FLEETIFY_HOME = {fleetify_home_var:?}"
            );
        }
    }

    #[test]
    fn relative_path_goes_under_home() {
        let home = Path::new("/h/.fleetify");
        assert_eq!(
            resolve_db_path_in("fleet.db", home, false),
            home.join("fleet.db")
        );
    }

    #[test]
    fn no_auth_on_the_shared_home_gets_its_own_file() {
        let home = Path::new("/h/.fleetify");
        assert_eq!(
            resolve_db_path_in("fleet.db", home, true),
            home.join("fleet-noauth.db")
        );
        // Only the file name changes; without an extension it is `<stem>-noauth`.
        assert_eq!(
            resolve_db_path_in("db/sessions", home, true),
            home.join("db").join("sessions-noauth")
        );
    }

    #[test]
    fn absolute_path_used_verbatim() {
        let abs = if cfg!(windows) {
            r"C:\data\fleet.db"
        } else {
            "/data/fleet.db"
        };
        assert_eq!(
            resolve_db_path_in(abs, Path::new("/home/.fleetify"), true),
            PathBuf::from(abs)
        );
        assert_eq!(
            resolve_db_path_in(abs, Path::new("/home/.fleetify"), false),
            PathBuf::from(abs)
        );
    }
}
