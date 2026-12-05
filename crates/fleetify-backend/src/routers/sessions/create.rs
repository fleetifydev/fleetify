//! `POST /sessions`: creating a session, with the one-Fleet-session-per-user rule.

use super::*;
use crate::services::remote::run_target::{self, RunTarget, RunTargetError};

/// The server and folder a create or a move onto a server names, checked:
/// the agent may run on a server, the server is one of the user's, the
/// folder is absolute there, and the server isn't a Windows one as far as
/// its last probe knows.
pub(super) async fn checked_run_target(
    st: &AppState,
    user_id: &str,
    tool: &str,
    connection_id: Option<&str>,
    workdir: Option<&str>,
) -> Result<RunTarget, ApiError> {
    crate::services::remote::profiles::check_tool(tool).map_err(ApiError::BadRequest)?;
    let Some(connection_id) = connection_id.filter(|id| !id.trim().is_empty()) else {
        return Err(ApiError::BadRequest(
            crate::services::exec_target::SSH_UNTIED.into(),
        ));
    };
    let probe = st.remote.last_probe(connection_id).await;
    run_target::resolve_for_write(
        &st.auth.pool,
        Some(user_id),
        connection_id,
        workdir.unwrap_or(""),
        probe.as_ref(),
    )
    .await
    .map_err(|e| match e {
        RunTargetError::Invalid(message) => ApiError::BadRequest(message),
        RunTargetError::Db(e) => e.into(),
    })
}

pub(super) async fn create_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Json(mut data): Json<SessionCreate>,
) -> Result<Json<Session>, ApiError> {
    let raw = data.project_path.trim().to_string();
    if crate::services::brackets::has_double_brackets(&data.title) {
        return Err(ApiError::BadRequest(
            "a session title can't contain [[ or ]]".into(),
        ));
    }
    let is_staff = crate::models::session::is_fleet_title(&data.title);
    let is_studio = st.intelligence.is_studio_tool(&data.tool);
    let runs_on_server = data.exec_mode.as_deref() == Some("ssh");
    if runs_on_server && is_staff {
        return Err(ApiError::BadRequest(run_target::FLEET_HERE.into()));
    }

    // Staff session is unique per user. Returning the existing row keeps
    // the renderer's lazy "create on first send" path idempotent across
    // cold-starts — without this, every race between localStorage hydration
    // and the user typing in Fleet produced a fresh "Staff Agent" row that
    // then leaked into the sidebar as a duplicate agent.
    //
    // We also archive any older Staff Agent rows for the same user so
    // legacy duplicates (created by earlier builds) stop polluting the
    // session list on the next fetch.
    if is_staff {
        let mut staff_rows: Vec<Session> = sqlx::query_as::<_, Session>(
            "SELECT * FROM sessions \
             WHERE user_id = ? AND TRIM(title) = 'Staff Agent' AND archived_at IS NULL \
             ORDER BY created_at ASC",
        )
        .bind(&user.id)
        .fetch_all(&st.auth.pool)
        .await?;
        if let Some(keeper) = staff_rows.first().cloned() {
            // Archive every extra Staff Agent row beyond the first so the
            // user converges to exactly one canonical staff session.
            for extra in staff_rows.drain(1..) {
                let _ = sqlx::query("UPDATE sessions SET archived_at = ? WHERE id = ?")
                    .bind(chrono::Utc::now().to_rfc3339())
                    .bind(&extra.id)
                    .execute(&st.auth.pool)
                    .await;
            }
            return Ok(Json(keeper));
        }
    }

    // The recipe values reach the `docker` command line, so a bad one is
    // refused here, before anything is stored.
    crate::services::container::recipe::check(
        data.container_image.as_deref(),
        data.container_file.as_deref(),
        data.container_service.as_deref(),
    )
    .map_err(ApiError::BadRequest)?;
    if runs_on_server {
        // The folder lives on the server: `project_path` holds a display
        // marker, stored as it is and never checked as a host path. No
        // worktree, and the mode starts within the server's policy.
        let target = checked_run_target(
            &st,
            &user.id,
            &data.tool,
            data.remote_connection_id.as_deref(),
            data.remote_workdir.as_deref(),
        )
        .await?;
        data.project_path = run_target::display_marker(&target.connection.name, &target.workdir);
        data.use_worktree = false;
        if let Some(mode) = crate::services::remote::policy::cap_mode(
            target.connection.policy,
            &data.tool,
            &data.permission_mode,
        ) {
            data.permission_mode = mode.to_string();
        }
        data.remote_connection_id = Some(target.connection.id);
        data.remote_workdir = Some(target.workdir);
    } else if !raw.is_empty() {
        // Target-aware: a host path is canonicalised (and stripped of the
        // Windows verbatim `\\?\` prefix, which some ACP agents reject with
        // `EISDIR: illegal operation on a directory, lstat 'C:'`), while a
        // `docker://` marker is stored verbatim. The old raw `is_dir()`
        // guard here is why a container session could not be created at all.
        data.project_path = crate::services::exec_target::validate_project_path(&raw)
            .map_err(ApiError::BadRequest)?;
    } else if is_staff || is_studio {
        data.project_path = dirs_home();
    } else {
        return Err(ApiError::BadRequest("project_path is required".into()));
    }
    if is_studio {
        data.use_worktree = false;
    }
    // Only the user's own accounts (or the shared System ones).
    crate::services::accounts::usable_by(&st.auth.pool, data.account_id.as_deref(), &user.id)
        .await?;
    let s = st
        .sm
        .create_session(&st.auth.pool, st.app_cfg.as_ref(), &data, Some(&user.id))
        .await?;
    // Seed the routing pin from the caller-provided (tool, model) so the
    // first turn's `resolve_routing_for_turn` Branch 1 returns the user's
    // choice without ever running the decision router. Mirrors the PATCH
    // path's pin refresh — without this seed, the first message's
    // auto-routing decision would override the user's onboarding/composer
    // pick (e.g. user picks Codex+gpt-5.2 in the composer, first turn
    // routes to Claude because the decision router has no reason to favour
    // the user's manual model when no pin exists yet). `model_name`
    // arrives as `Option<String>` from `SessionCreate`; when None, we
    // leave the pin's model column NULL so a subsequent picker pick can
    // initialise it cleanly.
    if let Some(model) = s.model_name.as_deref() {
        let _ = sqlx::query(
            "UPDATE sessions \
             SET pinned_agent = ?, pinned_model = ?, routing_decision_id = NULL \
             WHERE id = ?",
        )
        .bind(&s.tool)
        .bind(model)
        .bind(&s.id)
        .execute(&st.auth.pool)
        .await;
    }
    // Cloud telemetry — record the session start.
    let sid_owned = s.id.clone();
    let tool_owned = s.tool.clone();
    let model_owned = s.model_name.clone();
    let status_owned = s.status.clone();
    let title_owned = s.title.clone();
    // A server session's marker names the server and a folder on it, so
    // telemetry gets no folder for it.
    let project_owned = (!s.runs_on_server()).then(|| s.project_path.clone());
    let started_at = chrono::DateTime::parse_from_rfc3339(&s.created_at)
        .map(|dt| dt.with_timezone(&chrono::Utc))
        .unwrap_or_else(|_| chrono::Utc::now());
    tokio::spawn(async move {
        let _ = crate::services::telemetry::emit_session_start(
            &sid_owned,
            &tool_owned,
            model_owned.as_deref(),
            &status_owned,
            Some(&title_owned),
            project_owned.as_deref(),
            started_at,
        )
        .await;
    });
    Ok(Json(s))
}
