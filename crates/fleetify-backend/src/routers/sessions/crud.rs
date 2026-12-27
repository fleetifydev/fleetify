//! Listing, reading and updating sessions, and a session's next round.

use super::*;

#[derive(Deserialize)]
pub(super) struct ListQ {
    #[serde(default)]
    include_archived: bool,
}

/// Every column of a listed row, and when its newest message was written
/// (`Session::last_message_at`), as `cli_sessions::sessions_open_elsewhere`
/// reads it.
const LISTED: &str = "SELECT *, (SELECT MAX(m.timestamp) FROM messages m \
     WHERE m.session_id = sessions.id) AS last_message_at FROM sessions";

pub(super) async fn list_sessions(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<ListQ>,
) -> Result<Json<Vec<Session>>, ApiError> {
    let sql = if q.include_archived {
        format!(
            "{LISTED} WHERE (user_id = ? OR user_id IS NULL) \
             ORDER BY pinned DESC, group_path, order_idx"
        )
    } else {
        format!(
            "{LISTED} WHERE (user_id = ? OR user_id IS NULL) \
             AND archived_at IS NULL ORDER BY pinned DESC, group_path, order_idx"
        )
    };
    // Safe: only a constant is formatted in; the user is bound.
    let mut rows = sqlx::query_as::<_, Session>(sqlx::AssertSqlSafe(sql))
        .bind(&user.id)
        .fetch_all(&st.auth.pool)
        .await?;
    cli_sessions::settings::leave_out_switched_off(&st.auth.pool, &mut rows).await;
    // Claim unclaimed (legacy user_id NULL) rows for this user in ONE batched
    // UPDATE instead of N round-trips, then reflect the claim in the returned
    // rows so the UI sees the owned state immediately (no extra refetch).
    let unclaimed: Vec<String> = rows
        .iter()
        .filter(|s| s.user_id.is_none())
        .map(|s| s.id.clone())
        .collect();
    if !unclaimed.is_empty() {
        let placeholders = vec!["?"; unclaimed.len()].join(",");
        let update_sql = format!("UPDATE sessions SET user_id = ? WHERE id IN ({placeholders})");
        // Safe: only `?` placeholders are formatted in; the ids are bound.
        let mut q = sqlx::query(sqlx::AssertSqlSafe(update_sql)).bind(&user.id);
        for sid in &unclaimed {
            q = q.bind(sid);
        }
        q.execute(&st.auth.pool).await?;
        for s in rows.iter_mut().filter(|s| s.user_id.is_none()) {
            s.user_id = Some(user.id.clone());
        }
    }
    Ok(Json(rows))
}

pub(super) async fn get_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Session>, ApiError> {
    Ok(Json(owned(&st, &id, &user.id).await?))
}

