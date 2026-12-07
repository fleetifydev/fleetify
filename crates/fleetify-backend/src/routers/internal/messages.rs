//! `GET /api/internal/agents` and `POST /api/internal/message`: the dispatch
//! sidecar's `list_agents` and `send_message`, one agent finding and writing
//! to another (`services::agent_messages`).

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{caller_session, check_internal_secret, json_body};
use crate::routers::{ApiError, AppState};
use crate::services::agent_messages::{self, MessageError};

/// Query for `GET /api/internal/agents`. A missing caller id gets the
/// handler's answer, after the secret check.
#[derive(Deserialize)]
pub(super) struct AgentsQuery {
    #[serde(default)]
    caller_session_id: String,
    /// One agent (id or title) to tell more about; empty lists them all.
    #[serde(default)]
    agent: String,
}

/// Body for `POST /api/internal/message`.
#[derive(Deserialize)]
struct MessageBody {
    /// Caller session id (set from FLEETIFY_SESSION_ID on the MCP side).
    #[serde(default)]
    caller_session_id: String,
    /// Target agent: exact UUID or case-insensitive title.
    #[serde(default)]
    agent: String,
    #[serde(default)]
    message: String,
}

/// `GET /api/internal/agents` — the agents the caller may write to, or with
/// `agent`, what that one has been doing.
pub(super) async fn agents_list(
    State(st): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AgentsQuery>,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.internal_secret)?;
    let caller = caller_session(&st, &q.caller_session_id).await?;
    let agent_ref = q.agent.trim();
    if !agent_ref.is_empty() {
        let detail = agent_messages::agent_activity(&st, &caller, agent_ref)
            .await
            .map_err(|e| ApiError::NotFound(e.to_string()))?;
        return Ok(Json(json!({ "agent": detail })));
    }
    let agents = agent_messages::roster(&st, &caller).await?;
    Ok(Json(json!({ "agents": agents })))
}

/// `POST /api/internal/message` — send a message to another agent.
pub(super) async fn message_send(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.internal_secret)?;
    let b: MessageBody = json_body(&body)?;
    if b.agent.trim().is_empty() {
        return Err(ApiError::BadRequest("agent is required".into()));
    }
    let caller = caller_session(&st, &b.caller_session_id).await?;
    let sent = agent_messages::send(&st, &caller, &b.agent, &b.message)
        .await
        .map_err(|e| {
            let m = e.to_string();
            match e {
                MessageError::TargetNotFound(_) => ApiError::NotFound(m),
                MessageError::PermissionClamp(_) => ApiError::Forbidden(m),
                MessageError::Empty
                | MessageError::TooLong(_)
                | MessageError::ToItself
                | MessageError::RateLimited
                | MessageError::TooManyHops
                | MessageError::NotDelivered(_) => ApiError::BadRequest(m),
            }
        })?;
    Ok(Json(json!({
        "ok": true,
        "target_session_id": sent.target_session_id,
        "target_title": sent.target_title,
        "queued": sent.queued,
    })))
}
