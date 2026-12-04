//! Pi (`earendil-works/pi`) over its own RPC mode, `pi --mode rpc`.
//!
//! Pi has no ACP server, by its maintainer's choice; its RPC mode is the
//! documented way to drive it from another program
//! (`packages/coding-agent/docs/rpc.md`, `rpc-commands.md`, `json.md`). It is
//! JSONL, not JSON-RPC: one object per line, split on LF only. Commands carry
//! an optional `id`, which their `response` repeats; session events
//! (`message_update`, `tool_execution_*`, `agent_settled`, …) carry none.
//!
//! A session spawns `pi --mode rpc` once (resuming with `--session <id>`),
//! reads its state and models, and per turn sends `prompt`, then turns events
//! into [`BridgeEvent`]s until `agent_settled`. `abort` cancels.
//!
//! What Pi doesn't have, by design: a permission system (it never asks before
//! a tool call — Fleet's permission modes don't apply), and MCP servers passed
//! per session (it reads `~/.pi/agent/mcp.json`).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, oneshot, Mutex};

use super::{BridgeContext, BridgeEvent};

/// The catalog id.
pub const ID: &str = "pi-agent";

/// Seconds to wait for a command's response (a `prompt` answers once it is
/// accepted, not when the run ends).
const COMMAND_TIMEOUT_SECS: u64 = 60;

/// The title Fleetify's permission extension puts on its `confirm`.
const PERMISSION_TITLE: &str = "fleetify-permission";

/// Fleetify's permission gate, loaded with `--extension`: Pi has no
/// permission system of its own, and its documented way to add one is an
/// extension whose `tool_call` handler can block. Its `ctx.ui.confirm`
/// reaches this client as an `extension_ui_request` (checked against Pi
/// 1.7, 2026-12-01), which `Rpc` answers by the session's permission mode.
const PERMISSION_EXTENSION: &str = r#"// Fleetify's permission gate for Pi, which has no permission system of its
// own: every tool call is put to Fleetify, which answers by the session's
// permission mode and asks the user when the mode says to.
export default function (pi) {
  pi.on("tool_call", async (event, ctx) => {
    const ok = await ctx.ui.confirm(
      "fleetify-permission",
      JSON.stringify({ tool: event.toolName, input: event.input }),
    );
    if (!ok) {
      return { block: true, reason: "Fleetify's permission mode didn't allow this tool call." };
    }
  });
}
"#;

/// Pi's read-only tools: Fleet's `plan` mode runs Pi with only these.
const READ_ONLY_TOOLS: &str = "read,grep,find,ls";

/// Lower-case phrases Pi uses for "sign in or add a key first"
/// (`core/auth-guidance.ts`, `model-resolver.ts`).
const SIGN_IN_ERRORS: &[&str] = &[
    "no model selected",
    "no api key found",
    "no models available",
];

/// One model Pi can use. `id` is `provider/model`, the form `--model` takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
}

pub fn models_to_json(models: &[ModelInfo]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|m| json!({ "id": m.id, "label": m.name }))
            .collect(),
    )
}

// ─── Pure helpers (unit-tested) ──────────────────────────────────────────

/// `provider/model` for a Pi model object (`{id, name, provider, …}`). With
/// no usable model, `get_state` reports one whose id and provider are
/// `"unknown"`: that's no model at all.
fn model_ref(model: &Value) -> Option<String> {
    let id = model.get("id")?.as_str().filter(|id| *id != "unknown")?;
    match model.get("provider").and_then(|p| p.as_str()) {
        Some(p) if !p.is_empty() => Some(format!("{p}/{id}")),
        _ => Some(id.to_string()),
    }
}

