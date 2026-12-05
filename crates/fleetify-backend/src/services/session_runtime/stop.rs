//! Stopping a session, and the count of its Stops.

use std::collections::HashMap;

use fleetify_session_runtime::Supervisor;
use sqlx::SqlitePool;

use super::lock;
use crate::app_state::AppState;
use crate::session_manager::SessionManager;

/// Stops session `session_id`: ends its turn, sends or dispatched, and
/// cancels the sends that wait for one, then sets the status `stopped`. The
/// status is written last, so the ended turn can't write `idle` over it.
pub async fn stop_session(st: &AppState, session_id: &str) -> anyhow::Result<()> {
    stop_turn_then_session(&st.session_rt, st.sm, &st.auth.pool, session_id).await
}

/// [`stop_session`] with its parts given one by one.
pub(crate) async fn stop_turn_then_session(
    rt: &Supervisor,
    sm: &SessionManager,
    pool: &SqlitePool,
    session_id: &str,
) -> anyhow::Result<()> {
    // Counted first: a dispatched run that gets the session's turn after
    // this Stop began, and so isn't ended by it, sees the count change.
    *lock(stop_counts())
        .entry(session_id.to_owned())
        .or_default() += 1;
    rt.stop(session_id).await;
    sm.stop_session(pool, session_id).await
}

/// session id → how many Stops it has had in this process.
pub(super) fn stop_counts() -> &'static std::sync::Mutex<HashMap<String, u64>> {
    static COUNTS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, u64>>> =
        std::sync::OnceLock::new();
    COUNTS.get_or_init(Default::default)
}

/// How many Stops session `session_id` has had in this process. A run the
/// Fleet dispatched reads it when it is accepted and again once it holds the
/// session's turn: the runtime cancels only what waits in the session's own
/// queue, and the run waits for an agent slot before it joins that queue, so a
/// Stop that came in between shows only here.
pub(crate) fn stops_of(session_id: &str) -> u64 {
    lock(stop_counts()).get(session_id).copied().unwrap_or(0)
}
