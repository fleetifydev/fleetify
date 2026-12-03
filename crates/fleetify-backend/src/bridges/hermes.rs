//! Hermes agent bridge over the Agent Client Protocol (ACP).
//!
//! Drives `hermes acp` (a JSON-RPC 2.0 / nd-JSON ACP server over stdio).
//! Forked from the OpenCode bridge — same `AcpClient` transport, but Hermes
//! switches models via `session/set_model`, modes via `session/set_mode`
//! (`default`/`accept_edits`/`dont_ask`), and prepends a system prompt as a
//! leading text block when one is present (Hermes has no ACP system-prompt slot).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use fleetify_core::process::tokio_command;
use serde_json::{json, Value};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

use super::acp::AcpClient;
use super::{BridgeContext, BridgeEvent};

/// Seconds to wait for the ACP `initialize` response before declaring the
/// subprocess hung (parity with the Gemini bridge).
const INIT_TIMEOUT_SECS: u64 = 30;

/// One selectable model surfaced by OpenCode's session config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
}

/// Serialize a model list to the `[{id, label}]` array the renderer's model
/// picker consumes (mirrors the catalog `ModelSpec` shape's id/label).
pub fn models_to_json(models: &[ModelInfo]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|m| json!({ "id": m.id, "label": m.name }))
            .collect(),
    )
}

/// Discover the models Hermes offers WITHOUT starting a full chat — backs the
/// toolbar's `GET /agents/hermes/models` so the picker shows Hermes' real
/// per-provider list before any session has cold-started (parity with the
/// Cursor probe). Hermes only reports its model list in the `session/new`
/// result (`_build_model_state` → curated models for the active provider), so
/// we spawn a transient `hermes acp`, run the handshake, read the list out of a
/// throwaway `session/new`, then drop the process. Both calls are timeout-
/// bounded because Hermes' boot is heavy (loads skills + model caches).
///
/// Returns `Err` when Hermes isn't installed; an `Ok(vec![])` when Hermes has
/// no working provider (its `session/new` fails with "No LLM provider
/// configured"). The caller maps both to an empty list → the renderer keeps its
/// static `"Hermes (configured model)"` fallback.
pub async fn list_models(project_path: &str) -> Result<Vec<ModelInfo>> {
    let bin = resolve_hermes_bin().ok_or_else(|| anyhow!("hermes not found"))?;
    let cwd_raw = if project_path.is_empty() {
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string())
    } else {
        project_path.to_string()
    };
    let cwd = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&cwd_raw))
        .to_string_lossy()
        .into_owned();

    let mut cmd = tokio_command(&bin);
    cmd.args(hermes_acp_args())
        .current_dir(&cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let mut proc =
        super::acp::spawn_agent(&mut cmd).map_err(|e| anyhow!("hermes not found ({e})"))?;
    let stdin = proc.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = proc.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    if let Some(stderr) = proc.stderr.take() {
        tokio::spawn(async move {
            use tokio::io::{AsyncBufReadExt, BufReader};
            let mut r = BufReader::new(stderr).lines();
            while let Ok(Some(_)) = r.next_line().await {}
        });
    }

    let client = Arc::new(AcpClient::new());
    client.attach(stdout, stdin).await?;
    // Discovery runs no tools, so advertise no fs capability.
    let caps = json!({ "fs": { "readTextFile": false, "writeTextFile": false } });
    tokio::time::timeout(
        std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        client.initialize(caps),
    )
    .await
    .map_err(|_| anyhow!("hermes timed out during model discovery"))??;
    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        client.call("session/new", json!({ "cwd": cwd, "mcpServers": [] })),
    )
    .await
    .map_err(|_| anyhow!("hermes timed out creating discovery session"))??;
    let (_current, models) = parse_session_models(&resp);
    client.shutdown().await;
    // `proc` drops here → the transient ACP server is killed.
    Ok(models)
}

/// Emits `{models: [{id, name}], current}` for authenticated providers only,
/// ids `provider:model`. `current` is the configured provider+model
/// (`ctx.current_provider`/`ctx.current_model`, surfaced as `p["provider"]` /
/// `p["model"]`) encoded the same way — but ONLY when it's actually in the
/// emitted list, so the renderer never heals a session to a model the picker
/// can't show. (Python must sit at column 0 — passed verbatim to `python -c`.)
const INVENTORY_SCRIPT: &str = r#"import json
from hermes_cli.inventory import load_picker_context, build_models_payload
ctx = load_picker_context()
p = build_models_payload(ctx, include_unconfigured=False, picker_hints=True, max_models=50)
out = []
for r in p.get("providers", []):
    if not r.get("authenticated"):
        continue
    slug = r.get("slug")
    if not slug:
        continue
    for m in (r.get("models") or []):
        if isinstance(m, str) and m:
            out.append({"id": slug + ":" + m, "name": m})
ids = {o["id"] for o in out}
current = None
cp, cm = p.get("provider"), p.get("model")
if cp and cm:
    cand = str(cp) + ":" + str(cm)
    if cand in ids:
        current = cand
print(json.dumps({"models": out, "current": current}))
"#;

/// The command that runs [`INVENTORY_SCRIPT`] under Hermes' Python `py`, in
/// `cwd`.
///
/// `-I` is Python's isolated mode: the folder it runs in doesn't go first on
/// `sys.path`, as it does for `-c`, so no module comes from there, and
/// `PYTHON*` variables and the user's site-packages are ignored. Hermes runs
/// from its own environment, which uses neither.
fn inventory_command(py: &std::path::Path, cwd: &std::path::Path) -> tokio::process::Command {
    let mut cmd = tokio_command(py);
    cmd.args(["-I", "-c"])
        .arg(INVENTORY_SCRIPT)
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    cmd
}

