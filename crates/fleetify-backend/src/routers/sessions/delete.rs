//! Deleting a session, its children and its workspace, and empty drafts.

use super::*;

/// Hard-delete a session row for real.
///
/// Four tables reference `sessions(id)` without ON DELETE CASCADE (`messages`,
/// `cost_events`, `session_activity`, `session_memory` — 0001_init.sql), and
/// the pool runs with `foreign_keys=ON` (db.rs). So a bare
/// `DELETE FROM sessions` fails with SQLITE_CONSTRAINT_FOREIGNKEY the moment
/// the session has a single message — which is every session that ever ran a
/// turn. That was the "deleted session comes back after restart" bug: the
/// handler 500'd, the sidebar swallowed the rejection, and the in-memory
/// `_removedIds` tombstone hid the row until the next launch resurfaced it.
///
/// One transaction, children first, so a crash mid-way can never leave a
/// session stripped of its transcript but still alive.
pub(super) async fn hard_delete_session(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    delete_children(&mut tx, id).await?;
    sqlx::query("DELETE FROM sessions WHERE id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

/// Delete what hangs off session `id`: its messages, and its rows in the
/// other tables that reference `sessions(id)` without a cascade
/// ([`hard_delete_session`] says why that matters).
async fn delete_children(conn: &mut sqlx::SqliteConnection, id: &str) -> Result<(), sqlx::Error> {
    for sql in [
        "DELETE FROM messages WHERE session_id = ?",
        "DELETE FROM cost_events WHERE session_id = ?",
        "DELETE FROM session_activity WHERE session_id = ?",
        "DELETE FROM session_memory WHERE session_id = ?",
    ] {
        sqlx::query(sql).bind(id).execute(&mut *conn).await?;
    }
    crate::services::remote::attachments::delete_for_session(conn, id).await
}

/// The Delete of a row that has to stay as a dismissal
/// ([`remove_session_row`]): everything the row held goes, as for a row
/// deleted for real, and the row itself is archived as the user's.
///
/// That takes its messages, mirrored or Fleetify's own, and its cursor in
/// the transcript, so a row the user brings back from the archive reads the
/// transcript from the start. A plain archive keeps it all
/// ([`reconcile::dismiss`]). One transaction, like the hard delete.
pub(super) async fn empty_and_dismiss(pool: &sqlx::SqlitePool, id: &str) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    delete_children(&mut tx, id).await?;
    sqlx::query(
        "UPDATE sessions SET transcript_offset = NULL, transcript_leaf = NULL WHERE id = ?",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    reconcile::dismiss(&mut *tx, id, chrono::Utc::now()).await?;
    tx.commit().await?;
    Ok(())
}

/// Take a session's row away for the user who deleted it.
///
/// A deleted row must not come back five seconds later. So a row the poller
/// surfaced (a session from a terminal or from Claude's background), and any
/// row whose session is open elsewhere right now, stays as an archived
/// dismissal instead: the row left behind is what keeps the poller from
/// surfacing the conversation again while its CLI is still open. It is
/// emptied all the same ([`empty_and_dismiss`]), since Delete promises that
/// the messages go.
///
/// Every other row is deleted for real, a row of Fleetify's own whose
/// terminal session has closed among them. That conversation shows up again
/// only if a terminal opens it again.
pub(super) async fn remove_session_row(
    pool: &sqlx::SqlitePool,
    s: &Session,
) -> Result<(), ApiError> {
    let surfaced = matches!(s.origin.as_deref(), Some("cli" | "claude-bg"));
    if surfaced || s.external_where.is_some() {
        empty_and_dismiss(pool, &s.id).await?;
    } else {
        hard_delete_session(pool, &s.id).await?;
    }
    Ok(())
}

/// Stop a session that is about to be archived or deleted, and say whether
/// its end is Fleetify's to report.
///
/// A row surfaced from a terminal that the user never sent to from Fleetify
/// gets `false` and is left alone. Fleetify never ran a turn on it, so there
/// is nothing to stop, and telemetry never heard of it: no session start was
/// sent, so a status change or a stop now would be a stop without a start.
/// `stop_session` does nothing else that such a row needs. It ends the
/// session's turn, writes the status `stopped`, which nothing reads on a row
/// that is archived next, and tells the renderer and telemetry about it.
pub(super) async fn stop_before_removal(
    sm: &SessionManager,
    rt: &fleetify_session_runtime::Supervisor,
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Result<bool, ApiError> {
    let row = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    if row.as_ref().is_some_and(cli_sessions::is_unadopted) {
        return Ok(false);
    }
    crate::services::session_runtime::stop_turn_then_session(rt, sm, pool, id).await?;
    Ok(true)
}

/// Take away what Fleetify set up for session `s` to run in: its git
/// worktree, and a container it provisioned.
///
/// The worktree goes only when it holds no uncommitted work
/// ([`worktree::remove_clean_worktree`]): the sidebar stashes that work
/// before it asks for the delete, so work still there means the stash wasn't
/// made. A terminal-linked session's worktree always stays.
///
/// This comes BEFORE the row is removed: once the database forgets
/// `worktree_path`, there is no telling where to look. The worktree's branch
/// is kept on purpose, so the user can resume the work on another machine,
/// or carve a new session off the same name.
pub(super) async fn tear_down_workspace(s: &Session) {
    if let Some(wt) = s.worktree_path.as_deref() {
        if cli_sessions::is_terminal_linked(s) {
            // Its folder is one a session in a terminal uses (R45): a
            // terminal may be at work in it, so it stays.
            tracing::info!(target: "sessions", session = %s.id, worktree = wt, "kept the worktree of a terminal-linked session");
        } else {
            let _ =
                crate::services::git::worktree::remove_clean_worktree(&s.project_path, wt).await;
        }
    }
    // Deliberately scoped to `docker-run`: an ATTACHED container is the
    // user's own, and deleting a Fleetify session must never stop something
    // they started themselves. A compose stack is the user's too — Fleetify
    // only ever STARTS it, so delete leaves both the stack and its service
    // containers untouched.
    if s.exec_mode == "docker-run" && s.container_source != "compose" {
        if let Some(cid) = s.container_id.as_deref() {
            crate::services::container::lifecycle::teardown_provisioned(cid).await;
        }
        // An image built from the session's Dockerfile is session-scoped
        // state, same as the container; leaving it behind on every deleted
        // session slowly fills the image store. Best-effort.
        if s.container_source == "dockerfile" {
            crate::services::container::lifecycle::remove_built_image(&s.id).await;
        }
    }
}

pub(super) async fn delete_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    // Nothing is stopped before the owner check has passed.
    let s = owned(&st, &id, &user.id).await?;
    let reported = stop_before_removal(st.sm, &st.session_rt, &st.auth.pool, &id).await?;
    // A row whose session is open elsewhere right now stays as a dismissal
    // (`remove_session_row`), and the session goes on where it runs: in the
    // row's worktree, with what it hasn't committed, and in its container.
    // Those stay, as an archived row's do.
    if s.external_where.is_none() {
        tear_down_workspace(&s).await;
    }
    remove_session_row(&st.auth.pool, &s).await?;
    // A row that is gone takes its log with it, and nothing brings that back.
    // A row kept as a dismissal was emptied: its log starts over.
    let kept: Option<i64> = sqlx::query_scalar("SELECT 1 FROM sessions WHERE id = ?")
        .bind(&id)
        .fetch_optional(&st.auth.pool)
        .await?;
    if kept.is_some() {
        st.session_rt.reset_log(&id).await;
    } else {
        st.session_rt.forget(&id).await;
    }
    if reported {
        // Cloud telemetry — record the session stop.
        let sid_owned = s.id.clone();
        let tool_owned = s.tool.clone();
        let when = chrono::Utc::now();
        tokio::spawn(async move {
            let _ =
                crate::services::telemetry::emit_session_stop(&sid_owned, &tool_owned, when).await;
        });
    }
    Ok(Json(json!({"ok": true})))
}

pub(super) async fn delete_empty_drafts(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<Value>, ApiError> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT id FROM sessions s WHERE s.user_id = ? AND s.archived_at IS NULL \
         AND (s.project_path = '' OR s.project_path IS NULL) \
         AND (lower(coalesce(s.title,'')) = '' OR lower(coalesce(s.title,'')) = 'new chat') \
         AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.session_id = s.id)",
    )
    .bind(&user.id)
    .fetch_all(&st.auth.pool)
    .await?;
    let ids: Vec<String> = rows.into_iter().map(|r| r.0).collect();
    for sid in &ids {
        // Same FK trap as delete_session: "no messages" does NOT mean "no
        // children" — a draft that was started once can still own
        // session_activity / cost_events rows, and those block the bare DELETE.
        hard_delete_session(&st.auth.pool, sid).await?;
        st.session_rt.forget(sid).await;
    }
    Ok(Json(json!({"deleted": ids.len(), "ids": ids})))
}
