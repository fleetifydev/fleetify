//! `fleet-dispatch-mcp` — stdio MCP server letting an agent route a
//! sub-task to another fleet agent without going back to the user.
//! Faithful port of `services/dispatch_mcp.py`.
//!
//! Wire format: line-delimited JSON-RPC 2.0 on stdin/stdout. Same
//! shape as fleet-memory-mcp.
//!
//! Env (set by ClaudeBridge::build_mcp_config at spawn):
//!   FLEETIFY_SESSION_ID       — caller session id (used for rate-
//!                                limit keying + self-dispatch refuse)
//!   FLEETIFY_INTERNAL_SECRET  — loopback secret shared with the
//!                                in-process backend; authenticates
//!                                the dispatch POST without exposing
//!                                the user's JWT to a subprocess.
//!   FLEETIFY_BACKEND_URL      — defaults to http://127.0.0.1:8765
//!
//! Tools exposed:
//!   dispatch_to_agent(agent: <uuid|name>, task: <string>)
//!   spawn_agent(project_path, …)
//!   list_agents(agent?: <uuid|name>)
//!   send_message(agent: <uuid|name>, message: <string>)
//!
//! A dispatch hands over a task and its report comes back; a message is a
//! note the other agent reads in a turn of its own, and answers with
//! send_message if it needs to (`services::agent_messages` in the backend).
//!
//! Safety:
//!   - Per-session rate limit: max 5 dispatches per 60 s.
//!   - Self-dispatch (caller == target) refused.
//!   - Target resolved by EXACT UUID or case-insensitive name. No
//!     partial match (avoids mis-routing in fleets with similar names).

// Agent CLIs start this server with its standard streams piped, and not all of
// them stop Windows from opening a console window for a console program. A
// GUI-subsystem program gets no console, and this one needs none: it uses only
// the standard streams it inherits (Rust reads a missing one as end of input
// and drops what is written to it).
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Result;
use mcp_stdio::{Backend, Server, SECRET_HEADER};
use serde_json::{json, Value};

const RATE_WINDOW: Duration = Duration::from_secs(60);
const RATE_MAX: usize = 5;

const SERVER: Server = Server {
    name: "fleet-dispatch-mcp",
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
        "dispatch_to_agent" => dispatch_to_agent(args).await,
        "spawn_agent" => spawn_agent(args).await,
        "list_agents" => list_agents(args).await,
        "send_message" => send_message(args).await,
        other => Err(format!("unknown tool: {other}")),
    }
}