/// Discover the models for **every authenticated provider** Hermes can use
/// (not just the currently-selected one), so the picker can offer a provider
/// selector. Unlike [`list_models`] (a live `session/new` probe that only
/// reports the active provider's catalog), this reads Hermes' own picker
/// inventory — `hermes_cli.inventory.build_models_payload` — via the venv
/// Python, the same source the `hermes model` picker and dashboard
/// `/api/model/options` use. Returns one [`ModelInfo`] per (provider, model)
/// with the id encoded as `provider:model` (e.g. `copilot:claude-opus-4.8`) —
/// exactly the form `session/set_model` resolves back into a provider switch.
///
/// Couples to a Hermes internal function (no stable CLI exists); on any failure
/// it returns `Err`, and the caller falls back to [`list_models`].
///
/// It runs in the user's private helper folder
/// ([`fleetify_core::helper_cwd`]), not in a project: the inventory is the
/// same wherever it is read.
pub async fn list_provider_models() -> Result<(Vec<ModelInfo>, Option<String>)> {
    let py = resolve_hermes_python().ok_or_else(|| anyhow!("hermes venv python not found"))?;
    let cwd = fleetify_core::helper_cwd::helper_cwd()
        .map_err(|e| anyhow!("hermes model inventory: helper folder: {e}"))?;

    tracing::debug!(target: "hermes.discover", "list_provider_models: spawning {py:?}");
    let spawn = inventory_command(&py, &cwd).output();
    let output = match tokio::time::timeout(std::time::Duration::from_secs(20), spawn).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            tracing::warn!(target: "hermes.discover", "list_provider_models: spawn error: {e}");
            return Err(e.into());
        }
        Err(_) => {
            tracing::warn!(target: "hermes.discover", "list_provider_models: TIMED OUT after 20s");
            return Err(anyhow!("hermes model inventory timed out"));
        }
    };
    tracing::debug!(
        target: "hermes.discover",
        "list_provider_models: python exited status={:?} stdout={}B",
        output.status.code(),
        output.stdout.len()
    );
    if !output.status.success() {
        return Err(anyhow!(
            "hermes model inventory failed: {}",
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap_or("non-zero exit")
        ));
    }
    let parsed: Value = serde_json::from_slice(&output.stdout)?;
    let arr = parsed
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow!("hermes model inventory: expected a `models` array"))?;
    let models: Vec<ModelInfo> = arr
        .iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(|v| v.as_str())?.to_string();
            let name = m
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .to_string();
            Some(ModelInfo { id, name })
        })
        .collect();
    let current = parsed
        .get("current")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    tracing::debug!(
        target: "hermes.discover",
        "list_provider_models: parsed {} models, current={current:?}",
        models.len()
    );
    Ok((models, current))
}

/// Normalize an ACP `mcpServers` array so every **stdio** entry (one with a
/// `command`) carries an `env` field. OpenCode rejects stdio MCP entries that
/// omit `env` with `-32602 Invalid params` (verified against `opencode acp
/// 1.15.11`), even though the ACP spec marks stdio as the mandatory baseline
/// transport. http/sse entries (no `command`) pass through untouched.
fn ensure_stdio_env(servers: Value) -> Value {
    let Value::Array(arr) = servers else {
        return servers;
    };
    Value::Array(
        arr.into_iter()
            .map(|mut entry| {
                if let Value::Object(ref mut m) = entry {
                    if m.contains_key("command") && !m.contains_key("env") {
                        m.insert("env".to_string(), Value::Array(Vec::new()));
                    }
                }
                entry
            })
            .collect(),
    )
}

/// Map Fleetify's `permission_mode` onto a Hermes ACP session mode id
/// (`default` / `accept_edits` / `dont_ask`). Hermes has no `plan` mode, so
/// `plan` (and unknown/default) map to the default → `None` (skip the call).
fn permission_mode_to_session_mode(mode: &str) -> Option<&'static str> {
    match mode {
        "acceptEdits" => Some("accept_edits"),
        "bypassPermissions" | "dontAsk" => Some("dont_ask"),
        _ => None,
    }
}

/// Resolve the `hermes` binary. Honors the `HERMES_ACP_COMMAND` override,
/// then PATH, then the off-PATH locations the installers write to without
/// updating a running GUI's PATH. Returns `None` if nothing is found.
pub fn resolve_hermes_bin() -> Option<String> {
    if let Ok(cmd) = std::env::var("HERMES_ACP_COMMAND") {
        if !cmd.trim().is_empty() {
            return Some(cmd);
        }
    }
    if let Ok(p) = which::which("hermes") {
        return Some(p.to_string_lossy().to_string());
    }
    if let Ok(p) = which::which("hermes-acp") {
        return Some(p.to_string_lossy().to_string());
    }
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let base = std::path::Path::new(&local).join("hermes");
        candidates.push(
            base.join("hermes-agent")
                .join("venv")
                .join("Scripts")
                .join("hermes.exe"),
        );
        candidates.push(base.join("Scripts").join("hermes.exe"));
        candidates.push(base.join("hermes.exe"));
    }
    #[cfg(not(windows))]
    if let Ok(home) = std::env::var("HOME") {
        let h = std::path::Path::new(&home);
        candidates.push(h.join(".local").join("bin").join("hermes"));
        candidates.push(
            h.join(".hermes")
                .join("hermes-agent")
                .join("venv")
                .join("bin")
                .join("hermes"),
        );
        candidates.push(std::path::PathBuf::from("/usr/local/bin/hermes"));
    }
    candidates
        .into_iter()
        .find(|p| p.exists())
        .map(|p| p.to_string_lossy().to_string())
}

/// Resolve the Python interpreter that ships **inside Hermes' venv** — the
/// one with `hermes_cli` importable. Derived from the resolved `hermes`
/// binary (its sibling `python(.exe)` in the same Scripts/bin dir). We
/// deliberately do NOT fall back to a PATH python: a system interpreter
/// almost certainly lacks `hermes_cli`, so `None` (→ caller degrades) is the
/// honest answer when the venv python isn't found.
fn resolve_hermes_python() -> Option<std::path::PathBuf> {
    let bin = resolve_hermes_bin()?;
    let dir = std::path::Path::new(&bin).parent()?;
    let names: &[&str] = if cfg!(windows) {
        &["python.exe"]
    } else {
        &["python3", "python"]
    };
    names.iter().map(|n| dir.join(n)).find(|p| p.exists())
}

/// ACP launch args. `HERMES_ACP_ARGS` (space-separated) overrides the default
/// `acp` subcommand — e.g. to drive a uvx distribution.
fn hermes_acp_args() -> Vec<String> {
    match std::env::var("HERMES_ACP_ARGS") {
        Ok(s) if !s.trim().is_empty() => s.split_whitespace().map(String::from).collect(),
        _ => vec!["acp".to_string()],
    }
}

/// ACP has no system-prompt slot, so when a system prompt is present we
/// prepend it as a leading text block ahead of the user's text. Empty ⇒ a
/// single user block.
fn compose_prompt_content(system_prompt: Option<&str>, msg: &str) -> serde_json::Value {
    match system_prompt {
        Some(sp) if !sp.is_empty() => json!([
            { "type": "text", "text": sp },
            { "type": "text", "text": msg },
        ]),
        _ => json!([{ "type": "text", "text": msg }]),
    }
}

