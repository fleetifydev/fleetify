//! One bridge for every CLI agent that speaks the Agent Client Protocol (ACP)
//! the standard way, configured per agent by an [`AcpProfile`].
//!
//! The first ACP agents each got a hand-forked bridge (`kimi.rs`,
//! `opencode.rs`, `hermes.rs`, …). The agents added since — Kilo, Cline,
//! Qwen Code, Goose, Kiro, oh-my-pi, OpenClaw, Antigravity CLI — differ only in how they're
//! started and in a few habits, and they announce the rest themselves:
//! whether a session can be resumed (`agentCapabilities.loadSession`), which
//! models and modes they offer (`session/new`'s `models`, `modes` and
//! `configOptions`). This bridge reads those answers instead of hard-coding
//! them, so adding such an agent is a profile entry, not a 1,500-line fork.
//!
//! A session spawns `<bin> <args…>` once, runs `initialize`, then
//! `session/load` (resume) or `session/new`, applies the session's mode and
//! model, and forwards each turn's `session/update` notifications as
//! [`BridgeEvent`]s. Permission requests are answered here — by Fleet's
//! permission mode, the session's per-tool overrides, or the user's click —
//! with the option picked by its ACP `kind`, never by a guessed id.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

use super::acp::AcpClient;
use super::{BridgeContext, BridgeEvent};

/// Seconds to wait for `initialize` before calling the agent hung.
const INIT_TIMEOUT_SECS: u64 = 45;
/// What the shared client's error says when the agent's stdout closed (it
/// exited), so its stderr can say why.
const STREAM_CLOSED: &str = "ACP stream closed";

/// What differs between ACP agents that this bridge can't learn from the
/// protocol itself.
#[derive(Debug)]
pub struct AcpProfile {
    /// Catalog id (`"qwen-code"`).
    pub id: &'static str,
    /// The agent's name in messages (`"Qwen Code"`).
    pub name: &'static str,
    /// Binary name, resolved the way the scan resolves it.
    pub bin: &'static str,
    /// Arguments that start the agent's ACP server on stdio.
    pub args: &'static [&'static str],
    /// Environment that makes the agent a well-mannered subprocess.
    pub env: &'static [(&'static str, &'static str)],
    /// An env var given a fresh random value per spawn: Kilo's ACP mode
    /// starts a loopback HTTP server that is open unless it's set.
    pub secret_env: Option<&'static str>,
    /// How the user signs in or sets the agent up, for error messages.
    pub setup_hint: &'static str,
    /// Whether the agent takes `session/new`'s `mcpServers` at all: Cline
    /// ignores them (it reads its own settings file) and OpenClaw's Gateway
    /// bridge refuses any. Which transports it takes, it says itself
    /// (`agentCapabilities.mcpCapabilities`).
    pub mcp_servers: bool,
    /// A session mode that makes the agent ask before it acts. Goose's
    /// default (`auto`) approves every tool call by itself, so no request
    /// would ever reach Fleet's permission dialog.
    pub ask_mode: Option<&'static str>,
    /// An env var that does the same at spawn, for an agent that has no such
    /// mode: Kilo runs commands and writes files without asking unless its
    /// permission config says `ask` (checked 2026-11-30).
    pub ask_env: Option<(&'static str, &'static str)>,
    /// The agent's read-only planning mode, set for Fleet's `plan` mode.
    pub plan_mode: Option<&'static str>,
    /// Lower-case phrases that mean "sign in / set up first" in this agent's
    /// errors, beyond the ACP-wide ones `acp::is_sign_in_error` knows.
    pub sign_in_errors: &'static [&'static str],
}

/// Kilo's permission overlay (`KILO_PERMISSION`, merged over its config):
/// ask before shell commands, file edits and web fetches, which then reach
/// Fleet as `session/request_permission`.
const KILO_ASK: &str = r#"{"edit":"ask","bash":"ask","webfetch":"ask"}"#;

/// The agents this bridge drives. Each entry's facts were read from the
/// agent's current docs and source (2026-11-30).
pub static PROFILES: &[AcpProfile] = &[
    // Kilo CLI (an OpenCode fork). `kilo acp` answers signed out with
    // anonymous free models; a Kilo account (`kilo auth login`) or a provider
    // key adds the rest. Models, effort and mode are `configOptions` only.
    AcpProfile {
        id: "kilo-cli",
        name: "Kilo CLI",
        bin: "kilo",
        args: &["acp"],
        env: &[],
        secret_env: Some("KILO_SERVER_PASSWORD"),
        setup_hint: "run `kilo auth login`",
        mcp_servers: true,
        ask_mode: None,
        ask_env: Some(("KILO_PERMISSION", KILO_ASK)),
        plan_mode: Some("plan"),
        // Signed out, the `:free` models answer, but Auto Free and the paid
        // ones refuse: "You need to sign in to use this model." (2026-11-30).
        sign_in_errors: &["sign in to use this model"],
    },
    // Cline CLI. `local` keeps it from starting a detached hub daemon that
    // outlives the session. Signed out, `session/new` fails with -32000
    // "Authentication required"; signed in, it restores the saved login by
    // itself. It ignores `mcpServers` (MCP comes from its own settings).
    AcpProfile {
        id: "cline-cli",
        name: "Cline",
        bin: "cline",
        args: &["--acp"],
        env: &[("CLINE_SESSION_BACKEND_MODE", "local")],
        secret_env: None,
        setup_hint: "run `cline auth`",
        mcp_servers: false,
        ask_mode: None,
        ask_env: None,
        plan_mode: Some("plan"),
        sign_in_errors: &[],
    },
    // Qwen Code (a Gemini CLI fork). With no auth type chosen, `session/new`
    // fails with "Authentication required: Use /auth to sign in…"; signing in
    // happens in its own TUI (`qwen` → `/auth`).
    AcpProfile {
        id: "qwen-code",
        name: "Qwen Code",
        bin: "qwen",
        args: &["--acp"],
        env: &[],
        secret_env: None,
        setup_hint: "run `qwen` and sign in with `/auth`",
        mcp_servers: true,
        ask_mode: None,
        ask_env: None,
        plan_mode: Some("plan"),
        sign_in_errors: &["use /auth"],
    },
    // Goose. Its default mode approves everything, so the session is put in
    // `approve` and the bridge answers each request. With no provider set up
    // (`goose configure`), `session/new` can't resolve a provider and model.
    AcpProfile {
        id: "goose",
        name: "Goose",
        bin: "goose",
        args: &["acp"],
        env: &[],
        secret_env: None,
        setup_hint: "run `goose configure`",
        mcp_servers: true,
        ask_mode: Some("approve"),
        ask_env: None,
        plan_mode: None,
        sign_in_errors: &[
            "failed to resolve provider",
            "no provider configured",
            "provider is not configured",
        ],
    },
    // Kiro CLI (V3 engine, the default since 3.0). Signed out, every request
    // after `initialize` fails with "Authentication required. Not logged in";
    // models go through `session/set_config_option`.
    AcpProfile {
        id: "kiro-cli",
        name: "Kiro CLI",
        bin: "kiro-cli",
        args: &["acp"],
        env: &[],
        secret_env: None,
        setup_hint: "run `kiro-cli login`",
        mcp_servers: true,
        ask_mode: None,
        ask_env: None,
        plan_mode: None,
        sign_in_errors: &[],
    },
    // oh-my-pi. It never raises auth-required: a missing login shows up as
    // a prompt error ("No model selected… Use /login", "No API key found for
    // <provider>").
    AcpProfile {
        id: "oh-my-pi",
        name: "oh-my-pi",
        bin: "omp",
        args: &["acp"],
        env: &[],
        secret_env: None,
        setup_hint: "run `omp login`",
        mcp_servers: true,
        ask_mode: None,
        ask_env: None,
        plan_mode: Some("plan"),
        sign_in_errors: &["no model selected", "no api key found"],
    },
    // OpenClaw. `openclaw acp` is a stdio bridge to the OpenClaw Gateway,
    // which must already be running; it refuses any per-session MCP server.
    AcpProfile {
        id: "openclaw",
        name: "OpenClaw",
        bin: "openclaw",
        args: &["acp"],
        env: &[],
        secret_env: None,
        setup_hint: "run `openclaw onboard --install-daemon`",
        mcp_servers: false,
        ask_mode: None,
        ask_env: None,
        plan_mode: None,
        // "connect ECONNREFUSED 127.0.0.1:18789": no Gateway running, which
        // `openclaw onboard --install-daemon` sets up.
        sign_in_errors: &["no api key found", "econnrefused"],
    },
    // Antigravity CLI. `agy acp` resumes a conversation by its id, lists its
    // models and, in its `default` mode, asks before edits and commands.
    // Signed out it fails with "You are not logged into Antigravity". MCP
    // servers from `session/new` are started (agy 1.5.23, checked
    // 2026-12-03). Its folder trust is set before the spawn, in `cold_start`.
    AcpProfile {
        id: "antigravity-cli",
        name: "Antigravity CLI",
        bin: "agy",
        args: &["acp"],
        env: &[],
        secret_env: None,
        setup_hint: "run `agy` and sign in with Google",
        mcp_servers: true,
        ask_mode: Some("default"),
        ask_env: None,
        plan_mode: Some("plan"),
        sign_in_errors: &["not logged into antigravity"],
    },
];

