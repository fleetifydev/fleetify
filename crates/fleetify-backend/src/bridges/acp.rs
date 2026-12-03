//! Agent Client Protocol (ACP) client over stdio.
//!
//! Faithful port of `services/acp_client.py`. JSON-RPC 2.0 transport
//! agnostic of which ACP agent is on the other end — used by the
//! Gemini bridge and reusable for any future ACP agent.
//!
//! Wire shape (line-delimited JSON):
//!
//! ```text
//! → {"jsonrpc":"2.0","id":1,"method":"initialize","params":{...}}
//! ← {"jsonrpc":"2.0","id":1,"result":{...}}
//!
//! → {"jsonrpc":"2.0","method":"session/cancel","params":{...}}        (no reply)
//!
//! ← {"jsonrpc":"2.0","id":2,"method":"session/request_permission",…}  (agent → us)
//! → {"jsonrpc":"2.0","id":2,"result":{...}}
//!
//! ← {"jsonrpc":"2.0","method":"session/update","params":{...}}        (no reply)
//! ```
//!
//! Spec: https://agentclientprotocol.com/protocol

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc,
};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{oneshot, Mutex};

type PendingMap = HashMap<i64, oneshot::Sender<Result<Value>>>;

/// Handler signature for inbound agent-initiated requests
/// (session/request_permission, fs/read_text_file, fs/write_text_file).
/// Must return a JSON-RPC `result` value.
pub type RequestHandler = Arc<
    dyn Fn(Value) -> Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send>> + Send + Sync,
>;

/// Handler signature for inbound agent-initiated notifications
/// (session/update etc.). Errors are logged but do not propagate.
pub type NotificationHandler =
    Arc<dyn Fn(Value) -> Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync>;

/// Start an ACP agent process whose lifetime is tied to the returned handle.
///
/// A bridge keeps the `Child` next to its [`AcpClient`], and the chat router
/// builds a fresh bridge for every turn. Dropping a plain `Child` leaves the
/// process running, so each turn used to leave one idle agent (plus the MCP
/// servers it started) behind until the app quit. Every bridge spawns through
/// here so that dropping the handle, on any path, stops the agent.
pub(crate) fn spawn_agent(
    cmd: &mut tokio::process::Command,
) -> std::io::Result<tokio::process::Child> {
    cmd.kill_on_drop(true).spawn()
}

/// The file an ACP agent's `fs/read_text_file` or `fs/write_text_file`
/// names, resolved and refused unless it lies inside the project. The check
/// was a string prefix test, so `<project>/../x` and `<project>-other/x`
/// passed; this compares canonical paths by component (through symlinks,
/// and through the deepest existing ancestor for a file not yet written).
/// Without a project folder there is no root to hold the agent to, so every
/// request is refused ([`fs_capabilities`] doesn't offer them then).
pub(crate) fn resolve_in_project(project: &str, path: &str) -> anyhow::Result<std::path::PathBuf> {
    if project.is_empty() {
        return Err(anyhow::anyhow!(
            "this session has no project folder, so file requests are off: {path}"
        ));
    }
    crate::agentic::Workspace::new(project)?
        .resolve(path)
        .map_err(|_| anyhow::anyhow!("path outside project: {path}"))
}

/// The `clientCapabilities` a bridge offers an ACP agent: the file system
/// (`fs/read_text_file`, `fs/write_text_file`, served inside `project`)
/// only when the session has a project folder. Without one the agent uses
/// its own file tools, under its own permission checks.
pub(crate) fn fs_capabilities(project: &str) -> Value {
    let on = !project.is_empty();
    json!({ "fs": { "readTextFile": on, "writeTextFile": on } })
}

#[derive(Default)]
struct Handlers {
    permission: Option<RequestHandler>,
    fs_read: Option<RequestHandler>,
    fs_write: Option<RequestHandler>,
    session_update: Option<NotificationHandler>,
    /// `session/update` notifications that arrived BEFORE `session_update` was
    /// set (during cold_start, before the per-turn handler is wired). Replayed
    /// when `on_session_update` registers, so an ACP agent's initial
    /// `available_commands_update` (pushed right after `session/new`) isn't
    /// dropped — without this the agent's slash commands never reach the UI.
    session_update_pending: Vec<Value>,
    /// Handlers for arbitrary inbound *requests* keyed by method name —
    /// used for agent-specific extension methods (e.g. Cursor's blocking
    /// `cursor/ask_question` / `cursor/create_plan`). Consulted only after
    /// the built-in `session/request_permission` + `fs/*` arms miss.
    generic: HashMap<String, RequestHandler>,
    /// Same, for arbitrary inbound *notifications* (e.g. Cursor's
    /// `cursor/update_todos`). Consulted after `session/update` misses.
    generic_notify: HashMap<String, NotificationHandler>,
}

/// Pipe writer abstraction — any `AsyncWrite + Unpin + Send`.
type DynWriter = Pin<Box<dyn tokio::io::AsyncWrite + Send + Unpin>>;
/// Pipe reader abstraction — any `AsyncBufRead + Unpin + Send`.
type DynReader = Pin<Box<dyn tokio::io::AsyncBufRead + Send + Unpin>>;

