//! The session runtime as the backend hosts it: where its log lives, what
//! happens to a log file that can't be opened, and what start-up does with
//! the turns the last run left in flight.
//!
//! The runtime (`fleetify_session_runtime`) gives every session one actor
//! that owns its turn, its queue of sends and its prompts, so a turn belongs
//! to the app, not to the connection that started it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_session_runtime::{LogStore, Supervisor};
use serde_json::json;
use sqlx::SqlitePool;

use crate::models::session::Session;
use crate::services::exec_target::ExecTarget;

/// Written into the transcript of a session whose turn was cut off because
/// the app closed while it ran.
pub const INTERRUPTED_NOTICE: &str =
    "Fleetify closed while this turn was running, so the turn stopped. Send a message to continue.";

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
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Renames `path`, and its `-wal` and `-shm` files when they exist, to the
/// same names followed by `suffix`.
async fn set_aside(path: &Path, suffix: &str) -> std::io::Result<()> {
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
async fn rename_retrying(from: &Path, to: &Path) -> std::io::Result<()> {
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

/// The statuses of a session whose turn was in flight.
const BUSY_STATUSES: &str = "('running','compacting','starting','waiting')";

/// At start-up, before the first command and before the driver is installed:
/// tells every session whose turn the last run cut off that it was cut off.
///
/// A row left busy had a turn of ours in flight, unless it mirrors a
/// background agent (`origin = 'claude-bg'`): that row's status follows the
/// agent's own supervisor, so it is only set back to `idle` (the background
/// poller syncs it again) and never told Fleetify closed. Every session the
/// runtime marks interrupted (a busy row, or one whose log shows a turn in
/// flight) gets one notice in its transcript, is set `idle`, and, for a
/// Claude Code turn in a container, has that agent stopped there: it outlives
/// the app, since the container doesn't see the app go.
pub async fn reconcile_at_boot(pool: &SqlitePool, rt: &Supervisor) {
    let busy: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT id FROM sessions WHERE status IN {BUSY_STATUSES} \
         AND COALESCE(origin, '') <> 'claude-bg'"
    ))
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::warn!(target: "fleet-backend", "could not list the sessions left busy: {e}");
        Vec::new()
    });
    for id in rt.reconcile(&busy).await {
        let session = match sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(&id)
            .fetch_optional(pool)
            .await
        {
            Ok(Some(session)) => session,
            Ok(None) => continue,
            Err(e) => {
                tracing::warn!(target: "fleet-backend", session = %id, "could not read a cut-off session: {e}");
                continue;
            }
        };
        if let Err(e) = sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES (?,?,'system',?,0.0,?)",
        )
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&id)
        .bind(json!([{"type": "text", "text": INTERRUPTED_NOTICE}]).to_string())
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(pool)
        .await
        {
            tracing::warn!(target: "fleet-backend", session = %id, "could not tell a session its turn was cut off: {e}");
        }
        let _ = sqlx::query("UPDATE sessions SET status = 'idle' WHERE id = ?")
            .bind(&id)
            .execute(pool)
            .await;
        if session.tool == "claude-code" {
            if let ExecTarget::Container { id: container, .. } = session.exec_target() {
                tokio::spawn(async move {
                    crate::services::container::lifecycle::kill_in_container(&container, &id).await;
                });
            }
        }
    }
    // What is left busy has no turn of this process: background rows, and
    // rows whose log shows their last turn ended.
    let _ = sqlx::query(&format!(
        "UPDATE sessions SET status = 'idle' WHERE status IN {BUSY_STATUSES}"
    ))
    .execute(pool)
    .await;
}
