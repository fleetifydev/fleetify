//! `POST /sessions/spawn`: the spawn form card's Create.

use super::*;

/// `POST /api/sessions/spawn` — create a session from an already-resolved,
/// user-edited `SpawnSpec` (the inline Spawn Form card's "Create"). The spec
/// is canonical here; it re-validates the folder (here or on the server) and
/// the server's gates, mirroring `create_session`, before delegating to the
/// shared spawn core.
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
        server: spec.server,
        mode: spec.mode,
    };
    let mut resolved = crate::services::spawn::resolve_for(&st, Some(&user.id), &raw).await;
    // User-facing path: an absent first task falls back to the kickoff
    // message (agents are never created idle from the chat/picker flow).
    if resolved.spec.first_task.is_none() {
        resolved.spec.first_task = Some(crate::services::spawn::DEFAULT_KICKOFF_TASK.to_string());
    }
    if !resolved.gaps.is_empty() {
        return Err(ApiError::BadRequest(crate::services::spawn::gaps_message(
            &resolved,
        )));
    }
    // Where the agent runs, checked (mirror create_session): a real host
    // directory or a container marker, or for a server its gates, an
    // absolute folder there and its policy cap. It also picks the provider.
    crate::services::spawn::prepare(&st, Some(&user.id), &mut resolved.spec)
        .await
        .map_err(|e| match e {
            crate::services::spawn::SpawnRefusal::Invalid(m) => ApiError::BadRequest(m),
            crate::services::spawn::SpawnRefusal::Db(e) => e.into(),
        })?;
    // The Staff Agent asked for this spawn, and the user's Create finishes
    // it: clamp it as the staff directive would, now that the folder (and so
    // whether it runs in a container) is known. "Create anyway" skips it: the
    // user's click is the approval.
    if let Some(staff_id) = requested_by.as_deref().filter(|_| !override_clamp) {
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
