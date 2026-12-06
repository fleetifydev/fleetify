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
//!
//! The relay also answers the server's questions to the user
//! (`elicitation/create`): it declares the capability on the agent's
//! `initialize`, holds such a request back from the SSE stream, asks the user
//! with Fleet's question card and posts the answer to the server
//! (`services::mcp::elicitation`). Every agent gets them, whether or not it
//! supports elicitation itself.

use std::sync::OnceLock;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::routers::AppState;
use crate::services::mcp::{auth, elicitation, gateway, spawn_config, status};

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

/// How long a server's question waits for the user before the server is
/// told the user didn't answer.
const ELICIT_TIMEOUT: Duration = Duration::from_secs(600);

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
    State(st): State<AppState>,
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
    // The server learns it may ask the user things: the relay answers them.
    let body = if method == Method::POST {
        elicitation::with_elicitation_capability(&body)
            .map(Bytes::from)
            .unwrap_or(body)
    } else {
        body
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
    relay_response(
        resp,
        RelayCtx {
            st,
            sid,
            server,
            cfg,
            url,
            agent_headers: headers,
        },
    )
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

/// What answering a server's question needs: whose card to raise, and how
/// to reach the server again.
#[derive(Clone)]
struct RelayCtx {
    st: AppState,
    sid: String,
    server: String,
    cfg: Value,
    url: String,
    agent_headers: HeaderMap,
}

/// The server's answer for the agent: its status, the allowed headers, and
/// its body streamed through as it arrives. An SSE body goes through
/// [`intercept_elicitation`] on the way.
fn relay_response(resp: reqwest::Response, ctx: RelayCtx) -> Response {
    let mut out = axum::http::Response::builder().status(resp.status());
    for name in FORWARDED_RESPONSE_HEADERS {
        if let Some(v) = resp.headers().get(name) {
            out = out.header(name, v.clone());
        }
    }
    let is_sse = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            ct.trim_start()
                .to_ascii_lowercase()
                .starts_with("text/event-stream")
        });
    let body = if is_sse {
        Body::from_stream(intercept_elicitation(resp, ctx))
    } else {
        Body::from_stream(resp.bytes_stream())
    };
    out.body(body)
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

/// The server's SSE stream for the agent, event by event: an
/// `elicitation/create` request is held back (only its `id:` goes on, so the
/// agent's resume position stays right) and answered by a task of its own,
/// while every other event passes through unchanged and without waiting.
fn intercept_elicitation(
    resp: reqwest::Response,
    ctx: RelayCtx,
) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static {
    async_stream::stream! {
        let mut upstream = resp.bytes_stream();
        let mut splitter = elicitation::SseSplitter::new();
        while let Some(chunk) = upstream.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    yield Err(std::io::Error::other(e.without_url()));
                    return;
                }
            };
            for block in splitter.push(&chunk) {
                match elicitation::elicitation_request(&block) {
                    Some(req) => {
                        if let Some(id) = req.event_id.as_deref() {
                            yield Ok(Bytes::from(elicitation::id_only_event(id)));
                        }
                        tokio::spawn(answer_elicitation(ctx.clone(), req));
                    }
                    None => yield Ok(Bytes::from(block)),
                }
            }
        }
        let rest = splitter.finish();
        if !rest.is_empty() {
            yield Ok(Bytes::from(rest));
        }
    }
}

/// Ask the user the server's question with the session's question card and
/// post the answer to the server. No card can be raised (no chat turn open
/// for the session), or nobody answers within [`ELICIT_TIMEOUT`]: the
/// server hears `cancel`. A request Fleet can't show (not form mode):
/// `decline`. The answers themselves are never logged.
async fn answer_elicitation(ctx: RelayCtx, req: elicitation::ElicitRequest) {
    let result = match elicitation::plan_questions(&ctx.server, &req.params) {
        Err(why) => {
            tracing::info!(target: "mcp_gateway", server = %ctx.server, why, "declined a question Fleet can't show");
            json!({ "action": "decline" })
        }
        Ok((questions, plan)) => {
            let ask = {
                let guard = ctx.st.ask_registry.lock().await;
                guard.get(&ctx.sid).cloned()
            };
            match ask {
                None => json!({ "action": "cancel" }),
                Some(ask) => {
                    match tokio::time::timeout(
                        ELICIT_TIMEOUT,
                        ask(json!({ "questions": questions })),
                    )
                    .await
                    {
                        Ok(Ok(outcome)) => elicitation::result_for(&plan, &outcome),
                        _ => json!({ "action": "cancel" }),
                    }
                }
            }
        }
    };
    let reply = json!({ "jsonrpc": "2.0", "id": req.id, "result": result });
    let mut headers = HeaderMap::new();
    for name in ["mcp-session-id", "mcp-protocol-version"] {
        if let Some(v) = ctx.agent_headers.get(name) {
            headers.insert(HeaderName::from_static(name), v.clone());
        }
    }
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(
        header::ACCEPT,
        HeaderValue::from_static("application/json, text/event-stream"),
    );
    // The card may have been open for minutes.
    auth::ensure_fresh(&ctx.server).await;
    let body = Bytes::from(reply.to_string());
    match forward(
        &ctx.server,
        &ctx.cfg,
        &ctx.url,
        &Method::POST,
        &headers,
        &body,
    )
    .await
    {
        Ok(r) => {
            tracing::debug!(target: "mcp_gateway", server = %ctx.server, status = r.status().as_u16(), "answered a question")
        }
        Err(_) => {
            tracing::warn!(target: "mcp_gateway", server = %ctx.server, "couldn't send the answer to a question")
        }
    }
}
