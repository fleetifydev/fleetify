//! Claude Code's stdio prompt route: permission prompts over the CLI's own
//! stdin and stdout, with no listener and no shared secret.
//!
//! Started with [`PromptRoute::Stdio`](super::args::PromptRoute::Stdio), the
//! CLI reads stream-json on stdin. The host opens the control channel with an
//! `initialize` request, then sends the user's message ([`StdioControl::open`]).
//! Each tool that needs approval arrives on stdout as a `control_request`
//! with subtype `can_use_tool`, carrying the tool name and its input. The
//! answer goes back on stdin as a `control_response`: `allow` with the input
//! to run (`updatedInput`), or `deny` with a message. Once the turn's
//! `result` is out, closing stdin ends the CLI.
//!
//! The answers never carry `updatedPermissions`, so nothing the CLI suggests
//! (a rule, another mode) is ever applied: suggestions to change the mode are
//! reported to the host instead ([`mode_changes`]).

use std::io;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;
use tokio::task::AbortHandle;

use super::args::cli_mode;
use crate::prompt::{ModeChange, PromptAnswer, PromptProtocol, PromptRequest, Prompter};
use crate::transport::AgentStdin;

/// The id of the `initialize` request [`StdioControl::open`] sends.
const INITIALIZE_ID: &str = "fleetify-init-1";

/// The request that opens the control channel.
pub fn initialize_request(request_id: &str) -> Value {
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": { "subtype": "initialize" },
    })
}

/// The user's message, as stream-json input.
pub fn user_message(text: &str) -> Value {
    json!({
        "type": "user",
        "session_id": "",
        "parent_tool_use_id": null,
        "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
    })
}

/// A `can_use_tool` request: the CLI asks before it runs a tool.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolPermission {
    /// What the answer names.
    pub request_id: String,
    pub tool_name: String,
    /// The input the tool would run with.
    pub input: Value,
    /// The model's id for the tool call.
    pub tool_use_id: Option<String>,
    /// The request, whole: it also carries the CLI's reason for asking and
    /// its permission suggestions.
    pub request: Value,
}

/// What one stdout message is to the stdio route.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    /// The CLI asks before it runs a tool.
    CanUseTool(ToolPermission),
    /// Any other request from the CLI. The route serves none of them.
    OtherRequest { request_id: String, subtype: String },
    /// The CLI's answer to one of the host's requests.
    Response(Value),
}