/// The profile for catalog id `id`, if this bridge drives it.
pub fn profile(id: &str) -> Option<&'static AcpProfile> {
    PROFILES.iter().find(|p| p.id == id)
}

/// One model an agent offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
}

/// The `[{id, label}]` array the renderer's model picker reads.
pub fn models_to_json(models: &[ModelInfo]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|m| json!({ "id": m.id, "label": m.name }))
            .collect(),
    )
}

// ─── Pure helpers (unit-tested) ──────────────────────────────────────────

/// The modes that answer every request without asking: Fleet's, Kimi's
/// `yolo` and Antigravity's `always-proceed`.
pub(crate) fn is_bypass(mode: &str) -> bool {
    matches!(
        mode,
        "bypassPermissions" | "dontAsk" | "yolo" | "always-proceed"
    )
}

/// How to make the agent ask before acting, for a session: its ask mode and
/// ask env in every permission mode but the bypass ones. A request nobody
/// can answer (no dialog: a dispatched task, the staff agent) is then
/// refused, as OpenCode's bridge refuses it: the session's mode is never
/// quietly widened. Fleet's `plan` mode takes the agent's planning mode, or
/// its asking one when it has none (Goose), so writes still reach
/// `verdict`, which denies them.
fn ask_setup(
    profile: &AcpProfile,
    permission_mode: &str,
) -> (Option<&'static str>, Option<(&'static str, &'static str)>) {
    if is_bypass(permission_mode) {
        return (None, None);
    }
    let mode = if permission_mode == "plan" {
        profile.plan_mode.or(profile.ask_mode)
    } else {
        profile.ask_mode
    };
    (mode, profile.ask_env)
}

/// What Fleet's permission mode says about one tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Allow,
    Deny,
    Ask,
}

/// Fleet's permission mode applied to a tool call of ACP `kind`: the bypass
/// modes allow everything, `acceptEdits` allows reading and editing,
/// `plan` allows only reading, and anything else asks the user.
fn verdict(mode: &str, kind: &str) -> Verdict {
    let reads = matches!(kind, "read" | "search" | "think" | "fetch");
    let edits = matches!(kind, "edit" | "delete" | "move");
    if is_bypass(mode) {
        return Verdict::Allow;
    }
    match mode {
        "acceptEdits" if reads || edits => Verdict::Allow,
        "plan" if reads => Verdict::Allow,
        "plan" => Verdict::Deny,
        _ => Verdict::Ask,
    }
}

/// The `optionId` to answer a `session/request_permission` with, chosen by
/// option `kind` (`allow_once` / `allow_always` / `reject_once` /
/// `reject_always`): agents name their options differently (`allow_once`,
/// `once`, `accept`, `proceed_once`, …), but the kinds are the protocol's.
/// An approval is for this one call, so only `allow_once` answers it: an
/// `allow_always` would let the agent stop asking for the rest of its
/// scope. A refusal may fall back to `reject_always`, the narrower side.
fn pick_permission_option(options: &Value, approve: bool) -> Option<String> {
    let arr = options.as_array()?;
    let kind_is = |o: &&Value, k: &str| o.get("kind").and_then(|v| v.as_str()) == Some(k);
    let chosen = if approve {
        arr.iter().find(|o| kind_is(o, "allow_once"))?
    } else {
        arr.iter()
            .find(|o| kind_is(o, "reject_once"))
            .or_else(|| arr.iter().find(|o| kind_is(o, "reject_always")))?
    };
    chosen
        .get("optionId")
        .and_then(|v| v.as_str())
        .map(String::from)
}

/// The answer to a permission request: the chosen option, or `cancelled`
/// when the agent offered nothing that fits (the protocol's way to refuse
/// without picking).
fn permission_outcome(options: &Value, approve: bool) -> Value {
    match pick_permission_option(options, approve) {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    }
}

/// An ACP tool call as the `(name, input)` pair the Process Viewer and the
/// permission dialog understand: the protocol's `kind` becomes a
/// Claude-style tool name, the first location becomes `file_path`, and a
/// command given as an argv array becomes one string.
fn translate_acp_tool_call(update: &Value) -> (String, Value) {
    let kind = update
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("other");
    let name = match kind {
        "read" => "Read",
        "edit" => "Edit",
        "delete" => "Delete",
        "move" => "Move",
        "search" => "Grep",
        "execute" => "Bash",
        "think" => "Think",
        "fetch" => "WebFetch",
        _ => "Tool",
    };
    let mut input = match update.get("rawInput") {
        Some(v) if v.is_object() => v.clone(),
        _ => json!({}),
    };
    if let Some(Value::Array(parts)) = input.get("command") {
        let joined = parts
            .iter()
            .filter_map(|p| p.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        input["command"] = Value::String(joined);
    }
    if input.get("file_path").is_none() {
        if let Some(p) = update
            .get("locations")
            .and_then(|l| l.as_array())
            .and_then(|l| l.first())
            .and_then(|l| l.get("path"))
            .and_then(|p| p.as_str())
        {
            input["file_path"] = Value::String(p.to_string());
        }
    }
    (name.to_string(), input)
}

/// The name to show in the permission dialog for a tool call: the
/// Claude-style name when the kind maps to one, else the agent's own title
/// ("Run the linter", "mcp__memory__recall").
fn permission_tool_name(tool_call: &Value) -> (String, Value) {
    let (name, input) = translate_acp_tool_call(tool_call);
    if name != "Tool" {
        return (name, input);
    }
    let title = tool_call
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or("Tool");
    (title.to_string(), input)
}

/// Flatten an ACP tool `content` array into the text `ToolEnd` shows.
fn extract_tool_output(content: &Value) -> String {
    let Some(arr) = content.as_array() else {
        return String::new();
    };
    let mut parts = Vec::new();
    for block in arr {
        match block.get("type").and_then(|v| v.as_str()).unwrap_or("") {
            "content" => {
                if let Some(t) = block
                    .get("content")
                    .and_then(|c| c.get("text"))
                    .and_then(|v| v.as_str())
                {
                    parts.push(t.to_string());
                }
            }
            "text" => {
                if let Some(t) = block.get("text").and_then(|v| v.as_str()) {
                    parts.push(t.to_string());
                }
            }
            "diff" => {
                if let Some(p) = block.get("path").and_then(|v| v.as_str()) {
                    parts.push(format!("[diff: {p}]"));
                }
            }
            _ => {}
        }
    }
    parts.join("\n")
}

/// The `configOptions` entry for `key` (its `id`, or its `category` — an
/// agent may call its model option `"model"` or file it under that
/// category), if the setup result has one.
fn config_option<'a>(result: &'a Value, key: &str) -> Option<&'a Value> {
    result.get("configOptions")?.as_array()?.iter().find(|o| {
        o.get("id").and_then(|v| v.as_str()) == Some(key)
            || o.get("category").and_then(|v| v.as_str()) == Some(key)
    })
}

/// A select-type config option's entries, flat: ACP lets `options` hold the
/// entries themselves or groups of them (`{group, name, options: [...]}`).
fn select_entries(opt: &Value) -> Vec<&Value> {
    let Some(arr) = opt.get("options").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .flat_map(|o| match o.get("options").and_then(|v| v.as_array()) {
            Some(group) => group.iter().collect::<Vec<_>>(),
            None => vec![o],
        })
        .collect()
}

/// The values a select-type config option offers.
fn option_values(opt: &Value) -> Vec<String> {
    select_entries(opt)
        .into_iter()
        .filter_map(|o| o.get("value").and_then(|v| v.as_str()))
        .map(String::from)
        .collect()
}

