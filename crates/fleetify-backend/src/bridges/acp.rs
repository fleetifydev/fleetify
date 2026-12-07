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
    /// The agent runs on a read-only server ([`AcpClient::deny_writes`]):
    /// a permission request for anything but a read is turned down here,
    /// before any handler, mode or override sees it.
    deny_writes: bool,
}

/// The ACP tool kinds that only look (`read`, `search`, `fetch`,
/// `think`): all a read-only server lets an agent do.
const READ_KINDS: &[&str] = &["read", "search", "fetch", "think"];

/// What a read-only server answers a permission request that isn't a
/// read: its reject option, else a cancel. None for a read, which goes
/// on to the handler.
fn read_only_verdict(params: &Value) -> Option<Value> {
    let kind = params
        .get("toolCall")
        .and_then(|tc| tc.get("kind"))
        .and_then(|k| k.as_str());
    if kind.is_some_and(|k| READ_KINDS.contains(&k)) {
        return None;
    }
    let options = params.get("options").cloned().unwrap_or(Value::Null);
    Some(
        match crate::bridges::acp::forks::pick_permission_option(&options, false) {
            Some(option_id) => {
                json!({ "outcome": { "outcome": "selected", "optionId": option_id } })
            }
            None => json!({ "outcome": { "outcome": "cancelled" } }),
        },
    )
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

    /// Turns down, from now on, every permission request that isn't a read
    /// ([`READ_KINDS`]): the agent runs on a server whose policy is read
    /// only. Its own plan mode is the first line; this is the one Fleetify
    /// holds whatever the agent's mode does.
    pub async fn deny_writes(&self) {
        self.handlers.lock().await.deny_writes = true;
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

/// Does an agent's error mean "sign in first"? It lives with
/// `BridgeEvent::sign_in_or_error`, which reads it, in the drivers' crate.
pub use fleetify_agents::event::is_sign_in_error;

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
        if method == "session/request_permission" && guard.deny_writes {
            if let Some(verdict) = read_only_verdict(&params) {
                drop(guard);
                tracing::debug!(target: "acp", "a read-only server turned down a permission request");
                write_result(&writer, req_id, verdict).await;
                return;
            }
        }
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

pub(crate) mod forks;

#[cfg(test)]
mod tests;
