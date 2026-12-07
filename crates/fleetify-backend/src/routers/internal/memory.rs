//! `GET`/`POST /api/internal/memory`: the memory sidecar's `recall` and
//! `remember` on the caller session's memory.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::Value;

use super::{caller_session, check_internal_secret, json_body};
use crate::routers::sessions::{add_session_memory, list_session_memory, MEMORY_LIST_MAX};
use crate::routers::{ApiError, AppState};
use crate::session_backends::{refuses, Sink, Taken};

/// Body for `POST /api/internal/memory`, the memory sidecar's `remember`.
/// Every field defaults to empty, so a body without one gets the handler's
/// answer, after the secret check, rather than a deserialization error.
#[derive(Deserialize)]
struct MemoryCreateBody {
    /// Caller session id (set from FLEETIFY_SESSION_ID on the MCP side).
    #[serde(default)]
    caller_session_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    content: String,
    /// One of `MEMORY_KINDS`; anything else, empty included, saves `note`.
    #[serde(default)]
    kind: String,
}

/// Query for `GET /api/internal/memory`, the memory sidecar's `recall`.
/// Like [`MemoryCreateBody`], a missing caller id gets the handler's answer.
#[derive(Deserialize)]
pub(super) struct MemoryListQuery {
    #[serde(default)]
    caller_session_id: String,
    /// At most this many notes, newest first; [`MEMORY_LIST_MAX`] when unset.
    limit: Option<i64>,
}

/// `POST /api/internal/memory` — save a note in the caller session's
/// memory, as `agent`, for the memory sidecar's `remember` tool. The sidecar
/// can't use `POST /api/sessions/{id}/memory`: that needs this run's API
/// token, which only the window holds.
pub(super) async fn memory_create(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.internal_secret)?;
    let b: MemoryCreateBody = json_body(&body)?;
    if refuses(Sink::Memory, Taken::Session(&b.caller_session_id)) {
        return Err(ApiError::NotFound("Session not found".into()));
    }
    let caller = caller_session(&st, &b.caller_session_id).await?;
    let note = add_session_memory(
        &st.auth.pool,
        &caller,
        &b.title,
        &b.content,
        &b.kind,
        "agent",
    )
    .await?;
    Ok(Json(note))
}

/// `GET /api/internal/memory` — the caller session's memory, newest first,
/// for the memory sidecar's `recall` tool: what `GET
/// /api/sessions/{id}/memory` shows the window.
pub(super) async fn memory_list(
    State(st): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<MemoryListQuery>,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.internal_secret)?;
    if refuses(Sink::Memory, Taken::Session(&q.caller_session_id)) {
        return Err(ApiError::NotFound("Session not found".into()));
    }
    let caller = caller_session(&st, &q.caller_session_id).await?;
    let limit = q.limit.unwrap_or(MEMORY_LIST_MAX);
    let notes = list_session_memory(&st.auth.pool, &caller, limit).await?;
    Ok(Json(Value::Array(notes)))
}
