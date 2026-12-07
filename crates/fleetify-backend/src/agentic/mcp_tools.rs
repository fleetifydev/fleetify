//! The user's MCP servers as tools for API agents.
//!
//! CLI agents get the user's MCP servers in their own config. An API agent
//! (the agentic loop over an HTTP model) has no MCP client of its own, so the
//! loop is one: at its first turn a session connects to each remote server in
//! its spawn map (`build_session_map`), which reaches the server through the
//! MCP gateway, so credentials, refresh and the server's questions to the user
//! work as they do for every other agent. Each server tool is offered to the
//! model as `mcp__<server>__<tool>`; a call goes to that server's
//! `tools/call`.
//!
//! Only remote (`http`) servers are connected for now; stdio servers are left
//! to the CLI agents.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE};
use serde_json::{json, Value};

use super::catalog::Tool;
use crate::services::mcp::elicitation::SseSplitter;

/// The prefix of every MCP tool's name the model sees.
const PREFIX: &str = "mcp__";
/// The longest tool name providers accept.
const NAME_MAX: usize = 64;
/// The longest tool description passed on.
const DESCRIPTION_MAX: usize = 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const CALL_TIMEOUT: Duration = Duration::from_secs(300);
const PROTOCOL_VERSION: &str = "2025-06-18";

tokio::task_local! {
    /// The running turn's MCP tools, for the executor.
    static TOOLSET: Arc<McpToolset>;
}

/// Whether `name` is an MCP tool's name.
pub fn is_mcp_tool(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// Run `fut` (the agentic loop) with `set` as the turn's MCP tools.
pub async fn scope<F: std::future::Future>(set: Arc<McpToolset>, fut: F) -> F::Output {
    TOOLSET.scope(set, fut).await
}

/// Call the MCP tool `name` of the running turn with `input`. The text is
/// the tool's result; an error result is an `Err` with its text.
pub async fn call(name: &str, input: &Value) -> Result<String> {
    let set = TOOLSET
        .try_with(Arc::clone)
        .map_err(|_| anyhow!("no MCP servers are connected for this turn"))?;
    set.call(name, input).await
}

/// A session's MCP tools: the ones offered to the model, and which server
/// and tool each name stands for.
#[derive(Default)]
pub struct McpToolset {
    tools: Vec<Tool>,
    routes: HashMap<String, Route>,
}

struct Route {
    client: Arc<McpClient>,
    server: String,
    tool: String,
}

/// Whether the running turn's MCP tool `name` is one the user set to run
/// without asking (`autoApprove` on its server).
pub fn auto_approved(name: &str) -> bool {
    TOOLSET
        .try_with(|set| {
            set.routes
                .get(name)
                .is_some_and(|r| crate::services::mcp::options::auto_approves(&r.server, &r.tool))
        })
        .unwrap_or(false)
}

impl McpToolset {
    /// The tools to add to the model's catalog.
    pub fn tools(&self) -> &[Tool] {
        &self.tools
    }

    /// Connect to the session's remote MCP servers and list their tools. A
    /// server that can't be reached is left out (logged), never failing the
    /// turn.
    pub async fn discover(session_id: &str) -> Self {
        let map = crate::services::mcp_dispatch::build_session_map(session_id, false, None);
        let servers: Vec<(String, Value)> = map
            .into_iter()
            .filter(|(name, cfg)| {
                cfg.get("type").and_then(Value::as_str) == Some("http")
                    && cfg.get("builtin").and_then(Value::as_bool) != Some(true)
                    && !name.starts_with("fleet_")
            })
            .collect();
        let connected =
            futures_util::future::join_all(servers.into_iter().map(|(name, cfg)| async move {
                let result = connect(&cfg).await;
                (name, result)
            }))
            .await;
        let mut set = Self::default();
        let mut taken: HashSet<String> = HashSet::new();
        for (server, result) in connected {
            let (client, tools) = match result {
                Ok(ok) => ok,
                Err(e) => {
                    tracing::warn!(target: "agentic.mcp", %server, error = %e, "left out an MCP server");
                    continue;
                }
            };
            for t in tools {
                let Some(tool) = t.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let name = unique_name(&server, tool, &taken);
                taken.insert(name.clone());
                let description: String = t
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .chars()
                    .take(DESCRIPTION_MAX)
                    .collect();
                let parameters = t
                    .get("inputSchema")
                    .filter(|s| s.is_object())
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
                set.tools.push(Tool {
                    name: intern(&name),
                    description: intern(&format!("[{server}] {description}")),
                    parameters,
                });
                set.routes.insert(
                    name,
                    Route {
                        client: Arc::clone(&client),
                        server: server.clone(),
                        tool: tool.to_string(),
                    },
                );
            }
        }
        set
    }

    async fn call(&self, name: &str, input: &Value) -> Result<String> {
        let route = self
            .routes
            .get(name)
            .ok_or_else(|| anyhow!("unknown MCP tool `{name}`"))?;
        let result = route
            .client
            .request(
                "tools/call",
                json!({ "name": route.tool, "arguments": input }),
                CALL_TIMEOUT,
            )
            .await?;
        let text = result_text(&result);
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            bail!("{text}");
        }
        Ok(text)
    }
}