/// The session modes the agent offers (`modes.availableModes[].id`).
fn offered_modes(result: &Value) -> Vec<String> {
    result
        .get("modes")
        .and_then(|m| m.get("availableModes"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| m.get("id").and_then(|v| v.as_str()))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// How to switch the session into mode `mode`, if the agent offers it:
/// `session/set_mode` for a listed mode, else `session/set_config_option` on
/// a mode option that lists it.
fn mode_request(result: &Value, session_id: &str, mode: &str) -> Option<(&'static str, Value)> {
    if offered_modes(result).iter().any(|m| m == mode) {
        return Some((
            "session/set_mode",
            json!({ "sessionId": session_id, "modeId": mode }),
        ));
    }
    let opt = config_option(result, "mode")?;
    if !option_values(opt).iter().any(|v| v == mode) {
        return None;
    }
    let config_id = opt.get("id").and_then(|v| v.as_str()).unwrap_or("mode");
    Some((
        "session/set_config_option",
        json!({ "sessionId": session_id, "configId": config_id, "value": mode }),
    ))
}

/// How to switch the session's model: `session/set_config_option` when the
/// agent files its model under `configOptions` (Kilo, Goose, Kiro, omp
/// offer nothing else), else the `session/set_model` method.
fn model_request(result: &Value, session_id: &str, model: &str) -> (&'static str, Value) {
    match config_option(result, "model") {
        // An agent that lists its models in the `models` field takes those
        // ids through `session/set_model`, unless its config option offers
        // the same id: agy's offers only the base model, its effort tiers
        // being separate entries in `models`.
        Some(opt)
            if !reports_models_field(result) || option_values(opt).iter().any(|v| v == model) =>
        {
            let config_id = opt.get("id").and_then(|v| v.as_str()).unwrap_or("model");
            (
                "session/set_config_option",
                json!({ "sessionId": session_id, "configId": config_id, "value": model }),
            )
        }
        _ => (
            "session/set_model",
            json!({ "sessionId": session_id, "modelId": model }),
        ),
    }
}

/// Whether a setup result reports its models in the `models` field, the
/// source [`parse_session_models`] prefers over `configOptions`.
fn reports_models_field(result: &Value) -> bool {
    result.get("models").is_some_and(|m| {
        m.get("currentModelId")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty())
            || m.get("availableModels")
                .and_then(|v| v.as_array())
                .is_some_and(|a| !a.is_empty())
    })
}

/// `(currentModelId, availableModels)` from a setup or switch result:
/// the `models` field, else the model entry of `configOptions`.
fn parse_session_models(result: &Value) -> (String, Vec<ModelInfo>) {
    if let Some(models) = result.get("models") {
        let current = models
            .get("currentModelId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let list: Vec<ModelInfo> = models
            .get("availableModels")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| {
                        let id = m.get("modelId").and_then(|v| v.as_str())?;
                        let name = m.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                        Some(ModelInfo {
                            id: id.to_string(),
                            name: name.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !current.is_empty() || !list.is_empty() {
            return (current, list);
        }
    }
    if let Some(opt) = config_option(result, "model") {
        let current = opt
            .get("currentValue")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let list: Vec<ModelInfo> = select_entries(opt)
            .into_iter()
            .filter_map(|o| {
                let id = o.get("value").and_then(|v| v.as_str())?;
                let name = o.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                Some(ModelInfo {
                    id: id.to_string(),
                    name: name.to_string(),
                })
            })
            .collect();
        return (current, list);
    }
    (String::new(), Vec::new())
}

/// The `mcpServers` list this agent may be given: Fleet's merged map,
/// filtered to the transports the agent advertised in `initialize`
/// (`mcpCapabilities.http` / `.sse`; stdio is the baseline every agent takes
/// — Goose, for one, refuses a session with an sse entry), every stdio entry
/// carrying the `env` field strict agents require.
fn mcp_servers_for(takes_servers: bool, mcp_caps: &Value, servers: Value) -> Value {
    let Value::Array(entries) = servers else {
        return json!([]);
    };
    if !takes_servers {
        return json!([]);
    }
    let supports = |transport: &str| {
        mcp_caps
            .get(transport)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    Value::Array(
        entries
            .into_iter()
            .filter(|e| match e.get("type").and_then(|v| v.as_str()) {
                Some("http") => supports("http"),
                Some("sse") => supports("sse"),
                _ => true,
            })
            .map(|mut e| {
                if let Value::Object(ref mut m) = e {
                    if m.contains_key("command") && !m.contains_key("env") {
                        m.insert("env".to_string(), json!([]));
                    }
                }
                e
            })
            .collect(),
    )
}

/// The turn's prompt: a system prompt (staff orchestrator or agent
/// template) rides in as a leading text block — ACP's `session/new` has no
/// slot for one — then the user's message.
fn prompt_content(system_prompt: Option<&str>, msg: &str) -> Value {
    match system_prompt {
        Some(sp) if !sp.trim().is_empty() => json!([
            { "type": "text", "text": sp },
            { "type": "text", "text": msg },
        ]),
        _ => json!([{ "type": "text", "text": msg }]),
    }
}

/// Token counts from a `session/prompt` response's `usage` (ACP:
/// `inputTokens`, `outputTokens`, `thoughtTokens`, `cachedReadTokens`,
/// `cachedWriteTokens`). Thinking is billed as output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TurnTokens {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
}

impl TurnTokens {
    fn from_prompt_result(result: &Value) -> Self {
        let u = result.get("usage").unwrap_or(&Value::Null);
        let n = |k: &str| u.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        Self {
            input: n("inputTokens"),
            output: n("outputTokens") + n("thoughtTokens"),
            cache_read: n("cachedReadTokens"),
            cache_write: n("cachedWriteTokens"),
        }
    }
    fn any(&self) -> bool {
        self.input + self.output + self.cache_read + self.cache_write > 0
    }
}

/// This turn's cost from the session's running total (`usage_update`'s
/// `cost.amount` is cumulative): the growth since the previous turn, or the
/// whole total when it went down (a new or reloaded session).
fn turn_cost(previous_total: Option<f64>, total: f64) -> f64 {
    match previous_total {
        Some(p) if total >= p => total - p,
        _ => total,
    }
}

/// Does this error mean the agent needs a sign-in (or setup) first?
fn needs_sign_in(profile: &AcpProfile, error: &str) -> bool {
    if super::acp::is_sign_in_error(error) {
        return true;
    }
    let e = error.to_ascii_lowercase();
    profile.sign_in_errors.iter().any(|p| e.contains(p))
}

/// The event for a failed start or prompt: a sign-in card when the agent
/// says it needs one, else the error.
fn failure_event(profile: &AcpProfile, error: &str, fallback: String) -> BridgeEvent {
    if needs_sign_in(profile, error) {
        BridgeEvent::LoginRequired {
            provider: profile.id.to_string(),
            detail: Some(error.to_string()),
        }
    } else {
        BridgeEvent::Error { error: fallback }
    }
}

/// How long a session's setup calls (`session/load`, `session/new`) may take:
/// an agent can start its MCP servers there.
const SETUP_TIMEOUT_SECS: u64 = 90;
/// How long a mode or model switch may take.
const SWITCH_TIMEOUT_SECS: u64 = 30;

/// `call` with a deadline: an agent that answered `initialize` and then went
/// quiet would otherwise hold the turn (and the bridge's state lock) forever.
async fn bounded<T>(
    profile: &AcpProfile,
    what: &str,
    secs: u64,
    call: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::time::timeout(std::time::Duration::from_secs(secs), call)
        .await
        .map_err(|_| anyhow!("{} didn't answer `{what}` in {secs}s", profile.name))?
}

/// The error for an agent that never answered `initialize`.
fn init_timeout(profile: &AcpProfile) -> anyhow::Error {
    anyhow!(
        "{} didn't answer in {INIT_TIMEOUT_SECS}s. Check that `{} {}` runs in a terminal.",
        profile.name,
        profile.bin,
        profile.args.join(" ")
    )
}

/// What a turn says after a request was refused because nobody could be
/// asked: approval prompts don't reach a turn the Fleet sends, or the
/// Fleet's own session, yet. Some agents (agy) end the turn on a refusal
/// without a word, so without this the step just shows as failed.
fn unasked_refusal(profile: &AcpProfile, tool: &str) -> String {
    let step = if tool.is_empty() {
        "a step".to_string()
    } else {
        format!("`{tool}`")
    };
    format!(
        "{} asked for approval to run {step}, and this turn had no one to ask: approval \
         prompts don't reach tasks the Fleet sends yet. Ask the agent from its own chat, or \
         set its permission mode to one that doesn't ask.",
        profile.name
    )
}

/// A random hex token for `AcpProfile::secret_env`.
fn random_secret() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

// ─── The bridge ──────────────────────────────────────────────────────────

struct State {
    client: Arc<AcpClient>,
    /// Kept so dropping the bridge kills the agent (`kill_on_drop`).
    _proc: Child,
    acp_session_id: String,
    /// The setup result (`session/new` / `session/load`), kept for the
    /// agent's mode and model options when switching later.
    setup: Value,
    current_model_id: String,
    available_models: Vec<ModelInfo>,
    /// The session's cumulative cost after the last turn (`usage_update`).
    cost_total: Option<f64>,
}

pub struct AcpAgentBridge {
    pub profile: &'static AcpProfile,
    pub session_id: String,
    pub project_path: String,
    pub permission_mode: String,
    pub model_name: Option<String>,
    pub is_staff: bool,
    pub agent_template: Option<String>,
    /// The agent's session id from the last turn, to resume it.
    pub resume_session_id: Option<String>,
    /// Staff orchestrator prompt or agent-template prompt (see
    /// [`prompt_content`]).
    pub system_prompt: Option<String>,
    /// Asks the user about a tool call; unset ⇒ requests that need a human
    /// are refused.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Per-tool allow/deny overrides (lower-cased), checked first.
    pub tool_overrides: std::collections::HashMap<String, String>,
    aborted: Arc<AtomicBool>,
    /// Wakes a turn that has already sent its prompt when Stop comes.
    abort_notify: Arc<tokio::sync::Notify>,
    /// The tool of a request refused because nobody could be asked (a turn
    /// the Fleet sent, the Fleet's own session), so the turn says why
    /// instead of ending on a bare failed step.
    refused_unasked: Arc<Mutex<Option<String>>>,
    state: Arc<Mutex<Option<State>>>,
}

impl AcpAgentBridge {
    pub fn new(
        profile: &'static AcpProfile,
        session_id: impl Into<String>,
        project_path: impl Into<String>,
        permission_mode: impl Into<String>,
        model_name: Option<String>,
        is_staff: bool,
        agent_template: Option<String>,
    ) -> Self {
        Self {
            profile,
            session_id: session_id.into(),
            project_path: project_path.into(),
            permission_mode: permission_mode.into(),
            model_name,
            is_staff,
            agent_template,
            resume_session_id: None,
            system_prompt: None,
            permission_handler: None,
            tool_overrides: std::collections::HashMap::new(),
            aborted: Arc::new(AtomicBool::new(false)),
            abort_notify: Arc::new(tokio::sync::Notify::new()),
            refused_unasked: Arc::new(Mutex::new(None)),
            state: Arc::new(Mutex::new(None)),
        }
    }

    pub fn with_permission_handler(
        mut self,
        handler: super::permission::PermissionHandler,
    ) -> Self {
        self.permission_handler = Some(handler);
        self
    }

    /// The models the agent offered this session (empty before the first
    /// turn).
    pub async fn available_models(&self) -> Vec<ModelInfo> {
        self.state
            .lock()
            .await
            .as_ref()
            .map(|s| s.available_models.clone())
            .unwrap_or_default()
    }

    /// Switch the live session's model; returns the refreshed model list.
    pub async fn set_model(&self, model_id: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("{} session not started", self.profile.name))?;
        let (method, params) = model_request(&st.setup, &st.acp_session_id, model_id);
        let resp = st.client.call(method, params).await?;
        let (current, list) = parse_session_models(&resp);
        st.current_model_id = if current.is_empty() {
            model_id.to_string()
        } else {
            current
        };
        if !list.is_empty() {
            st.available_models = list;
        }
        Ok(st.available_models.clone())
    }

    /// Set a live-session config option the agent offers (effort, mode, …);
    /// returns the refreshed model list.
    pub async fn set_config(&self, config_id: &str, value: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("{} session not started", self.profile.name))?;
        let resp = st
            .client
            .call(
                "session/set_config_option",
                json!({ "sessionId": st.acp_session_id, "configId": config_id, "value": value }),
            )
            .await?;
        let (current, list) = parse_session_models(&resp);
        if !current.is_empty() {
            st.current_model_id = current;
        }
        if !list.is_empty() {
            st.available_models = list;
        }
        Ok(st.available_models.clone())
    }

    /// Spawn the agent, run the handshake and set the session up. Idempotent.
    async fn cold_start(
        &self,
        account_env: Vec<(String, String)>,
        home_override: Option<std::path::PathBuf>,
        mount_credentials: bool,
    ) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        let profile = self.profile;
        let target = crate::services::exec_target::parse(&self.project_path);
        if let crate::services::exec_target::ExecTarget::Unsupported(reason) = &target {
            anyhow::bail!("{reason}");
        }
        let in_container = matches!(
            target,
            crate::services::exec_target::ExecTarget::Container { .. }
        );
        let preflight =
            crate::services::container::spawn::preflight(&target, profile.id, mount_credentials)
                .await?;

        let bin = crate::providers::cli_auth::resolve_bin(profile.id, profile.bin)
            .unwrap_or_else(|| profile.bin.to_string());
        let cwd_raw = if self.project_path.is_empty() {
            fleetify_core::user_home().to_string_lossy().into_owned()
        } else {
            self.project_path.clone()
        };
        let cwd = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&cwd_raw))
            .to_string_lossy()
            .into_owned();

        let mut envs: Vec<(String, String)> = profile
            .env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        if let Some(name) = profile.secret_env {
            envs.push((name.to_string(), random_secret()));
        }
        let (ask_mode, ask_env) = ask_setup(profile, &self.permission_mode);
        if let Some((name, value)) = ask_env {
            envs.push((name.to_string(), value.to_string()));
        }
        // The account's HOME/XDG override is a host path; inside a container
        // the agent has its own home.
        if !in_container {
            envs.extend(account_env);
        }
        envs.extend(preflight.envs.iter().cloned());
        let mut args: Vec<String> = profile.args.iter().map(|a| a.to_string()).collect();
        args.extend(preflight.args.iter().cloned());
        // agy works only in a folder it trusts, and a new session worktree
        // isn't one yet: trust it in the account's own agy settings.
        if profile.id == "antigravity-cli" && !in_container {
            let home = home_override.unwrap_or_else(fleetify_core::user_home);
            super::antigravity::trust_workspace(&home, &cwd);
        }

        let mut cmd = crate::services::container::spawn::command(
            &crate::services::container::spawn::SpawnRequest {
                target: &target,
                provider_id: profile.id,
                host_program: &bin,
                args: &args,
                envs: &envs,
                cwd: &cwd,
                pipe_stdin: true,
            },
        )?;
        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            anyhow!(
                "{} couldn't start ({e}). Install it from Settings → Providers.",
                profile.name
            )
        })?;
        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for {}", profile.bin))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for {}", profile.bin))?;
        // Drain stderr so a chatty agent can't block on it, keeping its last
        // lines: an agent that exits before answering says why there.
        let stderr_tail = super::stderr_tail::StderrTail::default();
        if let Some(stderr) = proc.stderr.take() {
            stderr_tail.drain(stderr, profile.id);
        }

        let client = Arc::new(AcpClient::new());
        client.attach(stdout, stdin).await?;
        self.wire_handlers(&client).await;

        let client_caps = json!({ "fs": { "readTextFile": true, "writeTextFile": true } });
        let init = match tokio::time::timeout(
            std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
            client.initialize(client_caps),
        )
        .await
        {
            Ok(Ok(init)) => init,
            Ok(Err(e)) => return Err(stderr_tail.explain(e, STREAM_CLOSED).await),
            Err(_) => return Err(init_timeout(profile)),
        };
        let can_load = init
            .get("agentCapabilities")
            .and_then(|c| c.get("loadSession"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let mcp_caps = init
            .get("agentCapabilities")
            .and_then(|c| c.get("mcpCapabilities"))
            .cloned()
            .unwrap_or(Value::Null);

        // Fleet's MCP servers (user registry + built-ins). In a container
        // the built-ins point at host paths that don't exist inside.
        let mcp_servers = if in_container {
            json!([])
        } else {
            let map = crate::services::mcp_dispatch::build_merged_map(
                &self.session_id,
                self.is_staff,
                self.agent_template.as_deref(),
            );
            mcp_servers_for(
                profile.mcp_servers,
                &mcp_caps,
                crate::services::mcp_dispatch::to_acp_servers(&map),
            )
        };
        let agent_cwd = crate::services::container::spawn::agent_workdir(&target, &cwd);

        // Resume the agent's own session when it can, else start one. A
        // failed load (pruned session, another machine) starts fresh; the
        // replayed history it sends is dropped — the per-turn update
        // handler isn't wired yet, and Fleet already has the transcript.
        let resume = self
            .resume_session_id
            .clone()
            .filter(|s| !s.is_empty() && can_load);
        // A load that times out ends the start (the agent has stopped
        // answering); one it refuses promptly starts a fresh session.
        let load = |rid: String| {
            let params =
                json!({ "sessionId": rid, "cwd": agent_cwd, "mcpServers": mcp_servers.clone() });
            let client = client.clone();
            async move {
                tokio::time::timeout(
                    std::time::Duration::from_secs(SETUP_TIMEOUT_SECS),
                    client.call("session/load", params),
                )
                .await
            }
        };
        let start_new = || {
            bounded(
                profile,
                "session/new",
                SETUP_TIMEOUT_SECS,
                new_session(&client, &agent_cwd, mcp_servers.clone()),
            )
        };
        let (acp_session_id, setup) = match resume {
            Some(rid) => match load(rid.clone()).await {
                Ok(Ok(resp)) => (rid, resp),
                Ok(Err(e)) => {
                    tracing::warn!(target: "acp_agent", agent = profile.id, "session/load failed ({e}); starting fresh");
                    match start_new().await {
                        Ok(started) => started,
                        Err(e) => return Err(stderr_tail.explain(e, STREAM_CLOSED).await),
                    }
                }
                Err(_) => {
                    return Err(anyhow!(
                        "{} didn't answer `session/load` in {SETUP_TIMEOUT_SECS}s",
                        profile.name
                    ))
                }
            },
            None => match start_new().await {
                Ok(started) => started,
                Err(e) => return Err(stderr_tail.explain(e, STREAM_CLOSED).await),
            },
        };
        let (mut current_model_id, mut available_models) = parse_session_models(&setup);

        // Make the agent ask before acting, or put it in its planning mode.
        // The session's permission mode depends on it, so a mode that
        // doesn't take ends the start rather than running the agent wider.
        if let Some(mode) = ask_mode {
            let (method, params) =
                mode_request(&setup, &acp_session_id, mode).ok_or_else(|| {
                    anyhow!(
                        "{} doesn't offer its `{mode}` mode, which this session's permission \
                     mode needs",
                        profile.name
                    )
                })?;
            bounded(
                profile,
                method,
                SWITCH_TIMEOUT_SECS,
                client.call(method, params),
            )
            .await
            .map_err(|e| {
                anyhow!(
                    "{} couldn't switch to its `{mode}` mode, which this session's \
                         permission mode needs: {e:#}",
                    profile.name
                )
            })?;
        }

        // The session's model, when it isn't already the agent's current one
        // (`default` is the picker's placeholder for "what the agent is set
        // up with", never a model id).
        if let Some(model) = self
            .model_name
            .as_deref()
            .filter(|m| !m.is_empty() && *m != "default" && *m != current_model_id)
            .filter(|m| available_models.is_empty() || available_models.iter().any(|x| x.id == *m))
        {
            let (method, params) = model_request(&setup, &acp_session_id, model);
            match bounded(
                profile,
                method,
                SWITCH_TIMEOUT_SECS,
                client.call(method, params),
            )
            .await
            {
                Ok(resp) => {
                    let (current, list) = parse_session_models(&resp);
                    current_model_id = if current.is_empty() {
                        model.to_string()
                    } else {
                        current
                    };
                    if !list.is_empty() {
                        available_models = list;
                    }
                }
                Err(e) => {
                    tracing::warn!(target: "acp_agent", agent = profile.id, "couldn't set model {model}: {e}")
                }
            }
        }

        *guard = Some(State {
            client,
            _proc: proc,
            acp_session_id,
            setup,
            current_model_id,
            available_models,
            cost_total: None,
        });
        Ok(())
    }

    /// Permission requests and the file-system callbacks, scoped to the
    /// session's project.
    async fn wire_handlers(&self, client: &Arc<AcpClient>) {
        let mode = self.permission_mode.clone();
        let handler = self.permission_handler.clone();
        let overrides = self.tool_overrides.clone();
        let refused = self.refused_unasked.clone();
        let agent = self.profile.id;
        client
            .on_permission_request(Arc::new(move |params: Value| {
                let mode = mode.clone();
                let handler = handler.clone();
                let overrides = overrides.clone();
                let refused = refused.clone();
                Box::pin(async move {
                    let options = params.get("options").cloned().unwrap_or(Value::Null);
                    let tool_call = params.get("toolCall").cloned().unwrap_or(Value::Null);
                    let kind = tool_call
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("other")
                        .to_string();
                    let (name, input) = permission_tool_name(&tool_call);
                    if let Some(forced) = super::acp_override_decision(&overrides, Some(&tool_call)) {
                        return Ok(permission_outcome(&options, forced));
                    }
                    let approve = match verdict(&mode, &kind) {
                        Verdict::Allow => true,
                        Verdict::Deny => false,
                        Verdict::Ask => match handler {
                            Some(h) => h(name, input).await,
                            None => {
                                tracing::warn!(target: "acp_agent", agent, "refused a permission request: nobody to ask");
                                *refused.lock().await = Some(name);
                                false
                            }
                        },
                    };
                    Ok(permission_outcome(&options, approve))
                })
            }))
            .await;

        let project = self.project_path.clone();
        let read_root = project.clone();
        client
            .on_fs_read(Arc::new(move |params: Value| {
                let root = read_root.clone();
                Box::pin(async move { fs_read(&root, &params).await })
            }))
            .await;
        let write_root = project;
        let write_mode = self.permission_mode.clone();
        client
            .on_fs_write(Arc::new(move |params: Value| {
                let root = write_root.clone();
                let mode = write_mode.clone();
                Box::pin(async move { fs_write(&root, &mode, &params).await })
            }))
            .await;
    }

    pub async fn send_message(
        &self,
        msg: &str,
        ctx: BridgeContext,
    ) -> Result<mpsc::Receiver<BridgeEvent>> {
        self.aborted.store(false, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel::<BridgeEvent>(64);
        let profile = self.profile;
        let session_id = self.session_id.clone();
        let state_mu = self.state.clone();
        let aborted = self.aborted.clone();
        let abort_notify = self.abort_notify.clone();
        let refused_unasked = self.refused_unasked.clone();
        let content = prompt_content(self.system_prompt.as_deref(), msg);
        let cold_starter = if state_mu.lock().await.is_none() {
            Some(self.cold_start_fut(
                ctx.account_env.clone(),
                ctx.home_override.clone(),
                ctx.container_mount_credentials,
            ))
        } else {
            None
        };

        tokio::spawn(async move {
            let done = |tx: mpsc::Sender<BridgeEvent>| async move {
                let _ = tx
                    .send(BridgeEvent::Status {
                        status: "done".into(),
                    })
                    .await;
            };
            if let Some(fut) = cold_starter {
                if let Err(e) = fut.await {
                    let error = format!("{e:#}");
                    let _ = tx
                        .send(failure_event(
                            profile,
                            &error,
                            format!("{} couldn't start: {error}", profile.name),
                        ))
                        .await;
                    done(tx).await;
                    return;
                }
            }
            let Some((client, acp_sid, model_id, models, config_models)) =
                state_mu.lock().await.as_ref().map(|s| {
                    (
                        s.client.clone(),
                        s.acp_session_id.clone(),
                        s.current_model_id.clone(),
                        s.available_models.clone(),
                        !reports_models_field(&s.setup),
                    )
                })
            else {
                let _ = tx
                    .send(BridgeEvent::Error {
                        error: format!("{} session didn't start", profile.name),
                    })
                    .await;
                done(tx).await;
                return;
            };
            let model_label = if model_id.is_empty() {
                profile.name.to_string()
            } else {
                model_id.clone()
            };

            let _ = tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;
            let _ = tx
                .send(BridgeEvent::Init {
                    session_id: session_id.clone(),
                    claude_session_id: Some(acp_sid.clone()),
                    model: model_label.clone(),
                    tools_count: 0,
                })
                .await;
            if !models.is_empty() {
                let _ = tx
                    .send(BridgeEvent::AvailableModels {
                        models: models_to_json(&models),
                        current: model_id.clone(),
                    })
                    .await;
            }

            let cost_seen = Arc::new(Mutex::new(None::<f64>));
            let model_seen: ModelSeen = Arc::new(Mutex::new(None));
            {
                let tx = tx.clone();
                let cost_seen = cost_seen.clone();
                let model_seen = model_seen.clone();
                let aborted = aborted.clone();
                client
                    .on_session_update(Arc::new(move |params: Value| {
                        let tx = tx.clone();
                        let cost_seen = cost_seen.clone();
                        let model_seen = model_seen.clone();
                        let aborted = aborted.clone();
                        Box::pin(async move {
                            translate_session_update(
                                params,
                                &tx,
                                &cost_seen,
                                &aborted,
                                &model_seen,
                                config_models,
                            )
                            .await;
                        })
                    }))
                    .await;
            }

            // Stop may come at any point: before the prompt goes out (then it
            // never does), or after (then the turn is cancelled). Registered
            // before the flag is read, so a Stop between the two still wakes
            // the turn once its prompt is out.
            let stop = abort_notify.notified();
            tokio::pin!(stop);
            stop.as_mut().enable();
            if aborted.load(Ordering::SeqCst) {
                done(tx).await;
                return;
            }
            refused_unasked.lock().await.take();
            let prompt = client.session_prompt(&acp_sid, content);
            tokio::pin!(prompt);
            let prompt_res = tokio::select! {
                biased;
                res = &mut prompt => res,
                _ = &mut stop => {
                    let _ = client.session_cancel(&acp_sid).await;
                    prompt.await
                }
            };
            if let Some((current, list)) = model_seen.lock().await.take() {
                if let Some(s) = state_mu.lock().await.as_mut() {
                    if !current.is_empty() {
                        s.current_model_id = current;
                    }
                    if !list.is_empty() {
                        s.available_models = list;
                    }
                }
            }
            if let Some(tool) = refused_unasked.lock().await.take() {
                let _ = tx
                    .send(BridgeEvent::Error {
                        error: unasked_refusal(profile, &tool),
                    })
                    .await;
            }

            // Cost: the agent's own running total when it reports one,
            // else priced from the turn's tokens.
            let tokens = prompt_res
                .as_ref()
                .map(TurnTokens::from_prompt_result)
                .unwrap_or_default();
            let reported_total = *cost_seen.lock().await;
            let cost_usd = match reported_total {
                Some(total) => {
                    let mut guard = state_mu.lock().await;
                    let previous = guard.as_ref().and_then(|s| s.cost_total);
                    if let Some(s) = guard.as_mut() {
                        s.cost_total = Some(total);
                    }
                    turn_cost(previous, total)
                }
                None => crate::services::pricing::calculate_cost(
                    &model_label,
                    tokens.input as i64,
                    tokens.output as i64,
                    tokens.cache_read as i64,
                    tokens.cache_write as i64,
                ),
            };
            if tokens.any() || cost_usd > 0.0 {
                let _ = tx
                    .send(BridgeEvent::Cost {
                        usage: json!({
                            "input_tokens": tokens.input,
                            "output_tokens": tokens.output,
                            "cache_read_tokens": tokens.cache_read,
                            "cache_write_tokens": tokens.cache_write,
                        }),
                        cost_usd,
                        model: model_label.clone(),
                    })
                    .await;
            }

            if let Err(e) = prompt_res {
                let error = format!("{e:#}");
                let _ = tx
                    .send(failure_event(
                        profile,
                        &error,
                        format!("{} prompt failed: {error}", profile.name),
                    ))
                    .await;
            }
            done(tx).await;
        });
        Ok(rx)
    }

    /// Cancel the running prompt (ACP `session/cancel`).
    pub async fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        // The turn may not have sent its prompt yet; it reads the flag
        // before it does, and this wakes it once it has.
        self.abort_notify.notify_waiters();
        if let Some(st) = self.state.lock().await.as_ref() {
            let _ = st.client.session_cancel(&st.acp_session_id).await;
        }
    }

    fn cold_start_fut(
        &self,
        account_env: Vec<(String, String)>,
        home_override: Option<std::path::PathBuf>,
        mount_credentials: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
        let bridge = AcpAgentBridge {
            profile: self.profile,
            session_id: self.session_id.clone(),
            project_path: self.project_path.clone(),
            permission_mode: self.permission_mode.clone(),
            model_name: self.model_name.clone(),
            is_staff: self.is_staff,
            agent_template: self.agent_template.clone(),
            resume_session_id: self.resume_session_id.clone(),
            system_prompt: self.system_prompt.clone(),
            permission_handler: self.permission_handler.clone(),
            tool_overrides: self.tool_overrides.clone(),
            aborted: Arc::new(AtomicBool::new(false)),
            abort_notify: Arc::new(tokio::sync::Notify::new()),
            refused_unasked: self.refused_unasked.clone(),
            state: self.state.clone(),
        };
        Box::pin(async move {
            bridge
                .cold_start(account_env, home_override, mount_credentials)
                .await
        })
    }
}

