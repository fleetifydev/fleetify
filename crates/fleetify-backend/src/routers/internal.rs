//! Loopback-only dispatch endpoint used by stdio MCP servers
//! (currently `fleet-dispatch-mcp`) to route a sub-task from one
//! fleet agent to another without going back to the user.
//!
//! Wire surface: `POST /api/internal/dispatch` with
//! `X-Fleet-Internal: <secret>` header (the secret is generated at
//! backend startup and injected into the MCP's env via
//! `ClaudeBridge::build_mcp_config`). JWT auth is skipped — the
//! secret is the only authenticator here. These routes are mounted
//! under `/api/internal`, which the access guard (`crate::access`)
//! asks for no API token, so each handler's secret check is what
//! admits a request.
//!
//! Faithful with the Python `dispatch_mcp.py` flow:
//!   1. Resolve `agent` (UUID or case-insensitive title) → session_id.
//!   2. Verify ownership (target.user_id == caller.user_id).
//!   3. Reject self-dispatch.
//!   4. Persist the task as a `user` message on the target.
//!   5. Spawn the target's bridge in the background (same path as
//!      Fleet's own dispatches).
//!   6. Return `{ ok, target_session_id, task_dispatched }` to the MCP.
//!
//! `GET` and `POST /api/internal/memory` are the `fleet-memory-mcp`
//! sidecar's way to the caller session's memory (`recall` and `remember`),
//! with the same secret and the caller's session id.

use axum::extract::DefaultBodyLimit;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::Router;

use self::fleet_ops::{dispatch, spawn};
use self::mcp_gateway::{mcp_gateway, MAX_BODY_BYTES};
use self::memory::{memory_create, memory_list};
use self::messages::{agents_list, message_send};
use self::permission_mcp::{mcp_permission_get, mcp_permission_post, permission_prompt};
/// The permission server behind its auth check, for the tunnel's routes
/// (`routers::remote_tunnel`).
pub(crate) use self::permission_mcp::{serve_permission_get, serve_permission_post};
use self::shell_ops::{
    http_accounts, providers_reload, providers_warm_health, routing_registered, routing_reload,
    routing_test,
};
use crate::access::constant_time_eq;
use crate::models::session::Session;
use crate::routers::{ApiError, AppState};

pub fn router() -> Router<AppState> {
    // Mounted at `/api/internal` by `http::app`; this router just
    // adds the leaf routes so the final paths are
    // `POST /api/internal/dispatch`,
    // `GET /api/internal/agents`, `POST /api/internal/message`,
    // `GET`/`POST /api/internal/memory`,
    // `POST /api/internal/permission_prompt`,
    // `POST`/`GET`/`DELETE /api/internal/mcp/gw/{sid}/{server}`,
    // `POST /api/internal/routing/reload`,
    // `GET /api/internal/routing/registered`, and
    // `POST /api/internal/providers/reload`.
    Router::new()
        .route("/dispatch", post(dispatch))
        .route("/spawn", post(spawn))
        .route("/agents", get(agents_list))
        .route("/message", post(message_send))
        .route("/memory", get(memory_list).post(memory_create))
        .route("/permission_prompt", post(permission_prompt))
        // In-process MCP-over-HTTP permission server. Claude connects here as
        // a Streamable-HTTP MCP server (URL + Bearer baked into --mcp-config
        // by mcp_dispatch::builtin_mcp_config). Replaces the
        // `fleet-permission-mcp` stdio sidecar — no binary to build/bundle.
        .route(
            "/mcp/permission/{sid}",
            post(mcp_permission_post).get(mcp_permission_get),
        )
        // The MCP gateway: agents reach the user's remote MCP servers through
        // this relay, which adds each server's current credential
        // (`services::mcp::gateway`). Its own token check admits a request.
        .route(
            "/mcp/gw/{sid}/{server}",
            post(mcp_gateway)
                .get(mcp_gateway)
                .delete(mcp_gateway)
                .layer(DefaultBodyLimit::max(MAX_BODY_BYTES)),
        )
        .route("/routing/reload", post(routing_reload))
        .route("/routing/test", post(routing_test))
        .route("/routing/registered", get(routing_registered))
        .route("/providers/reload", post(providers_reload))
        .route("/providers/warm-health", post(providers_warm_health))
        .route("/accounts/http", axum::routing::get(http_accounts))
}

/// The secret check every route here makes: `X-Fleet-Internal` against
/// `secret`, in constant time. Most routes take the internal secret the
/// sidecars hold; the shell-only ones take `AppState::shell_secret`.
pub(super) fn check_internal_secret(headers: &HeaderMap, secret: &str) -> Result<(), ApiError> {
    let presented = headers
        .get("x-fleet-internal")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !constant_time_eq(presented.as_bytes(), secret.as_bytes()) {
        return Err(ApiError::Forbidden("internal-secret mismatch".into()));
    }
    Ok(())
}

/// A JSON body, parsed once the handler has checked the secret. The routes
/// here take the raw body rather than axum's `Json`, which parsed it before
/// the handler ran: a request without the secret is refused before anything
/// it sent is parsed. A body that isn't the JSON the route takes is a 400.
pub(super) fn json_body<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body)
        .map_err(|e| ApiError::BadRequest(format!("invalid JSON body: {e}")))
}

/// The caller's session, resolved as `spawn` resolves it: an empty id is a
/// 400, an id no session has a 404.
async fn caller_session(st: &AppState, caller_session_id: &str) -> Result<Session, ApiError> {
    let caller = caller_session_id.trim();
    if caller.is_empty() {
        return Err(ApiError::BadRequest("caller_session_id is required".into()));
    }
    sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(caller)
        .fetch_optional(&st.auth.pool)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("caller session {caller} not found")))
}

mod fleet_ops;
mod mcp_gateway;
mod memory;
mod messages;
mod permission_mcp;
mod shell_ops;

#[cfg(test)]
mod tests;
