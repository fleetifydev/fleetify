//! The tunnel listener's routes: what an agent on a server reaches over the
//! connection's reverse forward (`services::remote::tunnel`). It listens on
//! its own loopback port, apart from the backend's, and serves two routes
//! and nothing else:
//!
//! - `/api/internal/mcp/permission/{sid}`: the session's permission server,
//!   behind the session's permission token
//!   ([`tunnel::permission_token`]). The internal secret doesn't open it.
//! - `/api/internal/mcp/server/{sid}/{connection_id}`: an attached server's
//!   tools, behind its server token, as `routers::remote_mcp` serves them.
//!
//! Every other path is a 404. The forward reaches this machine with the
//! server's own port in its `Host` (`127.0.0.1:<port>` or
//! `localhost:<port>`), so any port is accepted there; any other `Host`
//! is refused, which holds even when sshd's `GatewayPorts` binds the
//! forward on every interface of the server. No CORS layer: no browser
//! has a reason to call it.

use axum::extract::{Path, Request, State};
use axum::http::header::HOST;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;

use super::internal::{serve_permission_get, serve_permission_post};
use super::remote_mcp::{server_get, server_post};
use crate::access::constant_time_eq;
use crate::routers::AppState;
use crate::services::remote::tunnel;

/// Largest permission request body, as the backend's own route allows.
const MAX_BODY: usize = 2 * 1024 * 1024;
const NOT_ALLOWED: &str = "Not allowed.";

/// The tunnel listener's app.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/api/internal/mcp/permission/{sid}",
            post(permission_post).get(permission_get),
        )
        .route(
            "/api/internal/mcp/server/{sid}/{connection_id}",
            post(server_post).get(server_get),
        )
        .layer(from_fn(loopback_host_only))
        .with_state(state)
}

/// Refuses a request unless its one `Host` is `127.0.0.1:<port>` or
/// `localhost:<port>`.
async fn loopback_host_only(req: Request, next: Next) -> Response {
    let mut hosts = req.headers().get_all(HOST).iter();
    let allowed = match (hosts.next(), hosts.next()) {
        (Some(host), None) => host.to_str().is_ok_and(loopback_host),
        _ => false,
    };
    if !allowed {
        return (StatusCode::FORBIDDEN, NOT_ALLOWED).into_response();
    }
    next.run(req).await
}

/// `127.0.0.1:<digits>` or `localhost:<digits>`.
fn loopback_host(host: &str) -> bool {
    host.strip_prefix("127.0.0.1:")
        .or_else(|| host.strip_prefix("localhost:"))
        .is_some_and(|port| {
            (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit())
        })
}

/// Whether `headers` carry session `sid`'s permission token.
fn permission_token_ok(headers: &HeaderMap, secret: &str, sid: &str) -> bool {
    let presented = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let expected = tunnel::permission_token(secret, sid);
    !presented.is_empty() && constant_time_eq(presented.as_bytes(), expected.as_bytes())
}

/// `POST` to the permission server, checked before the body is read.
async fn permission_post(
    State(st): State<AppState>,
    Path(sid): Path<String>,
    req: Request,
) -> Response {
    if !permission_token_ok(req.headers(), &st.internal_secret, &sid) {
        return (StatusCode::FORBIDDEN, NOT_ALLOWED).into_response();
    }
    let Ok(body) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "Request too large.").into_response();
    };
    serve_permission_post(&st, &sid, body).await
}

/// `GET`: the permission server's keep-alive channel.
async fn permission_get(
    State(st): State<AppState>,
    Path(sid): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !permission_token_ok(&headers, &st.internal_secret, &sid) {
        return (StatusCode::FORBIDDEN, NOT_ALLOWED).into_response();
    }
    serve_permission_get(&st, &sid).await
}
