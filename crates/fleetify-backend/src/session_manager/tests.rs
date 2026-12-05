use super::*;
use serde_json::json;

#[tokio::test]
async fn subscribe_session_delivers_published_payloads_in_order() {
    let sm = SessionManager::new();
    let mut rx = sm.subscribe_session("s1");
    sm.send_to_session_ws("s1", json!({"type": "dispatch_ack", "task": "a"}));
    sm.send_to_session_ws("s1", json!({"type": "dispatch_result", "success": true}));
    let first = rx.recv().await.unwrap();
    let second = rx.recv().await.unwrap();
    assert_eq!(first["type"], "dispatch_ack");
    assert_eq!(first["task"], "a");
    assert_eq!(second["type"], "dispatch_result");
    assert_eq!(second["success"], true);
}

#[tokio::test]
async fn send_to_session_without_subscriber_is_a_silent_noop() {
    let sm = SessionManager::new();
    // No subscriber → send drops the payload without panicking.
    // This is the on-reload-backstop path: persisted messages
    // are still the source of truth when no live WS is mounted.
    sm.send_to_session_ws("nobody", json!({"type": "ignored"}));
}

#[tokio::test]
async fn multiple_subscribers_each_receive_their_own_copy() {
    let sm = SessionManager::new();
    let mut a = sm.subscribe_session("s2");
    let mut b = sm.subscribe_session("s2");
    sm.send_to_session_ws("s2", json!({"event": "x"}));
    let from_a = a.recv().await.unwrap();
    let from_b = b.recv().await.unwrap();
    assert_eq!(from_a, from_b);
    assert_eq!(from_a["event"], "x");
}

#[tokio::test]
async fn sessions_are_isolated_from_each_other() {
    let sm = SessionManager::new();
    let mut rx_one = sm.subscribe_session("one");
    let mut rx_two = sm.subscribe_session("two");
    sm.send_to_session_ws("one", json!({"to": "one"}));
    let m = rx_one.recv().await.unwrap();
    assert_eq!(m["to"], "one");
    // "two" must not see "one"'s payload — use try_recv to avoid hanging.
    assert!(rx_two.try_recv().is_err());
}

/// A row with only the NOT NULL columns of `sessions` that have no
/// default, surfaced from `origin` when it has one.
async fn insert_row(pool: &SqlitePool, id: &str, origin: Option<&str>, adopted: bool) {
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,status,created_at,origin,adopted_at) \
             VALUES (?,?,'claude-code','claude-code','running','2026-01-01T00:00:00Z',?,?)",
    )
    .bind(id)
    .bind(id)
    .bind(origin)
    .bind(adopted.then_some("2026-01-02T00:00:00Z"))
    .execute(pool)
    .await
    .expect("insert session row");
}

async fn status_of(pool: &SqlitePool, id: &str) -> String {
    sqlx::query_scalar("SELECT status FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("the row exists")
}

/// A row surfaced from a terminal that the user never sent to from
/// Fleetify was never reported to telemetry: no session start was sent
/// for it. Stop, start, restart and reset from the UI still change its
/// status. The row and the renderer follow; telemetry hears nothing.
#[tokio::test]
async fn a_status_change_of_a_surfaced_row_nobody_adopted_is_not_reported() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let sm = SessionManager::for_tests();
    insert_row(&pool, "terminal", Some("cli"), false).await;
    insert_row(&pool, "background", Some("claude-bg"), false).await;
    let mut events = sm.subscribe_status();

    for id in ["terminal", "background"] {
        sm.stop_session(&pool, id).await.unwrap();
        assert_eq!(status_of(&pool, id).await, "stopped", "{id}");
        let event = events.try_recv().expect("the renderer is told");
        assert_eq!(
            (event.session_id.as_str(), event.status.as_str()),
            (id, "stopped")
        );

        sm.update_status(&pool, id, "idle").await.unwrap();
        assert_eq!(status_of(&pool, id).await, "idle", "{id}");
        let event = events.try_recv().expect("the renderer is told");
        assert_eq!(
            (event.session_id.as_str(), event.status.as_str()),
            (id, "idle")
        );
    }

    assert_eq!(*sm.reported_status_changes.lock(), []);
}

/// Every other row is reported as before: one of Fleetify's own, a
/// surfaced row from its first turn on, and a row of Fleetify's own
/// that a terminal had open (it is linked, not surfaced).
#[tokio::test]
async fn a_status_change_of_any_other_row_is_reported() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let sm = SessionManager::for_tests();
    insert_row(&pool, "own", None, false).await;
    insert_row(&pool, "adopted", Some("cli"), true).await;
    insert_row(&pool, "adopted-bg", Some("claude-bg"), true).await;
    insert_row(&pool, "seen", None, false).await;
    sqlx::query("UPDATE sessions SET external_seen_at = '2026-01-03T00:00:00Z' WHERE id = 'seen'")
        .execute(&pool)
        .await
        .unwrap();

    // So is a session that has no row (any more), as it always was.
    for id in ["own", "adopted", "adopted-bg", "seen", "no-such-row"] {
        sm.update_status(&pool, id, "idle").await.unwrap();
        sm.stop_session(&pool, id).await.unwrap();
    }

    let told = |id: &str| {
        [
            (id.to_string(), "idle".to_string()),
            (id.to_string(), "stopped".to_string()),
        ]
    };
    assert_eq!(
        *sm.reported_status_changes.lock(),
        [
            told("own"),
            told("adopted"),
            told("adopted-bg"),
            told("seen"),
            told("no-such-row")
        ]
        .concat()
    );
}

/// A row becomes one telemetry hears of when it is adopted, which a
/// turn does before its first status change.
#[tokio::test]
async fn a_surfaced_row_is_reported_from_its_adoption_on() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let sm = SessionManager::for_tests();
    insert_row(&pool, "terminal", Some("cli"), false).await;

    sm.update_status(&pool, "terminal", "idle").await.unwrap();
    sqlx::query("UPDATE sessions SET adopted_at = '2026-01-02T00:00:00Z' WHERE id = 'terminal'")
        .execute(&pool)
        .await
        .unwrap();
    sm.update_status(&pool, "terminal", "running")
        .await
        .unwrap();

    assert_eq!(
        *sm.reported_status_changes.lock(),
        [("terminal".to_string(), "running".to_string())]
    );
}

#[test]
fn dispatch_chain_set_get_clear_round_trip() {
    let sm = SessionManager::new();
    assert!(sm.get_dispatch_chain("x").is_empty());
    sm.set_dispatch_chain("x", vec!["a".into(), "b".into()]);
    assert_eq!(
        sm.get_dispatch_chain("x"),
        vec!["a".to_string(), "b".to_string()],
    );
    sm.clear_dispatch_chain("x");
    assert!(sm.get_dispatch_chain("x").is_empty());
    // Clearing a chain that was never set is a no-op.
    sm.clear_dispatch_chain("never-set");
}

#[test]
fn dispatch_chain_max_depth_constant_matches_python_default() {
    assert_eq!(SessionManager::MAX_DISPATCH_CHAIN_DEPTH, 5);
}