pub struct AcpClient {
    writer: Arc<Mutex<Option<DynWriter>>>,
    pending: Arc<Mutex<PendingMap>>,
    handlers: Arc<Mutex<Handlers>>,
    next_id: AtomicI64,
    read_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Default for AcpClient {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AcpClient {
    /// The read loop holds a clone of the agent's stdin writer. Left running
    /// after the client is gone, it keeps that stdin open, so an agent that
    /// outlives its bridge never sees EOF.
    fn drop(&mut self) {
        if let Some(task) = self.read_task.get_mut().take() {
            task.abort();
        }
    }
}

impl AcpClient {
    pub fn new() -> Self {
        Self {
            writer: Arc::new(Mutex::new(None)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            handlers: Arc::new(Mutex::new(Handlers::default())),
            next_id: AtomicI64::new(1),
            read_task: Mutex::new(None),
        }
    }

    /// Bind the client to an already-spawned subprocess's pipes and
    /// start the read loop. Errors if called twice.
    pub async fn attach<R, W>(&self, reader: R, writer: W) -> Result<()>
    where
        R: tokio::io::AsyncRead + Send + Unpin + 'static,
        W: tokio::io::AsyncWrite + Send + Unpin + 'static,
    {
        {
            let mut task = self.read_task.lock().await;
            if task.as_ref().is_some_and(|h| !h.is_finished()) {
                return Err(anyhow!("AcpClient already attached"));
            }
            let dyn_w: DynWriter = Box::pin(writer);
            *self.writer.lock().await = Some(dyn_w);

            let dyn_r: DynReader = Box::pin(BufReader::new(reader));
            let pending = self.pending.clone();
            let handlers = self.handlers.clone();
            let writer_ref = self.writer.clone();
            let handle = tokio::spawn(read_loop(dyn_r, pending, handlers, writer_ref));
            *task = Some(handle);
        }
        Ok(())
    }

    pub async fn is_running(&self) -> bool {
        self.read_task
            .lock()
            .await
            .as_ref()
            .is_some_and(|h| !h.is_finished())
    }

    /// Stop the read loop, close the writer, fail any pending futures.
    pub async fn shutdown(&self) {
        // Abort the reader.
        if let Some(handle) = self.read_task.lock().await.take() {
            handle.abort();
        }
        // Drain pending futures with an error.
        let mut pending = self.pending.lock().await;
        for (_, tx) in pending.drain() {
            let _ = tx.send(Err(anyhow!("AcpClient shut down")));
        }
        // Drop the writer (closes the pipe).
        let mut w = self.writer.lock().await;
        *w = None;
    }

    pub async fn on_permission_request(&self, h: RequestHandler) {
        self.handlers.lock().await.permission = Some(h);
    }
    pub async fn on_fs_read(&self, h: RequestHandler) {
        self.handlers.lock().await.fs_read = Some(h);
    }
    pub async fn on_fs_write(&self, h: RequestHandler) {
        self.handlers.lock().await.fs_write = Some(h);
    }
    pub async fn on_session_update(&self, h: NotificationHandler) {
        // Register the handler AND replay any `session/update` notifications
        // buffered before it was set (e.g. the agent's `available_commands_update`
        // pushed during cold_start). Otherwise that initial advertisement is lost.
        let pending: Vec<Value> = {
            let mut g = self.handlers.lock().await;
            g.session_update = Some(h.clone());
            std::mem::take(&mut g.session_update_pending)
        };
        // One task, in arrival order (not a task per update, which runs
        // them in any order). Not awaited here: the consumer of what the
        // handler emits may only start once cold start returns.
        if !pending.is_empty() {
            tokio::spawn(async move {
                for params in pending {
                    h(params).await;
                }
            });
        }
    }
    /// Register a handler for an arbitrary inbound request method (e.g. an
    /// agent extension like `cursor/ask_question`). The handler's `Ok` value
    /// is written back as the JSON-RPC `result`; `Err` becomes a `-32000`.
    pub async fn on_request(&self, method: &str, h: RequestHandler) {
        self.handlers
            .lock()
            .await
            .generic
            .insert(method.to_string(), h);
    }
    /// Register a handler for an arbitrary inbound notification method (e.g.
    /// `cursor/update_todos`). Fire-and-forget; errors are not propagated.
    pub async fn on_notification(&self, method: &str, h: NotificationHandler) {
        self.handlers
            .lock()
            .await
            .generic_notify
            .insert(method.to_string(), h);
    }

    /// Send a JSON-RPC request and await the response.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(e) = write_frame(&self.writer, &frame).await {
            self.pending.lock().await.remove(&id);
            return Err(e);
        }
        match rx.await {
            Ok(r) => r,
            Err(_) => Err(anyhow!("ACP response channel dropped")),
        }
    }

    /// Send a JSON-RPC notification (no response awaited).
    pub async fn notify(&self, method: &str, params: Value) -> Result<()> {
        let frame = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        write_frame(&self.writer, &frame).await
    }

    // ── Typed convenience methods ────────────────────────────────
    pub async fn initialize(&self, client_capabilities: Value) -> Result<Value> {
        self.call(
            "initialize",
            json!({ "protocolVersion": 1, "clientCapabilities": client_capabilities }),
        )
        .await
    }

    pub async fn authenticate(&self, method_id: &str) -> Result<Value> {
        self.call("authenticate", json!({ "methodId": method_id }))
            .await
    }

    /// Open a throwaway session (model discovery) and hang up, whatever the
    /// agent answered: closing its stdin ends an agent spawned for the probe,
    /// so one that refused the session (signed out) isn't left running.
    /// `session/new` is bounded like `initialize`: one that never answers
    /// would otherwise hold the discovery request (and the agent) open for
    /// good.
    pub async fn probe_session(
        &self,
        client_capabilities: Value,
        cwd: &str,
        init_timeout: std::time::Duration,
    ) -> Result<Value> {
        let result = async {
            tokio::time::timeout(init_timeout, self.initialize(client_capabilities))
                .await
                .map_err(|_| anyhow!("no answer to initialize in {}s", init_timeout.as_secs()))??;
            tokio::time::timeout(
                init_timeout,
                self.call("session/new", json!({ "cwd": cwd, "mcpServers": [] })),
            )
            .await
            .map_err(|_| anyhow!("no answer to session/new in {}s", init_timeout.as_secs()))?
        }
        .await;
        self.shutdown().await;
        result
    }

    pub async fn session_new(&self, cwd: &str, mcp_servers: Value) -> Result<String> {
        let r = self
            .call(
                "session/new",
                json!({ "cwd": cwd, "mcpServers": mcp_servers }),
            )
            .await?;
        r.get("sessionId")
            .and_then(|v| v.as_str())
            .map(String::from)
            .ok_or_else(|| anyhow!("session/new: missing sessionId"))
    }

    pub async fn session_load(
        &self,
        session_id: &str,
        cwd: &str,
        mcp_servers: Value,
    ) -> Result<()> {
        self.call(
            "session/load",
            json!({
                "sessionId": session_id,
                "cwd": cwd,
                "mcpServers": mcp_servers,
            }),
        )
        .await?;
        Ok(())
    }

    pub async fn session_prompt(&self, session_id: &str, content: Value) -> Result<Value> {
        self.call(
            "session/prompt",
            json!({ "sessionId": session_id, "prompt": content }),
        )
        .await
    }

    pub async fn session_cancel(&self, session_id: &str) -> Result<()> {
        self.notify("session/cancel", json!({ "sessionId": session_id }))
            .await
    }
}

async fn write_frame(writer: &Arc<Mutex<Option<DynWriter>>>, frame: &Value) -> Result<()> {
    let mut guard = writer.lock().await;
    let Some(w) = guard.as_mut() else {
        return Err(anyhow!("AcpClient not attached"));
    };
    let mut line = serde_json::to_vec(frame)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await?;
    Ok(())
}

async fn write_result(writer: &Arc<Mutex<Option<DynWriter>>>, req_id: Value, result: Value) {
    let frame = json!({ "jsonrpc": "2.0", "id": req_id, "result": result });
    let _ = write_frame(writer, &frame).await;
}

async fn write_error(
    writer: &Arc<Mutex<Option<DynWriter>>>,
    req_id: Value,
    code: i64,
    message: String,
) {
    let frame = json!({
        "jsonrpc": "2.0",
        "id": req_id,
        "error": { "code": code, "message": message }
    });
    let _ = write_frame(writer, &frame).await;
}

async fn read_loop(
    mut reader: DynReader,
    pending: Arc<Mutex<PendingMap>>,
    handlers: Arc<Mutex<Handlers>>,
    writer: Arc<Mutex<Option<DynWriter>>>,
) {
    let mut line = String::new();
    loop {
        line.clear();
        let n = match reader.read_line(&mut line).await {
            Ok(0) => break, // EOF
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(target: "acp", "read_error: {e}");
                break;
            }
        };
        let _ = n;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(target: "acp", "parse_error: {e} raw={}",
                    &trimmed.chars().take(200).collect::<String>());
                continue;
            }
        };
        dispatch(msg, &pending, &handlers, &writer).await;
    }
    // Stream ended — fail every still-pending request.
    let mut map = pending.lock().await;
    for (_, tx) in map.drain() {
        let _ = tx.send(Err(anyhow!("ACP stream closed")));
    }
}

