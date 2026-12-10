//! Start, stop, restart, reset, archive, clear and fork.

use axum::response::{IntoResponse, Response};

use super::*;

pub(super) async fn start_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    st.sm.update_status(&st.auth.pool, &id, "idle").await?;
    Ok(Json(json!({"ok": true, "status": "idle"})))
}

/// `?command_id=` on a stop: the ID the renderer gave a backend session's
/// stop, which a retry sends again. A local session's stop has none.
#[derive(Deserialize)]
pub(super) struct StopQ {
    #[serde(default)]
    command_id: Option<String>,
}

pub(super) async fn stop_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Query(q): Query<StopQ>,
) -> Result<Response, ApiError> {
    // A session of another backend is stopped by that backend: no row of
    // this app's is read or written for it.
    if crate::session_backends::is_backend_session_id(&id) {
        return Ok(crate::routers::session_backends::stop(&st, &id, q.command_id.as_deref()).await);
    }
    owned(&st, &id, &user.id).await?;
    crate::services::session_runtime::stop_session(&st, &id).await?;
    Ok(Json(json!({"ok": true, "status": "stopped"})).into_response())
}

pub(super) async fn restart_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    crate::services::session_runtime::stop_session(&st, &id).await?;
    st.sm.update_status(&st.auth.pool, &id, "idle").await?;
    Ok(Json(json!({"ok": true, "status": "idle"})))
}

pub(super) async fn reset_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    crate::services::session_runtime::stop_session(&st, &id).await?;
    let upstream = reset_row(&st.auth.pool, &id).await?;
    Ok(Json(
        json!({"ok": true, "status": "idle", "claude_session_id": upstream}),
    ))
}

/// Put a session back to `idle` for the user who reset it, and return the
/// upstream id it is left with.
///
/// A reset gives up the CLI conversation the session is on, so that its next
/// turn starts a new one. A terminal-linked row has to stay on the
/// conversation it mirrors: it keeps its upstream id, and only its status
/// changes.
pub(super) async fn reset_row(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Result<Option<String>, sqlx::Error> {
    // Safe: only a constant is formatted in; the id is bound.
    let upstream: Option<Option<String>> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET claude_session_id = \
         CASE WHEN {linked} THEN claude_session_id ELSE NULL END, status = 'idle' \
         WHERE id = ? RETURNING claude_session_id",
        linked = cli_sessions::TERMINAL_LINKED_SQL
    )))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(upstream.flatten())
}

/// The answer to a change that a terminal-linked row doesn't take: Clear, or
/// a move to another provider, folder or account.
pub(super) fn linked_refusal() -> ApiError {
    ApiError::Conflict(json!({
        "error": "linked_to_cli",
        "message": cli_sessions::LINKED_REFUSAL,
    }))
}

pub(super) async fn archive_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    stop_before_removal(st.sm, &st.session_rt, &st.auth.pool, &id).await?;
    // The user's archive is a dismissal: the poller that surfaces sessions
    // from terminals never brings this conversation back on its own.
    let now = chrono::Utc::now();
    reconcile::dismiss(&st.auth.pool, &id, now).await?;
    Ok(Json(json!({"ok": true, "archived_at": now.to_rfc3339()})))
}

pub(super) async fn unarchive_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    // `archived_by` goes with it: it says who archived the row, and the row
    // is no longer archived.
    sqlx::query("UPDATE sessions SET archived_at = NULL, archived_by = NULL WHERE id = ?")
        .bind(&id)
        .execute(&st.auth.pool)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub(super) async fn clear_messages(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let row = owned(&st, &id, &user.id).await?;
    // A turn still running on it stops first, and has ended before the
    // messages go, so nothing it writes as it ends outlives the clear. A
    // terminal-linked row takes no clear (below), and its turn runs on.
    if !cli_sessions::is_terminal_linked(&row) && st.session_rt.state(&id).await.has_live_turn() {
        crate::services::session_runtime::stop_session(&st, &id).await?;
    }
    // Clear empties a session and takes it off its CLI conversation. A
    // terminal-linked row mirrors that conversation, so it can do neither.
    match clear_unlinked(&st.auth.pool, &id).await? {
        Cleared::Yes => {
            // The session's log starts over, so a window that reconnects
            // doesn't replay what was cleared.
            st.session_rt.reset_log(&id).await;
            Ok(Json(json!({"ok": true})))
        }
        Cleared::Linked => Err(linked_refusal()),
        Cleared::Gone => Err(ApiError::NotFound("Session not found".into())),
    }
}