/// `mcp__<server>__<tool>` made safe for every provider
/// (`[A-Za-z0-9_-]`, at most 64 characters) and unlike any name in `taken`.
fn unique_name(server: &str, tool: &str, taken: &HashSet<String>) -> String {
    let clean: String = format!("{PREFIX}{server}__{tool}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let base: String = clean.chars().take(NAME_MAX).collect();
    if !taken.contains(&base) {
        return base;
    }
    (2..)
        .map(|n| {
            let suffix = format!("_{n}");
            let keep = NAME_MAX - suffix.len();
            format!("{}{suffix}", base.chars().take(keep).collect::<String>())
        })
        .find(|candidate| !taken.contains(candidate))
        .expect("an unused suffix exists")
}

/// A `&'static str` for a tool's name or description. The catalog's `Tool`
/// holds static strings; each distinct one is kept once, so repeated turns
/// don't grow memory.
fn intern(s: &str) -> &'static str {
    static SEEN: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(&kept) = seen.get(s) {
        return kept;
    }
    let kept: &'static str = Box::leak(s.to_owned().into_boxed_str());
    seen.insert(kept);
    kept
}

/// A tool result's content as text for the model.
fn result_text(result: &Value) -> String {
    let parts: Vec<String> = result
        .get("content")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| match item.get("type").and_then(Value::as_str) {
                    Some("text") => item
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    Some("resource") => item
                        .pointer("/resource/text")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            format!(
                                "[resource {}]",
                                item.pointer("/resource/uri")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                            )
                        }),
                    Some("resource_link") => format!(
                        "[link {}]",
                        item.get("uri").and_then(Value::as_str).unwrap_or("")
                    ),
                    Some(other) => format!(
                        "[{other} {}]",
                        item.get("mimeType").and_then(Value::as_str).unwrap_or("")
                    ),
                    None => String::new(),
                })
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if parts.is_empty() {
        if let Some(structured) = result.get("structuredContent") {
            return serde_json::to_string_pretty(structured).unwrap_or_default();
        }
    }
    parts.join("\n")
}