fn tools_list() -> Value {
    json!([
        {
            "name": "dispatch_to_agent",
            "description": "Send a task to another fleet agent and continue your own work. Use when you've identified a sub-task that another agent is better positioned to handle (different project, different specialty, different angle). The target agent runs the task in the background while you go on with your work: you do NOT wait for it. When every task you dispatched has finished, their reports come back to you in a new message. Rate-limited to 5 dispatches per minute. Cannot dispatch to yourself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agent": { "type": "string", "description": "Exact UUID or case-insensitive title of the target agent." },
                    "task":  { "type": "string", "description": "Task description for the target. Be specific — the agent only sees this string, not your context." }
                },
                "required": ["agent", "task"]
            }
        },
        {
            "name": "spawn_agent",
            "description": "Create a NEW fleet agent (a fresh session) for a project, configured with a provider, model, and permission mode. Use when no existing agent fits and you need to stand one up. Returns the new session_id, which you can then dispatch_to_agent. The spawned agent cannot exceed YOUR permission level. Optional fields are inferred server-side (best available provider, its default model).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_path":    { "type": "string", "description": "Absolute path of the project folder the agent works in. Required." },
                    "task":            { "type": "string", "description": "Optional first task — if set, the agent starts working on it immediately; if omitted, it is created idle for a later dispatch_to_agent." },
                    "title":           { "type": "string", "description": "Short agent name, e.g. \"code-reviewer\"." },
                    "tool":            { "type": "string", "description": "Provider id, e.g. \"claude\", \"openai\", \"gemini\". Omit to auto-pick the best available." },
                    "model":           { "type": "string", "description": "Model hint, e.g. \"opus 4.8\" — canonicalised server-side. Omit for the provider's default model." },
                    "permission_mode": { "type": "string", "description": "The permission mode: the provider's own mode id, or plain words (\"ask\", \"accept edits\", \"plan\", \"full auto\") that take that provider's mode for them, e.g. \"full auto\" is always-proceed on antigravity-cli and yolo on kimi-code. A provider with no mode for the words starts in its default. Omit for the default. Clamped to your own level." },
                    "agent_template":  { "type": "string", "description": "Optional builtin template id, e.g. \"reverse_engineering\"." },
                    "server":          { "type": "string", "description": "Optional: the name of one of the user's saved servers (Settings → Remote). With mode \"run\" the agent runs on that server and project_path is an absolute folder there; with mode \"attach\" it runs here in project_path and gets that server's tools. Omit to work on this machine." },
                    "mode":            { "type": "string", "description": "\"run\" or \"attach\", only with server. Omit for the server's own default." },
                    "use_worktree":    { "type": "boolean", "description": "Git worktree isolation. Default false (work directly in the folder); set true only when isolation is explicitly needed." }
                },
                "required": ["project_path"]
            }
        },
        {
            "name": "list_agents",
            "description": "List the user's other agents (sessions) you can write to with send_message or give work to with dispatch_to_agent: each one's id, title, provider, model, project folder and status. A `running` agent reads a message once its current turn ends. `can_message` is false for an agent that runs with more permissions than you, which you can't write to. The agents working in your project come first, each with `in_your_project`: whether it works in your folder or in a worktree of its own (and its branch), what it was asked last, and the files it edited in the last day. With `agent`, you get that one agent's last requests, its recent activity (files edited, commands run, other tools) and, for an agent in its own worktree, what its branch changed and what it hasn't committed yet: check it before you edit files another agent works on.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agent": { "type": "string", "description": "Optional: exact id or case-insensitive title of one agent to see what it has been doing. Omit to list them all." }
                }
            }
        },
        {
            "name": "send_message",
            "description": "Send a short message to another of the user's agents: to tell it something it should know (\"I changed the API in src/api.rs\"), or to ask it something. It isn't a task and nothing comes back by itself: the agent reads the message in a turn of its own (after its current turn, if it is busy) and answers with send_message only if the message needs an answer, so its answer arrives later as a new message to you. To hand over work and get a report, use dispatch_to_agent instead. Don't answer a message that needs no answer, such as a thank-you. Call list_agents to find the agents. Rate-limited to 6 messages per minute; after 6 messages in a row between agents without the user, sending is refused until the user writes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "agent":   { "type": "string", "description": "Exact id or case-insensitive title of the agent, as list_agents gives it." },
                    "message": { "type": "string", "description": "The message. The agent sees only this and your name, not your context: say what it needs to know." }
                },
                "required": ["agent", "message"]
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

fn check_rate(session_id: &str) -> Result<(), String> {
    static LOG: std::sync::OnceLock<Mutex<HashMap<String, Vec<Instant>>>> =
        std::sync::OnceLock::new();
    let log = LOG.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = log.lock().unwrap();
    let entry = g.entry(session_id.to_string()).or_default();
    let now = Instant::now();
    entry.retain(|t| now.duration_since(*t) < RATE_WINDOW);
    if entry.len() >= RATE_MAX {
        return Err(format!(
            "rate-limited: {RATE_MAX} dispatches per {}s",
            RATE_WINDOW.as_secs()
        ));
    }
    entry.push(now);
    Ok(())
}

async fn dispatch_to_agent(args: Value) -> Result<Value, String> {
    let Backend {
        url: backend,
        secret,
        session_id: caller,
    } = Backend::from_env()?;

    let agent_ref = args
        .get("agent")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let task = args
        .get("task")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if agent_ref.is_empty() || task.is_empty() {
        return Err("agent and task are required".into());
    }
    check_rate(&caller)?;

    // Single round-trip to the loopback dispatch endpoint. The
    // backend resolves agent_ref (UUID or title), ownership-checks,
    // refuses self-dispatch, persists the target user message, and
    // spawns the bridge run. Once every task the caller dispatched has
    // finished, their reports come back to it in a new message.
    let url = format!("{backend}/api/internal/dispatch");
    let r = backend_client()?
        .post(&url)
        .header(SECRET_HEADER, &secret)
        .json(&json!({
            "caller_session_id": caller,
            "agent": agent_ref,
            "task": task,
        }))
        .send()
        .await
        .map_err(|e| format!("POST /api/internal/dispatch failed: {e}"))?;
    let status = r.status();
    if !status.is_success() {
        let body = r.text().await.unwrap_or_default();
        return Err(format!(
            "/api/internal/dispatch returned {}: {}",
            status.as_u16(),
            body.trim()
        ));
    }
    let v: Value = r
        .json()
        .await
        .map_err(|e| format!("decode dispatch response failed: {e}"))?;
    Ok(v)
}