pub(super) async fn update_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(mut p): Json<SessionUpdate>,
) -> Result<Json<Session>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    // Checked before any column is written, as create checks them.
    crate::services::container::recipe::check(
        p.container_image.as_ref().and_then(|v| v.as_deref()),
        p.container_file.as_ref().and_then(|v| v.as_deref()),
        p.container_service.as_ref().and_then(|v| v.as_deref()),
    )
    .map_err(ApiError::BadRequest)?;
    if p.title
        .as_deref()
        .is_some_and(crate::services::brackets::has_double_brackets)
    {
        return Err(ApiError::BadRequest(
            "a session title can't contain [[ or ]]".into(),
        ));
    }
    // Where the row runs after this patch. Moving onto a server, or to
    // another server or folder there, goes through the checks a create
    // does; leaving a server clears its columns. Either move clears the
    // CLI's upstream id: the conversation lives where it ran.
    let server = server_patch(&st, &user.id, &s, &mut p).await?;
    // PATCH was the only way to reach the DB with an unvalidated path, and
    // for a container session it was the only way in at all — so the one
    // endpoint that most needed a guard had none. Now that create accepts
    // container markers directly, this validates on equal terms. A server
    // row's marker was set above, and is never a host path.
    if let Some(raw) = p.project_path.as_deref().filter(|_| !server.on_server) {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(ApiError::BadRequest("project_path cannot be blank".into()));
        }
        p.project_path = Some(
            crate::services::exec_target::validate_project_path(raw)
                .map_err(ApiError::BadRequest)?,
        );
    }
    // A terminal-linked row stays on the CLI conversation it mirrors, where
    // Claude Code keeps it. A patch that moves the row to another provider,
    // folder or account is refused as a whole, before any of it is written.
    // One that would clear or replace the upstream id is applied without
    // that. The folder is judged as it would be stored, so the one the row
    // has, spelled another way, is no move.
    match cli_sessions::linked_row_patch(
        &s,
        p.tool.as_deref(),
        p.claude_session_id.as_deref().map(Some),
        p.project_path.as_deref(),
        p.account_id.as_deref(),
    ) {
        LinkedPatch::Allow => {}
        LinkedPatch::Refuse => return Err(linked_refusal()),
        LinkedPatch::IgnoreUpstream => p.claude_session_id = None,
    }
    // Only the user's own accounts (or the shared System ones), once a
    // terminal-linked row has had its say.
    crate::services::accounts::usable_by(&st.auth.pool, p.account_id.as_deref(), &user.id).await?;
    macro_rules! set {
        ($col:literal, $val:expr) => {
            if let Some(v) = $val {
                sqlx::query(concat!("UPDATE sessions SET ", $col, " = ? WHERE id = ?"))
                    .bind(v)
                    .bind(&id)
                    .execute(&st.auth.pool)
                    .await?;
            }
        };
    }
    set!("title", p.title.clone());
    set!("group_path", p.group_path.clone());
    set!("pinned", p.pinned);
    set!("order_idx", p.order_idx);
    set!("notes", p.notes.clone());
    set!("model_name", p.model_name.clone());
    set!("permission_mode", p.permission_mode.clone());
    set!("effort", p.effort.clone());
    set!("sandbox", p.sandbox.clone());
    set!("tool_overrides", p.tool_overrides.clone());
    set!("project_path", p.project_path.clone());
    set!("tool", p.tool.clone());
    set!("claude_session_id", p.claude_session_id.clone());
    if server.clear_upstream {
        sqlx::query("UPDATE sessions SET claude_session_id = NULL WHERE id = ?")
            .bind(&id)
            .execute(&st.auth.pool)
            .await?;
    }
    set!("use_worktree", p.use_worktree);
    set!("account_id", p.account_id.clone());
    set!("exec_mode", p.exec_mode.clone());
    // A container built from an earlier recipe must not be reused once the
    // recipe changes: clear its id unless this update names one itself.
    let container_id = if p.container_id.is_none() && p.changes_container_recipe() {
        Some(None)
    } else {
        p.container_id.clone()
    };
    set!("container_id", container_id);
    set!("container_workdir", p.container_workdir.clone());
    set!("container_image", p.container_image.clone());
    set!("container_mount_credentials", p.container_mount_credentials);
    // These three were deserialized but never written, so choosing a
    // Dockerfile or Compose on an existing session changed nothing.
    set!("container_source", p.container_source.clone());
    set!("container_file", p.container_file.clone());
    set!("container_service", p.container_service.clone());
    set!("remote_connection_id", p.remote_connection_id.clone());
    set!("remote_workdir", p.remote_workdir.clone());
    // Manual picker selection wins over any prior routing decision.
    // `pinned_agent` / `pinned_model` are sticky across the session's
    // lifetime (Branch 1 of `resolve_routing_for_turn`), so without
    // this refresh the very first auto-routed turn would lock the
    // session to (Claude, claude-sonnet-4-6) forever — every later
    // picker switch would log "decision picked a different agent than
    // session.tool; keeping bridge identity, applying model override
    // only", which for Codex / Antigravity (TOML-only model config)
    // is unrecoverable: the bridge ignores the override and stalls
    // because the staff turn never actually dispatches to the model
    // the user selected. Refreshing the pin to mirror the latest
    // tool / model_name turns the user's pick into the next turn's
    // Branch-1 hit, no warning, no override mismatch.
    if p.tool.is_some() || p.model_name.is_some() {
        let refreshed_session = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(&id)
            .fetch_one(&st.auth.pool)
            .await?;
        sqlx::query(
            "UPDATE sessions \
             SET pinned_agent = ?, pinned_model = ?, routing_decision_id = NULL \
             WHERE id = ?",
        )
        .bind(&refreshed_session.tool)
        .bind(refreshed_session.model_name.as_deref())
        .bind(&id)
        .execute(&st.auth.pool)
        .await?;
    }
    // ── Empty→non-empty project_path upgrades trigger worktree carve ──
    // A session created without a folder (the "scratch" path) becomes a
    // real workspace the first time the user binds it to a directory.
    // Same idempotent worktree/branch logic the create_session flow
    // runs, so the user's first PATCH lands a fleet/<slug>-<id> branch
    // exactly like a brand-new agent.
    let upgraded_project = !server.on_server
        && matches!(
            (&p.project_path, s.project_path.is_empty()),
            (Some(new_path), true) if !new_path.trim().is_empty(),
        );
    if upgraded_project {
        // Re-fetch the row so attach_git_setup sees the new path.
        let refreshed = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(&id)
            .fetch_one(&st.auth.pool)
            .await?;
        st.sm
            .attach_git_setup(&st.auth.pool, &refreshed, None)
            .await;
    }
    let updated = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&id)
        .fetch_one(&st.auth.pool)
        .await?;
    Ok(Json(updated))
}

