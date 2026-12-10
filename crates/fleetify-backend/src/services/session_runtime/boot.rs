//! What start-up does with the turns the last run left in flight.

use fleetify_session_runtime::Supervisor;
use serde_json::json;
use sqlx::SqlitePool;

use super::INTERRUPTED_NOTICE;
use crate::models::session::Session;
use crate::services::exec_target::ExecTarget;

/// The statuses of a session whose turn was in flight.
pub(super) const BUSY_STATUSES: &str = "('running','compacting','starting','waiting')";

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
/// the app, since the container doesn't see the app go. It returns once those
/// agents are stopped (each `docker exec` is bounded), since the stop finds
/// the agent by its session's ID, which the session's next agent has too.
pub async fn reconcile_at_boot(pool: &SqlitePool, rt: &Supervisor) {
    // Safe: only a constant is formatted in.
    let busy: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM sessions WHERE status IN {BUSY_STATUSES} \
         AND COALESCE(origin, '') <> 'claude-bg'"
    )))
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::warn!(target: "fleet-backend", "could not list the sessions left busy: {e}");
        Vec::new()
    });
    // The agents stopped in their containers: awaited below, side by side,
    // so none of them is still being stopped when the first send comes.
    let mut kills = tokio::task::JoinSet::new();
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
                kills.spawn(async move {
                    crate::services::container::lifecycle::kill_in_container(&container, &id).await;
                });
            }
        }
    }
    while kills.join_next().await.is_some() {}
    // What is left busy has no turn of this process: background rows, and
    // rows whose log shows their last turn ended.
    // Safe: only a constant is formatted in.
    let _ = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET status = 'idle' WHERE status IN {BUSY_STATUSES}"
    )))
    .execute(pool)
    .await;
}
