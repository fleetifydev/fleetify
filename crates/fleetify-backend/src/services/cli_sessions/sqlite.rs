//! A provider's own SQLite database, read the one way the adapters may
//! ([`read`]): read-only, never created, never written, and only for as
//! long as a listing reads it.

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{ConnectOptions, Connection};

/// How long a read waits for the provider's own write to finish.
const BUSY_TIMEOUT: Duration = Duration::from_millis(500);

/// What `query` gives, run on a read-only connection to the provider's
/// database at `db`. `None` when there is no such file. An error when it is
/// there and can't be opened, or `query` fails.
///
/// The connection is closed before this returns, once SQLite has finished
/// what it was doing: nothing here gives up on a step SQLite has started,
/// which would go on running all the same, unseen. The listing that reads
/// has a deadline of its own, and stops waiting for this then (`bounded`).
pub(super) async fn read<T>(
    db: &Path,
    query: impl AsyncFnOnce(&mut SqliteConnection) -> Result<T, String>,
) -> Result<Option<T>, String> {
    match tokio::fs::metadata(db).await {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("could not look for the database: {e}")),
    }
    let mut conn = SqliteConnectOptions::new()
        .filename(db)
        .read_only(true)
        .create_if_missing(false)
        .busy_timeout(BUSY_TIMEOUT)
        .connect()
        .await
        .map_err(|e| format!("could not open the database: {e}"))?;
    let read = query(&mut conn).await;
    // This waits for SQLite to finish its step, and to close.
    let _ = conn.close().await;
    read.map(Some)
}