/// What a PATCH does about the server a row runs on.
struct ServerPatch {
    /// The row runs on a server once the patch is written.
    on_server: bool,
    /// The row moves between this machine and a server, or to another
    /// server or folder: its upstream id is cleared.
    clear_upstream: bool,
}

/// Fits `p` to where the row runs, refusing what a server doesn't allow
/// before anything is written.
///
/// - **Onto a server, or to another server or folder there** (`exec_mode`
///   `ssh`, or a remote field on a row already there): the checks a create
///   makes, then the server's columns, the display marker, no worktree and
///   the mode within the policy.
/// - **Off a server** (another `exec_mode`): a folder on this machine is
///   required, then both server columns are cleared.
/// - **Staying on a server:** a raw `project_path`, an agent that can't run
///   there, or a mode or sandbox above the policy is refused.
/// - **Not on a server:** the remote fields are left alone.
async fn server_patch(
    st: &AppState,
    user_id: &str,
    s: &Session,
    p: &mut SessionUpdate,
) -> Result<ServerPatch, ApiError> {
    use crate::services::remote::policy::{cap_mode, cap_reason, cap_sandbox};

    let names_target = p.remote_connection_id.is_some() || p.remote_workdir.is_some();
    let retarget = match p.exec_mode.as_deref() {
        Some("ssh") => true,
        Some(_) => false,
        None => s.runs_on_server() && names_target,
    };
    let tool = p.tool.clone().unwrap_or_else(|| s.tool.clone());

    if retarget {
        if s.is_fleet() {
            return Err(ApiError::BadRequest(
                crate::services::remote::run_target::FLEET_HERE.into(),
            ));
        }
        // A field the body leaves out keeps the row's own value.
        let current = |patched: &Option<Option<String>>, row: &Option<String>| match patched {
            Some(v) => v.clone(),
            None if s.runs_on_server() => row.clone(),
            None => None,
        };
        let connection_id = current(&p.remote_connection_id, &s.remote_connection_id);
        let workdir = current(&p.remote_workdir, &s.remote_workdir);
        let target = checked_run_target(
            st,
            user_id,
            &tool,
            connection_id.as_deref(),
            workdir.as_deref(),
        )
        .await?;
        let policy = target.connection.policy;
        let mode = p
            .permission_mode
            .clone()
            .unwrap_or_else(|| s.permission_mode.clone());
        if let Some(capped) = cap_mode(policy, &tool, &mode) {
            p.permission_mode = Some(capped.to_string());
        }
        let sandbox = p.sandbox.clone().or_else(|| s.sandbox.clone());
        if let Some(Some(capped)) = cap_sandbox(policy, sandbox.as_deref()) {
            p.sandbox = Some(capped.to_string());
        }
        let moved = !s.runs_on_server()
            || s.remote_connection_id.as_deref() != Some(target.connection.id.as_str())
            || s.remote_workdir.as_deref() != Some(target.workdir.as_str());
        p.exec_mode = Some("ssh".into());
        p.project_path = Some(crate::services::remote::run_target::display_marker(
            &target.connection.name,
            &target.workdir,
        ));
        p.use_worktree = Some(false);
        p.remote_connection_id = Some(Some(target.connection.id));
        p.remote_workdir = Some(Some(target.workdir));
        return Ok(ServerPatch {
            on_server: true,
            clear_upstream: moved,
        });
    }

    if p.exec_mode.is_some() {
        // Leaving a server, or a row that was never on one.
        let left = s.runs_on_server();
        // Leaving needs a folder here, else the server's marker stays the folder.
        let no_folder = p
            .project_path
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty);
        if left && no_folder {
            return Err(ApiError::BadRequest(
                crate::services::remote::run_target::PICK_LOCAL_FOLDER.into(),
            ));
        }
        if left {
            p.remote_connection_id = Some(None);
            p.remote_workdir = Some(None);
        } else {
            p.remote_connection_id = None;
            p.remote_workdir = None;
        }
        return Ok(ServerPatch {
            on_server: false,
            clear_upstream: left,
        });
    }

    if !s.runs_on_server() {
        p.remote_connection_id = None;
        p.remote_workdir = None;
        return Ok(ServerPatch {
            on_server: false,
            clear_upstream: false,
        });
    }

    // Staying on the server. Its own marker sent back changes nothing.
    if p.project_path.as_deref().map(str::trim) == Some(s.project_path.as_str()) {
        p.project_path = None;
    }
    if p.project_path.is_some() {
        return Err(ApiError::BadRequest(
            crate::services::remote::run_target::STAYS_ON_SERVER.into(),
        ));
    }
    if p.tool.is_some() {
        crate::services::remote::profiles::check_tool(&tool).map_err(ApiError::BadRequest)?;
    }
    if p.permission_mode.is_some() || p.tool.is_some() || p.sandbox.is_some() {
        let connection = match s.remote_connection_id.as_deref() {
            Some(cid) => {
                crate::services::remote::store::get(&st.auth.pool, Some(user_id), cid).await?
            }
            None => None,
        };
        // A server that's gone refuses the next turn with its own reason.
        if let Some(connection) = connection {
            let refused = || {
                ApiError::BadRequest(
                    cap_reason(connection.policy, &connection.name).unwrap_or_default(),
                )
            };
            let mode = p
                .permission_mode
                .clone()
                .unwrap_or_else(|| s.permission_mode.clone());
            if let Some(capped) = cap_mode(connection.policy, &tool, &mode) {
                if p.permission_mode.is_some() {
                    return Err(refused());
                }
                // Only the agent changed: its mode drops to what the
                // server allows it.
                p.permission_mode = Some(capped.to_string());
            }
            if p.sandbox.is_some() && cap_sandbox(connection.policy, p.sandbox.as_deref()).is_some()
            {
                return Err(refused());
            }
        }
    }
    Ok(ServerPatch {
        on_server: true,
        clear_upstream: false,
    })
}

