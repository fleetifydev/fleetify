//! Device presence heartbeat. Long-running task that emits one
//! `device_heartbeat` event every `HEARTBEAT_INTERVAL_S` so the cloud
//! keeps `telemetry_device.last_seen_at` fresh — that's how the
//! dashboard shows a workstation as "online" even when no agent
//! session is actively running.
//!
//! Each beat also lists the sessions open in the app
//! ([`emitters::OpenSession`]), which the cloud takes as the truth about
//! this device's sessions.

use std::time::Duration;

use chrono::Utc;
use sqlx::SqlitePool;

use super::emitters::{emit_heartbeat, OpenSession};
use crate::services::cli_sessions::UNADOPTED_SQL;

pub const HEARTBEAT_INTERVAL_S: u64 = 60;

/// Most sessions one heartbeat lists, the most recently used first. The
/// cloud accepts up to this many.
const OPEN_SESSIONS_MAX: u32 = 500;

/// Long-running task. Started at backend serve() startup alongside the
/// WS client loop. Never returns (cancellation expected on shutdown).
pub async fn run_heartbeat_loop(pool: SqlitePool) {
    // First beat fires immediately so the device shows up on the
    // dashboard as soon as the WS client gets a bearer, and so the
    // sessions a crash left marked running there go back to what they
    // are now.
    loop {
        let open = open_sessions(&pool).await;
        if let Err(e) = emit_heartbeat(Utc::now(), open.as_deref()).await {
            tracing::warn!(
                target: "fleetify.telemetry",
                "telemetry: heartbeat emit failed ({e}); will retry"
            );
        }
        tokio::time::sleep(Duration::from_secs(HEARTBEAT_INTERVAL_S)).await;
    }
}

/// The sessions open in the app: the rows the sidebar lists (not
/// archived; a dismissed row is archived too), less the terminal sessions
/// the user hasn't brought into Fleetify, which telemetry never hears of
/// ([`UNADOPTED_SQL`]).
///
/// Every local account's rows, not only the signed-in one's: the backend
/// doesn't know which account the dashboard connection belongs to. The
/// list carries random ids and statuses only, and the cloud matches them
/// against the sessions it already holds for that account, so another
/// account's ids match nothing there.
///
/// `None` when the rows can't be read: the heartbeat then leaves the list
/// out instead of sending an empty one, which would close every session on
/// the dashboard.
async fn open_sessions(pool: &SqlitePool) -> Option<Vec<OpenSession>> {
    let sql = format!(
        "SELECT id, status FROM sessions \
         WHERE archived_at IS NULL AND NOT {UNADOPTED_SQL} \
         ORDER BY COALESCE(last_accessed, created_at) DESC \
         LIMIT {OPEN_SESSIONS_MAX}"
    );
    // Safe: only constants are formatted in.
    match sqlx::query_as::<_, (String, String)>(sqlx::AssertSqlSafe(sql))
        .fetch_all(pool)
        .await
    {
        Ok(rows) => Some(
            rows.into_iter()
                .map(|(local_session_id, status)| OpenSession {
                    local_session_id,
                    status,
                })
                .collect(),
        ),
        Err(e) => {
            tracing::warn!(
                target: "fleetify.telemetry",
                "telemetry: couldn't list the open sessions for the heartbeat ({e})"
            );
            None
        }
    }
}
