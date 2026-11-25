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
    // PATCH was the only way to reach the DB with an unvalidated path, and
    // for a container session it was the only way in at all — so the one
    // endpoint that most needed a guard had none. Now that create accepts
    // container markers directly, this validates on equal terms.
    if let Some(raw) = p.project_path.as_deref() {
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
    let upgraded_project = matches!(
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