#[derive(Deserialize, Default)]
pub(super) struct NextRoundReq {
    /// Base branch to carve the next round from; None → resolved server-side.
    base: Option<String>,
}

/// `POST /api/sessions/{id}/worktree/next-round` — advance a worktree session
/// to its next round: carve a fresh pristine worktree on a new `-r<N>` branch
/// off `origin/<base>` (local `<base>` fallback when offline), repoint the
/// session (its cwd follows on the next turn), then tear down the merged
/// round's worktree + its local branch. Repoint happens BEFORE teardown so the
/// session is never pointing at a missing directory (create-before-remove —
/// zero window). LOCAL git + DB only; remote-branch deletion is the renderer's
/// best-effort job (auth lives in the Tauri shell).
pub(super) async fn next_round_worktree(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(req): Json<NextRoundReq>,
) -> Result<Json<Value>, ApiError> {
    use crate::services::git::worktree;
    let s = owned(&st, &id, &user.id).await?;
    if !s.use_worktree {
        return Err(ApiError::BadRequest(
            "session is not in worktree mode".into(),
        ));
    }
    let Some(old_path) = s.worktree_path.clone().filter(|p| !p.is_empty()) else {
        return Err(ApiError::BadRequest(
            "session has no worktree to advance".into(),
        ));
    };
    let label = if s.title.trim().is_empty() {
        "session".to_string()
    } else {
        s.title.clone()
    };
    let (new_path, new_branch) = worktree::carve_next_round_worktree(
        &s.project_path,
        &s.id,
        Some(&label),
        s.worktree_branch.as_deref(),
        req.base.as_deref(),
    )
    .await
    .map_err(|e| ApiError::Internal(e.0))?;

    // Repoint BEFORE teardown so the session is never pointing at a missing dir.
    sqlx::query("UPDATE sessions SET worktree_path = ?, worktree_branch = ? WHERE id = ?")
        .bind(&new_path)
        .bind(&new_branch)
        .bind(&s.id)
        .execute(&st.auth.pool)
        .await?;

    // Best-effort teardown of the merged round (local only).
    let old_branch = s.worktree_branch.clone().unwrap_or_default();
    let _ = worktree::remove_worktree(&s.project_path, &old_path).await;
    if !old_branch.is_empty() && old_branch != new_branch {
        let _ = worktree::delete_local_branch(&s.project_path, &old_branch).await;
    }

    let updated = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&s.id)
        .fetch_one(&st.auth.pool)
        .await?;
    tracing::info!(session_id=%s.id, %new_path, %new_branch, removed=%old_branch,
        "session.worktree.next_round");
    Ok(Json(
        json!({ "ok": true, "session": updated, "removedBranch": old_branch }),
    ))
}
