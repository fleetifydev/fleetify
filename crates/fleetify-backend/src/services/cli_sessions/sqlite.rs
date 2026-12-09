//! A provider's own SQLite database, opened the one way the adapters may:
//! read-only, never created, never written, and only for as long as a
//! listing reads it ([`open_read_only`]).

use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::ConnectOptions;

/// How long opening a provider's database may take.
const OPEN_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a read waits for the provider's own write to finish.
const BUSY_TIMEOUT: Duration = Duration::from_millis(500);

/// How long a listing's read of a provider's database may take, its
/// queries together.
pub(super) const READ_TIMEOUT: Duration = Duration::from_secs(2);

/// A read-only connection to the provider's database at `db`. `None` when
/// there is no such file. An error when it is there and can't be opened in
/// time. Close it once read.
pub(super) async fn open_read_only(db: &Path) -> Result<Option<SqliteConnection>, String> {
    match tokio::fs::metadata(db).await {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("could not look for the database: {e}")),
    }
    let options = SqliteConnectOptions::new()
        .filename(db)
        .read_only(true)
        .create_if_missing(false)
        .busy_timeout(BUSY_TIMEOUT);
    let conn = tokio::time::timeout(OPEN_TIMEOUT, options.connect())
        .await
        .map_err(|_| "opening the database took too long".to_string())?
        .map_err(|e| format!("could not open the database: {e}"))?;
    Ok(Some(conn))
}