/// Decide whether to issue a `session/set_model` for the requested model.
/// Returns `Some(model)` only when a model was requested, differs from the
/// session's current model, and is actually offered by Hermes.
fn select_model_to_apply(
    requested: Option<&str>,
    current: &str,
    available: &[ModelInfo],
) -> Option<String> {
    match requested {
        // `"default"` is the picker's cold-start placeholder id (shown before
        // the live model list arrives) — never a real Hermes model, so skip it.
        Some("default") => None,
        // Apply when a model is requested, differs from current, and is
        // either offered OR the list is unknown yet (best-effort).
        Some(m)
            if m != current && (available.is_empty() || available.iter().any(|x| x.id == m)) =>
        {
            Some(m.to_string())
        }
        _ => None,
    }
}

/// Extract `(currentModelId, availableModels)` from a `session/new` (or
/// `session/set_config_option`) result. Prefers the dedicated `models` field,
/// falling back to the `configOptions` entry whose `category`/`id` is
/// `"model"`.
fn parse_session_models(result: &Value) -> (String, Vec<ModelInfo>) {
    // Preferred: the dedicated `models` field.
    if let Some(models) = result.get("models") {
        let cur = models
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
        if !cur.is_empty() || !list.is_empty() {
            return (cur, list);
        }
    }
    // Fallback: the `configOptions` entry categorised as `model`.
    if let Some(opts) = result.get("configOptions").and_then(|v| v.as_array()) {
        for opt in opts {
            let is_model = opt.get("id").and_then(|v| v.as_str()) == Some("model")
                || opt.get("category").and_then(|v| v.as_str()) == Some("model");
            if is_model {
                let cur = opt
                    .get("currentValue")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let list: Vec<ModelInfo> = opt
                    .get("options")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                let id = m.get("value").and_then(|v| v.as_str())?;
                                let name = m.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                                Some(ModelInfo {
                                    id: id.to_string(),
                                    name: name.to_string(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                return (cur, list);
            }
        }
    }
    (String::new(), Vec::new())
}

/// Per-turn `(input_tokens, output_tokens)` from a `session/prompt` response.
/// OpenCode reports `usage: {inputTokens, outputTokens, thoughtTokens, ...}`;
/// thinking tokens are billed as output, so they fold into the output count.
fn tokens_from_prompt_result(result: &Value) -> (u64, u64) {
    let u = result.get("usage").unwrap_or(result);
    let input = u.get("inputTokens").and_then(|v| v.as_u64()).unwrap_or(0);
    let output = u.get("outputTokens").and_then(|v| v.as_u64()).unwrap_or(0);
    let thought = u.get("thoughtTokens").and_then(|v| v.as_u64()).unwrap_or(0);
    (input, output + thought)
}

/// OpenCode's own cumulative cost in USD from a `usage_update` event
/// (`update.cost.amount`). `None` when absent.
fn cost_from_usage_update(update: &Value) -> Option<f64> {
    update
        .get("cost")
        .and_then(|c| c.get("amount"))
        .and_then(|v| v.as_f64())
}

/// Translate an ACP `tool_call` / `tool_call_update` into a Claude-style
/// `(name, input)` pair the renderer's Process Viewer already classifies.
/// Protocol-level (kind→name) — same mapping the Gemini bridge uses.
fn translate_acp_tool_call(update: &Value) -> (String, Value) {
    let raw_kind = update
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("other");
    let raw_input = update
        .get("rawInput")
        .cloned()
        .unwrap_or(Value::Object(Default::default()));
    let locations: Vec<Value> = update
        .get("locations")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let tool_name = match raw_kind {
        "read" => "Read",
        "edit" => "Edit",
        "delete" => "Delete",
        "move" => "Move",
        "search" => "Grep",
        "execute" => "Bash",
        "think" => "Think",
        "fetch" => "WebFetch",
        _ => "Tool",
    }
    .to_string();

    let mut input = if raw_input.is_object() {
        raw_input
    } else {
        json!({})
    };
    if input.get("file_path").is_none() {
        if let Some(p) = locations
            .first()
            .and_then(|l| l.get("path"))
            .and_then(|p| p.as_str())
        {
            input["file_path"] = Value::String(p.to_string());
        }
    }
    (tool_name, input)
}

/// Pick the `optionId` to return for a `session/request_permission`, by
/// matching the option `kind` rather than assuming a literal id. The ACP
/// permission request carries `options: [{optionId, name, kind}]` where kind
/// is `allow_once|allow_always|reject_once|reject_always`. For `approve` we
/// prefer `allow_once` (fall back to any `allow_*`); for deny we prefer
/// `reject_once` (fall back to any `reject_*`). `None` if no option matches.
fn pick_permission_option(options: &Value, approve: bool) -> Option<String> {
    let arr = options.as_array()?;
    let (exact, prefix) = if approve {
        ("allow_once", "allow")
    } else {
        ("reject_once", "reject")
    };
    let chosen = arr
        .iter()
        .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some(exact))
        .or_else(|| {
            arr.iter().find(|o| {
                o.get("kind")
                    .and_then(|v| v.as_str())
                    .is_some_and(|k| k.starts_with(prefix))
            })
        })?;
    chosen
        .get("optionId")
        .and_then(|v| v.as_str())
        .map(String::from)
}

/// Flatten an ACP tool `content` block array into display text for `ToolEnd`.
fn extract_tool_output(content: &Value) -> String {
    let Some(arr) = content.as_array() else {
        return String::new();
    };
    let mut buf = String::new();
    for block in arr {
        let kind = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "content" => {
                if let Some(text) = block
                    .get("content")
                    .and_then(|inner| inner.get("text"))
                    .and_then(|v| v.as_str())
                {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(text);
                }
            }
            "text" => {
                if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(text);
                }
            }
            "diff" => {
                if let Some(p) = block.get("path").and_then(|v| v.as_str()) {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(&format!("[diff: {p}]"));
                }
            }
            _ => {}
        }
    }
    buf
}

// ── Bridge state (Arc'd so handlers can hold a reference) ────────
struct State {
    client: Arc<AcpClient>,
    /// Process handle so `abort()`/drop can SIGKILL the subprocess.
    _proc: Child,
    /// ACP session id returned by `session/new`.
    acp_session_id: String,
    /// Currently-applied model id (after any `set_config_option`).
    current_model_id: String,
    /// Models Hermes offered for this session — surfaced to the renderer
    /// for the live model picker (Phase 2).
    available_models: Vec<ModelInfo>,
}

