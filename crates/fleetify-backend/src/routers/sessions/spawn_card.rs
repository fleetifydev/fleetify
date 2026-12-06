//! `POST /sessions/spawn`: the spawn form card's Create.

use super::*;

/// `POST /api/sessions/spawn` — create a session from an already-resolved,
/// user-edited `SpawnSpec` (the inline Spawn Form card's "Create"). The spec
/// is canonical here; we only re-validate `project_path` (required, must be a
/// real dir), mirroring `create_session`, before delegating to the shared
/// spawn core.
pub(super) async fn spawn_session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Json(spec): Json<crate::services::spawn::SpawnSpec>,
) -> Result<Json<Session>, ApiError> {
    // A card the Staff Agent's spawn left for the folder picker names the
    // staff session; the user's override is their "Create anyway".
    let requested_by = spec.requested_by.clone();
    let override_clamp = spec.override_clamp;
    // Re-resolve through the canonicaliser so the form can pass human-ish
    // edits (e.g. "opus 4.8" / "claude code"); the folder picker supplies an
    // absolute project_path, which resolves to itself.
    let raw = crate::services::spawn::RawSpawn {
        title: spec.title,
        project: spec.project_path,
        tool: spec.tool,
        model: spec.model_name,
        perm: spec.permission_mode,
        template: spec.agent_template,
        effort: spec.effort,
        task: spec.first_task,
        worktree: spec.use_worktree,
        server: None,
        mode: None,
    };
    let known = crate::services::spawn::known_project_paths(&st.auth.pool, Some(&user.id)).await;
    let mut resolved = crate::services::spawn::resolve(&raw, &known);
    // User-facing path: an absent first task falls back to the kickoff
    // message (agents are never created idle from the chat/picker flow).
    if resolved.spec.first_task.is_none() {
        resolved.spec.first_task = Some(crate::services::spawn::DEFAULT_KICKOFF_TASK.to_string());
    }
    if !resolved.gaps.is_empty() {
        let fields: Vec<String> = resolved.gaps.iter().map(|g| g.field.clone()).collect();
        return Err(ApiError::BadRequest(format!(
            "spawn spec incomplete; unresolved fields: {}",
            fields.join(", ")
        )));
    }
    // project_path must be an executable target (mirror create_session): a
    // real host directory, or a container marker. A raw `is_dir()` here
    // rejected every `docker://` path, since that is never a directory.
    if let Some(p) = resolved.spec.project_path.as_deref() {
        let validated =
            crate::services::exec_target::validate_project_path(p).map_err(ApiError::BadRequest)?;
        resolved.spec.project_path = Some(validated);
    }
    // The Staff Agent asked for this spawn, and the user's Create finishes
    // it: clamp it as the staff directive would, now that the folder (and so
    // whether it runs in a container) is known. "Create anyway" skips it: the
    // user's click is the approval.
    if let Some(staff_id) = requested_by.as_deref().filter(|_| !override_clamp) {
        if resolved.spec.tool.is_none() {
            resolved.spec.tool = Some(st.intelligence.pick_spawn_tool(&st).await);
        }
        let staff = owned(&st, staff_id, &user.id).await.map_err(|_| {
            ApiError::Forbidden(
                "permission clamp: the session that asked for this agent could not be read".into(),
            )
        })?;
        crate::services::permission_clamp::check_spawn(
            &staff,
            resolved.spec.tool.as_deref().unwrap_or("claude-code"),
            resolved
                .spec
                .permission_mode
                .as_deref()
                .unwrap_or("default"),
            resolved.spec.project_path.as_deref(),
        )
        .map_err(ApiError::Forbidden)?;
    }
    let (kick_result_sid, requester) = spawn_kick(requested_by.as_deref(), override_clamp);
    let s = crate::services::spawn::create(
        &st,
        Some(&user.id),
        &resolved.spec,
        kick_result_sid,
        requester,
    )
    .await
    .map_err(|e| ApiError::BadRequest(e.to_string()))?;
    Ok(Json(s))
}

/// Who the first turn of a spawn made through the spawn route answers to,
/// as `(kick_result_sid, requester)` for `spawn::create`. A Staff Agent
/// spawn the user finishes in the folder picker (without "Create anyway")
/// is the staff agent's: its result reaches the staff chat, and the turn is
/// clamped again when admitted. Anything else is the user's own.
pub(super) fn spawn_kick(
    requested_by: Option<&str>,
    override_clamp: bool,
) -> (Option<&str>, crate::services::dispatch_exec::Requester) {
    use crate::services::dispatch_exec::Requester;
    match requested_by {
        Some(staff) if !override_clamp => (Some(staff), Requester::Agent),
        _ => (None, Requester::User),
    }
}
