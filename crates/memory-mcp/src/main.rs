//! `fleet-memory-mcp` — stdio MCP server that exposes `remember` and
//! `recall` tools to a Claude / Gemini / Codex session. The session
//! reaches Fleet's session_memory store through the embedded backend's
//! loopback memory route, `/api/internal/memory`.
//!
//! Faithful subset of `services/memory_mcp.py`.
//!
//! Wire format: line-delimited JSON-RPC 2.0 on stdin/stdout. Session
//! context and the loopback secret come from env (set by the backend's
//! `mcp_dispatch::builtin_mcp_config` at spawn):
//!
//!   FLEETIFY_SESSION_ID       — the session this MCP belongs to: the
//!                                tools read and write its memory, which
//!                                every session on its project recalls
//!   FLEETIFY_INTERNAL_SECRET  — loopback secret shared with the
//!                                in-process backend, sent as
//!                                `X-Fleet-Internal`
//!   FLEETIFY_BACKEND_URL      — defaults to http://127.0.0.1:8765
//!
//! Not `/api/sessions/{id}/memory`, the window's route: that one needs the
//! backend's per-run API token, which only the window holds.
//!
//! Tools:
//!   remember(title: string, content: string, kind?: string)
//!   recall(query?: string, limit?: number)

// Agent CLIs start this server with its standard streams piped, and not all of
// them stop Windows from opening a console window for a console program. A
// GUI-subsystem program gets no console, and this one needs none: it uses only
// the standard streams it inherits (Rust reads a missing one as end of input
// and drops what is written to it).
#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::Result;
use mcp_stdio::{Backend, Server, SECRET_HEADER};
use serde_json::{json, Value};

const SERVER: Server = Server {
    name: "fleet-memory-mcp",
    version: env!("CARGO_PKG_VERSION"),
    tools: tools_list,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    mcp_stdio::serve(&SERVER, call).await
}

/// The reply to one JSON-RPC message (`mcp_stdio::handle`).
#[cfg(test)]
async fn handle(msg: Value) -> Option<Value> {
    mcp_stdio::handle(&SERVER, msg, call).await
}

/// Run the tool `name`.
async fn call(name: String, args: Value) -> Result<Value, String> {
    match name.as_str() {
        "remember" => remember(args).await,
        "recall" => recall(args).await,
        other => Err(format!("unknown tool: {other}")),
    }
}

fn tools_list() -> Value {
    json!([
        {
            "name": "remember",
            "description": "Save a curated note / decision / learning to Fleet's long-term memory for this project. Survives across sessions for the same project_path so a fresh agent inherits prior context.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title":   { "type": "string", "description": "Short one-sentence title (≤ 12 words)." },
                    "content": { "type": "string", "description": "1-3 sentence detail." },
                    "kind":    { "type": "string", "enum": ["decision", "learning", "gotcha", "plan", "note"], "default": "note" }
                },
                "required": ["title", "content"]
            }
        },
        {
            "name": "recall",
            "description": "Search Fleet's memory for items relevant to a query. Returns up to `limit` items ordered by recency.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Free-text search." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10 }
                }
            }
        }
    ])
}

/// The client for calls to the backend: never through a proxy, which would
/// see the internal secret (`fleetify_core::loopback`).
fn backend_client() -> Result<reqwest::Client, String> {
    fleetify_core::loopback::http_client_builder()
        .build()
        .map_err(|e| format!("HTTP client: {e}"))
}

/// How many notes `recall` returns unless asked for another number, and the
/// most it returns.
const RECALL_DEFAULT_LIMIT: i64 = 10;
const RECALL_MAX_LIMIT: i64 = 50;

/// The backend's memory route for the sidecars.
fn memory_url(backend: &Backend) -> String {
    format!("{}/api/internal/memory", backend.url)
}

fn str_arg<'a>(args: &'a Value, name: &str) -> &'a str {
    args.get(name).and_then(|v| v.as_str()).unwrap_or("")
}

