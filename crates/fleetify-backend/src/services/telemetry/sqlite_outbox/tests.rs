use super::*;
use serde_json::json;

// Scratch databases only: these never touch either outbox's process-wide
// pool, so they need no test lock.

/// The outboxes' table shape, under a table name of the test's choosing.
fn ddl(table: &str) -> String {
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (
    id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    enqueued_at INTEGER NOT NULL,
    attempt_count INTEGER NOT NULL DEFAULT 0
);"
    )
}

async fn scratch(table: &'static str) -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = connect(&dir.path().join("ob.sqlite"), &ddl(table))
        .await
        .unwrap();
    (dir, pool)
}

#[tokio::test]
async fn enqueue_peek_count_clear_behave_the_same_for_both_tables() {
    for table in ["telemetry_outbox", "posthog_events"] {
        let (_dir, pool) = scratch(table).await;
        enqueue(&pool, table, "evt-1", json!({ "n": 1 }).to_string())
            .await
            .unwrap();
        enqueue(&pool, table, "evt-2", json!({ "n": 2 }).to_string())
            .await
            .unwrap();
        // A duplicate id is a no-op and keeps the first payload.
        enqueue(&pool, table, "evt-1", json!({ "n": 9 }).to_string())
            .await
            .unwrap();
        assert_eq!(count(&pool, table).await.unwrap(), 2, "{table}");

        let pending = peek_pending(&pool, table, 10).await.unwrap();
        assert_eq!(pending.len(), 2, "{table}");
        assert_eq!(pending[0].0, "evt-1", "{table}");
        assert_eq!(pending[0].1["n"], 1, "{table}");
        assert_eq!(pending[1].0, "evt-2", "{table}");

        // Peeking marks nothing; the limit caps the batch.
        assert_eq!(peek_pending(&pool, table, 1).await.unwrap().len(), 1);
        assert_eq!(count(&pool, table).await.unwrap(), 2, "{table}");

        clear(&pool, table).await.unwrap();
        assert_eq!(count(&pool, table).await.unwrap(), 0, "{table}");
        pool.close().await;
    }
}

#[tokio::test]
async fn rows_enqueued_in_the_same_millisecond_come_back_by_id() {
    let table = "telemetry_outbox";
    let (_dir, pool) = scratch(table).await;
    for (id, at) in [("b", 5_i64), ("a", 5), ("c", 4)] {
        sqlx::query("INSERT INTO telemetry_outbox (id, payload, enqueued_at) VALUES (?, '{}', ?)")
            .bind(id)
            .bind(at)
            .execute(&pool)
            .await
            .unwrap();
    }
    let ids: Vec<String> = peek_pending(&pool, table, 10)
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids, ["c", "a", "b"]);
    pool.close().await;
}

#[test]
fn now_ms_is_after_2020() {
    assert!(now_ms() > 1_577_836_800_000);
}
