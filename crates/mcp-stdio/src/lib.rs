//! What the Fleet MCP sidecars (`fleet-memory-mcp`, `fleet-dispatch-mcp`,
//! `fleet-reveng-mcp`, `fleet-browser-mcp`) share: the stdio JSON-RPC loop
//! ([`serve`], [`handle`]) and, for those that call the app's backend, where
//! it listens and the secret its internal routes take ([`Backend`]).
//!
//! Wire format: line-delimited JSON-RPC 2.0 on stdin/stdout. A sidecar gives
//! its name, version and tool list ([`Server`]) and one function that runs a
//! tool call by name; this crate answers `initialize`, `tools/list` and
//! `tools/call`, and refuses any other method.

use std::future::Future;

use reqwest::header::HeaderValue;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// A sidecar's MCP server, as `initialize` and `tools/list` describe it.
pub struct Server {
    /// `serverInfo.name`.
    pub name: &'static str,
    /// `serverInfo.version`: the sidecar's own `CARGO_PKG_VERSION`.
    pub version: &'static str,
    /// The tools `tools/list` returns.
    pub tools: fn() -> Value,
}

/// Answer requests from stdin on stdout until stdin ends. `call` runs a
/// tool by name with its arguments: `Ok` is the tool's result, sent as its
/// text, and `Err` a tool error.
pub async fn serve<F, Fut>(server: &Server, call: F) -> anyhow::Result<()>
where
    F: Fn(String, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    serve_on(
        server,
        BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
        call,
    )
    .await
}

/// [`serve`], reading `input` and writing `output`. A blank line or one
/// that isn't JSON is skipped; each reply is one line.
async fn serve_on<R, W, F, Fut>(
    server: &Server,
    mut input: R,
    mut output: W,
    call: F,
) -> anyhow::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
    F: Fn(String, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let mut line = String::new();
    loop {
        line.clear();
        let n = input.read_line(&mut line).await?;
        if n == 0 {
            break; // EOF
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(reply) = handle(server, msg, &call).await {
            let mut buf = serde_json::to_vec(&reply)?;
            buf.push(b'\n');
            output.write_all(&buf).await?;
            output.flush().await?;
        }
    }
    Ok(())
}

/// The reply to one JSON-RPC message, or `None` for a notification (no
/// `id`), which gets no reply.
pub async fn handle<F, Fut>(server: &Server, msg: Value, call: F) -> Option<Value>
where
    F: Fn(String, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let id = msg.get("id").cloned()?;
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = msg
        .get("params")
        .cloned()
        .unwrap_or(Value::Object(Default::default()));

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": server.name, "version": server.version }
            }
        })),
        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": (server.tools)() }
        })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or(Value::Object(Default::default()));
            Some(match call(name, args).await {
                Ok(v) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": v.to_string() }],
                        "isError": false
                    }
                }),
                Err(e) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": e }],
                        "isError": true
                    }
                }),
            })
        }
        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("method not handled: {method}") }
        })),
    }
}

/// The header the backend's internal routes read the secret from.
pub const SECRET_HEADER: &str = "X-Fleet-Internal";

/// Where the backend listens when `FLEETIFY_BACKEND_URL` is unset. The
/// backend always sets it for the sidecars it starts.
pub const DEFAULT_BACKEND_URL: &str = "http://127.0.0.1:8765";

/// `FLEETIFY_BACKEND_URL`, else [`DEFAULT_BACKEND_URL`].
pub fn backend_url_from_env() -> String {
    backend_url(|name| std::env::var(name).ok())
}

/// [`backend_url_from_env`], with `var` standing in for the environment.
fn backend_url(var: impl Fn(&str) -> Option<String>) -> String {
    var("FLEETIFY_BACKEND_URL").unwrap_or_else(|| DEFAULT_BACKEND_URL.to_string())
}

/// What a sidecar needs to call the backend's internal routes for its
/// session, from the environment the backend starts it with.
pub struct Backend {
    /// `FLEETIFY_BACKEND_URL`, else [`DEFAULT_BACKEND_URL`].
    pub url: String,
    /// `FLEETIFY_INTERNAL_SECRET`.
    pub secret: String,
    /// `FLEETIFY_SESSION_ID`: the session the sidecar was started for.
    pub session_id: String,
}

impl Backend {
    /// Fails, naming the variable, when the session id or the secret is
    /// missing.
    pub fn from_env() -> Result<Self, String> {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// [`Backend::from_env`], with `var` standing in for the environment.
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let session_id = var("FLEETIFY_SESSION_ID").ok_or("FLEETIFY_SESSION_ID env var missing")?;
        let secret =
            var("FLEETIFY_INTERNAL_SECRET").ok_or("FLEETIFY_INTERNAL_SECRET env var missing")?;
        let url = backend_url(var);
        Ok(Self {
            url,
            secret,
            session_id,
        })
    }

    /// The secret as a header value, marked sensitive so that no debug
    /// output shows it.
    pub fn secret_header(&self) -> Result<HeaderValue, String> {
        let mut value = HeaderValue::from_str(&self.secret)
            .map_err(|_| "FLEETIFY_INTERNAL_SECRET isn't a valid header value".to_string())?;
        value.set_sensitive(true);
        Ok(value)
    }
}

#[cfg(test)]
mod tests;
