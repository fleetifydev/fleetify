//! Keeps Fleetify's data private on disk ([`fleetify_core::private_fs`]).
//!
//! New folders and databases are created private where they are made: the
//! clones root, each CLI account's home, and the sessions and telemetry
//! databases. [`secure_data_home`] tightens what an earlier version left
//! with the default umask, once at startup.

use std::path::Path;

use fleetify_core::private_fs::{self, Links};

/// The SQLite databases under the Fleetify home, by file name. Each has
/// `-wal`, `-shm` and `-journal` companions that hold its rows too.
const DATABASES: &[&str] = &[
    "fleet.db",
    "fleet-noauth.db",
    "telemetry-outbox.sqlite",
    "posthog-outbox.sqlite",
];

/// The folders under the Fleetify home that hold clones' remotes and the
/// CLI accounts' sign-ins.
const FOLDERS: &[&str] = &["clones", "accounts"];

/// Make the Fleetify home private: the home itself, the clones root, the
/// accounts folder and each account's home, the session DB at `db_path` and
/// every database the home holds, with their companion files. Creates the
/// home when it's missing. Best-effort: what can't be tightened is logged and
/// left.
///
/// The home and the session DB are tightened through a symlink: the user may
/// keep them elsewhere on purpose. Any other link (a `clones` or `accounts`
/// folder, a `-wal`, `-shm` or `-journal` file, another database) is left as
/// it is, with a warning, rather than having its target's mode changed.
pub fn secure_data_home(home: &Path, db_path: &Path) {
    if let Err(e) = std::fs::create_dir_all(home) {
        tracing::warn!(target: "private_data", home = %home.display(), "can't create the Fleetify home: {e}");
        return;
    }
    report(home, private_fs::restrict_dir(home, Links::Follow));
    for name in FOLDERS {
        let dir = home.join(name);
        report(&dir, private_fs::restrict_dir(&dir, Links::Skip));
    }
    // accounts/<provider>/<account>: each account's home.
    for provider in real_subfolders(&home.join("accounts")) {
        report(&provider, private_fs::restrict_dir(&provider, Links::Skip));
        for account in real_subfolders(&provider) {
            report(&account, private_fs::restrict_dir(&account, Links::Skip));
        }
    }
    let databases = DATABASES
        .iter()
        .map(|name| (home.join(name), Links::Skip))
        .chain(std::iter::once((db_path.to_path_buf(), Links::Follow)));
    for (db, main_links) in databases {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = db.clone().into_os_string();
            name.push(suffix);
            let file = std::path::PathBuf::from(name);
            let links = if suffix.is_empty() {
                main_links
            } else {
                Links::Skip
            };
            report(&file, private_fs::restrict_file(&file, links));
        }
    }
}

/// The folders directly in `dir` (not symlinks: an account home is always
/// made in place).
fn real_subfolders(dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect()
}

fn report(path: &Path, result: std::io::Result<()>) {
    if let Err(e) = result {
        tracing::warn!(target: "private_data", path = %path.display(), "can't make it private: {e}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn open_dir(path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn open_file(path: &Path) {
        std::fs::write(path, "rows").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    /// A home an earlier version made with the default umask comes out
    /// private: folders 0700, databases and their companions 0600.
    #[test]
    fn an_open_home_is_tightened_at_startup() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join(".fleetify");
        let account = home.join("accounts").join("claude-code").join("a1");
        for dir in [
            &home,
            &home.join("clones"),
            &home.join("clones").join("github.com"),
            &home.join("accounts"),
            &home.join("accounts").join("claude-code"),
            &account,
        ] {
            open_dir(dir);
        }
        let elsewhere = tmp.path().join("custom.db");
        let files = [
            home.join("fleet.db"),
            home.join("fleet.db-wal"),
            home.join("fleet.db-shm"),
            home.join("fleet-noauth.db"),
            home.join("telemetry-outbox.sqlite"),
            home.join("posthog-outbox.sqlite-wal"),
            elsewhere.clone(),
        ];
        for file in &files {
            open_file(file);
        }
        let notes = home.join("notes.json");
        open_file(&notes);

        secure_data_home(&home, &elsewhere);

        for dir in [
            &home,
            &home.join("clones"),
            &home.join("accounts"),
            &home.join("accounts").join("claude-code"),
            &account,
        ] {
            assert_eq!(mode(dir), 0o700, "{}", dir.display());
        }
        for file in &files {
            assert_eq!(mode(file), 0o600, "{}", file.display());
        }
        // Behind the private home anyway; only the databases are retouched.
        assert_eq!(mode(&notes), 0o644);
    }

    #[test]
    fn a_missing_home_is_created_private() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("fresh");
        secure_data_home(&home, &home.join("fleet.db"));
        assert_eq!(mode(&home), 0o700);
        assert!(!home.join("fleet.db").exists());
    }

    /// A link inside the home (the clones or accounts folder, a WAL file, a
    /// database other than the session DB) is left alone: its target keeps
    /// its mode. The session DB is followed: the user may keep it elsewhere.
    #[test]
    fn links_inside_the_home_are_left_alone_except_the_session_db() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join(".fleetify");
        open_dir(&home);
        let elsewhere = tmp.path().join("elsewhere");
        let clones = elsewhere.join("clones");
        let accounts = elsewhere.join("accounts");
        open_dir(&clones);
        open_dir(&accounts);
        std::os::unix::fs::symlink(&clones, home.join("clones")).unwrap();
        std::os::unix::fs::symlink(&accounts, home.join("accounts")).unwrap();
        let wal = elsewhere.join("wal");
        let outbox = elsewhere.join("outbox");
        let db = elsewhere.join("fleet.db");
        for file in [&wal, &outbox, &db] {
            open_file(file);
        }
        std::os::unix::fs::symlink(&wal, home.join("fleet.db-wal")).unwrap();
        std::os::unix::fs::symlink(&outbox, home.join("telemetry-outbox.sqlite")).unwrap();
        std::os::unix::fs::symlink(&db, home.join("fleet.db")).unwrap();

        secure_data_home(&home, &home.join("fleet.db"));

        assert_eq!(mode(&home), 0o700);
        assert_eq!(mode(&clones), 0o755, "the clones link was followed");
        assert_eq!(mode(&accounts), 0o755, "the accounts link was followed");
        assert_eq!(mode(&wal), 0o644, "the WAL link was followed");
        assert_eq!(mode(&outbox), 0o644, "the outbox link was followed");
        assert_eq!(mode(&db), 0o600, "the session DB is tightened where it is");
    }

    /// A home the user keeps elsewhere through a symlink is tightened where
    /// it really is.
    #[test]
    fn a_symlinked_home_is_tightened_where_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("data");
        open_dir(&real);
        let home = tmp.path().join(".fleetify");
        std::os::unix::fs::symlink(&real, &home).unwrap();
        secure_data_home(&home, &home.join("fleet.db"));
        assert_eq!(mode(&real), 0o700);
    }
}