/// Reads `msg` as control traffic; `None` for any other message.
pub fn classify(msg: &Value) -> Option<Control> {
    match msg.get("type").and_then(Value::as_str)? {
        "control_request" => {
            let request_id = msg
                .get("request_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let request = msg.get("request").cloned().unwrap_or(json!({}));
            let subtype = request
                .get("subtype")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if subtype != "can_use_tool" {
                return Some(Control::OtherRequest {
                    request_id,
                    subtype,
                });
            }
            let field = |k: &str| request.get(k).and_then(Value::as_str).map(str::to_string);
            Some(Control::CanUseTool(ToolPermission {
                request_id,
                tool_name: field("tool_name").unwrap_or_default(),
                input: request.get("input").cloned().unwrap_or(json!({})),
                tool_use_id: field("tool_use_id"),
                request,
            }))
        }
        "control_response" => Some(Control::Response(msg.clone())),
        _ => None,
    }
}

/// What the person is shown for a tool's input: the command, path, URL,
/// query or pattern when the input names one, else the input itself.
fn summary_of(tool: &str, input: &Value) -> String {
    let field = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    let named = match tool.to_ascii_lowercase().as_str() {
        "bash" | "powershell" => field("command"),
        "notebookread" | "notebookedit" => field("notebook_path"),
        "read" | "write" | "edit" | "multiedit" => field("file_path"),
        "webfetch" => field("url"),
        "websearch" => field("query"),
        "glob" | "grep" => field("pattern"),
        _ => None,
    };
    match named {
        Some(v) => v.to_string(),
        None => serde_json::to_string_pretty(input).unwrap_or_default(),
    }
}

/// The prompt a `can_use_tool` request puts to the host.
pub fn prompt_request(permission: &ToolPermission) -> PromptRequest {
    PromptRequest {
        protocol: PromptProtocol::ClaudeCode,
        agent_request_id: permission.tool_use_id.clone(),
        tool_name: permission.tool_name.clone(),
        input: permission.input.clone(),
        summary: summary_of(&permission.tool_name, &permission.input),
    }
}

/// Every attempt to change the permission mode a `can_use_tool` request
/// carries: a `setMode` among its permission suggestions, and the plan-mode
/// tools, which ask to leave or enter plan mode. None is applied; the
/// request itself is still put to the host.
pub fn mode_changes(permission: &ToolPermission) -> Vec<ModeChange> {
    let mut out = Vec::new();
    let suggestions = permission
        .request
        .get("permission_suggestions")
        .and_then(Value::as_array);
    for suggestion in suggestions.into_iter().flatten() {
        if suggestion.get("type").and_then(Value::as_str) == Some("setMode") {
            out.push(ModeChange {
                protocol: PromptProtocol::ClaudeCode,
                requested: suggestion
                    .get("mode")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                via: "permission_suggestions".into(),
                detail: suggestion.clone(),
            });
        }
    }
    let requested = match permission.tool_name.as_str() {
        "ExitPlanMode" => Some(None),
        "EnterPlanMode" => Some(Some("plan".to_string())),
        _ => None,
    };
    if let Some(requested) = requested {
        out.push(ModeChange {
            protocol: PromptProtocol::ClaudeCode,
            requested,
            via: permission.tool_name.clone(),
            detail: permission.input.clone(),
        });
    }
    out
}

/// The mode a `system` message says the CLI runs in, when it says one.
pub fn reported_mode(msg: &Value) -> Option<&str> {
    if msg.get("type").and_then(Value::as_str) != Some("system") {
        return None;
    }
    msg.get("permissionMode").and_then(Value::as_str)
}

/// The answer to a `can_use_tool` request. An allow runs `updated_input`
/// when the host gave one, else the input the CLI asked with.
pub fn control_response(request_id: &str, answer: &PromptAnswer, asked_input: &Value) -> Value {
    let inner = match answer {
        PromptAnswer::Allow { updated_input } => json!({
            "behavior": "allow",
            "updatedInput": updated_input.clone().unwrap_or_else(|| asked_input.clone()),
        }),
        PromptAnswer::Deny { message } => json!({
            "behavior": "deny",
            "message": message.as_deref().unwrap_or("The request was not approved."),
        }),
    };
    json!({
        "type": "control_response",
        "response": { "subtype": "success", "request_id": request_id, "response": inner },
    })
}

/// The refusal of a request the route doesn't serve.
pub fn error_response(request_id: &str, error: &str) -> Value {
    json!({
        "type": "control_response",
        "response": { "subtype": "error", "request_id": request_id, "error": error },
    })
}

/// The host's end of one CLI's stdio prompt route: it writes the control
/// channel's messages to stdin and answers the CLI's requests.
#[derive(Clone)]
pub struct StdioControl {
    stdin: Arc<Mutex<Option<AgentStdin>>>,
    prompter: Prompter,
    /// The CLI's name for the mode the caller fixed ([`cli_mode`]).
    fixed_mode: &'static str,
    /// The tasks still waiting on the host for an answer, ended by
    /// [`close`](Self::close).
    asks: Arc<parking_lot::Mutex<Vec<AbortHandle>>>,
}

impl StdioControl {
    /// `permission_mode` is the mode the CLI was started in, as passed to
    /// [`ArgsBuilder::permission_mode`](super::args::ArgsBuilder::permission_mode).
    pub fn new(stdin: AgentStdin, prompter: Prompter, permission_mode: &str) -> Self {
        Self {
            stdin: Arc::new(Mutex::new(Some(stdin))),
            prompter,
            fixed_mode: cli_mode(permission_mode),
            asks: Arc::default(),
        }
    }

    /// Opens the control channel and sends the user's message. Stdin stays
    /// open for the answers.
    pub async fn open(&self, prompt: &str) -> io::Result<()> {
        self.send(&initialize_request(INITIALIZE_ID)).await?;
        self.send(&user_message(prompt)).await
    }

    /// Writes one message to stdin, as a line.
    pub async fn send(&self, msg: &Value) -> io::Result<()> {
        let mut line = serde_json::to_vec(msg)?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        let Some(pipe) = stdin.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the CLI's stdin is closed",
            ));
        };
        pipe.write_all(&line).await?;
        pipe.flush().await
    }

    /// Ends the input, which ends the CLI once its turn is done. A request
    /// still waiting on the host is withdrawn: no answer can reach the CLI
    /// any more.
    pub async fn close(&self) {
        for ask in self.asks.lock().drain(..) {
            ask.abort();
        }
        if let Some(mut pipe) = self.stdin.lock().await.take() {
            let _ = pipe.shutdown().await;
        }
    }

    /// Handles `msg` when it is control traffic and says whether it was.
    /// Each permission request is put to the host on a task of its own, so
    /// stdout is read on while the host decides; a request the route doesn't
    /// serve is refused.
    pub fn handle(&self, msg: &Value) -> bool {
        let Some(control) = classify(msg) else {
            return false;
        };
        match control {
            Control::CanUseTool(permission) => {
                // A request carrying a change the host failed to hear is
                // denied rather than asked.
                let mut heard = true;
                for change in mode_changes(&permission) {
                    heard &= self.prompter.report(change);
                }
                let this = self.clone();
                let ask = tokio::spawn(async move {
                    let answer = if heard {
                        this.prompter.ask(prompt_request(&permission)).await
                    } else {
                        PromptAnswer::Deny { message: None }
                    };
                    let reply =
                        control_response(&permission.request_id, &answer, &permission.input);
                    if let Err(e) = this.send(&reply).await {
                        tracing::warn!(
                            target: "fleetify::bridges::claude",
                            error = %e,
                            "could not answer claude's permission request"
                        );
                    }
                });
                let mut asks = self.asks.lock();
                asks.retain(|a| !a.is_finished());
                asks.push(ask.abort_handle());
            }
            Control::OtherRequest {
                request_id,
                subtype,
            } => {
                tracing::debug!(
                    target: "fleetify::bridges::claude",
                    %subtype,
                    "refusing a control request the stdio route doesn't serve"
                );
                let this = self.clone();
                tokio::spawn(async move {
                    let reply = error_response(&request_id, "not supported by this host");
                    let _ = this.send(&reply).await;
                });
            }
            Control::Response(_) => {}
        }
        true
    }

    /// Reports a mode other than the fixed one when a `system` message says
    /// the CLI runs in it. Nothing changes it back: the host decides. No
    /// request rides on it, so a host that fails to hear it denies nothing.
    pub fn observe(&self, msg: &Value) {
        if let Some(mode) = reported_mode(msg).filter(|m| *m != self.fixed_mode) {
            let _ = self.prompter.report(ModeChange {
                protocol: PromptProtocol::ClaudeCode,
                requested: Some(mode.to_string()),
                via: "permissionMode".into(),
                detail: msg.clone(),
            });
        }
    }
}