/// The models in a `get_available_models` response's data.
fn parse_models(data: &Value) -> Vec<ModelInfo> {
    data.get("models")
        .and_then(|m| m.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = model_ref(m)?;
                    let name = m
                        .get("name")
                        .and_then(|n| n.as_str())
                        .filter(|n| !n.is_empty())
                        .map(String::from)
                        .unwrap_or_else(|| id.clone());
                    Some(ModelInfo { id, name })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `(provider, modelId)` for `set_model` from a `provider/model` id. Model
/// ids can hold slashes themselves (`openrouter/anthropic/claude-…`), so
/// only the first one splits.
fn split_model_ref(model: &str) -> Option<(&str, &str)> {
    let (provider, id) = model.split_once('/')?;
    (!provider.is_empty() && !id.is_empty()).then_some((provider, id))
}

/// The arguments `pi --mode rpc` starts with: resume Pi's own session when
/// there is one, and start on the session's model.
fn spawn_args(
    resume: Option<&str>,
    model: Option<&str>,
    permission_mode: &str,
    extension: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["--mode".to_string(), "rpc".to_string()];
    if let Some(id) = resume.filter(|s| !s.is_empty()) {
        args.push("--session".into());
        args.push(id.into());
    }
    if let Some(m) = model.filter(|m| m.contains('/')) {
        args.push("--model".into());
        args.push(m.into());
    }
    if let Some(path) = extension {
        args.push("--extension".into());
        args.push(path.into());
    }
    if permission_mode == "plan" {
        args.push("--tools".into());
        args.push(READ_ONLY_TOOLS.into());
    }
    args
}

fn is_bypass(mode: &str) -> bool {
    matches!(mode, "bypassPermissions" | "dontAsk" | "yolo")
}

/// What Fleet's permission mode says about one Pi tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    Allow,
    Deny,
    Ask,
}

/// Pi's read-only tools pass (as Claude Code's reads do), edits pass in
/// `acceptEdits`, `plan` refuses the rest (it runs with read-only tools
/// anyway), and every other call asks the user.
fn gate(mode: &str, tool: &str) -> Gate {
    if is_bypass(mode) || matches!(tool, "read" | "grep" | "find" | "ls") {
        return Gate::Allow;
    }
    match mode {
        "acceptEdits" if matches!(tool, "edit" | "write") => Gate::Allow,
        "plan" => Gate::Deny,
        _ => Gate::Ask,
    }
}

/// The permission extension's file, written into Fleetify's home (and
/// rewritten when this build's copy differs).
fn permission_extension_path() -> Result<std::path::PathBuf> {
    let dir = fleetify_core::fleetify_home().join("agents").join("pi");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("fleet-permissions.js");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(PERMISSION_EXTENSION) {
        std::fs::write(&path, PERMISSION_EXTENSION)?;
    }
    Ok(path)
}

/// What an `extension_ui_request` from Pi needs from this client.
#[derive(Debug, PartialEq)]
enum UiRequest {
    /// The permission extension asking about a tool call: `{tool, input}`.
    Permission(Value),
    /// Another extension's dialog, which nobody here can answer.
    Cancel,
    /// A notice that expects no answer.
    Ignore,
}

fn classify_ui_request(record: &Value) -> UiRequest {
    let method = record.get("method").and_then(|m| m.as_str()).unwrap_or("");
    if !matches!(method, "confirm" | "select" | "input" | "editor") {
        return UiRequest::Ignore;
    }
    if method == "confirm" && record.get("title").and_then(|t| t.as_str()) == Some(PERMISSION_TITLE)
    {
        let request = record
            .get("message")
            .and_then(|m| m.as_str())
            .and_then(|m| serde_json::from_str(m).ok())
            .unwrap_or(Value::Null);
        return UiRequest::Permission(request);
    }
    UiRequest::Cancel
}

/// A Pi tool call as the Claude-style `(name, input)` pair the Process
/// Viewer reads: `read`/`edit`/`write` take `path`, which becomes
/// `file_path`; an edit's first replacement becomes `old_string` /
/// `new_string`.
fn translate_tool(tool: &str, args: &Value) -> (String, Value) {
    let name = match tool {
        "read" => "Read",
        "bash" => "Bash",
        "powershell" => "PowerShell",
        "edit" => "Edit",
        "write" => "Write",
        "grep" => "Grep",
        "find" => "Glob",
        "ls" => "LS",
        other => other,
    }
    .to_string();
    let mut input = if args.is_object() {
        args.clone()
    } else {
        json!({})
    };
    if input.get("file_path").is_none() {
        if let Some(p) = input.get("path").and_then(|v| v.as_str()).map(String::from) {
            input["file_path"] = Value::String(p);
        }
    }
    if let Some(first) = input
        .get("edits")
        .and_then(|e| e.as_array())
        .and_then(|e| e.first())
        .cloned()
    {
        if let Some(old) = first.get("oldText").and_then(|v| v.as_str()) {
            input["old_string"] = json!(old);
        }
        if let Some(new) = first.get("newText").and_then(|v| v.as_str()) {
            input["new_string"] = json!(new);
        }
    }
    (name, input)
}

/// The text of a tool result (`{content: [{type: "text", text}, …]}`).
fn result_text(result: &Value) -> String {
    result
        .get("content")
        .and_then(|c| c.as_array())
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// One turn's usage, summed over its assistant messages (`message_end`'s
/// `message.usage`; Pi prices it with its own model table).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct TurnUsage {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    cost: f64,
}

impl TurnUsage {
    fn add(&mut self, usage: &Value) {
        let n = |k: &str| usage.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        self.input += n("input");
        self.output += n("output");
        self.cache_read += n("cacheRead");
        self.cache_write += n("cacheWrite");
        self.cost += usage
            .get("cost")
            .and_then(|c| c.get("total"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
    }
    fn any(&self) -> bool {
        self.input + self.output + self.cache_read + self.cache_write > 0 || self.cost > 0.0
    }
}

/// What a session event means for the turn.
#[derive(Debug, PartialEq)]
enum Step {
    Emit(BridgeEvent),
    /// An assistant message finished: its usage, and its error if the
    /// provider failed.
    MessageDone {
        usage: Value,
        error: Option<String>,
    },
    /// Pi won't continue on its own: the turn is over.
    Settled,
    Ignore,
}

fn translate_event(event: &Value) -> Step {
    match event.get("type").and_then(|t| t.as_str()).unwrap_or("") {
        "message_update" => {
            let e = event.get("assistantMessageEvent").unwrap_or(&Value::Null);
            let delta = e
                .get("delta")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_string();
            match e.get("type").and_then(|t| t.as_str()) {
                Some("text_delta") if !delta.is_empty() => {
                    Step::Emit(BridgeEvent::MessageDelta { text: delta })
                }
                Some("thinking_delta") if !delta.is_empty() => {
                    Step::Emit(BridgeEvent::Thinking { text: delta })
                }
                _ => Step::Ignore,
            }
        }
        "message_end" => {
            let msg = event.get("message").unwrap_or(&Value::Null);
            if msg.get("role").and_then(|r| r.as_str()) != Some("assistant") {
                return Step::Ignore;
            }
            let error =
                (msg.get("stopReason").and_then(|s| s.as_str()) == Some("error")).then(|| {
                    msg.get("errorMessage")
                        .and_then(|e| e.as_str())
                        .unwrap_or("Pi's model request failed")
                        .to_string()
                });
            Step::MessageDone {
                usage: msg.get("usage").cloned().unwrap_or(Value::Null),
                error,
            }
        }
        "tool_execution_start" => {
            let (name, input) = translate_tool(
                event.get("toolName").and_then(|t| t.as_str()).unwrap_or(""),
                event.get("args").unwrap_or(&Value::Null),
            );
            Step::Emit(BridgeEvent::ToolStart {
                tool_id: event
                    .get("toolCallId")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .to_string(),
                name,
                input,
            })
        }
        "tool_execution_end" => Step::Emit(BridgeEvent::ToolEnd {
            tool_id: event
                .get("toolCallId")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string(),
            output: result_text(event.get("result").unwrap_or(&Value::Null)),
            is_error: event
                .get("isError")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        }),
        "agent_settled" => Step::Settled,
        _ => Step::Ignore,
    }
}

fn needs_sign_in(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    super::acp::is_sign_in_error(error) || SIGN_IN_ERRORS.iter().any(|p| e.contains(p))
}

/// A failed start or prompt: a sign-in card when Pi has no usable model,
/// else the error.
fn failure_event(error: &str, fallback: String) -> BridgeEvent {
    if needs_sign_in(error) {
        BridgeEvent::LoginRequired {
            provider: ID.to_string(),
            detail: Some(error.lines().next().unwrap_or(error).to_string()),
        }
    } else {
        BridgeEvent::Error { error: fallback }
    }
}

/// The turn's text: a system prompt (staff orchestrator or agent template)
/// ahead of the message, since `prompt` takes one string.
fn prompt_text(system_prompt: Option<&str>, msg: &str) -> String {
    match system_prompt {
        Some(sp) if !sp.trim().is_empty() => format!("{sp}\n\n{msg}"),
        _ => msg.to_string(),
    }
}

// ─── The RPC connection ──────────────────────────────────────────────────

/// One `pi --mode rpc` connection: commands out, responses matched by id,
/// events to whichever turn is listening.
struct Rpc {
    writer: Mutex<ChildStdin>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    events: Mutex<Option<mpsc::UnboundedSender<Value>>>,
    /// Set when a write timed out, maybe mid-line: nothing more may follow
    /// on this connection.
    broken: AtomicBool,
    /// Answers the permission extension (`{tool, input}` → allowed).
    permission: Mutex<Option<PermissionGate>>,
    /// Puts another extension's dialog to the user on the app's card.
    question: Mutex<Option<super::questions::Asker>>,
}

type PermissionGate =
    Arc<dyn Fn(Value) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

impl Rpc {
    fn start(stdin: ChildStdin, stdout: ChildStdout) -> Arc<Self> {
        let rpc = Arc::new(Rpc {
            writer: Mutex::new(stdin),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            events: Mutex::new(None),
            broken: AtomicBool::new(false),
            permission: Mutex::new(None),
            question: Mutex::new(None),
        });
        let reader = rpc.clone();
        tokio::spawn(async move {
            // `lines()` splits on LF (dropping a CR before it) and not on
            // U+2028/U+2029, which JSON strings may hold — what Pi requires.
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(record) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let id = record.get("id").and_then(|v| v.as_str()).map(String::from);
                if record.get("type").and_then(|t| t.as_str()) == Some("extension_ui_request") {
                    let Some(id) = id else { continue };
                    // A dialog the user can answer, put to them on the app's
                    // card when one is wired; else cancelled, as below.
                    if let Some(asked) = super::questions::pi_question(&record, PERMISSION_TITLE) {
                        if let Some(ask) = reader.question.lock().await.clone() {
                            let rpc = reader.clone();
                            tokio::spawn(async move {
                                let answers = ask(vec![asked.question.clone()]).await;
                                let reply =
                                    super::questions::pi_reply(&id, &asked, answers.as_deref());
                                let _ = rpc.write_record(&reply).await;
                            });
                            continue;
                        }
                    }
                    let answer = match classify_ui_request(&record) {
                        UiRequest::Ignore => continue,
                        UiRequest::Cancel => None,
                        UiRequest::Permission(request) => Some(request),
                    };
                    // Answered off the read loop: asking the user can take a
                    // while, and Pi's events keep coming meanwhile.
                    let rpc = reader.clone();
                    tokio::spawn(async move {
                        let reply = match answer {
                            Some(request) => {
                                let gate = rpc.permission.lock().await.clone();
                                let allowed = match gate {
                                    Some(gate) => gate(request).await,
                                    None => false,
                                };
                                json!({ "type": "extension_ui_response", "id": id, "confirmed": allowed })
                            }
                            None => {
                                json!({ "type": "extension_ui_response", "id": id, "cancelled": true })
                            }
                        };
                        let _ = rpc.write_record(&reply).await;
                    });
                    continue;
                }
                if record.get("type").and_then(|t| t.as_str()) == Some("response") {
                    if let Some(tx) = match id {
                        Some(id) => reader.pending.lock().await.remove(&id),
                        None => None,
                    } {
                        let _ = tx.send(record);
                    }
                    continue;
                }
                if let Some(tx) = reader.events.lock().await.as_ref() {
                    let _ = tx.send(record);
                }
            }
            // Pi exited: fail what's waiting and end the turn.
            reader.pending.lock().await.clear();
            if let Some(tx) = reader.events.lock().await.as_ref() {
                let _ = tx.send(json!({ "type": "__exited" }));
            }
        });
        rpc
    }

    /// Write one JSONL record, within the command deadline. A write that
    /// times out may have stopped mid-line, so it breaks the connection.
    async fn write_record(&self, record: &Value) -> Result<()> {
        if self.broken.load(Ordering::SeqCst) {
            return Err(anyhow!("Pi's connection is broken"));
        }
        let mut line = serde_json::to_vec(record)?;
        line.push(b'\n');
        let write = async {
            let mut w = self.writer.lock().await;
            w.write_all(&line).await?;
            w.flush().await
        };
        match tokio::time::timeout(std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS), write)
            .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(anyhow!("Pi isn't running: {e}")),
            Err(_) => {
                self.broken.store(true, Ordering::SeqCst);
                Err(anyhow!("Pi stopped reading its input"))
            }
        }
    }

    /// Send a command and wait for its response; `Ok(data)` on success,
    /// `Err(error)` on `success: false`. One deadline covers the write and
    /// the answer, and the pending entry goes on any failure.
    async fn command(&self, mut cmd: Value) -> Result<Value> {
        let id = format!("fleet-{}", self.next_id.fetch_add(1, Ordering::SeqCst));
        cmd["id"] = json!(id);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), tx);
        let deadline =
            tokio::time::Instant::now() + std::time::Duration::from_secs(COMMAND_TIMEOUT_SECS);
        let wait = async {
            self.write_record(&cmd).await?;
            rx.await.map_err(|_| anyhow!("Pi exited"))
        };
        let resp = match tokio::time::timeout_at(deadline, wait).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(e)) => {
                self.pending.lock().await.remove(&id);
                return Err(e);
            }
            Err(_) => {
                self.pending.lock().await.remove(&id);
                return Err(anyhow!("Pi didn't answer `{}`", cmd["type"]));
            }
        };
        if resp.get("success").and_then(|v| v.as_bool()) == Some(true) {
            Ok(resp.get("data").cloned().unwrap_or(Value::Null))
        } else {
            Err(anyhow!(
                "{}",
                resp.get("error")
                    .and_then(|e| e.as_str())
                    .unwrap_or("Pi refused the command")
            ))
        }
    }

    async fn listen(&self) -> mpsc::UnboundedReceiver<Value> {
        let (tx, rx) = mpsc::unbounded_channel();
        *self.events.lock().await = Some(tx);
        rx
    }
}