pub struct HermesBridge {
    pub session_id: String,
    pub project_path: String,
    pub permission_mode: String,
    pub model_name: Option<String>,
    /// Reasoning-effort lever, applied via the `effort` config option when
    /// the active model exposes one (best-effort — ignored otherwise).
    pub effort: Option<String>,
    /// Same gating as the other CLI bridges — staff sessions skip the live
    /// permission dialog (they only call read-only tools).
    pub is_staff: bool,
    pub agent_template: Option<String>,
    /// The MCP entries of the servers attached to the session
    /// ([`ServerEntry`](crate::services::mcp_dispatch::ServerEntry)): none
    /// for staff or a container turn.
    pub servers: Vec<crate::services::mcp_dispatch::ServerEntry>,
    /// Prior Hermes ACP session id to resume via `session/load` instead of
    /// `session/new`. The chat router sets this from the persisted
    /// `session.claude_session_id` (which our `Init` event populated on the
    /// previous turn), mirroring the Claude bridge's resume wiring.
    pub resume_session_id: Option<String>,
    /// Optional system prompt (staff orchestrator / agent template). ACP has
    /// no system-prompt slot, so it's prepended as a leading text block via
    /// `compose_prompt_content` (Hermes concatenates all text blocks).
    pub system_prompt: Option<String>,
    /// Live tool-permission callback wired by the chat router. When set and
    /// the mode is not a bypass mode, Hermes's `session/request_permission`
    /// routes through here to the renderer's dialog.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    aborted: Arc<AtomicBool>,
    state: Arc<Mutex<Option<State>>>,
}

impl HermesBridge {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session_id: impl Into<String>,
        project_path: impl Into<String>,
        permission_mode: impl Into<String>,
        model_name: Option<String>,
        effort: Option<String>,
        is_staff: bool,
        agent_template: Option<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            project_path: project_path.into(),
            permission_mode: permission_mode.into(),
            model_name,
            effort,
            is_staff,
            agent_template,
            servers: Vec::new(),
            resume_session_id: None,
            system_prompt: None,
            permission_handler: None,
            aborted: Arc::new(AtomicBool::new(false)),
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

    /// Models Hermes offered for the current session (empty until the
    /// session is cold-started). Used by the renderer's live model picker.
    pub async fn available_models(&self) -> Vec<ModelInfo> {
        self.state
            .lock()
            .await
            .as_ref()
            .map(|s| s.available_models.clone())
            .unwrap_or_default()
    }

    /// Switch the live session's model via ACP `session/set_model`. Hermes
    /// returns an empty response, so update the current id locally and return
    /// the cached available list (the offered set does not change on a switch).
    pub async fn set_model(&self, model_id: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Hermes session not started"))?;
        st.client
            .call(
                "session/set_model",
                json!({ "sessionId": st.acp_session_id, "modelId": model_id }),
            )
            .await?;
        st.current_model_id = model_id.to_string();
        Ok(st.available_models.clone())
    }

    /// Set an arbitrary Hermes session config option (`effort`, …) on the live
    /// session via `session/set_config_option`, returning the refreshed model
    /// list. Mode switches are intercepted and routed to `session/set_mode`.
    /// Errors if the session isn't started.
    pub async fn set_config(&self, config_id: &str, value: &str) -> Result<Vec<ModelInfo>> {
        let mut guard = self.state.lock().await;
        let st = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Hermes session not started"))?;
        // Mode switches use the standard ACP `session/set_mode`; everything
        // else falls through to the generic config-option call below.
        if config_id == "mode" {
            let mode = permission_mode_to_session_mode(value).unwrap_or("default");
            st.client
                .call(
                    "session/set_mode",
                    json!({ "sessionId": st.acp_session_id, "modeId": mode }),
                )
                .await?;
            return Ok(st.available_models.clone());
        }
        let resp = st
            .client
            .call(
                "session/set_config_option",
                json!({ "sessionId": st.acp_session_id, "configId": config_id, "value": value }),
            )
            .await?;
        let (cur, list) = parse_session_models(&resp);
        if !cur.is_empty() {
            st.current_model_id = cur;
        }
        if !list.is_empty() {
            st.available_models = list;
        }
        Ok(st.available_models.clone())
    }

    /// Lazily spawn `hermes acp`, run the ACP handshake (no `authenticate`),
    /// create the session, and apply model / mode. Idempotent.
    async fn cold_start(
        &self,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> Result<()> {
        let mut guard = self.state.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        let bin = resolve_hermes_bin().unwrap_or_else(|| "hermes".to_string());

        let cwd_raw = if self.project_path.is_empty() {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".to_string())
        } else {
            self.project_path.clone()
        };
        let cwd = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&cwd_raw))
            .to_string_lossy()
            .into_owned();

        // Where this turn runs. `Unsupported` fails cold_start with the
        // reason rather than falling through to a host spawn.
        let target = crate::services::exec_target::parse(&self.project_path);
        if let crate::services::exec_target::ExecTarget::Unsupported(reason) = &target {
            anyhow::bail!("{reason}");
        }
        let in_container = matches!(
            target,
            crate::services::exec_target::ExecTarget::Container { .. }
        );

        // Everything that must hold before a container turn is worth
        // spawning: the CLI is actually installed inside (cached — the
        // picker's answer goes stale the moment the container is stopped or
        // replaced, but re-asking uncached cost a docker round trip on every
        // message), and a credential can reach it. Refusing here names the
        // fix; the alternative is the CLI's own opaque failure mid-stream.
        let preflight = crate::services::container::spawn::preflight(
            &target,
            "hermes-agent",
            mount_credentials,
        )
        .await?;

        // Multi-account isolation (no-op for the System account). On Windows
        // Hermes reads %LOCALAPPDATA%\hermes, which `account_env` relocates —
        // host paths, so they stop at the boundary. Inside, Hermes reads its
        // own state dir (the official image mounts it at /opt/data).
        let envs: Vec<(String, String)> = if in_container {
            Vec::new()
        } else {
            account_env.clone()
        };
        // Credentials that crossed the boundary (Tier A). Empty on the host.
        let mut envs = envs;
        envs.extend(preflight.envs.iter().cloned());
        let mut args: Vec<String> = hermes_acp_args().iter().map(|a| a.to_string()).collect();
        args.extend(preflight.args.iter().cloned());