/// `session/new`, returning the session id and the whole result.
async fn new_session(client: &AcpClient, cwd: &str, mcp_servers: Value) -> Result<(String, Value)> {
    let resp = client
        .call(
            "session/new",
            json!({ "cwd": cwd, "mcpServers": mcp_servers }),
        )
        .await
        .map_err(|e| anyhow!("session/new failed: {e:#}"))?;
    let sid = resp
        .get("sessionId")
        .and_then(|v| v.as_str())
        .map(String::from)
        .ok_or_else(|| anyhow!("session/new: missing sessionId"))?;
    Ok((sid, resp))
}

/// `fs/read_text_file`: the file, held to the project, from its 1-based
/// `line` for `limit` lines when the agent asks for a range.
async fn fs_read(root: &str, params: &Value) -> Result<Value> {
    let path = params.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let target = super::acp::resolve_in_project(root, path)?;
    let body = tokio::fs::read_to_string(&target)
        .await
        .map_err(|e| anyhow!("read {path}: {e}"))?;
    let line = params.get("line").and_then(|v| v.as_u64());
    let limit = params.get("limit").and_then(|v| v.as_u64());
    Ok(json!({ "content": line_range(&body, line, limit) }))
}

/// Lines `line..line+limit` (1-based) of `body`, line endings kept; the
/// whole of it when neither is given.
fn line_range(body: &str, line: Option<u64>, limit: Option<u64>) -> String {
    if line.is_none() && limit.is_none() {
        return body.to_string();
    }
    let skip = line.unwrap_or(1).max(1) - 1;
    let lines = body.split_inclusive('\n').skip(skip as usize);
    match limit {
        Some(n) => lines.take(n as usize).collect(),
        None => lines.collect(),
    }
}