// ─── The bridge ──────────────────────────────────────────────────────────

struct State {
    rpc: Arc<Rpc>,
    /// Kept so dropping the bridge kills Pi (`kill_on_drop`).
    _proc: Child,
    pi_session_id: String,
    model: String,
    models: Vec<ModelInfo>,
}

pub struct PiBridge {
    pub session_id: String,
    pub project_path: String,
    pub model_name: Option<String>,
    /// Pi's session id from the last turn, to resume it.
    pub resume_session_id: Option<String>,
    pub system_prompt: Option<String>,
    /// Fleet's permission mode for the session; every mode but the bypass
    /// ones loads the permission extension.
    pub permission_mode: String,
    /// Asks the user, for the calls the mode leaves to them. Without one
    /// (a dispatched task, the staff agent) those calls are refused.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Puts another extension's dialogs (`select`, `confirm`, `input`,
    /// `editor`) to the user on the app's card. Unset, they are cancelled.
    pub question_asker: Option<super::questions::Asker>,
    aborted: Arc<AtomicBool>,
    abort_notify: Arc<tokio::sync::Notify>,
    state: Arc<Mutex<Option<State>>>,
}

impl PiBridge {
    pub fn new(
        session_id: impl Into<String>,
        project_path: impl Into<String>,
        model_name: Option<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            project_path: project_path.into(),
            model_name,
            resume_session_id: None,
            system_prompt: None,
            permission_mode: "default".to_string(),
            permission_handler: None,
            question_asker: None,
            aborted: Arc::new(AtomicBool::new(false)),
            abort_notify: Arc::new(tokio::sync::Notify::new()),
            state: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn set_model(&self, model: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Pi session not started"))?;
        let (provider, model_id) = split_model_ref(model)
            .ok_or_else(|| anyhow!("Pi models are named provider/model, not {model:?}"))?;
        st.rpc
            .command(json!({ "type": "set_model", "provider": provider, "modelId": model_id }))
            .await?;
        st.model = model.to_string();
        Ok(st.models.clone())
    }

    async fn cold_start(&self, account_env: Vec<(String, String)>) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        if let crate::services::exec_target::ExecTarget::Container { .. } =
            crate::services::exec_target::parse(&self.project_path)
        {
            anyhow::bail!(
                "Pi has no container profile yet, so Fleetify can't run it inside a container. \
                 Switch this session to a local folder."
            );
        }
        let bin = crate::providers::cli_auth::resolve_bin(ID, "pi")
            .ok_or_else(|| anyhow!("Pi isn't installed. Install it from Settings → Providers."))?;
        let cwd = if self.project_path.is_empty() {
            fleetify_core::user_home().to_string_lossy().into_owned()
        } else {
            fleetify_core::strip_verbatim_prefix(std::path::Path::new(&self.project_path))
                .to_string_lossy()
                .into_owned()
        };
        let extension = if is_bypass(&self.permission_mode) {
            None
        } else {
            Some(
                permission_extension_path()
                    .map_err(|e| anyhow!("couldn't write Pi's permission extension: {e}"))?
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        let mut cmd = fleetify_core::process::tokio_command(&bin);
        cmd.args(spawn_args(
            self.resume_session_id.as_deref(),
            self.model_name.as_deref(),
            &self.permission_mode,
            extension.as_deref(),
        ))
        .current_dir(&cwd)
        .envs(account_env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
        super::apply_clean_path(&mut cmd);
        let mut proc = cmd
            .spawn()
            .map_err(|e| anyhow!("Pi couldn't start ({e})."))?;
        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for pi"))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for pi"))?;
        // Pi says on stderr why it stopped when it exits before answering.
        let stderr_tail = super::stderr_tail::StderrTail::default();
        if let Some(stderr) = proc.stderr.take() {
            stderr_tail.drain(stderr, ID);
        }
        let rpc = Rpc::start(stdin, stdout);
        *rpc.question.lock().await = self.question_asker.clone();
        let mode = self.permission_mode.clone();
        let handler = self.permission_handler.clone();
        *rpc.permission.lock().await = Some(Arc::new(move |request: Value| {
            let mode = mode.clone();
            let handler = handler.clone();
            Box::pin(async move {
                let tool = request.get("tool").and_then(|t| t.as_str()).unwrap_or("");
                match gate(&mode, tool) {
                    Gate::Allow => true,
                    Gate::Deny => false,
                    Gate::Ask => match handler {
                        Some(ask) => {
                            let input = request.get("input").cloned().unwrap_or(Value::Null);
                            let (name, input) = translate_tool(tool, &input);
                            ask(name, input).await
                        }
                        None => {
                            tracing::warn!(target: "pi", "refused a {tool} call: nobody to ask");
                            false
                        }
                    },
                }
            })
        }));

        let state = match rpc.command(json!({ "type": "get_state" })).await {
            Ok(state) => state,
            Err(e) => return Err(stderr_tail.explain(e, "Pi exited").await),
        };
        let models = rpc
            .command(json!({ "type": "get_available_models" }))
            .await
            .map(|d| parse_models(&d))
            .unwrap_or_default();
        let model = state.get("model").and_then(model_ref).unwrap_or_default();
        let pi_session_id = state
            .get("sessionId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        *guard = Some(State {
            rpc,
            _proc: proc,
            pi_session_id,
            model,
            models,
        });
        Ok(())
    }

