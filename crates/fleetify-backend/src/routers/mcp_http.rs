//! One JSON-RPC dispatcher for Fleetify's in-process MCP servers that agents
//! reach over Streamable HTTP (`fleet_permission`, the per-attachment
//! `server_*` endpoints).
//!
//! A route checks its own auth, then hands the raw body to [`handle_post`]
//! (or answers a GET with [`handle_get`]). The dispatcher knows the protocol;
//! the [`McpServer`] it is given knows the tools.

use axum::http::{HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

/// The protocol version we answer with when `initialize` names none.
const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";

/// One tool call's outcome: the text of its single content block, and
/// whether the client should read it as an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolResult {
    pub text: String,
    pub is_error: bool,
}

impl McpToolResult {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
        }
    }
}

/// An MCP server the dispatcher can serve: a name, a tool list, and a way to
/// call one tool. The caller has already authenticated the request.
#[async_trait::async_trait]
pub trait McpServer: Send + Sync {
    /// Reported as `serverInfo.name` and in the `mcp-session-id` header.
    fn name(&self) -> &str;
    /// The tool definitions (`name`, `description`, `inputSchema`).
    async fn list_tools(&self) -> Vec<Value>;
    /// Run one tool. Unknown names are the server's to answer.
    async fn call_tool(&self, name: &str, args: Value) -> McpToolResult;
}

/// One JSON-RPC message → its reply, or `None` for a notification (no `id`).
async fn dispatch(server: &dyn McpServer, msg: &Value) -> Option<Value> {
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = msg.get("id").cloned()?; // notifications get no response
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    let reply = match method {
        "initialize" => json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "protocolVersion": params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or(DEFAULT_PROTOCOL_VERSION),
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": server.name(), "version": env!("CARGO_PKG_VERSION") }
            }
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0", "id": id,
            "result": { "tools": server.list_tools().await }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let result = server.call_tool(name, args).await;
            json!({ "jsonrpc": "2.0", "id": id, "result": {
                "content": [{ "type": "text", "text": result.text }],
                "isError": result.is_error
            }})
        }
        other => json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": -32601, "message": format!("method not handled: {other}") }
        }),
    };
    Some(reply)
}

/// The POST half of a Streamable-HTTP MCP server: one JSON-RPC message or a
/// batch. A batch is answered in order; a body of notifications only gets
/// 202; a body that isn't JSON gets 400.
pub async fn handle_post(body: &[u8], server: &dyn McpServer) -> Response {
    let Ok(parsed) = serde_json::from_slice::<Value>(body) else {
        return (StatusCode::BAD_REQUEST, "invalid json-rpc body").into_response();
    };
    let is_batch = parsed.is_array();
    let msgs = match parsed {
        Value::Array(items) => items,
        other => vec![other],
    };
    let mut replies = Vec::new();
    for m in &msgs {
        if let Some(r) = dispatch(server, m).await {
            replies.push(r);
        }
    }
    if replies.is_empty() {
        return StatusCode::ACCEPTED.into_response(); // notifications only
    }
    let payload = if is_batch {
        Value::Array(replies)
    } else {
        replies.into_iter().next().unwrap_or(Value::Null)
    };
    let mut resp = Json(payload).into_response();
    if let Ok(v) = HeaderValue::from_str(server.name()) {
        resp.headers_mut().insert("mcp-session-id", v);
    }
    resp
}

/// The GET half: the optional server→client SSE channel. We never push, so it
/// stays open with keep-alives; every reply travels on a POST response.
pub fn handle_get() -> Response {
    let stream = futures_util::stream::pending::<Result<Event, std::convert::Infallible>>();
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}