/// Pull the most actionable string out of a JSON-RPC `error.data`.
///
/// ACP agents vary: most put the explanation in `data.details` or a bare-string
/// `data`, but some use `error` / `reason` / `message` / `description`. Returns
/// the first non-empty string. An unrecognised *object* shape is intentionally
/// NOT dumped into chat — the raw error is logged (`tracing`, see `dispatch`)
/// for diagnosis instead, so the chat message stays clean.
fn extract_error_detail(data: &Value) -> Option<&str> {
    if let Some(s) = data.as_str() {
        return (!s.trim().is_empty()).then_some(s);
    }
    [
        "details",
        "error",
        "reason",
        "message",
        "error_description",
        "description",
    ]
    .into_iter()
    .find_map(|k| {
        data.get(k)
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
    })
}

/// Does an agent's error mean "sign in first"? ACP reserves `-32000` for
/// auth-required, worded "Authentication required" (Grok, Kimi, Cursor);
/// neither half is enough alone, since Fleetify's own handler errors use
/// `-32000` too and "407 Proxy Authentication Required" isn't the agent's
/// login. Outside that code agents say "Not authenticated" (Cursor), "No
/// authentication information found" (Copilot) or "Not logged in" (Codex),
/// and Hermes' equivalent is having no model provider configured (`hermes
/// model` fixes it). Matched on the formatted error text so every ACP bridge
/// can use it on start-up and prompt errors. Fleetify's own wrappers (Kimi's
/// "Kimi authentication failed (…)") don't count by themselves: the agent's
/// words inside them decide.
pub fn is_sign_in_error(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    if m.contains("-32000") && m.contains("authentication required") {
        return true;
    }
    [
        "not authenticated",
        "unauthenticated",
        "no authentication information found",
        "not logged in",
        "login required",
        "please log in",
        "please login",
        "no llm provider configured",
    ]
    .iter()
    .any(|phrase| m.contains(phrase))
}