    pub async fn send_message(
        &self,
        msg: &str,
        ctx: BridgeContext,
    ) -> Result<mpsc::Receiver<BridgeEvent>> {
        self.aborted.store(false, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel::<BridgeEvent>(64);
        let text = prompt_text(self.system_prompt.as_deref(), msg);
        let session_id = self.session_id.clone();
        let aborted = self.aborted.clone();
        let abort_notify = self.abort_notify.clone();
        let state_mu = self.state.clone();
        let needs_start = state_mu.lock().await.is_none();
        let starter = needs_start.then(|| {
            let bridge = PiBridge {
                session_id: self.session_id.clone(),
                project_path: self.project_path.clone(),
                model_name: self.model_name.clone(),
                resume_session_id: self.resume_session_id.clone(),
                system_prompt: None,
                permission_mode: self.permission_mode.clone(),
                permission_handler: self.permission_handler.clone(),
                question_asker: self.question_asker.clone(),
                aborted: Arc::new(AtomicBool::new(false)),
                abort_notify: self.abort_notify.clone(),
                state: self.state.clone(),
            };
            let env = ctx.account_env.clone();
            async move { bridge.cold_start(env).await }
        });

        tokio::spawn(async move {
            let done = |tx: mpsc::Sender<BridgeEvent>| async move {
                let _ = tx
                    .send(BridgeEvent::Status {
                        status: "done".into(),
                    })
                    .await;
            };
            if let Some(start) = starter {
                if let Err(e) = start.await {
                    let error = format!("{e:#}");
                    let _ = tx
                        .send(failure_event(&error, format!("Pi couldn't start: {error}")))
                        .await;
                    done(tx).await;
                    return;
                }
            }
            let Some((rpc, pi_sid, model, models)) = state_mu.lock().await.as_ref().map(|s| {
                (
                    s.rpc.clone(),
                    s.pi_session_id.clone(),
                    s.model.clone(),
                    s.models.clone(),
                )
            }) else {
                done(tx).await;
                return;
            };
            let model_label = if model.is_empty() {
                "Pi".to_string()
            } else {
                model.clone()
            };
            let _ = tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;
            let _ = tx
                .send(BridgeEvent::Init {
                    session_id,
                    claude_session_id: (!pi_sid.is_empty()).then_some(pi_sid),
                    model: model_label.clone(),
                    tools_count: 0,
                })
                .await;
            if !models.is_empty() {
                let _ = tx
                    .send(BridgeEvent::AvailableModels {
                        models: models_to_json(&models),
                        current: model.clone(),
                    })
                    .await;
            }

            // Stop may come before the prompt goes out (then it never does)
            // or after (then the run is aborted). Registered before the flag
            // is read, so a Stop between the two still reaches the run.
            let stop = abort_notify.notified();
            tokio::pin!(stop);
            stop.as_mut().enable();
            if aborted.load(Ordering::SeqCst) {
                done(tx).await;
                return;
            }

            // Listen before prompting, so a fast run can't finish unseen.
            let mut events = rpc.listen().await;
            match rpc
                .command(json!({ "type": "prompt", "message": text }))
                .await
            {
                Err(e) => {
                    let error = format!("{e:#}");
                    let _ = tx
                        .send(failure_event(
                            &error,
                            format!("Pi refused the prompt: {error}"),
                        ))
                        .await;
                    done(tx).await;
                    return;
                }
                // An extension command consumed it: no run follows.
                Ok(data) if data.get("disposition").and_then(|d| d.as_str()) == Some("handled") => {
                    done(tx).await;
                    return;
                }
                Ok(_) => {}
            }

            let mut usage = TurnUsage::default();
            let mut failure: Option<String> = None;
            let mut stop_sent = false;
            loop {
                let event = tokio::select! {
                    biased;
                    event = events.recv() => event,
                    _ = &mut stop, if !stop_sent => {
                        stop_sent = true;
                        let rpc = rpc.clone();
                        tokio::spawn(async move {
                            let _ = rpc.command(json!({ "type": "abort" })).await;
                        });
                        continue;
                    }
                };
                let Some(event) = event else { break };
                if event.get("type").and_then(|t| t.as_str()) == Some("__exited") {
                    failure.get_or_insert_with(|| "Pi exited during the turn".to_string());
                    // The next turn starts Pi again, unless another
                    // connection has already taken this one's place.
                    let mut guard = state_mu.lock().await;
                    if guard.as_ref().is_some_and(|s| Arc::ptr_eq(&s.rpc, &rpc)) {
                        *guard = None;
                    }
                    break;
                }
                match translate_event(&event) {
                    Step::Emit(e) => {
                        if !aborted.load(Ordering::SeqCst) {
                            let _ = tx.send(e).await;
                        }
                    }
                    Step::MessageDone { usage: u, error } => {
                        usage.add(&u);
                        if let Some(e) = error {
                            failure = Some(e);
                        }
                    }
                    Step::Settled => break,
                    Step::Ignore => {}
                }
            }

            if usage.any() {
                let cost_usd = if usage.cost > 0.0 {
                    usage.cost
                } else {
                    crate::services::pricing::calculate_cost(
                        &model_label,
                        usage.input as i64,
                        usage.output as i64,
                        usage.cache_read as i64,
                        usage.cache_write as i64,
                    )
                };
                let _ = tx
                    .send(BridgeEvent::Cost {
                        usage: json!({
                            "input_tokens": usage.input,
                            "output_tokens": usage.output,
                            "cache_read_tokens": usage.cache_read,
                            "cache_write_tokens": usage.cache_write,
                        }),
                        cost_usd,
                        model: model_label.clone(),
                    })
                    .await;
            }
            if let Some(error) = failure.filter(|_| !aborted.load(Ordering::SeqCst)) {
                let _ = tx.send(failure_event(&error, format!("Pi: {error}"))).await;
            }
            done(tx).await;
        });
        Ok(rx)
    }

    pub async fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        // The turn may not have sent its prompt yet; it reads the flag
        // before it does, and this wakes it once it has.
        self.abort_notify.notify_waiters();
        let rpc = self.state.lock().await.as_ref().map(|s| s.rpc.clone());
        if let Some(rpc) = rpc {
            let _ = rpc.command(json!({ "type": "abort" })).await;
        }
    }
}

