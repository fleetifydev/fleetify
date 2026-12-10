//! `POST /api/internal/spawn` and `/dispatch`: one agent starting or giving
//! work to another.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{check_internal_secret, json_body};
use crate::models::session::Session;
use crate::routers::{ApiError, AppState};

#[derive(Deserialize)]
struct DispatchBody {
    /// Caller session id (set from FLEETIFY_SESSION_ID on the MCP side).
    caller_session_id: String,
    /// Target agent — exact UUID or case-insensitive title.
    agent: String,
    /// Task body. The target sees it verbatim as a `user` message.
    task: String,
}

/// Body for `POST /api/internal/spawn` — the `spawn_agent` MCP tool's
/// semi-structured args. Resolved server-side; required fields must resolve.
#[derive(Deserialize)]
struct SpawnBody {
    caller_session_id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    project_path: Option<String>,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    permission_mode: Option<String>,
    #[serde(default)]
    agent_template: Option<String>,
    #[serde(default)]
    task: Option<String>,
    /// Git worktree isolation — default OFF (work directly in the folder).
    #[serde(default)]
    use_worktree: Option<bool>,
    /// One of the user's saved servers, by name or id; none for this machine.
    #[serde(default)]
    server: Option<String>,
    /// `run` or `attach`, with `server`; the server's default when absent.
    #[serde(default)]
    mode: Option<String>,
}

/// `POST /api/internal/spawn` — create a new agent on behalf of a worker
/// (the `spawn_agent` MCP tool). Resolves the semi-structured args; a gap-free
/// spec creates the session, otherwise returns a structured error the worker
/// can react to. Checks the folder (here or on the server) and the server's
/// gates as the spawn card's route does, then enforces the K3 permission
/// clamp (spawned mode ≤ caller's) on the mode the server's policy capped.
pub(super) async fn spawn(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.internal_secret)?;
    let b: SpawnBody = json_body(&body)?;

    let SpawnBody {
        caller_session_id,
        title,
        project_path,
        tool,
        model,
        permission_mode,
        agent_template,
        task,
        use_worktree,
        server,
        mode,
    } = b;
    let caller = caller_session_id.trim();
    if caller.is_empty() {
        return Err(ApiError::BadRequest("caller_session_id is required".into()));
    }

    let caller_row: Option<Session> =
        sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(caller)
            .fetch_optional(&st.auth.pool)
            .await?;
    let Some(caller_row) = caller_row else {
        return Err(ApiError::NotFound(format!(
            "caller session {caller} not found"
        )));
    };
    st.intelligence
        .authorize_spawn(&caller_row)
        .map_err(ApiError::Forbidden)?;

    let raw = crate::services::spawn::RawSpawn {
        title,
        project: project_path,
        tool,
        model,
        perm: permission_mode,
        template: agent_template,
        effort: None,
        task,
        worktree: use_worktree,
        server,
        mode,
    };
    let uid = caller_row.user_id.as_deref();
    let mut resolved = crate::services::spawn::resolve_for(&st, uid, &raw).await;
    if !resolved.gaps.is_empty() {
        return Err(ApiError::BadRequest(crate::services::spawn::gaps_message(
            &resolved,
        )));
    }
    // Where the agent runs, checked, as the spawn card's route does: the
    // folder, and for a server its gates and its policy cap. It also picks
    // the provider, since a mode ranks by the provider it runs on.
    crate::services::spawn::prepare(&st, uid, &mut resolved.spec)
        .await
        .map_err(|e| match e {
            crate::services::spawn::SpawnRefusal::Invalid(m) => ApiError::BadRequest(m),
            crate::services::spawn::SpawnRefusal::Db(e) => e.into(),
        })?;

    // K3 permission clamp: the spawned agent may not run with more
    // permissions than the caller, on the mode the server's policy capped.
    // A run spawn's folder is the folder on the server, so it ranks as a
    // host target.
    crate::services::permission_clamp::check_spawn(
        &caller_row,
        resolved.spec.tool.as_deref().unwrap_or("claude-code"),
        resolved
            .spec
            .permission_mode
            .as_deref()
            .unwrap_or("default"),
        resolved.spec.project_path.as_deref(),
    )
    .map_err(ApiError::Forbidden)?;

    let session = crate::services::spawn::create(
        &st,
        caller_row.user_id.as_deref(),
        &resolved.spec,
        Some(caller),
        crate::services::dispatch_exec::Requester::Agent,
    )
    .await
    .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(json!({ "ok": true, "session_id": session.id })))
}

pub(super) async fn dispatch(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    // Auth: only the loopback secret, compared in constant time.
    check_internal_secret(&headers, &st.internal_secret)?;
    let b: DispatchBody = json_body(&body)?;

    // Resolve + guard + spawn now live in services::dispatch_exec so the Fleet
    // Hub delegation can reuse the exact same path. This endpoint is a thin
    // secret-gated wrapper that maps DispatchError → ApiError.
    let spec = crate::services::dispatch_exec::DispatchSpec {
        agent_ref: b.agent.trim().to_string(),
        task: b.task.trim().to_string(),
    };
    if b.caller_session_id.trim().is_empty() || spec.agent_ref.is_empty() || spec.task.is_empty() {
        return Err(ApiError::BadRequest(
            "caller_session_id, agent, and task are required".into(),
        ));
    }
    st.intelligence
        .authorize_dispatch(b.caller_session_id.trim())
        .map_err(ApiError::Forbidden)?;

    // The caller's agent asked through the fleet dispatch tool, so the
    // permission clamp applies.
    let (target, _join) = crate::services::dispatch_exec::dispatch_one(
        &st,
        b.caller_session_id.trim(),
        &spec,
        crate::services::dispatch_exec::Requester::Agent,
    )
    .await
    .map_err(|e| {
        use crate::services::dispatch_exec::DispatchError as DE;
        match e {
            DE::CallerNotFound => ApiError::NotFound(format!(
                "caller session {} not found",
                b.caller_session_id.trim()
            )),
            DE::TargetNotFound(r) => ApiError::NotFound(format!("no session matches {r:?}")),
            DE::SelfDispatch => ApiError::BadRequest("cannot dispatch to self".into()),
            DE::Cycle(m) => ApiError::BadRequest(format!("dispatch cycle detected: {m}")),
            DE::DepthExceeded(n) => ApiError::BadRequest(format!(
                "dispatch chain too deep ({n} hops, max {})",
                crate::session_manager::SessionManager::MAX_DISPATCH_CHAIN_DEPTH,
            )),
            DE::PermissionClamp(m) => ApiError::Forbidden(m),
        }
    })?;

    Ok(Json(json!({
        "ok": true,
        "target_session_id": target.id,
        "task_dispatched": spec.task,
    })))
}