/// What [`clear_unlinked`] did with a row.
#[derive(Debug, PartialEq)]
pub(super) enum Cleared {
    /// It cleared it.
    Yes,
    /// The row is terminal-linked, and was left as it is.
    Linked,
    /// There is no such row.
    Gone,
}

/// Clear session `id`, unless it is terminal-linked: take it off its CLI
/// conversation and delete its messages.
///
/// One transaction, and the check is the write's own: the `UPDATE` changes
/// the row only while it isn't linked. The poller can link a row at any
/// time, when the user opens its conversation in a terminal, also between a
/// read of the row and this. Such a row keeps its conversation and its
/// messages. So can the row be deleted, which the same transaction tells
/// apart from a linked one.
pub(super) async fn clear_unlinked(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Result<Cleared, sqlx::Error> {
    let mut tx = pool.begin().await?;
    // Safe: only a constant is formatted in; the id is bound.
    let changed = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET claude_session_id = NULL WHERE id = ? AND {}",
        cli_sessions::NOT_TERMINAL_LINKED_SQL
    )))
    .bind(id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed == 0 {
        // Nothing was written: the transaction ends with nothing to undo.
        let still_there: Option<i64> = sqlx::query_scalar("SELECT 1 FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        return Ok(match still_there {
            Some(_) => Cleared::Linked,
            None => Cleared::Gone,
        });
    }
    sqlx::query("DELETE FROM messages WHERE session_id = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Cleared::Yes)
}

pub(super) async fn fork_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Session>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let new_id = uuid::Uuid::new_v4().to_string();
    let created = chrono::Utc::now().to_rfc3339();
    // A fork of a server row runs on the same server and folder, with no
    // worktree, its mode within the server's policy. Its attached servers
    // aren't copied (R49).
    let on_server = s.runs_on_server();
    let mut mode = "default";
    if on_server {
        if let Some(cid) = s.remote_connection_id.as_deref() {
            if let Some(c) =
                crate::services::remote::store::get(&st.auth.pool, Some(&user.id), cid).await?
            {
                mode = crate::services::remote::policy::cap_mode(c.policy, &s.tool, mode)
                    .unwrap_or(mode);
            }
        }
    }
    let (exec_mode, remote_connection_id, remote_workdir) = if on_server {
        (
            "ssh",
            s.remote_connection_id.as_deref(),
            s.remote_workdir.as_deref(),
        )
    } else {
        ("host", None, None)
    };
    sqlx::query(
        "INSERT INTO sessions (id,title,project_path,group_path,tool,command,status,\
         parent_id,user_id,created_at,notes,use_worktree,permission_mode,session_mode,\
         account_id,pinned,order_idx,budget_used,exec_mode,remote_connection_id,remote_workdir) \
         VALUES (?,?,?,?,?,?,'idle',?,?,?,?,?,?,'new',?,0,0,0.0,?,?,?)",
    )
    .bind(&new_id)
    // A title Fleetify makes goes in neutralised: titles go into Fleet's
    // prompts, and an older row's title may still hold double brackets.
    .bind(crate::services::brackets::neutralize(&format!(
        "{} (fork)",
        s.title
    )))
    .bind(&s.project_path)
    .bind(&s.group_path)
    .bind(&s.tool)
    .bind(&s.command)
    .bind(&s.id)
    .bind(&user.id)
    .bind(&created)
    .bind(&s.notes)
    .bind(!on_server)
    .bind(mode)
    .bind(&s.account_id)
    .bind(exec_mode)
    .bind(remote_connection_id)
    .bind(remote_workdir)
    .execute(&st.auth.pool)
    .await?;
    let msgs = sqlx::query_as::<_, Message>(
        "SELECT * FROM messages WHERE session_id = ? ORDER BY timestamp",
    )
    .bind(&id)
    .fetch_all(&st.auth.pool)
    .await?;
    // Copy every message under ONE transaction so the fork commits once
    // instead of fsync-ing per message (the N+1 round-trips under WAL+NORMAL).
    if !msgs.is_empty() {
        let mut tx = st.auth.pool.begin().await?;
        for m in &msgs {
            sqlx::query(
                "INSERT INTO messages (id,session_id,role,content,model,usage_json,cost_usd,timestamp) \
                 VALUES (?,?,?,?,?,?,0.0,?)",
            )
            .bind(uuid::Uuid::new_v4().to_string())
            .bind(&new_id)
            .bind(&m.role)
            .bind(&m.content)
            .bind(&m.model)
            .bind(&m.usage_json)
            .bind(&m.timestamp)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
    }
    let forked = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&new_id)
        .fetch_one(&st.auth.pool)
        .await?;
    Ok(Json(forked))
}