/// `remember`'s request: `POST /api/internal/memory`, with the secret, the
/// caller's session id and the note.
fn remember_request(
    client: &reqwest::Client,
    backend: &Backend,
    args: &Value,
) -> Result<reqwest::Request, String> {
    let title = str_arg(args, "title");
    let content = str_arg(args, "content");
    let kind = args.get("kind").and_then(|v| v.as_str()).unwrap_or("note");
    if title.is_empty() || content.is_empty() {
        return Err("title and content are required".into());
    }
    client
        .post(memory_url(backend))
        .header(SECRET_HEADER, backend.secret_header()?)
        .json(&json!({
            "caller_session_id": backend.session_id,
            "title": title,
            "content": content,
            "kind": kind,
        }))
        .build()
        .map_err(|e| format!("building the remember request failed: {e}"))
}

/// `recall`'s arguments: the query, lowercased and empty when there is none,
/// and how many notes to return, held to 1..=[`RECALL_MAX_LIMIT`].
fn recall_args(args: &Value) -> (String, usize) {
    let query = str_arg(args, "query").to_lowercase();
    let limit = args
        .get("limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(RECALL_DEFAULT_LIMIT)
        .clamp(1, RECALL_MAX_LIMIT);
    (query, limit as usize)
}

/// `recall`'s request: `GET /api/internal/memory`, with the secret and the
/// caller's session id, for the newest `limit` notes, or without a `limit`
/// for as many as the backend returns.
fn recall_request(
    client: &reqwest::Client,
    backend: &Backend,
    limit: Option<usize>,
) -> Result<reqwest::Request, String> {
    let mut query = vec![("caller_session_id", backend.session_id.clone())];
    if let Some(limit) = limit {
        query.push(("limit", limit.to_string()));
    }
    client
        .get(memory_url(backend))
        .header(SECRET_HEADER, backend.secret_header()?)
        .query(&query)
        .build()
        .map_err(|e| format!("building the recall request failed: {e}"))
}

/// The notes in `body` that mention `query` in their title, content or
/// kind, ignoring case: the first `limit` of them, which are the newest, as
/// the backend lists notes newest first. The backend's memory route can't
/// search, so the sidecar filters.
fn matching_notes(body: Value, query: &str, limit: usize) -> Value {
    let Some(notes) = body.as_array() else {
        return body;
    };
    let matching: Vec<Value> = notes
        .iter()
        .filter(|note| {
            let hay = format!(
                "{}\n{}\n{}",
                note.get("title").and_then(|x| x.as_str()).unwrap_or(""),
                note.get("content").and_then(|x| x.as_str()).unwrap_or(""),
                note.get("kind").and_then(|x| x.as_str()).unwrap_or("")
            )
            .to_lowercase();
            hay.contains(query)
        })
        .take(limit)
        .cloned()
        .collect();
    Value::Array(matching)
}

/// Send `request` to the backend. A status other than 2xx is an error that
/// carries the backend's message.
async fn send(
    client: &reqwest::Client,
    request: reqwest::Request,
) -> Result<reqwest::Response, String> {
    let what = format!("{} {}", request.method(), request.url().path());
    let response = client
        .execute(request)
        .await
        .map_err(|e| format!("{what} failed: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "{what} returned {}: {}",
            status.as_u16(),
            body.trim()
        ));
    }
    Ok(response)
}

async fn remember(args: Value) -> Result<Value, String> {
    let backend = Backend::from_env()?;
    let client = backend_client()?;
    let request = remember_request(&client, &backend, &args)?;
    send(&client, request).await?;
    let title = str_arg(&args, "title");
    let kind = args.get("kind").and_then(|v| v.as_str()).unwrap_or("note");
    Ok(json!({ "ok": true, "kind": kind, "title": title }))
}

async fn recall(args: Value) -> Result<Value, String> {
    let backend = Backend::from_env()?;
    let (query, limit) = recall_args(&args);
    let client = backend_client()?;
    // Without a query the backend picks the newest `limit` notes. With one,
    // the filter needs every note the backend returns, not only the newest
    // `limit`, and keeps the newest `limit` matches itself.
    let fetch = query.is_empty().then_some(limit);
    let request = recall_request(&client, &backend, fetch)?;
    let body: Value = send(&client, request)
        .await?
        .json()
        .await
        .map_err(|e| format!("decode failed: {e}"))?;
    if query.is_empty() {
        return Ok(body);
    }
    Ok(matching_notes(body, &query, limit))
}

#[cfg(test)]
mod tests;