/// Connect to one remote server: initialize, then list every tool.
async fn connect(cfg: &Value) -> Result<(Arc<McpClient>, Vec<Value>)> {
    let url = cfg
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("no url"))?
        .to_string();
    let mut headers = HeaderMap::new();
    if let Some(own) = cfg.get("headers").and_then(Value::as_object) {
        for (k, v) in own {
            if let (Ok(name), Some(Ok(value))) = (
                HeaderName::from_bytes(k.as_bytes()),
                v.as_str().map(HeaderValue::from_str),
            ) {
                headers.insert(name, value);
            }
        }
    }
    let client = Arc::new(McpClient {
        url,
        headers,
        session: Mutex::new(None),
        protocol: Mutex::new(None),
        next_id: AtomicU64::new(1),
    });
    let init = client
        .request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "fleetify-api-agent", "version": env!("CARGO_PKG_VERSION") },
            }),
            CONNECT_TIMEOUT,
        )
        .await?;
    if let Some(v) = init.get("protocolVersion").and_then(Value::as_str) {
        *client.protocol.lock().unwrap_or_else(|p| p.into_inner()) = Some(v.to_string());
    }
    client.notify("notifications/initialized").await;
    let mut tools = Vec::new();
    let mut cursor: Option<String> = None;
    // A server that pages forever stops at 20 pages.
    for _ in 0..20 {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        let page = client
            .request("tools/list", params, CONNECT_TIMEOUT)
            .await?;
        if let Some(list) = page.get("tools").and_then(Value::as_array) {
            tools.extend(list.iter().cloned());
        }
        cursor = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    Ok((client, tools))
}

/// A Streamable-HTTP MCP client for one server session.
struct McpClient {
    url: String,
    headers: HeaderMap,
    /// The server's `Mcp-Session-Id`, once it gave one.
    session: Mutex<Option<HeaderValue>>,
    /// The protocol version `initialize` settled on.
    protocol: Mutex<Option<String>>,
    next_id: AtomicU64,
}

fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        fleetify_core::tls::credential_client_builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .expect("a client with prebuilt TLS settings builds")
    })
}

impl McpClient {
    fn builder(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut req = http()
            .post(&self.url)
            .headers(self.headers.clone())
            .header(ACCEPT, "application/json, text/event-stream")
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string());
        if let Some(session) = self
            .session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            req = req.header("mcp-session-id", session);
        }
        if let Some(version) = self
            .protocol
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            req = req.header("mcp-protocol-version", version);
        }
        req
    }

    /// One request; its `result`, or the server's error.
    async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let resp = self
            .builder(&body)
            .timeout(timeout)
            .send()
            .await
            .map_err(|e| anyhow!("{method}: {}", e.without_url()))?;
        if let Some(session) = resp.headers().get("mcp-session-id") {
            *self.session.lock().unwrap_or_else(|p| p.into_inner()) = Some(session.clone());
        }
        let status = resp.status();
        if !status.is_success() {
            let text: String = resp
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(300)
                .collect();
            bail!("{method} answered HTTP {}: {text}", status.as_u16());
        }
        let is_sse = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/event-stream"));
        let message = if is_sse {
            read_sse_response(resp, id).await?
        } else {
            resp.json::<Value>()
                .await
                .map_err(|e| anyhow!("{method}: unreadable answer: {e}"))?
        };
        if let Some(err) = message.get("error") {
            bail!(
                "{method}: {}",
                err.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
            );
        }
        Ok(message.get("result").cloned().unwrap_or(Value::Null))
    }

    /// A notification: no answer awaited, failures ignored.
    async fn notify(&self, method: &str) {
        let body = json!({ "jsonrpc": "2.0", "method": method });
        let _ = self.builder(&body).timeout(CONNECT_TIMEOUT).send().await;
    }
}

/// Read an SSE answer until the message answering request `id` arrives.
async fn read_sse_response(resp: reqwest::Response, id: u64) -> Result<Value> {
    let mut stream = resp.bytes_stream();
    let mut splitter = SseSplitter::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| anyhow!("the answer broke off: {}", e.without_url()))?;
        for block in splitter.push(&chunk) {
            if let Some(message) = sse_message(&block) {
                if message.get("id").and_then(Value::as_u64) == Some(id)
                    && (message.get("result").is_some() || message.get("error").is_some())
                {
                    return Ok(message);
                }
            }
        }
    }
    bail!("the server closed the stream without an answer")
}

/// The JSON-RPC message an SSE event carries, if any.
fn sse_message(block: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(block).ok()?;
    let data: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter_map(|l| l.strip_prefix("data:"))
        .map(|d| d.strip_prefix(' ').unwrap_or(d))
        .collect();
    if data.is_empty() {
        return None;
    }
    serde_json::from_str(&data.join("\n")).ok()
}