        let mut cmd = crate::services::container::spawn::command(
            &crate::services::container::spawn::SpawnRequest {
                target: &target,
                provider_id: "hermes-agent",
                host_program: &bin,
                args: &args,
                envs: &envs,
                cwd: &cwd,
                pipe_stdin: true,
            },
        )?;

        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            anyhow!("Hermes CLI not found ({e}). Install: pip install \"hermes-agent[acp]\" (or see hermes-agent.nousresearch.com)")
        })?;

        let stdin = proc
            .stdin
            .take()
            .ok_or_else(|| anyhow!("no stdin for hermes acp"))?;
        let stdout = proc
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no stdout for hermes acp"))?;
        if let Some(stderr) = proc.stderr.take() {
            tokio::spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                let mut r = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = r.next_line().await {
                    tracing::debug!(target: "hermes.stderr", "{line}");
                }
            });
        }

        let client = Arc::new(AcpClient::new());
        client.attach(stdout, stdin).await?;

        // Permission routing — bypass auto-allows, a wired handler asks the
        // renderer, neither auto-denies. The returned `optionId` is matched
        // by `kind` against the request's own options (see pick_*).
        let perm_mode = self.permission_mode.clone();
        let perm_handler = self.permission_handler.clone();
        client
            .on_permission_request(Arc::new(move |params: Value| {
                let bypass = matches!(
                    perm_mode.as_str(),
                    "bypassPermissions" | "dontAsk" | "dangerouslySkipPermissions"
                );
                let handler = perm_handler.clone();
                Box::pin(async move {
                    let options = params.get("options").cloned().unwrap_or(Value::Null);
                    let approve = if bypass {
                        true
                    } else if let Some(h) = handler {
                        let tool_name = params
                            .get("toolCall")
                            .and_then(|tc| {
                                tc.get("title")
                                    .or_else(|| tc.get("kind"))
                                    .or_else(|| tc.get("name"))
                            })
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        h(tool_name, params.clone()).await
                    } else {
                        tracing::warn!(
                            target: "hermes.permission",
                            "auto-denied permission — no permission_handler wired"
                        );
                        false
                    };
                    let option_id =
                        pick_permission_option(&options, approve).unwrap_or_else(|| {
                            if approve {
                                "allow_once".into()
                            } else {
                                "reject_once".into()
                            }
                        });
                    Ok(json!({ "outcome": { "outcome": "selected", "optionId": option_id } }))
                })
            }))
            .await;

        // fs read/write scoped to the project dir.
        let project = self.project_path.clone();
        let project_read = project.clone();
        client
            .on_fs_read(Arc::new(move |params: Value| {
                let project = project_read.clone();
                Box::pin(async move {
                    let path = params.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    if path.is_empty() {
                        return Err(anyhow!("path is required"));
                    }
                    let target = super::acp::resolve_in_project(&project, path)?;
                    let body = tokio::fs::read_to_string(&target)
                        .await
                        .map_err(|e| anyhow!("read {path}: {e}"))?;
                    Ok(json!({ "content": body }))
                })
            }))
            .await;
        let project_write = project.clone();
        client
            .on_fs_write(Arc::new(move |params: Value| {
                let project = project_write.clone();
                Box::pin(async move {
                    let path = params.get("path").and_then(|v| v.as_str()).unwrap_or("");
                    let content = params.get("content").and_then(|v| v.as_str()).unwrap_or("");
                    if path.is_empty() {
                        return Err(anyhow!("path is required"));
                    }
                    let target = super::acp::resolve_in_project(&project, path)?;
                    if let Some(parent) = target.parent() {
                        let _ = tokio::fs::create_dir_all(parent).await;
                    }
                    tokio::fs::write(&target, content)
                        .await
                        .map_err(|e| anyhow!("write {path}: {e}"))?;
                    Ok(json!({}))
                })
            }))
            .await;

        // Handshake. Hermes needs NO `authenticate` — creds resolved from
        // ~/.hermes/ out of band.
        let client_caps = super::acp::fs_capabilities(&project);
        let init = tokio::time::timeout(
            std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
            client.initialize(client_caps),
        )
        .await
        .map_err(|_| {
            anyhow!("Hermes timed out after {INIT_TIMEOUT_SECS}s. Check that `hermes acp` runs locally.")
        })??;

        // Mount the merged MCP map (user registry + fleet built-ins) over
        // ACP. Hermes supports stdio MCP (the ACP baseline transport);
        // `to_acp_servers` emits the right shape and `ensure_stdio_env`
        // backfills the `env` field Hermes requires on stdio entries.
        let mcp_map = crate::services::mcp_dispatch::build_merged_map(
            &self.session_id,
            self.is_staff,
            self.agent_template.as_deref(),
            &self.servers,
        );
        // The attached servers' entries go only to an agent that advertises
        // http MCP in `initialize`; the turn runs without them otherwise.
        let mcp_servers = crate::services::mcp_dispatch::acp_server_entries_for(
            &crate::services::mcp_dispatch::acp_mcp_caps(&init),
            ensure_stdio_env(crate::services::mcp_dispatch::to_acp_servers(&mcp_map)),
        );
        // In a container the fleet sidecars are unavailable: mcp_registry
        // resolves them to an absolute HOST path next to the running exe,
        // which does not exist inside, and mcp_dispatch's
        // FLEETIFY_BACKEND_URL points at 127.0.0.1 — the container itself.
        // Advertising servers that cannot start is how the model ends up
        // calling a tool that never answers, so drop them and let the UI say
        // which are missing instead.
        let mcp_servers = if in_container {
            tracing::info!(
                target: "fleetify::container",
                session_id = %self.session_id,
                "fleet MCP servers dropped for this container turn (host sidecar paths are unreachable inside)"
            );
            serde_json::Value::Array(Vec::new())
        } else {
            mcp_servers
        };

        // Resume a prior Hermes session via `session/load` when we have its
        // id, falling back to `session/new` if the load fails (e.g. the
        // session was pruned). `session/load` replays history as
        // `session/update` notifications, which we intentionally drop here:
        // cold start runs before the per-turn update handler is wired and the
        // Fleet DB already holds the transcript.
        // The cwd hermes is TOLD about, which is not the one docker got.
        // session/new and session/load name the directory a second time over
        // the protocol; the host path does not exist on hermes' side.
        let cwd = crate::services::container::spawn::agent_workdir(&target, &cwd);

        let resume = self.resume_session_id.clone().filter(|s| !s.is_empty());
        let new_session = |servers: Value| {
            let client = client.clone();
            let cwd = cwd.clone();
            async move {
                let resp = client
                    .call("session/new", json!({ "cwd": cwd, "mcpServers": servers }))
                    .await
                    .map_err(|e| anyhow!("session/new failed: {e}"))?;
                let sid = resp
                    .get("sessionId")
                    .and_then(|v| v.as_str())
                    .map(String::from)
                    .ok_or_else(|| anyhow!("session/new: missing sessionId"))?;
                Ok::<(String, Value), anyhow::Error>((sid, resp))
            }
        };
        let (acp_session_id, setup_res) = match resume {
            Some(rid) => {
                match client
                    .call(
                        "session/load",
                        json!({ "sessionId": rid, "cwd": cwd, "mcpServers": mcp_servers.clone() }),
                    )
                    .await
                {
                    Ok(resp) => (rid, resp),
                    Err(e) => {
                        tracing::warn!(target: "hermes", "session/load failed ({e}); starting fresh");
                        new_session(mcp_servers).await?
                    }
                }
            }
            None => new_session(mcp_servers).await?,
        };
        let (mut current_model_id, available_models) = parse_session_models(&setup_res);

        // Apply the requested model via the standard ACP `session/set_model`;
        // its response is empty, so set the current id locally.
        if let Some(model) = select_model_to_apply(
            self.model_name.as_deref(),
            &current_model_id,
            &available_models,
        ) {
            match client
                .call(
                    "session/set_model",
                    json!({ "sessionId": acp_session_id, "modelId": model }),
                )
                .await
            {
                Ok(_) => current_model_id = model,
                Err(e) => tracing::warn!(target: "hermes", "set model failed: {e}"),
            }
        }

        // Apply session mode via the standard ACP `session/set_mode`
        // (best-effort). Hermes has no effort lever, so effort is not applied.
        if let Some(mode) = permission_mode_to_session_mode(&self.permission_mode) {
            let _ = client
                .call(
                    "session/set_mode",
                    json!({ "sessionId": acp_session_id, "modeId": mode }),
                )
                .await;
        }

        *guard = Some(State {
            client,
            _proc: proc,
            acp_session_id,
            current_model_id,
            available_models,
        });
        Ok(())
    }

    pub async fn send_message(
        &self,
        msg: &str,
        ctx: BridgeContext,
    ) -> Result<mpsc::Receiver<BridgeEvent>> {
        self.aborted.store(false, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel::<BridgeEvent>(32);
        let bridge_tx = tx.clone();

        if ctx.model_override.is_some() {
            tracing::debug!(
                target: "hermes",
                "model_override applied at session level via set_model, not per-message"
            );
        }

        let session_id = self.session_id.clone();
        let state_mu = self.state.clone();
        let aborted = self.aborted.clone();
        let msg_owned = msg.to_string();
        let system_prompt = self.system_prompt.clone();
        let needs_cold_start = state_mu.lock().await.is_none();
        let cold_starter = if needs_cold_start {
            Some(self.cold_start_fut(ctx.account_env.clone(), ctx.container_mount_credentials))
        } else {
            None
        };

        tokio::spawn(async move {
            if let Some(fut) = cold_starter {
                if let Err(e) = fut.await {
                    let _ = bridge_tx
                        .send(BridgeEvent::sign_in_or_error(
                            "hermes-agent",
                            &e.to_string(),
                            format!("Hermes start-up failed: {e}"),
                        ))
                        .await;
                    let _ = bridge_tx
                        .send(BridgeEvent::Status {
                            status: "done".into(),
                        })
                        .await;
                    return;
                }
            }

            let (client, acp_sid, model_label, models_json) = {
                let g = state_mu.lock().await;
                match g.as_ref() {
                    Some(s) => (
                        s.client.clone(),
                        s.acp_session_id.clone(),
                        s.current_model_id.clone(),
                        models_to_json(&s.available_models),
                    ),
                    None => {
                        let _ = bridge_tx
                            .send(BridgeEvent::Error {
                                error: "Hermes bridge: cold start did not initialise".into(),
                            })
                            .await;
                        let _ = bridge_tx
                            .send(BridgeEvent::Status {
                                status: "done".into(),
                            })
                            .await;
                        return;
                    }
                }
            };

            let _ = bridge_tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;
            let _ = bridge_tx
                .send(BridgeEvent::Init {
                    session_id: session_id.clone(),
                    claude_session_id: Some(acp_sid.clone()),
                    model: if model_label.is_empty() {
                        "hermes".into()
                    } else {
                        model_label.clone()
                    },
                    tools_count: 0,
                })
                .await;

            // Surface Hermes's live model list so the composer can render a
            // picker + round-trip a `model_switch` (Phase 2). Skip when empty.
            if models_json.as_array().is_some_and(|a| !a.is_empty()) {
                let _ = bridge_tx
                    .send(BridgeEvent::AvailableModels {
                        models: models_json,
                        current: model_label.clone(),
                    })
                    .await;
            }

            let cost_acc = Arc::new(Mutex::new(None::<f64>));
            let event_tx = bridge_tx.clone();
            let acc_clone = cost_acc.clone();
            let aborted_h = aborted.clone();
            client
                .on_session_update(Arc::new(move |params: Value| {
                    let event_tx = event_tx.clone();
                    let acc = acc_clone.clone();
                    let aborted = aborted_h.clone();
                    Box::pin(async move {
                        translate_session_update(params, &event_tx, &acc, &aborted).await;
                    })
                }))
                .await;

            let content = compose_prompt_content(system_prompt.as_deref(), &msg_owned);
            let prompt_res = client.session_prompt(&acp_sid, content).await;

            if let Ok(result) = &prompt_res {
                let (input, output) = tokens_from_prompt_result(result);
                let cost_usd = cost_acc.lock().await.unwrap_or(0.0);
                if input + output > 0 || cost_usd > 0.0 {
                    let _ = bridge_tx
                        .send(BridgeEvent::Cost {
                            usage: json!({
                                "input_tokens": input,
                                "output_tokens": output,
                                "cache_read_tokens": 0,
                                "cache_write_tokens": 0,
                            }),
                            cost_usd,
                            model: model_label.clone(),
                        })
                        .await;
                }
            }

            if let Err(e) = prompt_res {
                let _ = bridge_tx
                    .send(BridgeEvent::sign_in_or_error(
                        "hermes-agent",
                        &e.to_string(),
                        format!("Hermes prompt failed: {e}"),
                    ))
                    .await;
            }

            let _ = bridge_tx
                .send(BridgeEvent::Status {
                    status: "done".into(),
                })
                .await;
        });

        Ok(rx)
    }

    pub async fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        let g = self.state.lock().await;
        if let Some(state) = g.as_ref() {
            let _ = state.client.session_cancel(&state.acp_session_id).await;
        }
    }

    fn cold_start_fut(
        &self,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send>> {
        let bridge = HermesBridge {
            session_id: self.session_id.clone(),
            project_path: self.project_path.clone(),
            permission_mode: self.permission_mode.clone(),
            model_name: self.model_name.clone(),
            effort: self.effort.clone(),
            is_staff: self.is_staff,
            agent_template: self.agent_template.clone(),
            servers: self.servers.clone(),
            resume_session_id: self.resume_session_id.clone(),
            system_prompt: self.system_prompt.clone(),
            permission_handler: self.permission_handler.clone(),
            aborted: Arc::new(AtomicBool::new(false)),
            state: self.state.clone(),
        };
        Box::pin(async move { bridge.cold_start(account_env, mount_credentials).await })
    }
}

