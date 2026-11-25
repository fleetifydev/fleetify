//! What the two telemetry outboxes share: the cloud-sync outbox
//! (`outbox`, table `telemetry_outbox`) and the product-analytics outbox
//! (`posthog::outbox`, table `posthog_events`). Both are a SQLite file
//! with one table of `(id, payload, enqueued_at, attempt_count)` rows,
//! read oldest first.
//!
//! Each outbox keeps its own file, schema, pool, migrations and ack rules;
//! only the connection setup and the plain table queries live here. Table
//! names are the outboxes' own constants, never input.

use std::path::Path;
use std::str::FromStr;

use anyhow::Result;
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

/// Open (creating if missing) the SQLite file at `path` in WAL mode with
/// two connections, and run the outbox's `ddl`.
pub(super) async fn connect(path: &Path, ddl: &str) -> Result<SqlitePool> {
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let opts = SqliteConnectOptions::from_str(&url)?
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .synchronous(sqlx::sqlite::SqliteSynchronous::Normal);
    let pool = SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(opts)
        .await?;
    // Safe: `ddl` is the outbox's own constant.
    sqlx::query(sqlx::AssertSqlSafe(ddl)).execute(&pool).await?;
    Ok(pool)
}

/// Milliseconds since the Unix epoch; 0 if the clock is before it.
pub(super) fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Queue a serialised payload under `event_id`. A duplicate id is a no-op.
pub(super) async fn enqueue(
    pool: &SqlitePool,
    table: &'static str,
    event_id: &str,
    blob: String,
) -> Result<()> {
    let sql = format!("INSERT OR IGNORE INTO {table} (id, payload, enqueued_at) VALUES (?, ?, ?)");
    // Safe: `table` is one of the outboxes' constants; every value is bound.
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(event_id)
        .bind(blob)
        .bind(now_ms())
        .execute(pool)
        .await?;
    Ok(())
}

/// Up to `limit` queued rows, oldest first (ties by id). Marks nothing.
pub(super) async fn peek_pending(
    pool: &SqlitePool,
    table: &'static str,
    limit: i64,
) -> Result<Vec<(String, Value)>> {
    let sql = format!("SELECT id, payload FROM {table} ORDER BY enqueued_at ASC, id ASC LIMIT ?");
    // Safe: `table` is one of the outboxes' constants; every value is bound.
    let rows: Vec<(String, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(limit)
        .fetch_all(pool)
        .await?;
    rows.into_iter()
        .map(|(id, blob)| Ok((id, serde_json::from_str(&blob)?)))
        .collect()
}

/// How many rows are queued.
pub(super) async fn count(pool: &SqlitePool, table: &'static str) -> Result<i64> {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    // Safe: `table` is one of the outboxes' constants; every value is bound.
    let (n,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_one(pool)
        .await?;
    Ok(n)
}

/// Drop every queued row.
pub(super) async fn clear(pool: &SqlitePool, table: &'static str) -> Result<()> {
    let sql = format!("DELETE FROM {table}");
    // Safe: `table` is one of the outboxes' constants; every value is bound.
    sqlx::query(sqlx::AssertSqlSafe(sql)).execute(pool).await?;
    Ok(())
}

#[cfg(test)]
mod tests;