/// `fs/write_text_file`: held to the project, and refused when the
/// session's permission mode denies edits (`plan`) — the agent's own
/// permission request isn't the only way a write can arrive.
async fn fs_write(root: &str, mode: &str, params: &Value) -> Result<Value> {
    let path = params.get("path").and_then(|v| v.as_str()).unwrap_or("");
    if verdict(mode, "edit") == Verdict::Deny {
        return Err(anyhow!(
            "this session's permission mode ({mode}) doesn't allow writing {path}"
        ));
    }
    let content = params.get("content").and_then(|v| v.as_str()).unwrap_or("");
    let target = super::acp::resolve_in_project(root, path)?;
    if let Some(parent) = target.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    tokio::fs::write(&target, content)
        .await
        .map_err(|e| anyhow!("write {path}: {e}"))?;
    Ok(json!({}))
}

/// The models an agent offers, from a throwaway session (no MCP servers):
/// the model picker's list before the first turn. Fails when the agent
/// refuses the session — signed out, not set up.
pub async fn list_models(profile: &'static AcpProfile, cwd: &str) -> Result<Vec<ModelInfo>> {
    let bin = crate::providers::cli_auth::resolve_bin(profile.id, profile.bin)
        .ok_or_else(|| anyhow!("{} isn't installed", profile.name))?;
    let mut cmd = fleetify_core::process::tokio_command(&bin);
    cmd.args(profile.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    for (k, v) in profile.env {
        cmd.env(k, v);
    }
    if let Some(name) = profile.secret_env {
        cmd.env(name, random_secret());
    }
    let dir = if cwd.is_empty() {
        fleetify_core::user_home().to_string_lossy().into_owned()
    } else {
        cwd.to_string()
    };
    cmd.current_dir(&dir);
    super::apply_clean_path(&mut cmd);
    let mut child = super::acp::spawn_agent(&mut cmd)?;
    let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let client = AcpClient::new();
    client.attach(stdout, stdin).await?;
    let result = client
        .probe_session(
            json!({ "fs": { "readTextFile": false, "writeTextFile": false } }),
            &dir,
            std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        )
        .await?;
    let _ = child.kill().await;
    // agy saves a conversation from `session/new` on, so each probe would
    // leave an empty one in the user's agy history.
    if profile.id == "antigravity-cli" {
        if let Some(sid) = result.get("sessionId").and_then(|v| v.as_str()) {
            super::antigravity::forget_probe_conversation(&bin, sid).await;
        }
    }
    Ok(parse_session_models(&result).1)
}

// ─── session/update → BridgeEvent ────────────────────────────────────────

/// What a turn's `config_option_update` said about the session's model:
/// `(current, list)`, applied to the bridge's state once the turn ends (a
/// handler runs in the client's read loop, where taking the state lock could
/// wait on a call that loop has to answer).
type ModelSeen = Arc<Mutex<Option<(String, Vec<ModelInfo>)>>>;

async fn translate_session_update(
    params: Value,
    tx: &mpsc::Sender<BridgeEvent>,
    cost_total: &Arc<Mutex<Option<f64>>>,
    aborted: &Arc<AtomicBool>,
    model_seen: &ModelSeen,
    // The session's models come from `configOptions`, so a config update
    // can change them. When they come from the `models` field, the config
    // entry may be coarser (agy's lists one base model) and is ignored.
    config_models: bool,
) {
    if aborted.load(Ordering::SeqCst) {
        return;
    }
    let update = params.get("update").cloned().unwrap_or(Value::Null);
    let text_of = |u: &Value| {
        u.get("content")
            .and_then(|c| c.get("text"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    match update
        .get("sessionUpdate")
        .and_then(|v| v.as_str())
        .unwrap_or("")
    {
        "agent_message_chunk" => {
            let text = text_of(&update);
            let thought = update
                .get("content")
                .and_then(|c| c.get("annotations"))
                .and_then(|a| a.get("thought"))
                .and_then(|t| t.as_bool())
                .unwrap_or(false);
            if !text.is_empty() {
                let _ = tx
                    .send(if thought {
                        BridgeEvent::Thinking { text }
                    } else {
                        BridgeEvent::MessageDelta { text }
                    })
                    .await;
            }
        }
        "agent_thought_chunk" => {
            let text = text_of(&update);
            if !text.is_empty() {
                let _ = tx.send(BridgeEvent::Thinking { text }).await;
            }
        }
        "tool_call" => {
            let (name, input) = translate_acp_tool_call(&update);
            let tool_id = update
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let _ = tx
                .send(BridgeEvent::ToolStart {
                    tool_id: tool_id.clone(),
                    name,
                    input,
                })
                .await;
            // Some agents report a call that already finished in one update.
            if let Some(status @ ("completed" | "failed")) =
                update.get("status").and_then(|v| v.as_str())
            {
                let _ = tx
                    .send(BridgeEvent::ToolEnd {
                        tool_id,
                        output: extract_tool_output(update.get("content").unwrap_or(&Value::Null)),
                        is_error: status == "failed",
                    })
                    .await;
            }
        }
        "tool_call_update" => {
            let tool_id = update
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mut patch = serde_json::Map::new();
            if update.get("rawInput").is_some() || update.get("locations").is_some() {
                if let Value::Object(obj) = translate_acp_tool_call(&update).1 {
                    patch.extend(obj);
                }
            }
            for block in update
                .get("content")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                if block.get("type").and_then(|v| v.as_str()) == Some("diff") {
                    if let Some(old) = block.get("oldText").and_then(|v| v.as_str()) {
                        patch.insert("old_string".into(), json!(old));
                    }
                    if let Some(new) = block.get("newText").and_then(|v| v.as_str()) {
                        patch.insert("new_string".into(), json!(new));
                    }
                    if !patch.contains_key("file_path") {
                        if let Some(p) = block.get("path").and_then(|v| v.as_str()) {
                            patch.insert("file_path".into(), json!(p));
                        }
                    }
                }
            }
            if !patch.is_empty() {
                let _ = tx
                    .send(BridgeEvent::ToolUpdate {
                        tool_id: tool_id.clone(),
                        input: Value::Object(patch),
                    })
                    .await;
            }
            if let Some(status @ ("completed" | "failed")) =
                update.get("status").and_then(|v| v.as_str())
            {
                let _ = tx
                    .send(BridgeEvent::ToolEnd {
                        tool_id,
                        output: extract_tool_output(update.get("content").unwrap_or(&Value::Null)),
                        is_error: status == "failed",
                    })
                    .await;
            }
        }
        "usage_update" => {
            if let Some(amount) = update
                .get("cost")
                .and_then(|c| c.get("amount"))
                .and_then(|v| v.as_f64())
            {
                *cost_total.lock().await = Some(amount);
            }
        }
        "available_commands_update" => {
            let commands = update
                .get("availableCommands")
                .cloned()
                .unwrap_or_else(|| json!([]));
            let _ = tx.send(BridgeEvent::SlashCommands { commands }).await;
        }
        "config_option_update" if config_models => {
            // The agent changed its model by itself (a fallback, a `/model`
            // command): keep the picker in step.
            let (current, list) = parse_session_models(&update);
            if !list.is_empty() || !current.is_empty() {
                *model_seen.lock().await = Some((current.clone(), list.clone()));
            }
            if !list.is_empty() {
                let _ = tx
                    .send(BridgeEvent::AvailableModels {
                        models: models_to_json(&list),
                        current,
                    })
                    .await;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_is_found_by_its_id_and_is_a_catalog_cli_agent() {
        for p in PROFILES {
            assert!(std::ptr::eq(profile(p.id).unwrap(), p));
            let spec = crate::providers::find_agent(p.id)
                .unwrap_or_else(|| panic!("{} is missing from the catalog", p.id));
            assert_eq!(spec.bin, p.bin, "{}: catalog bin differs", p.id);
            assert!(!p.args.is_empty());
        }
        assert!(profile("claude-code").is_none());
    }

    #[test]
    fn fleet_modes_decide_tool_calls_by_kind() {
        assert_eq!(verdict("bypassPermissions", "execute"), Verdict::Allow);
        assert_eq!(verdict("dontAsk", "delete"), Verdict::Allow);
        assert_eq!(verdict("acceptEdits", "edit"), Verdict::Allow);
        assert_eq!(verdict("acceptEdits", "read"), Verdict::Allow);
        assert_eq!(verdict("acceptEdits", "execute"), Verdict::Ask);
        assert_eq!(verdict("plan", "search"), Verdict::Allow);
        assert_eq!(verdict("plan", "edit"), Verdict::Deny);
        assert_eq!(verdict("plan", "execute"), Verdict::Deny);
        assert_eq!(verdict("default", "read"), Verdict::Ask);
        assert_eq!(verdict("default", "execute"), Verdict::Ask);
    }

    #[test]
    fn permission_answers_pick_options_by_kind_not_id() {
        // Kilo/OpenCode ids, OpenHands-style ids, Cline's: the kinds decide.
        let options = json!([
            {"optionId": "once", "name": "Allow once", "kind": "allow_once"},
            {"optionId": "always", "name": "Always", "kind": "allow_always"},
            {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        ]);
        assert_eq!(
            pick_permission_option(&options, true).as_deref(),
            Some("once")
        );
        assert_eq!(
            pick_permission_option(&options, false).as_deref(),
            Some("reject")
        );
        // Only an "always" allow on offer: a one-call approval mustn't
        // become a remembered grant, so the answer is `cancelled`.
        let only_always = json!([{"optionId": "a", "kind": "allow_always"}]);
        assert_eq!(pick_permission_option(&only_always, true), None);
        assert_eq!(
            permission_outcome(&only_always, true),
            json!({"outcome": {"outcome": "cancelled"}})
        );
        // Nothing to reject with: cancel.
        assert_eq!(
            permission_outcome(&only_always, false),
            json!({"outcome": {"outcome": "cancelled"}})
        );
    }

    #[test]
    fn tool_calls_become_claude_style_names_with_readable_input() {
        let (name, input) = translate_acp_tool_call(&json!({
            "kind": "execute",
            "rawInput": {"command": ["npm", "test"]},
        }));
        assert_eq!(name, "Bash");
        assert_eq!(input["command"], "npm test");
        let (name, input) = translate_acp_tool_call(&json!({
            "kind": "edit",
            "locations": [{"path": "/p/src/main.rs"}],
        }));
        assert_eq!(name, "Edit");
        assert_eq!(input["file_path"], "/p/src/main.rs");
        // An unmapped kind shows the agent's title in the dialog.
        let (name, _) =
            permission_tool_name(&json!({"kind": "other", "title": "mcp__memory__recall"}));
        assert_eq!(name, "mcp__memory__recall");
    }

    #[test]
    fn modes_switch_by_set_mode_or_by_the_mode_option() {
        let listed = json!({"modes": {"availableModes": [{"id": "approve"}, {"id": "auto"}]}});
        assert_eq!(
            mode_request(&listed, "s1", "approve"),
            Some((
                "session/set_mode",
                json!({"sessionId": "s1", "modeId": "approve"})
            ))
        );
        // Kilo files its mode under configOptions only.
        let option = json!({"configOptions": [
            {"id": "mode", "options": [{"value": "build"}, {"value": "plan"}]}
        ]});
        assert_eq!(
            mode_request(&option, "s1", "plan"),
            Some((
                "session/set_config_option",
                json!({"sessionId": "s1", "configId": "mode", "value": "plan"})
            ))
        );
        // A mode the agent doesn't offer isn't requested.
        assert_eq!(mode_request(&option, "s1", "approve"), None);
        assert_eq!(mode_request(&json!({}), "s1", "plan"), None);
    }

    #[test]
    fn models_switch_through_the_config_option_when_there_is_one() {
        let kilo = json!({"configOptions": [{"id": "model", "currentValue": "kilo/free",
            "options": [{"value": "kilo/free", "name": "Free"}, {"value": "anthropic/x", "name": "X"}]}]});
        assert_eq!(
            model_request(&kilo, "s", "anthropic/x").0,
            "session/set_config_option"
        );
        let (current, list) = parse_session_models(&kilo);
        assert_eq!(current, "kilo/free");
        assert_eq!(list.len(), 2);
        let legacy = json!({"models": {"currentModelId": "m1",
            "availableModels": [{"modelId": "m1", "name": "One"}]}});
        assert_eq!(
            model_request(&legacy, "s", "m1"),
            (
                "session/set_model",
                json!({"sessionId": "s", "modelId": "m1"})
            )
        );
        assert_eq!(parse_session_models(&legacy).1[0].name, "One");
    }

    #[test]
    fn mcp_servers_follow_the_transports_each_agent_advertises() {
        let servers = json!([
            {"name": "fleet", "command": "/x/fleet-memory-mcp", "args": []},
            {"name": "remote", "type": "http", "url": "http://127.0.0.1:1/mcp"},
            {"name": "old", "type": "sse", "url": "http://127.0.0.1:2/sse"},
        ]);
        // Kilo, Qwen, omp: everything.
        let all = mcp_servers_for(true, &json!({"http": true, "sse": true}), servers.clone());
        assert_eq!(all.as_array().unwrap().len(), 3);
        assert_eq!(all[0]["env"], json!([]));
        // Goose (captured 2026-11-30): {"http": true, "sse": false}.
        let goose = mcp_servers_for(true, &json!({"http": true, "sse": false}), servers.clone());
        assert_eq!(goose.as_array().unwrap().len(), 2);
        assert!(goose.as_array().unwrap().iter().all(|e| e["type"] != "sse"));
        // Nothing advertised: the stdio baseline only.
        let stdio = mcp_servers_for(true, &Value::Null, servers.clone());
        assert_eq!(stdio.as_array().unwrap().len(), 1);
        // Cline, OpenClaw: none at all.
        assert_eq!(
            mcp_servers_for(false, &json!({"http": true}), servers),
            json!([])
        );
    }

    #[test]
    fn a_system_prompt_rides_ahead_of_the_message() {
        assert_eq!(
            prompt_content(None, "hi"),
            json!([{"type": "text", "text": "hi"}])
        );
        assert_eq!(
            prompt_content(Some("You are staff."), "hi")[0]["text"],
            "You are staff."
        );
        assert_eq!(
            prompt_content(Some("  "), "hi").as_array().unwrap().len(),
            1
        );
    }

    #[test]
    fn turn_cost_is_the_growth_of_the_running_total() {
        assert_eq!(turn_cost(None, 0.25), 0.25);
        assert!((turn_cost(Some(0.25), 0.40) - 0.15).abs() < 1e-9);
        // A reloaded session restarts its total.
        assert_eq!(turn_cost(Some(0.40), 0.05), 0.05);
        let t = TurnTokens::from_prompt_result(&json!({"usage": {
            "inputTokens": 10, "outputTokens": 5, "thoughtTokens": 2, "cachedReadTokens": 3
        }}));
        assert_eq!((t.input, t.output, t.cache_read), (10, 7, 3));
    }

    #[test]
    fn grouped_select_options_are_read_like_flat_ones() {
        let result = json!({"configOptions": [
            {"id": "model", "category": "model", "currentValue": "m1", "options": [
                {"group": "fast", "name": "Fast", "options": [
                    {"value": "m1", "name": "Model 1"},
                ]},
                {"value": "m2", "name": "Model 2"},
            ]},
            {"id": "mode", "category": "mode", "options": [
                {"group": "g", "name": "G", "options": [{"value": "plan", "name": "Plan"}]},
            ]},
        ]});
        let (current, models) = parse_session_models(&result);
        assert_eq!(current, "m1");
        assert_eq!(
            models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["m1", "m2"]
        );
        assert!(mode_request(&result, "s", "plan").is_some());
    }

    #[test]
    fn reads_honor_a_requested_line_range() {
        let body = "one\ntwo\nthree\n";
        assert_eq!(line_range(body, None, None), body);
        assert_eq!(line_range(body, Some(2), Some(1)), "two\n");
        assert_eq!(line_range(body, Some(2), None), "two\nthree\n");
        assert_eq!(line_range(body, None, Some(1)), "one\n");
        assert_eq!(line_range(body, Some(9), Some(1)), "");
    }

    #[tokio::test]
    async fn a_plan_session_refuses_file_writes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "before").unwrap();
        let params = json!({"path": file.to_string_lossy(), "content": "after"});
        assert!(fs_write(&root, "plan", &params).await.is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "before");
        // Other modes write (the agent's own request already went through
        // `verdict`).
        fs_write(&root, "default", &params).await.unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "after");
        // And never outside the project.
        let outside = json!({"path": format!("{root}/../x.txt"), "content": "no"});
        assert!(fs_write(&root, "default", &outside).await.is_err());
    }

    #[test]
    fn agents_are_made_to_ask_in_every_mode_but_bypass() {
        let kilo = profile("kilo-cli").unwrap();
        let goose = profile("goose").unwrap();
        // Kilo gets its overlay, Goose its asking mode — with or without a
        // dialog: an unanswered request is refused, never skipped.
        assert_eq!(
            ask_setup(kilo, "default"),
            (None, Some(("KILO_PERMISSION", KILO_ASK)))
        );
        assert_eq!(ask_setup(goose, "acceptEdits"), (Some("approve"), None));
        // The bypass modes run the agent as it is.
        assert_eq!(ask_setup(kilo, "bypassPermissions"), (None, None));
        assert_eq!(ask_setup(goose, "dontAsk"), (None, None));
        // Plan mode: the planning mode, or the asking one for an agent with
        // none, so `verdict` sees (and denies) its writes.
        assert_eq!(
            ask_setup(kilo, "plan"),
            (Some("plan"), Some(("KILO_PERMISSION", KILO_ASK)))
        );
        assert_eq!(ask_setup(goose, "plan"), (Some("approve"), None));
        // The overlay is the JSON Kilo merges over its permission config.
        let overlay: Value = serde_json::from_str(KILO_ASK).unwrap();
        assert_eq!(overlay["bash"], "ask");
        assert_eq!(overlay["edit"], "ask");
    }

    #[test]
    fn each_agents_own_setup_errors_ask_for_a_sign_in() {
        let omp = profile("oh-my-pi").unwrap();
        assert!(needs_sign_in(
            omp,
            "No model selected. Use /login to sign in."
        ));
        let goose = profile("goose").unwrap();
        assert!(needs_sign_in(
            goose,
            "ACP error -32603: Failed to resolve provider and model"
        ));
        // The ACP-wide wording counts for every agent.
        let cline = profile("cline-cli").unwrap();
        assert!(needs_sign_in(
            cline,
            "ACP error -32000: Authentication required: Call authenticate before starting a session"
        ));
        assert!(!needs_sign_in(cline, "ACP error -32603: tool crashed"));
        // What each signed-out agent really answers `session/new` with, as the
        // client formats it (captured 2026-11-30 against the released CLIs).
        let captured = [
            (
                "goose",
                "ACP error -32603: Internal error — Failed to resolve provider and model: \
                 Configuration value not found: GOOSE_PROVIDER",
            ),
            (
                "qwen-code",
                "ACP error -32000: Authentication required: Use /auth to sign in or configure \
                 a model first.",
            ),
            (
                "kiro-cli",
                "ACP error -32000: Authentication required. Not logged in. Set the KIRO_API_KEY \
                 environment variable or run `kiro-cli login` first. Then reconnect to start \
                 the Kiro agent.",
            ),
        ];
        let captured = captured.into_iter().chain([
            (
                "openclaw",
                "ACP bridge failed: connect ECONNREFUSED 127.0.0.1:18789",
            ),
            (
                "kilo-cli",
                "ACP error -32603: Internal error: You need to sign in to use this model.",
            ),
        ]);
        for (id, error) in captured {
            assert!(needs_sign_in(profile(id).unwrap(), error), "{id}: {error}");
        }
        assert!(matches!(
            failure_event(goose, "Failed to resolve provider and model", "x".into()),
            BridgeEvent::LoginRequired { ref provider, .. } if provider == "goose"
        ));
    }

    #[tokio::test]
    async fn session_updates_become_bridge_events() {
        let (tx, mut rx) = mpsc::channel(16);
        let cost = Arc::new(Mutex::new(None));
        let aborted = Arc::new(AtomicBool::new(false));
        for update in [
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hi"}}),
            json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hmm"}}),
            json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "read", "status": "pending",
                   "locations": [{"path": "/p/a"}]}),
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                   "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}]}),
            json!({"sessionUpdate": "usage_update", "used": 10, "size": 100, "cost": {"amount": 0.5, "currency": "USD"}}),
        ] {
            translate_session_update(
                json!({"sessionId": "s", "update": update}),
                &tx,
                &cost,
                &aborted,
                &Arc::new(Mutex::new(None)),
                true,
            )
            .await;
        }
        drop(tx);
        let mut events = Vec::new();
        while let Some(e) = rx.recv().await {
            events.push(e);
        }
        assert!(matches!(&events[0], BridgeEvent::MessageDelta { text } if text == "Hi"));
        assert!(matches!(&events[1], BridgeEvent::Thinking { text } if text == "hmm"));
        assert!(
            matches!(&events[2], BridgeEvent::ToolStart { name, input, .. }
            if name == "Read" && input["file_path"] == "/p/a")
        );
        assert!(
            matches!(&events[3], BridgeEvent::ToolEnd { output, is_error: false, .. } if output == "ok")
        );
        assert_eq!(events.len(), 4);
        assert_eq!(*cost.lock().await, Some(0.5));
    }
}
