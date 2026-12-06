//! The MCP gateway's relay: `POST`, `GET` and `DELETE
//! /api/internal/mcp/gw/{sid}/{server}`.
//!
//! An agent's spawn map points each remote server that goes through the
//! gateway here (`services::mcp::gateway`), with a token minted for its
//! session. Each request is forwarded to the server's real URL. The agent's
//! own `Authorization` header stays here, and the server's credential goes in
//! its place: its static headers, and its OAuth token, refreshed when it is
//! about to expire or when the server answers 401. The response streams back
//! as it arrives, so a tool call's long SSE answer or an open `GET` stream
//! passes through unbuffered.

use std::sync::OnceLock;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::Path;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use crate::services::mcp::{auth, gateway, spawn_config, status};

/// The largest request body the relay takes. A tool call can carry a file's
/// contents.
pub(super) const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// The agent's request headers the server gets. Anything else stays here,
/// the agent's `Authorization` above all.
const FORWARDED_REQUEST_HEADERS: [&str; 5] = [
    "content-type",
    "accept",
    "mcp-session-id",
    "mcp-protocol-version",
    "last-event-id",
];

/// The server's response headers the agent gets.
const FORWARDED_RESPONSE_HEADERS: [&str; 3] = ["content-type", "mcp-session-id", "cache-control"];

/// One client for every server: it follows a redirect only within the origin
/// it was sent to, since it carries credentials. No overall timeout, because
/// an answer can stream for as long as the tool runs.
fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        fleetify_core::tls::credential_client_builder()
            .connect_timeout(Duration::from_secs(15))
            .build()
            .expect("a client with prebuilt TLS settings builds")
    })
}

/// The bearer token the agent presented, or "" when there is none.
fn bearer(headers: &HeaderMap) -> &str {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
}

pub(super) async fn mcp_gateway(
    Path((sid, server)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !gateway::token_ok(&sid, bearer(&headers)) {
        return (StatusCode::FORBIDDEN, "gateway token mismatch").into_response();
    }
    let Some(cfg) = gateway::upstream_config(&server) else {
        return (
            StatusCode::NOT_FOUND,
            format!("no gateway server named {server:?}"),
        )
            .into_response();
    };
    let Some(url) = cfg
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
    else {
        return (StatusCode::BAD_GATEWAY, format!("{server} has no url")).into_response();
    };

    auth::ensure_fresh(&server).await;
    let mut resp = match forward(&server, &cfg, &url, &method, &headers, &body).await {
        Ok(r) => r,
        Err(refusal) => return *refusal,
    };
    if resp.status() == StatusCode::UNAUTHORIZED {
        // One refresh and one retry, never more: a token the server still
        // refuses after a refresh needs the user to sign in again.
        let refreshed = matches!(auth::refresh(&server).await, Ok(true));
        if refreshed {
            resp = match forward(&server, &cfg, &url, &method, &headers, &body).await {
                Ok(r) => r,
                Err(refusal) => return *refusal,
            };
        }
        if !refreshed || resp.status() == StatusCode::UNAUTHORIZED {
            tracing::warn!(target: "mcp_gateway", %server, "the server refused its credential; it needs a new sign-in");
            let name = server.clone();
            tokio::spawn(async move {
                status::probe_and_cache(&name).await;
            });
            // Not a 401: that would send the agent looking for an OAuth
            // server at the gateway itself.
            return (
                StatusCode::FORBIDDEN,
                format!("{server} needs you to sign in again: Settings → MCP"),
            )
                .into_response();
        }
    }
    tracing::debug!(target: "mcp_gateway", %server, %method, status = resp.status().as_u16(), "relayed");
    relay_response(resp)
}

/// Send the agent's request to the server with its current credential. The
/// error is the response to give the agent (boxed: a `Response` is large).
async fn forward(
    server: &str,
    cfg: &Value,
    url: &str,
    method: &Method,
    incoming: &HeaderMap,
    body: &Bytes,
) -> Result<reqwest::Response, Box<Response>> {
    // The stored OAuth token goes into `headers` only for the origin it was
    // issued for.
    let spliced = spawn_config::splice_for_probe(server, cfg);
    let headers = upstream_headers(incoming, &spliced)
        .map_err(|e| Box::new((StatusCode::BAD_GATEWAY, e).into_response()))?;
    let mut req = client().request(method.clone(), url).headers(headers);
    if !body.is_empty() {
        req = req.body(body.clone());
    }
    req.send().await.map_err(|e| {
        let e = e.without_url();
        tracing::warn!(target: "mcp_gateway", %server, error = %e, "couldn't reach the server");
        Box::new((StatusCode::BAD_GATEWAY, format!("{server}: {e}")).into_response())
    })
}

/// The headers the server gets: the allowed ones from the agent's request,
/// then the server's own from its config (credential included). An invalid
/// one is named, its value never.
fn upstream_headers(incoming: &HeaderMap, spliced: &Value) -> Result<HeaderMap, String> {
    let mut out = HeaderMap::new();
    for name in FORWARDED_REQUEST_HEADERS {
        if let Some(v) = incoming.get(name) {
            out.insert(HeaderName::from_static(name), v.clone());
        }
    }
    if let Some(own) = spliced.get("headers").and_then(Value::as_object) {
        for (k, v) in own {
            let name = HeaderName::from_bytes(k.as_bytes())
                .map_err(|_| format!("invalid header name {k:?} in the server's config"))?;
            let value = v
                .as_str()
                .and_then(|s| HeaderValue::from_str(s).ok())
                .ok_or_else(|| format!("invalid value for header {k:?} in the server's config"))?;
            out.insert(name, value);
        }
    }
    Ok(out)
}

/// The server's answer for the agent: its status, the allowed headers, and
/// its body streamed through as it arrives.
fn relay_response(resp: reqwest::Response) -> Response {
    let mut out = axum::http::Response::builder().status(resp.status());
    for name in FORWARDED_RESPONSE_HEADERS {
        if let Some(v) = resp.headers().get(name) {
            out = out.header(name, v.clone());
        }
    }
    out.body(Body::from_stream(resp.bytes_stream()))
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}