/// Format a JSON-RPC `error` object into a human-readable string.
///
/// ACP agents routinely keep the top-level `message` generic ("Internal
/// error") and put the *actionable* explanation in `error.data` (Hermes:
/// "No LLM provider configured. Run `hermes model`…"). Surfacing that detail
/// turns an opaque "ACP error -32603: Internal error" into something the user
/// can act on, for every ACP bridge (Gemini / OpenCode / Cursor / GitHub
/// Copilot / Hermes / Grok).
fn format_acp_error(err: &Value) -> String {
    let code = err.get("code").and_then(|v| v.as_i64()).unwrap_or(0);
    let message = err
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    // Surface `error.data` (in any of the shapes agents use), dropping it when
    // empty or identical to `message` (no value added).
    let detail = err
        .get("data")
        .and_then(extract_error_detail)
        .map(str::trim)
        .filter(|d| !d.is_empty() && *d != message);
    let base = if message.is_empty() {
        format!("ACP error {code}")
    } else {
        format!("ACP error {code}: {message}")
    };
    match detail {
        Some(d) => format!("{base} — {d}"),
        None => base,
    }
}

/// A `session/update` that belongs to a conversation's transcript. One that
/// arrives before any turn's handler is history an agent replays while
/// answering `session/load` (Kilo streams every past message, thought and
/// tool call): Fleet already holds that transcript, so it's dropped rather
/// than handed to the next turn, where it would show the old turns again.
fn is_transcript_update(params: &Value) -> bool {
    matches!(
        params
            .get("update")
            .and_then(|u| u.get("sessionUpdate"))
            .and_then(|k| k.as_str()),
        Some(
            "user_message_chunk"
                | "agent_message_chunk"
                | "agent_thought_chunk"
                | "tool_call"
                | "tool_call_update"
                | "plan"
        )
    )
}

async fn dispatch(
    msg: Value,
    pending: &Arc<Mutex<PendingMap>>,
    handlers: &Arc<Mutex<Handlers>>,
    writer: &Arc<Mutex<Option<DynWriter>>>,
) {
    // A JSON-RPC id is a number or a string: agy numbers its requests "1",
    // "2", …. Ours are numbers, so a response is matched by number, and an
    // agent's request gets its id back exactly as it came. Read as a number
    // only, agy's permission requests passed for notifications: never
    // answered, so its turn waited forever and no dialog opened.
    let id = msg.get("id").filter(|v| !v.is_null()).cloned();
    let has_result_or_error = msg.get("result").is_some() || msg.get("error").is_some();
    let method = msg.get("method").and_then(|v| v.as_str()).map(String::from);

    // Response to one of OUR requests.
    if let Some(id) = id {
        if has_result_or_error {
            let Some(req_id) = id.as_i64() else {
                return;
            };
            if let Some(tx) = pending.lock().await.remove(&req_id) {
                if let Some(err) = msg.get("error") {
                    // Log the COMPLETE raw JSON-RPC error (code + message + data,
                    // verbatim) before it's collapsed to a display string. ACP
                    // agents often return a bare `-32603 Internal error` whose
                    // real cause lives in a `data` shape we don't surface to chat
                    // — this is the only place that cause is recoverable.
                    tracing::warn!(target: "acp", req_id, raw = %err, "ACP request failed");
                    let _ = tx.send(Err(anyhow!("{}", format_acp_error(err))));
                } else {
                    let r = msg.get("result").cloned().unwrap_or(Value::Null);
                    let _ = tx.send(Ok(r));
                }
            }
            return;
        }

        // Inbound REQUEST from the agent (has id + method, no result/error).
        if let Some(m) = method {
            handle_inbound_request(id, m, msg, handlers.clone(), writer.clone()).await;
            return;
        }
    }

    // Notification (no id).
    if let Some(m) = method {
        handle_inbound_notification(m, msg, handlers.clone()).await;
    }
}

async fn handle_inbound_request(
    req_id: Value,
    method: String,
    msg: Value,
    handlers: Arc<Mutex<Handlers>>,
    writer: Arc<Mutex<Option<DynWriter>>>,
) {
    let params = msg
        .get("params")
        .cloned()
        .unwrap_or(Value::Object(Default::default()));
    let h = {
        let guard = handlers.lock().await;
        match method.as_str() {
            "session/request_permission" => guard.permission.clone(),
            "fs/read_text_file" => guard.fs_read.clone(),
            "fs/write_text_file" => guard.fs_write.clone(),
            other => guard.generic.get(other).cloned(),
        }
    };
    let Some(handler) = h else {
        write_error(
            &writer,
            req_id,
            -32601,
            format!("Method not handled: {method}"),
        )
        .await;
        return;
    };
    // Spawn so a slow handler can't block the read loop.
    tokio::spawn(async move {
        let result = handler(params).await;
        match result {
            Ok(v) => write_result(&writer, req_id, v).await,
            Err(e) => {
                tracing::warn!(target: "acp", "handler_error method={method} error={e}");
                write_error(&writer, req_id, -32000, e.to_string()).await;
            }
        }
    });
}