/// The models Pi can use, from a short-lived `pi --mode rpc --no-session`.
/// None at all means it has no credentials: that's an error (the scan reads
/// it as signed out), not an empty list.
pub async fn list_models(cwd: &str) -> Result<Vec<ModelInfo>> {
    let bin = crate::providers::cli_auth::resolve_bin(ID, "pi")
        .ok_or_else(|| anyhow!("Pi isn't installed"))?;
    let mut cmd = fleetify_core::process::tokio_command(&bin);
    cmd.args(["--mode", "rpc", "--no-session"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    if !cwd.is_empty() {
        cmd.current_dir(cwd);
    }
    super::apply_clean_path(&mut cmd);
    let mut child = cmd.spawn()?;
    let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let rpc = Rpc::start(stdin, stdout);
    let data = rpc.command(json!({ "type": "get_available_models" })).await;
    let _ = child.kill().await;
    let models = parse_models(&data?);
    if models.is_empty() {
        anyhow::bail!("Pi is not logged in to any model provider (no models available)");
    }
    Ok(models)
}

#[cfg(test)]
mod tests {

    #[test]
    fn tool_calls_are_gated_by_the_permission_mode() {
        // Reads pass in every mode.
        for mode in ["default", "acceptEdits", "plan"] {
            assert_eq!(gate(mode, "read"), Gate::Allow, "{mode}");
            assert_eq!(gate(mode, "grep"), Gate::Allow, "{mode}");
        }
        assert_eq!(gate("default", "bash"), Gate::Ask);
        assert_eq!(gate("default", "write"), Gate::Ask);
        assert_eq!(gate("acceptEdits", "edit"), Gate::Allow);
        assert_eq!(gate("acceptEdits", "bash"), Gate::Ask);
        assert_eq!(gate("plan", "write"), Gate::Deny);
        assert_eq!(gate("plan", "bash"), Gate::Deny);
        assert_eq!(gate("bypassPermissions", "bash"), Gate::Allow);
        // An extension's or MCP server's tool asks too.
        assert_eq!(gate("default", "mcp__x__y"), Gate::Ask);
    }

    #[test]
    fn extension_dialogs_are_told_apart() {
        // What Pi 1.7 sent for the permission extension (2026-12-01).
        let ours = json!({
            "type": "extension_ui_request", "id": "e1", "method": "confirm",
            "title": "fleetify-permission",
            "message": "{\"tool\":\"bash\",\"input\":{\"command\":\"ls\"}}"
        });
        assert_eq!(
            classify_ui_request(&ours),
            UiRequest::Permission(json!({"tool": "bash", "input": {"command": "ls"}}))
        );
        let other = json!({"type": "extension_ui_request", "id": "e2", "method": "select",
                           "title": "Pick one", "options": ["a"]});
        assert_eq!(classify_ui_request(&other), UiRequest::Cancel);
        let notice = json!({"type": "extension_ui_request", "id": "e3", "method": "notify",
                            "message": "hi"});
        assert_eq!(classify_ui_request(&notice), UiRequest::Ignore);
    }

    use super::*;

    #[test]
    fn models_are_named_provider_slash_model() {
        let data = json!({"models": [
            {"id": "claude-opus-5-5", "name": "Claude Opus 5.5", "provider": "anthropic"},
            {"id": "anthropic/claude-x", "provider": "openrouter"},
        ]});
        let models = parse_models(&data);
        assert_eq!(models[0].id, "anthropic/claude-opus-5-5");
        assert_eq!(models[0].name, "Claude Opus 5.5");
        assert_eq!(models[1].id, "openrouter/anthropic/claude-x");
        assert_eq!(models[1].name, "openrouter/anthropic/claude-x");
        assert_eq!(
            split_model_ref("openrouter/anthropic/claude-x"),
            Some(("openrouter", "anthropic/claude-x"))
        );
        assert_eq!(split_model_ref("no-slash"), None);
        // Signed out, Pi's state names an "unknown" model (seen on 1.7.0).
        assert_eq!(
            model_ref(&json!({"id": "unknown", "name": "unknown", "provider": "unknown"})),
            None
        );
    }

    #[test]
    fn spawn_resumes_and_picks_the_model() {
        assert_eq!(
            spawn_args(None, None, "bypassPermissions", None),
            ["--mode", "rpc"]
        );
        assert_eq!(
            spawn_args(
                Some("abc"),
                Some("anthropic/claude-opus-5-5"),
                "default",
                None
            ),
            [
                "--mode",
                "rpc",
                "--session",
                "abc",
                "--model",
                "anthropic/claude-opus-5-5"
            ]
        );
        // A placeholder model name isn't a Pi model reference.
        assert_eq!(
            spawn_args(Some(""), Some("default"), "default", None),
            ["--mode", "rpc"]
        );
        // The permission extension, and read-only tools for plan mode.
        assert_eq!(
            spawn_args(None, None, "plan", Some("/h/fleet-permissions.js")),
            [
                "--mode",
                "rpc",
                "--extension",
                "/h/fleet-permissions.js",
                "--tools",
                "read,grep,find,ls"
            ]
        );
    }

    #[test]
    fn events_become_bridge_events() {
        assert_eq!(
            translate_event(&json!({"type": "message_update",
                "assistantMessageEvent": {"type": "text_delta", "contentIndex": 0, "delta": "Hi"}})),
            Step::Emit(BridgeEvent::MessageDelta { text: "Hi".into() })
        );
        assert_eq!(
            translate_event(&json!({"type": "message_update",
                "assistantMessageEvent": {"type": "thinking_delta", "contentIndex": 1, "delta": "hmm"}})),
            Step::Emit(BridgeEvent::Thinking { text: "hmm".into() })
        );
        match translate_event(&json!({"type": "tool_execution_start", "toolCallId": "c1",
            "toolName": "edit", "args": {"path": "/p/a.rs", "edits": [{"oldText": "a", "newText": "b"}]}}))
        {
            Step::Emit(BridgeEvent::ToolStart {
                tool_id,
                name,
                input,
            }) => {
                assert_eq!((tool_id.as_str(), name.as_str()), ("c1", "Edit"));
                assert_eq!(input["file_path"], "/p/a.rs");
                assert_eq!(
                    (input["old_string"].as_str(), input["new_string"].as_str()),
                    (Some("a"), Some("b"))
                );
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            translate_event(
                &json!({"type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash",
                "result": {"content": [{"type": "text", "text": "done"}]}, "isError": false})
            ),
            Step::Emit(BridgeEvent::ToolEnd {
                tool_id: "c1".into(),
                output: "done".into(),
                is_error: false
            })
        );
        assert_eq!(
            translate_event(&json!({"type": "agent_settled", "aborted": false})),
            Step::Settled
        );
        assert_eq!(
            translate_event(&json!({"type": "agent_end", "messages": []})),
            Step::Ignore
        );
    }

    #[test]
    fn a_failed_model_call_and_its_usage_are_reported() {
        match translate_event(
            &json!({"type": "message_end", "message": {"role": "assistant",
            "stopReason": "error", "errorMessage": "No API key found for Anthropic.",
            "usage": {"input": 0, "output": 0, "cost": {"total": 0}}}}),
        ) {
            Step::MessageDone { error, .. } => {
                let e = error.unwrap();
                assert!(matches!(
                    failure_event(&e, "x".into()),
                    BridgeEvent::LoginRequired { .. }
                ));
            }
            other => panic!("{other:?}"),
        }
        let mut usage = TurnUsage::default();
        usage.add(
            &json!({"input": 100, "output": 20, "cacheRead": 5, "cacheWrite": 0,
            "cost": {"total": 0.0123}}),
        );
        usage.add(&json!({"input": 10, "output": 2, "cost": {"total": 0.001}}));
        assert_eq!((usage.input, usage.output, usage.cache_read), (110, 22, 5));
        assert!((usage.cost - 0.0133).abs() < 1e-9);
        // A user message's end isn't an assistant result.
        assert_eq!(
            translate_event(&json!({"type": "message_end", "message": {"role": "user"}})),
            Step::Ignore
        );
    }

    #[test]
    fn no_usable_model_asks_for_a_sign_in() {
        assert!(needs_sign_in("No model selected.\n\nUse /login …"));
        assert!(needs_sign_in(
            "No models available. Check your installation or add models"
        ));
        assert!(!needs_sign_in("ENOENT: no such file"));
        assert_eq!(
            prompt_text(Some("You are staff."), "hi"),
            "You are staff.\n\nhi"
        );
        assert_eq!(prompt_text(None, "hi"), "hi");
    }
}
