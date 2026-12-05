//! Where the runtime's log lives, and what happens to a log file that can't
//! be opened.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_session_runtime::LogStore;

/// The runtime's log file for the sessions database at `db_path`: beside it,
/// its file stem followed by `-runtime` (`fleet.db` → `fleet-runtime.db`).
pub fn runtime_db_path(db_path: &Path) -> PathBuf {
    let mut name = db_path
        .file_stem()
        .unwrap_or_else(|| OsStr::new("fleet"))
        .to_os_string();
    name.push("-runtime");
    if let Some(ext) = db_path.extension() {
        name.push(".");
        name.push(ext);
    }
    db_path.with_file_name(name)
}

/// Opens the runtime's log at `db_path`, or in memory when it is `None`.
///
/// A file that can't be opened or migrated never stops the app: it is
/// renamed to `<file>.corrupt-<unix seconds>`, with its `-wal` and `-shm`
/// files (so SQLite can't replay an old journal into the new file), and a
/// fresh file is opened at the same path. Only when no fresh file can be made
/// does the log live in memory. Either way one error is logged. An error is
/// returned only when not even the in-memory log opens.
pub async fn open_log_store(db_path: Option<&Path>) -> anyhow::Result<LogStore> {
    let Some(path) = db_path else {
        return Ok(LogStore::open_in_memory().await?);
    };
    let error = match LogStore::open(path).await {
        Ok(store) => return Ok(store),
        Err(error) => error,
    };
    let suffix = format!(
        ".corrupt-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    );
    let aside = with_suffix(path, &suffix);
    let fresh = match set_aside(path, &suffix).await {
        Ok(()) => LogStore::open(path)
            .await
            .map_err(|e| format!("a fresh log couldn't be created: {e}")),
        Err(e) => Err(format!("it couldn't be set aside: {e}")),
    };
    match fresh {
        Ok(store) => {
            tracing::error!(
                target: "fleet-backend",
                file = %path.display(),
                set_aside = %aside.display(),
                %error,
                "the session log couldn't be opened; it was moved to {} and a fresh one started",
                aside.display()
            );
            Ok(store)
        }
        Err(why) => {
            tracing::error!(
                target: "fleet-backend",
                file = %path.display(),
                %error,
                "the session log couldn't be opened and {why}; it lives in memory until the app restarts"
            );
            Ok(LogStore::open_in_memory().await?)
        }
    }
}

/// `path` with `suffix` appended to its file name.
pub(super) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Renames `path`, and its `-wal` and `-shm` files when they exist, to the
/// same names followed by `suffix`.
pub(super) async fn set_aside(path: &Path, suffix: &str) -> std::io::Result<()> {
    rename_retrying(path, &with_suffix(path, suffix)).await?;
    for journal in ["-wal", "-shm"] {
        let from = with_suffix(path, journal);
        match rename_retrying(&from, &with_suffix(&from, suffix)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Renames `from` to `to`, trying again for a moment while the file is still
/// held: on Windows a file a closing connection still has open can't be moved.
pub(super) async fn rename_retrying(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
            Err(e) if tries >= 10 => return Err(e),
            Err(_) => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}