/// Create a new fleet agent via the loopback `/api/internal/spawn`. The
/// backend resolves the semi-structured args (provider/model/permission hints),
/// enforces the permission clamp, and returns the new session_id. Rate-limited
/// with the same 5/60s window as dispatch to throttle spawn loops.
async fn spawn_agent(args: Value) -> Result<Value, String> {
    let Backend {
        url: backend,
        secret,
        session_id: caller,
    } = Backend::from_env()?;

    let project = args
        .get("project_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if project.is_empty() {
        return Err("project_path is required".into());
    }
    check_rate(&caller)?;

    // Forward the caller id + whatever optional hints were provided. The
    // backend does all resolution/validation/clamping.
    let mut body = serde_json::Map::new();
    body.insert("caller_session_id".into(), json!(caller));
    for key in [
        "project_path",
        "title",
        "tool",
        "model",
        "permission_mode",
        "agent_template",
        "task",
        "use_worktree",
        "server",
        "mode",
    ] {
        if let Some(v) = args.get(key) {
            body.insert(key.into(), v.clone());
        }
    }

    let url = format!("{backend}/api/internal/spawn");
    let r = backend_client()?
        .post(&url)
        .header(SECRET_HEADER, &secret)
        .json(&Value::Object(body))
        .send()
        .await
        .map_err(|e| format!("POST /api/internal/spawn failed: {e}"))?;
    let status = r.status();
    if !status.is_success() {
        let body = r.text().await.unwrap_or_default();
        return Err(format!(
            "/api/internal/spawn returned {}: {}",
            status.as_u16(),
            body.trim()
        ));
    }
    r.json::<Value>()
        .await
        .map_err(|e| format!("decode spawn response failed: {e}"))
}

/// The user's other agents, or with `agent` what that one has been doing,
/// from the loopback `/api/internal/agents`.
async fn list_agents(args: Value) -> Result<Value, String> {
    let Backend {
        url: backend,
        secret,
        session_id: caller,
    } = Backend::from_env()?;
    let agent_ref = args
        .get("agent")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let url = format!("{backend}/api/internal/agents");
    let r = backend_client()?
        .get(&url)
        .header(SECRET_HEADER, &secret)
        .query(&[
            ("caller_session_id", caller.as_str()),
            ("agent", agent_ref.as_str()),
        ])
        .send()
        .await
        .map_err(|e| format!("GET /api/internal/agents failed: {e}"))?;
    let status = r.status();
    if !status.is_success() {
        let body = r.text().await.unwrap_or_default();
        return Err(format!(
            "/api/internal/agents returned {}: {}",
            status.as_u16(),
            body.trim()
        ));
    }
    r.json::<Value>()
        .await
        .map_err(|e| format!("decode agents response failed: {e}"))
}

/// Send a message to another agent through the loopback
/// `/api/internal/message`. The backend resolves the agent, applies the
/// permission clamp and its own limits, and queues the message as a send of
/// the target's.
async fn send_message(args: Value) -> Result<Value, String> {
    let Backend {
        url: backend,
        secret,
        session_id: caller,
    } = Backend::from_env()?;
    let agent_ref = args
        .get("agent")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let message = args
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if agent_ref.is_empty() || message.is_empty() {
        return Err("agent and message are required".into());
    }

    let url = format!("{backend}/api/internal/message");
    let r = backend_client()?
        .post(&url)
        .header(SECRET_HEADER, &secret)
        .json(&json!({
            "caller_session_id": caller,
            "agent": agent_ref,
            "message": message,
        }))
        .send()
        .await
        .map_err(|e| format!("POST /api/internal/message failed: {e}"))?;
    let status = r.status();
    if !status.is_success() {
        let body = r.text().await.unwrap_or_default();
        return Err(format!(
            "/api/internal/message returned {}: {}",
            status.as_u16(),
            body.trim()
        ));
    }
    r.json::<Value>()
        .await
        .map_err(|e| format!("decode message response failed: {e}"))
}

#[cfg(test)]
mod tests;
