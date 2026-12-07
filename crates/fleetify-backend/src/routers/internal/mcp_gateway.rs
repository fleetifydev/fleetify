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

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::routers::AppState;
use crate::services::mcp::{bridge, elicitation, gateway, status};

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
    // The older transports go through a bridge per agent session.
    if cfg.get("type").and_then(Value::as_str) != Some("http") {
        return bridge_relay(st, sid, server, cfg, method, headers, body).await;
    }
    // The server learns it may ask the user things: the relay answers them.
    let body = if method == Method::POST {
        elicitation::with_elicitation_capability(&body)
            .map(Bytes::from)
            .unwrap_or(body)
    } else {
        body
    };

    let cred = gateway::credential_cfg(&server, &cfg).await;
    let mut resp = match forward(&server, &cred, &url, &method, &headers, &body).await {
        Ok(r) => r,
        Err(refusal) => return *refusal,
    };
    if resp.status() == StatusCode::UNAUTHORIZED {
        // One refresh and one retry, never more: a token the server still
        // refuses after a refresh needs the user to sign in again.
        let refreshed = gateway::refresh_after_401(&server, &cfg).await;
        if refreshed {
            let cred = gateway::credential_cfg(&server, &cfg).await;
            resp = match forward(&server, &cred, &url, &method, &headers, &body).await {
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
            return (StatusCode::FORBIDDEN, gateway::sign_in_hint(&server, &cfg)).into_response();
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

/// Send the agent's request to the server. `cred` is the server's config
/// with its current credential in `headers` ([`gateway::credential_cfg`]).
/// The error is the response to give the agent (boxed: a `Response` is
/// large).
async fn forward(
    server: &str,
    cred: &Value,
    url: &str,
    method: &Method,
    incoming: &HeaderMap,
    body: &Bytes,
) -> Result<reqwest::Response, Box<Response>> {
    let headers = upstream_headers(incoming, cred)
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
    let result = elicitation_result(&ctx.st, &ctx.sid, &ctx.server, &req.params).await;
    post_elicitation_answer(&ctx, req.id, result).await;
}

/// The answer to a server's `elicitation/create` with `params`, from the
/// session's question card: `decline` for a request Fleet can't show,
/// `cancel` when no card can be raised or nobody answers in time. The answers
/// themselves are never logged.
async fn elicitation_result(st: &AppState, sid: &str, server: &str, params: &Value) -> Value {
    match elicitation::plan_questions(server, params) {
        Err(why) => {
            tracing::info!(target: "mcp_gateway", server = %server, why, "declined a question Fleet can't show");
            json!({ "action": "decline" })
        }
        Ok((questions, plan)) => {
            let ask = {
                let guard = st.ask_registry.lock().await;
                guard.get(sid).cloned()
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
    }
}

/// Post the answer `result` to the server's request `id` (Streamable HTTP).
async fn post_elicitation_answer(ctx: &RelayCtx, id: Value, result: Value) {
    let reply = json!({ "jsonrpc": "2.0", "id": id, "result": result });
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
    // The card may have been open for minutes: take the credential now.
    let cred = gateway::credential_cfg(&ctx.server, &ctx.cfg).await;
    let body = Bytes::from(reply.to_string());
    match forward(&ctx.server, &cred, &ctx.url, &Method::POST, &headers, &body).await {
        Ok(r) => {
            tracing::debug!(target: "mcp_gateway", server = %ctx.server, status = r.status().as_u16(), "answered a question")
        }
        Err(_) => {
            tracing::warn!(target: "mcp_gateway", server = %ctx.server, "couldn't send the answer to a question")
        }
    }
}

/// How long the gateway waits for a bridged server to answer a request.
const BRIDGE_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

/// The gateway for an `sse` or `ws` server: the agent's Streamable-HTTP
/// requests go through the session's [`bridge::Bridge`]; its `initialize`
/// opens one, `DELETE` closes it, and `GET` streams the server's own
/// messages.
async fn bridge_relay(
    st: AppState,
    sid: String,
    server: String,
    cfg: Value,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let session = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    match method {
        Method::DELETE => {
            if let Some(id) = session.as_deref() {
                bridge::remove(id);
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Method::GET => {
            let Some(b) = session.as_deref().and_then(bridge::get) else {
                return (StatusCode::NOT_FOUND, "no such session").into_response();
            };
            let mut rx = b.subscribe();
            let stream = async_stream::stream! {
                loop {
                    match rx.recv().await {
                        Ok(msg) => yield Ok::<Bytes, std::io::Error>(Bytes::from(format!("data: {msg}\n\n"))),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
            };
            axum::http::Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .header(header::CACHE_CONTROL, "no-cache")
                .body(Body::from_stream(stream))
                .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
        }
        _ => {
            let Ok(mut msg) = serde_json::from_slice::<Value>(&body) else {
                return (StatusCode::BAD_REQUEST, "invalid json-rpc body").into_response();
            };
            if !msg.is_object() {
                return (StatusCode::BAD_REQUEST, "one JSON-RPC message per request")
                    .into_response();
            }
            let is_init = msg.get("method").and_then(Value::as_str) == Some("initialize");
            let (bridge_id, b) = match (session, is_init) {
                (Some(id), false) => match bridge::get(&id) {
                    Some(b) => (id, b),
                    None => {
                        return (StatusCode::NOT_FOUND, "no such session").into_response();
                    }
                },
                _ => {
                    // Opening: the server learns it may ask the user things.
                    if let Some(with_cap) = elicitation::with_elicitation_capability(&body) {
                        if let Ok(v) = serde_json::from_slice(&with_cap) {
                            msg = v;
                        }
                    }
                    let hook_st = st.clone();
                    let hook_sid = sid.clone();
                    let hook_server = server.clone();
                    let hook: bridge::RequestHook = Arc::new(move |req: Value| {
                        let st = hook_st.clone();
                        let sid = hook_sid.clone();
                        let server = hook_server.clone();
                        Box::pin(async move {
                            if req.get("method").and_then(Value::as_str)
                                != Some("elicitation/create")
                            {
                                return None;
                            }
                            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
                            Some(elicitation_result(&st, &sid, &server, &params).await)
                        })
                    });
                    match bridge::open(&server, &cfg, hook).await {
                        Ok(opened) => opened,
                        Err(e) => {
                            tracing::warn!(target: "mcp_gateway", %server, error = %e, "couldn't open a bridge");
                            return (StatusCode::BAD_GATEWAY, format!("{server}: {e}"))
                                .into_response();
                        }
                    }
                }
            };
            if msg.get("id").is_some() && msg.get("method").is_some() {
                match b.request(&msg, BRIDGE_REQUEST_TIMEOUT).await {
                    Ok(answer) => (
                        [(HeaderName::from_static("mcp-session-id"), bridge_id)],
                        axum::Json(answer),
                    )
                        .into_response(),
                    Err(e) => (StatusCode::BAD_GATEWAY, format!("{server}: {e}")).into_response(),
                }
            } else {
                match b.send(&msg).await {
                    Ok(()) => StatusCode::ACCEPTED.into_response(),
                    Err(e) => (StatusCode::BAD_GATEWAY, format!("{server}: {e}")).into_response(),
                }
            }
        }
    }
}