async fn handle_inbound_notification(method: String, msg: Value, handlers: Arc<Mutex<Handlers>>) {
    let params = msg
        .get("params")
        .cloned()
        .unwrap_or(Value::Object(Default::default()));
    if method == "session/update" {
        let mut g = handlers.lock().await;
        if let Some(h) = g.session_update.clone() {
            drop(g);
            // Awaited in the read loop, so updates are handled in the order
            // the agent sent them. A task per update ran them in any order
            // (swapped text chunks, a tool's end before its start), and the
            // turn's `session/prompt` answer, handled inline, could overtake
            // queued updates, which were then dropped with the turn.
            h(params).await;
        } else if !is_transcript_update(&params) && g.session_update_pending.len() < 128 {
            // No handler yet (cold_start) — buffer so `on_session_update` can
            // replay it, instead of dropping the initial advertisement. Not
            // the transcript: see `is_transcript_update`.
            g.session_update_pending.push(params);
        }
        return;
    }
    // Agent-specific extension notifications (e.g. Cursor's
    // `cursor/update_todos` / `cursor/task` / `cursor/generate_image`).
    let generic = handlers.lock().await.generic_notify.get(&method).cloned();
    if let Some(h) = generic {
        h(params).await;
        return;
    }
    tracing::debug!(target: "acp", "notification_unhandled method={method}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// Smoke-test: client sends request, the "agent" responds, client
    /// resolves the future with the parsed result.
    #[tokio::test]
    async fn call_resolves_with_agent_response() {
        // Build two duplex pipes — one for client→agent, one for agent→client.
        let (client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);

        let client = Arc::new(AcpClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        // Fake agent: read one line, parse, write a matching response.
        let agent = tokio::spawn(async move {
            let mut reader = BufReader::new(client_to_agent_r);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let msg: Value = serde_json::from_str(line.trim()).unwrap();
            let id = msg["id"].as_i64().unwrap();
            assert_eq!(msg["method"], "initialize");
            let reply = json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "protocolVersion": 1, "authMethods": [] }
            });
            let mut bytes = serde_json::to_vec(&reply).unwrap();
            bytes.push(b'\n');
            agent_to_client_w.write_all(&bytes).await.unwrap();
            agent_to_client_w.flush().await.unwrap();
        });

        let r = client.initialize(json!({})).await.unwrap();
        assert_eq!(r["protocolVersion"], 1);
        let _ = agent.await;
        client.shutdown().await;
    }

    /// A `session/update` that arrives BEFORE `on_session_update` is registered
    /// (the cold_start race: an agent pushes `available_commands_update` right
    /// after `session/new`, before the per-turn handler is wired) must be
    /// buffered and replayed — not dropped — so the agent's slash commands reach
    /// the UI.
    #[tokio::test]
    async fn session_update_before_handler_is_buffered_and_replayed() {
        let (_client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = Arc::new(AcpClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        // Agent advertises commands while NO session_update handler is set yet.
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "update": {
                "sessionUpdate": "available_commands_update",
                "availableCommands": [{ "name": "review" }]
            } }
        });
        let mut bytes = serde_json::to_vec(&notif).unwrap();
        bytes.push(b'\n');
        agent_to_client_w.write_all(&bytes).await.unwrap();
        agent_to_client_w.flush().await.unwrap();
        // Let the read loop receive + buffer it.
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;

        // Registering the handler must replay the buffered notification.
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(4);
        client
            .on_session_update(Arc::new(move |params: Value| {
                let tx = tx.clone();
                Box::pin(async move {
                    let _ = tx.send(params).await;
                })
            }))
            .await;

        let got = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
            .await
            .expect("handler should be replayed")
            .expect("params present");
        assert_eq!(got["update"]["sessionUpdate"], "available_commands_update");
        client.shutdown().await;
    }

    /// Dropping the client must release the agent's stdin even while the
    /// agent is still running (its stdout stays open). The read loop holds a
    /// clone of the writer, so if it outlived the client the agent would
    /// never see EOF and would sit idle for the rest of the app's life.
    #[tokio::test]
    async fn dropping_the_client_closes_the_agents_stdin() {
        use tokio::io::AsyncReadExt;
        let (mut client_to_agent_r, client_to_agent_w) = duplex(4096);
        // Held open for the whole test: the agent has NOT exited.
        let (_agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = AcpClient::new();
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        drop(client);

        let mut buf = [0u8; 1];
        let n = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client_to_agent_r.read(&mut buf),
        )
        .await
        .expect("the agent's stdin is still open after the client was dropped")
        .unwrap();
        assert_eq!(n, 0, "expected EOF on the agent's stdin");
    }

    /// An agent started through `spawn_agent` dies with its handle. Its
    /// stdout pipe reaches EOF only once the process is gone, which is what
    /// the read below waits for.
    #[cfg(unix)]
    #[tokio::test]
    async fn spawned_agent_is_stopped_when_its_handle_is_dropped() {
        use tokio::io::AsyncReadExt;
        let mut cmd = fleetify_core::process::tokio_command("sleep");
        cmd.arg("30").stdout(std::process::Stdio::piped());
        let mut child = spawn_agent(&mut cmd).unwrap();
        let mut stdout = child.stdout.take().unwrap();

        drop(child);

        let mut buf = [0u8; 1];
        let n = tokio::time::timeout(std::time::Duration::from_secs(5), stdout.read(&mut buf))
            .await
            .expect("the agent is still running after its handle was dropped")
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn a_file_request_outside_the_project_is_refused_by_path_not_by_prefix() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("app");
        let sibling = root.path().join("app-secrets");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(sibling.join(".env"), "KEY=1").unwrap();
        let p = project.to_string_lossy();

        assert!(resolve_in_project(&p, &project.join("src/main.rs").to_string_lossy()).is_ok());
        assert!(resolve_in_project(&p, "src/new_file.rs").is_ok());
        for outside in [
            sibling.join(".env").to_string_lossy().into_owned(),
            format!("{p}/../app-secrets/.env"),
            "/etc/hostname".to_string(),
        ] {
            assert!(resolve_in_project(&p, &outside).is_err(), "{outside}");
        }
    }

    /// A session without a project folder has no root to hold an agent's
    /// file requests to: they are refused, and the client doesn't offer the
    /// file system to the agent at all.
    #[test]
    fn without_a_project_the_file_system_is_off() {
        for path in ["/etc/hostname", "notes.txt", "~/.ssh/id_ed25519"] {
            assert!(resolve_in_project("", path).is_err(), "{path}");
        }
        assert_eq!(
            fs_capabilities(""),
            json!({ "fs": { "readTextFile": false, "writeTextFile": false } })
        );
        assert_eq!(
            fs_capabilities("/work/app"),
            json!({ "fs": { "readTextFile": true, "writeTextFile": true } })
        );
    }

    /// Regression: each `session/update` ran in its own task, so a burst of
    /// text chunks could reach the handler out of order.
    #[tokio::test]
    async fn session_updates_reach_the_handler_in_the_order_sent() {
        let (_client_to_agent_r, client_to_agent_w) = duplex(1 << 16);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(1 << 16);
        let client = AcpClient::new();
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();
        let seen = Arc::new(Mutex::new(Vec::<i64>::new()));
        let seen_h = seen.clone();
        client
            .on_session_update(Arc::new(move |params: Value| {
                let seen = seen_h.clone();
                Box::pin(async move {
                    // Uneven work per update: a spawned task per update
                    // would finish these out of order.
                    let n = params["n"].as_i64().unwrap();
                    if n % 3 == 0 {
                        tokio::task::yield_now().await;
                    }
                    seen.lock().await.push(n);
                })
            }))
            .await;

        let mut burst = Vec::new();
        for n in 0..50 {
            let msg = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"n": n}});
            burst.extend(serde_json::to_vec(&msg).unwrap());
            burst.push(b'\n');
        }
        agent_to_client_w.write_all(&burst).await.unwrap();
        agent_to_client_w.flush().await.unwrap();

        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while seen.lock().await.len() < 50 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("all 50 updates handled");
        assert_eq!(*seen.lock().await, (0..50).collect::<Vec<_>>());
    }

    /// What `session/load` replays (Kilo streams every past message, thought
    /// and tool call, captured 2026-11-30) is history Fleet already holds:
    /// none of it may reach the next turn's handler. The state updates around
    /// it still do.
    #[tokio::test]
    async fn a_replayed_transcript_is_not_handed_to_the_next_turn() {
        let (_client_to_agent_r, client_to_agent_w) = duplex(64 * 1024);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(64 * 1024);
        let client = Arc::new(AcpClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        // More history than the buffer holds, then the commands advertisement.
        let mut kinds: Vec<&str> = Vec::new();
        for _ in 0..40 {
            kinds.extend([
                "user_message_chunk",
                "agent_thought_chunk",
                "tool_call",
                "tool_call_update",
                "agent_message_chunk",
            ]);
        }
        kinds.push("available_commands_update");
        for kind in kinds {
            let notif = json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": { "update": { "sessionUpdate": kind } }
            });
            let mut bytes = serde_json::to_vec(&notif).unwrap();
            bytes.push(b'\n');
            agent_to_client_w.write_all(&bytes).await.unwrap();
        }
        agent_to_client_w.flush().await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;

        let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(512);
        client
            .on_session_update(Arc::new(move |params: Value| {
                let tx = tx.clone();
                Box::pin(async move {
                    let _ = tx.send(params).await;
                })
            }))
            .await;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;

        let mut delivered = Vec::new();
        while let Ok(params) = rx.try_recv() {
            delivered.push(
                params["update"]["sessionUpdate"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            );
        }
        assert_eq!(delivered, vec!["available_commands_update".to_string()]);
        client.shutdown().await;
    }

    /// EOF before a response arrives must fail the future, not hang.
    #[tokio::test]
    async fn call_fails_on_eof_before_response() {
        let (client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = Arc::new(AcpClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        // Move BOTH agent-side halves into the spawned task so they
        // drop together → the client's reader sees EOF on the
        // agent_to_client pipe, which fails the pending future.
        let agent = tokio::spawn(async move {
            let mut reader = BufReader::new(client_to_agent_r);
            let mut line = String::new();
            let _ = reader.read_line(&mut line).await;
            drop(reader);
            drop(agent_to_client_w);
        });

        let err = client.initialize(json!({})).await.unwrap_err();
        assert!(format!("{err}").contains("ACP stream closed"));
        let _ = agent.await;
    }

    /// Inbound request from the agent gets dispatched to the registered
    /// handler and the handler's result is written back as a response.
    #[tokio::test]
    async fn inbound_request_invokes_handler_and_writes_result() {
        let (client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = Arc::new(AcpClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        client
            .on_permission_request(Arc::new(|_params: Value| {
                Box::pin(async move {
                    Ok(json!({ "outcome": { "outcome": "selected", "optionId": "allow_once" } }))
                })
            }))
            .await;

        // Agent sends a session/request_permission request.
        let request = json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "session/request_permission",
            "params": { "options": [], "sessionId": "s1", "toolCall": {} }
        });
        let mut req_bytes = serde_json::to_vec(&request).unwrap();
        req_bytes.push(b'\n');
        agent_to_client_w.write_all(&req_bytes).await.unwrap();
        agent_to_client_w.flush().await.unwrap();

        // Read the response written back by the client.
        let mut reader = BufReader::new(client_to_agent_r);
        let mut line = String::new();
        // Bounded wait so a regression hangs the test, not the suite.
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            reader.read_line(&mut line),
        )
        .await
        .expect("timed out waiting for response")
        .unwrap();
        let resp: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(resp["id"], 42);
        assert_eq!(resp["result"]["outcome"]["outcome"], "selected");
        client.shutdown().await;
    }

    /// A generic inbound request (an agent extension method like
    /// `cursor/create_plan`) registered via `on_request` is dispatched to
    /// that handler and its result is written back as the JSON-RPC response.
    #[tokio::test]
    async fn generic_inbound_request_invokes_registered_handler() {
        let (client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = Arc::new(AcpClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        client
            .on_request(
                "cursor/create_plan",
                Arc::new(|_params: Value| {
                    Box::pin(async move { Ok(json!({ "outcome": { "outcome": "accepted" } })) })
                }),
            )
            .await;

        let request = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "cursor/create_plan",
            "params": { "plan": "1. do the thing" }
        });
        let mut req_bytes = serde_json::to_vec(&request).unwrap();
        req_bytes.push(b'\n');
        agent_to_client_w.write_all(&req_bytes).await.unwrap();
        agent_to_client_w.flush().await.unwrap();

        let mut reader = BufReader::new(client_to_agent_r);
        let mut line = String::new();
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            reader.read_line(&mut line),
        )
        .await
        .expect("timed out waiting for response")
        .unwrap();
        let resp: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(resp["id"], 7);
        assert_eq!(resp["result"]["outcome"]["outcome"], "accepted");
        client.shutdown().await;
    }

    /// Model discovery spawns the agent just for this probe. When the agent
    /// refuses the session (signed out), the probe must still hang up, or
    /// every discovery of a signed-out agent leaves one running.
    #[tokio::test]
    async fn a_refused_probe_still_closes_the_agents_stdin() {
        let (client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = Arc::new(AcpClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        let agent = tokio::spawn(async move {
            let mut reader = BufReader::new(client_to_agent_r);
            let reply = |line: &str, body: Value| {
                let id = serde_json::from_str::<Value>(line).unwrap()["id"].clone();
                let mut msg = json!({ "jsonrpc": "2.0", "id": id });
                msg.as_object_mut()
                    .unwrap()
                    .extend(body.as_object().unwrap().clone());
                format!("{msg}\n")
            };
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap(); // initialize
            let out = reply(&line, json!({ "result": { "protocolVersion": 1 } }));
            agent_to_client_w.write_all(out.as_bytes()).await.unwrap();
            line.clear();
            reader.read_line(&mut line).await.unwrap(); // session/new
            let out = reply(
                &line,
                json!({ "error": { "code": -32000, "message": "Authentication required" } }),
            );
            agent_to_client_w.write_all(out.as_bytes()).await.unwrap();
            // Now the client must hang up: end of file on the agent's stdin.
            line.clear();
            let read = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                reader.read_line(&mut line),
            )
            .await;
            (read, agent_to_client_w)
        });

        let res = client
            .probe_session(json!({}), "/work", std::time::Duration::from_secs(5))
            .await;
        assert!(res.is_err(), "the agent refused the session");
        let (read, _still_open) = agent.await.unwrap();
        let n = read
            .expect("the probe left the agent's stdin open")
            .unwrap();
        assert_eq!(n, 0, "expected end of file, got more input");
    }

    /// A `session/new` that never gets an answer is bounded like
    /// `initialize`: the probe gives up and hangs up instead of holding the
    /// discovery request, and the agent, open for good.
    #[tokio::test(start_paused = true)]
    async fn a_probe_whose_session_never_opens_gives_up_and_hangs_up() {
        let (client_to_agent_r, client_to_agent_w) = duplex(4096);
        let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
        let client = Arc::new(AcpClient::new());
        client
            .attach(agent_to_client_r, client_to_agent_w)
            .await
            .unwrap();

        let agent = tokio::spawn(async move {
            let mut reader = BufReader::new(client_to_agent_r);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap(); // initialize
            let id = serde_json::from_str::<Value>(&line).unwrap()["id"].clone();
            let out = json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } });
            agent_to_client_w
                .write_all(format!("{out}\n").as_bytes())
                .await
                .unwrap();
            line.clear();
            reader.read_line(&mut line).await.unwrap(); // session/new, never answered
            line.clear();
            let n = reader.read_line(&mut line).await.unwrap();
            (n, agent_to_client_w)
        });

        let res = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            client.probe_session(json!({}), "/work", std::time::Duration::from_secs(5)),
        )
        .await
        .expect("the probe waited on session/new for good");
        let err = res.expect_err("session/new never answered");
        assert!(err.to_string().contains("session/new"), "{err}");
        let (n, _still_open) = agent.await.unwrap();
        assert_eq!(n, 0, "expected end of file on the agent's stdin");
    }

    #[test]
    fn sign_in_errors_are_recognised_across_agents() {
        for msg in [
            // Grok / Kimi session/new, as cold_start formats it.
            "session/new failed: ACP error -32000: Authentication required — no auth method id provided",
            "Kimi authentication failed (ACP error -32000: Authentication required). Run `kimi` in a terminal and `/login` first.",
            // Cursor's documented wording, Copilot's, and Hermes' equivalent.
            "session/new failed: ACP error -32603: Not authenticated",
            "session/new failed: ACP error -32603: Internal error — Error: No authentication information found",
            "session/new failed: ACP error -32603: Internal error — No LLM provider configured. Run `hermes model` to select a provider.",
            // Grok's prompt-time expiry.
            "Grok prompt failed: ACP error -32000: Authentication required — your session has expired",
            // Cursor's own words when signed out (model discovery's probe).
            "ACP error -32000: Authentication required — Authentication required. Please run 'agent login' first, then call authenticate() with methodId 'cursor_login'.",
        ] {
            assert!(is_sign_in_error(msg), "{msg}");
        }
        // A different -32000 (Fleetify's own handler error) and plain failures
        // must NOT turn into a sign-in card, nor count as the agent saying
        // it's signed out.
        for msg in [
            "session/new failed: ACP error -32000: Invalid params",
            "Grok CLI not found. Install: …",
            "Cursor prompt failed: ACP error -32603: Internal error",
            // Kimi's own wrapper around a crash during `authenticate`.
            "Kimi authentication failed (ACP stream closed). Run `kimi` in a terminal and `/login` first.",
            // Look-alikes that signing in to the agent doesn't fix.
            "MCP server `linear` failed: OAuth required",
            "request failed: 407 Proxy Authentication Required",
        ] {
            assert!(!is_sign_in_error(msg), "{msg}");
        }
    }

    #[test]
    fn format_acp_error_surfaces_data_details() {
        // Hermes' real shape: generic message, actionable text in data.details.
        let err = json!({
            "code": -32603,
            "message": "Internal error",
            "data": { "details": "No LLM provider configured. Run `hermes model` to select a provider." }
        });
        let s = format_acp_error(&err);
        assert!(s.contains("-32603"), "keeps the code: {s}");
        assert!(s.contains("Internal error"), "keeps the message: {s}");
        assert!(
            s.contains("No LLM provider configured. Run `hermes model` to select a provider."),
            "surfaces the actionable detail: {s}"
        );
    }

    #[test]
    fn format_acp_error_falls_back_to_string_data() {
        // Some agents put a bare string in `data` instead of `data.details`.
        let s = format_acp_error(
            &json!({ "code": -32000, "message": "boom", "data": "extra context" }),
        );
        assert_eq!(s, "ACP error -32000: boom — extra context");
    }

    #[test]
    fn format_acp_error_without_detail_is_code_and_message() {
        let s = format_acp_error(&json!({ "code": -32601, "message": "Method not found" }));
        assert_eq!(s, "ACP error -32601: Method not found");
    }

    #[test]
    fn format_acp_error_skips_detail_that_duplicates_message() {
        // No double-printing when details just echoes the message.
        let s =
            format_acp_error(&json!({ "code": 1, "message": "dup", "data": { "details": "dup" } }));
        assert_eq!(s, "ACP error 1: dup");
    }

    #[test]
    fn format_acp_error_handles_empty_message_with_detail() {
        let s = format_acp_error(&json!({ "code": -32603, "data": { "details": "why it broke" } }));
        assert_eq!(s, "ACP error -32603 — why it broke");
    }

    #[test]
    fn format_acp_error_surfaces_alternative_data_keys() {
        // Some agents put the cause under `data.error` / `data.reason`, not
        // `data.details`. Surface those too instead of dropping them.
        let s = format_acp_error(&json!({
            "code": -32603, "message": "Internal error",
            "data": { "error": "model not enabled for this account" }
        }));
        assert!(s.contains("-32603"), "keeps the code: {s}");
        assert!(
            s.contains("model not enabled for this account"),
            "surfaces data.error: {s}"
        );
        let r = format_acp_error(&json!({
            "code": -32000, "message": "bad", "data": { "reason": "rate limited" }
        }));
        assert_eq!(r, "ACP error -32000: bad — rate limited");
    }

    #[test]
    fn format_acp_error_drops_unrecognised_object_data() {
        // An object with no known string key isn't dumped into chat (the full
        // raw error is logged for diagnosis instead).
        let s = format_acp_error(&json!({
            "code": -32603, "message": "Internal error", "data": { "trace_id": "abc123" }
        }));
        assert_eq!(s, "ACP error -32603: Internal error");
    }
}
