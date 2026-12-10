//! Telling telemetry about session starts and status changes.

use super::*;

impl SessionManager {
    /// Tell telemetry that a session started (`session_start`): the row `s`
    /// as it is, under `title`, as of `started_at`. The routers send a new
    /// session's start themselves, where the full row is in scope; this is
    /// for a row that starts being reported later, a terminal's that the
    /// user adopts (`cli_sessions::guard::mark_adopted`).
    ///
    /// Fire-and-forget, as [`Self::report_status_change`] is.
    pub(crate) fn report_session_start(
        &self,
        s: &Session,
        title: Option<&str>,
        started_at: chrono::DateTime<chrono::Utc>,
    ) {
        #[cfg(test)]
        self.reported_session_starts.lock().push(serde_json::json!({
            "session_id": s.id,
            "tool": s.tool,
            "model": s.model_name,
            "status": s.status,
            "title": title,
            "project_path": s.project_path,
            "started_at": started_at.to_rfc3339(),
        }));
        // A server session's marker names the server and a folder on it:
        // no folder is sent for it.
        let (sid, tool, model, status, project) = (
            s.id.clone(),
            s.tool.clone(),
            s.model_name.clone(),
            s.status.clone(),
            (!s.runs_on_server()).then(|| s.project_path.clone()),
        );
        let title = title.map(str::to_string);
        tokio::spawn(async move {
            let _ = crate::services::telemetry::emit_session_start(
                &sid,
                &tool,
                model.as_deref(),
                &status,
                title.as_deref(),
                project.as_deref(),
                started_at,
            )
            .await;
        });
    }

    /// Tell telemetry that a session's status changed.
    /// Currently dispatches `status_change` events (session_start +
    /// session_stop live on the routers since they need extra context, and
    /// an adopted terminal session's start goes through
    /// [`Self::report_session_start`]).
    /// Fire-and-forget — the outbox absorbs the write and the WS client
    /// drains it on its own schedule.
    ///
    /// Not for a row telemetry never heard of ([`Self::is_reported`]). This
    /// is the one place a status change is reported from, so no caller has
    /// to ask first: the row's status and the renderer's event are the
    /// caller's, and happen either way.
    pub(super) async fn report_status_change(
        &self,
        pool: &SqlitePool,
        session_id: &str,
        status: &str,
    ) {
        if !Self::is_reported(pool, session_id).await {
            return;
        }
        #[cfg(test)]
        self.reported_status_changes
            .lock()
            .push((session_id.to_string(), status.to_string()));
        let sid = session_id.to_string();
        let st = status.to_string();
        tokio::spawn(async move {
            let _ =
                crate::services::telemetry::emit_status_change(&sid, &st, chrono::Utc::now()).await;
        });
    }

    /// Whether telemetry is told what happens to a session.
    ///
    /// It isn't for a row the poller surfaced from a terminal, or from
    /// Claude's background supervisor, that the user has not sent to from
    /// Fleetify (`cli_sessions::is_unadopted`). Fleetify shows such a row,
    /// but no session start was ever sent for it: the session is the
    /// user's own, and it stays out of telemetry until they bring it into
    /// Fleetify with a first turn, which sends its session start. A status
    /// change is still possible before that, from Stop, Start, Restart or
    /// Reset on the row.
    ///
    /// A session without a row is reported, as it always was. When the row
    /// can't be read, nothing is: a status change that goes missing costs
    /// less than one that is sent for a session of the user's own.
    async fn is_reported(pool: &SqlitePool, session_id: &str) -> bool {
        // Safe: only a constant is formatted in; the id is bound.
        let unadopted: Result<Option<i64>, sqlx::Error> =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT {} FROM sessions WHERE id = ?",
                crate::services::cli_sessions::UNADOPTED_SQL
            )))
            .bind(session_id)
            .fetch_optional(pool)
            .await;
        match unadopted {
            Ok(unadopted) => unadopted != Some(1),
            Err(e) => {
                tracing::warn!(
                    session_id = %session_id,
                    "could not tell whether telemetry knows this session, \
                     so its status change is not reported: {e}"
                );
                false
            }
        }
    }
}