// ── session/update → BridgeEvent translation ─────────────────────
async fn translate_session_update(
    params: Value,
    tx: &mpsc::Sender<BridgeEvent>,
    cost_acc: &Arc<Mutex<Option<f64>>>,
    aborted: &Arc<AtomicBool>,
) {
    if aborted.load(Ordering::SeqCst) {
        return;
    }
    let update = params.get("update").cloned().unwrap_or(Value::Null);
    let kind = update
        .get("sessionUpdate")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    match kind {
        "agent_message_chunk" => {
            let content = update.get("content").cloned().unwrap_or(Value::Null);
            let text = content.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let is_thought = content
                .get("annotations")
                .and_then(|a| a.get("thought"))
                .and_then(|t| t.as_bool())
                .unwrap_or(false);
            if !text.is_empty() {
                let event = if is_thought {
                    BridgeEvent::Thinking { text: text.into() }
                } else {
                    BridgeEvent::MessageDelta { text: text.into() }
                };
                let _ = tx.send(event).await;
            }
        }
        "agent_thought_chunk" => {
            let text = update
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !text.is_empty() {
                let _ = tx.send(BridgeEvent::Thinking { text: text.into() }).await;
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
                    tool_id,
                    name,
                    input,
                })
                .await;
        }
        "tool_call_update" => {
            let status = update
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let tool_id = update
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let mut input_patch = serde_json::Map::new();
            if update.get("rawInput").is_some() || update.get("locations").is_some() {
                let (_, translated) = translate_acp_tool_call(&update);
                if let Some(obj) = translated.as_object() {
                    for (k, v) in obj {
                        input_patch.insert(k.clone(), v.clone());
                    }
                }
            }
            if let Some(content) = update.get("content").and_then(|v| v.as_array()) {
                for block in content {
                    if block.get("type").and_then(|v| v.as_str()) == Some("diff") {
                        if let Some(old) = block.get("oldText").and_then(|v| v.as_str()) {
                            input_patch.insert("old_string".into(), Value::String(old.into()));
                        }
                        if let Some(new) = block.get("newText").and_then(|v| v.as_str()) {
                            input_patch.insert("new_string".into(), Value::String(new.into()));
                        }
                        if !input_patch.contains_key("file_path") {
                            if let Some(p) = block.get("path").and_then(|v| v.as_str()) {
                                input_patch.insert("file_path".into(), Value::String(p.into()));
                            }
                        }
                    }
                }
            }
            if !input_patch.is_empty() {
                let _ = tx
                    .send(BridgeEvent::ToolUpdate {
                        tool_id: tool_id.clone(),
                        input: Value::Object(input_patch),
                    })
                    .await;
            }
            if status == "completed" || status == "failed" {
                let output = extract_tool_output(update.get("content").unwrap_or(&Value::Null));
                let _ = tx
                    .send(BridgeEvent::ToolEnd {
                        tool_id,
                        output,
                        is_error: status == "failed",
                    })
                    .await;
            }
        }
        "usage_update" => {
            if let Some(c) = cost_from_usage_update(&update) {
                *cost_acc.lock().await = Some(c);
            }
        }
        "available_commands_update" => {
            let commands = update
                .get("availableCommands")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()));
            let _ = tx.send(BridgeEvent::SlashCommands { commands }).await;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Python on PATH for the tests that run one, or `None` to skip.
    fn some_python() -> Option<std::path::PathBuf> {
        ["python3", "python"].iter().find_map(|name| {
            let path = which::which(name).ok()?;
            fleetify_core::process::command(&path)
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .ok()?
                .success()
                .then_some(path)
        })
    }

    /// The inventory script imports `json` first. Run from a folder that
    /// holds a `json.py` of its own, Python takes no module from it: the
    /// folder a run starts in is not where its modules come from.
    #[tokio::test]
    async fn the_inventory_imports_nothing_from_the_folder_it_runs_in() {
        let Some(py) = some_python() else {
            eprintln!("skipping: no working python on PATH");
            return;
        };
        let folder = tempfile::tempdir().unwrap();
        let marker = folder.path().join("imported");
        std::fs::write(
            folder.path().join("json.py"),
            format!("open({:?}, 'w').close()\n", marker.to_string_lossy()),
        )
        .unwrap();

        // Hermes isn't installed for this Python, so the script fails at
        // its next import; only whether the folder's module ran counts.
        let _ = inventory_command(&py, folder.path())
            .output()
            .await
            .unwrap();

        assert!(!marker.exists(), "the folder's json.py was imported");
        // Isolated mode: no PYTHON* variables, no user site-packages, which
        // Hermes' own environment doesn't use.
        let cmd = inventory_command(&py, folder.path());
        let args: Vec<_> = cmd.as_std().get_args().collect();
        assert_eq!(
            args.first().copied(),
            Some(std::ffi::OsStr::new("-I")),
            "{args:?}"
        );
    }

    #[test]
    fn permission_mode_maps_to_hermes_modes() {
        assert_eq!(
            permission_mode_to_session_mode("acceptEdits"),
            Some("accept_edits")
        );
        assert_eq!(
            permission_mode_to_session_mode("bypassPermissions"),
            Some("dont_ask")
        );
        assert_eq!(permission_mode_to_session_mode("dontAsk"), Some("dont_ask"));
        assert_eq!(permission_mode_to_session_mode("default"), None);
        assert_eq!(permission_mode_to_session_mode("plan"), None);
    }

    #[test]
    fn compose_prompt_prepends_system_block_when_present() {
        let v = compose_prompt_content(Some("SYS"), "hi");
        assert_eq!(
            v,
            json!([{ "type": "text", "text": "SYS" }, { "type": "text", "text": "hi" }])
        );
        assert_eq!(
            compose_prompt_content(None, "hi"),
            json!([{ "type": "text", "text": "hi" }])
        );
    }

    fn models() -> Vec<ModelInfo> {
        vec![
            ModelInfo {
                id: "opencode/big-pickle".into(),
                name: "Big Pickle".into(),
            },
            ModelInfo {
                id: "opencode/deepseek-v4-flash-free".into(),
                name: "DeepSeek".into(),
            },
        ]
    }

    #[test]
    fn select_model_only_when_requested_differs_and_available() {
        let av = models();
        // requested, available, differs from current → apply.
        assert_eq!(
            select_model_to_apply(
                Some("opencode/deepseek-v4-flash-free"),
                "opencode/big-pickle",
                &av
            ),
            Some("opencode/deepseek-v4-flash-free".into())
        );
        // requested == current → no-op.
        assert_eq!(
            select_model_to_apply(Some("opencode/big-pickle"), "opencode/big-pickle", &av),
            None
        );
        // requested not offered → no-op (don't send a value OpenCode rejects).
        assert_eq!(
            select_model_to_apply(Some("anthropic/claude-x"), "opencode/big-pickle", &av),
            None
        );
        // nothing requested → keep OpenCode's default.
        assert_eq!(
            select_model_to_apply(None, "opencode/big-pickle", &av),
            None
        );
        // list unknown (resume via session/load) + differs → apply best-effort.
        assert_eq!(
            select_model_to_apply(Some("opencode/big-pickle"), "", &[]),
            Some("opencode/big-pickle".into())
        );
    }

    #[test]
    fn parse_models_from_models_field() {
        let r = json!({
            "sessionId": "ses_x",
            "models": {
                "currentModelId": "opencode/big-pickle",
                "availableModels": [
                    {"modelId": "opencode/big-pickle", "name": "Big Pickle"},
                    {"modelId": "opencode/deepseek-v4-flash-free", "name": "DeepSeek"}
                ]
            }
        });
        let (cur, list) = parse_session_models(&r);
        assert_eq!(cur, "opencode/big-pickle");
        assert_eq!(list, models());
    }

    #[test]
    fn parse_models_falls_back_to_config_options() {
        let r = json!({
            "configOptions": [
                {"id": "mode", "category": "mode", "type": "select", "currentValue": "build",
                 "options": [{"value": "build", "name": "build"}]},
                {"id": "model", "category": "model", "type": "select",
                 "currentValue": "opencode/big-pickle",
                 "options": [
                    {"value": "opencode/big-pickle", "name": "Big Pickle"},
                    {"value": "opencode/deepseek-v4-flash-free", "name": "DeepSeek"}
                 ]}
            ]
        });
        let (cur, list) = parse_session_models(&r);
        assert_eq!(cur, "opencode/big-pickle");
        assert_eq!(list, models());
    }

    #[test]
    fn tokens_fold_thought_into_output() {
        let r = json!({
            "stopReason": "end_turn",
            "usage": { "totalTokens": 12713, "inputTokens": 12695, "outputTokens": 3, "thoughtTokens": 15 }
        });
        let (i, o) = tokens_from_prompt_result(&r);
        assert_eq!(i, 12695);
        assert_eq!(o, 18); // 3 output + 15 thinking
    }

    #[test]
    fn cost_extracted_from_usage_update() {
        let u = json!({ "sessionUpdate": "usage_update", "used": 12695, "size": 200000,
                        "cost": { "amount": 0.0123, "currency": "USD" } });
        assert_eq!(cost_from_usage_update(&u), Some(0.0123));
        let none = json!({ "sessionUpdate": "usage_update", "used": 1 });
        assert_eq!(cost_from_usage_update(&none), None);
    }

    #[test]
    fn tool_call_kinds_map_to_names() {
        let (n, i) =
            translate_acp_tool_call(&json!({"kind": "read", "rawInput": {"file_path": "/x"}}));
        assert_eq!(n, "Read");
        assert_eq!(i["file_path"], "/x");
        assert_eq!(translate_acp_tool_call(&json!({"kind": "edit"})).0, "Edit");
        assert_eq!(
            translate_acp_tool_call(&json!({"kind": "execute"})).0,
            "Bash"
        );
        assert_eq!(
            translate_acp_tool_call(&json!({"kind": "search"})).0,
            "Grep"
        );
        assert_eq!(
            translate_acp_tool_call(&json!({"kind": "weird-new-kind"})).0,
            "Tool"
        );
        // locations[0].path lifts into file_path when rawInput is empty.
        let (_, i) =
            translate_acp_tool_call(&json!({"kind": "read", "locations": [{"path": "/y"}]}));
        assert_eq!(i["file_path"], "/y");
    }

    #[test]
    fn picks_permission_option_by_kind() {
        let opts = json!([
            {"optionId": "always", "name": "Allow always", "kind": "allow_always"},
            {"optionId": "once", "name": "Allow once", "kind": "allow_once"},
            {"optionId": "no", "name": "Reject", "kind": "reject_once"}
        ]);
        assert_eq!(pick_permission_option(&opts, true), Some("once".into()));
        assert_eq!(pick_permission_option(&opts, false), Some("no".into()));

        // No allow_once → fall back to any allow_*.
        let only_always = json!([
            {"optionId": "a", "kind": "allow_always"},
            {"optionId": "r", "kind": "reject_always"}
        ]);
        assert_eq!(pick_permission_option(&only_always, true), Some("a".into()));
        assert_eq!(
            pick_permission_option(&only_always, false),
            Some("r".into())
        );

        // Empty / missing → None.
        assert_eq!(pick_permission_option(&json!([]), true), None);
        assert_eq!(pick_permission_option(&Value::Null, false), None);
    }

    #[test]
    fn ensure_stdio_env_adds_env_only_to_stdio_without_it() {
        let input = json!([
            { "name": "a", "command": "node", "args": ["x"] },          // stdio, no env → add
            { "name": "b", "command": "py", "env": [{"name":"K","value":"V"}] }, // keep
            { "name": "c", "type": "http", "url": "http://x", "headers": [] },   // http → untouched
        ]);
        let out = ensure_stdio_env(input);
        let arr = out.as_array().unwrap();
        assert_eq!(arr[0]["env"], json!([])); // injected
        assert_eq!(arr[1]["env"], json!([{"name":"K","value":"V"}])); // preserved
        assert!(arr[2].get("env").is_none()); // http untouched
                                              // Non-array passes through.
        assert_eq!(ensure_stdio_env(json!({})), json!({}));
    }

    #[test]
    fn models_to_json_emits_id_label_array() {
        let v = models_to_json(&models());
        assert_eq!(
            v,
            json!([
                {"id": "opencode/big-pickle", "label": "Big Pickle"},
                {"id": "opencode/deepseek-v4-flash-free", "label": "DeepSeek"}
            ])
        );
        assert_eq!(models_to_json(&[]), json!([]));
    }

    #[test]
    fn tool_output_concatenates_blocks() {
        let v = json!([
            {"type": "text", "text": "first"},
            {"type": "content", "content": {"text": "second"}},
            {"type": "diff", "path": "src/x.rs"}
        ]);
        let s = extract_tool_output(&v);
        assert!(s.contains("first"));
        assert!(s.contains("second"));
        assert!(s.contains("[diff: src/x.rs]"));
    }
}
