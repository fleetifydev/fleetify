//! GitHub Copilot CLI bridge. Spawns `copilot --acp --stdio` and drives
//! the shared `AcpClient`. Mirrors `bridges/gemini.rs` (also ACP-based).
//!
//! Auth model: `AuthSpec::None`. The Copilot CLI manages its own OAuth
//! token in the OS keychain (service name `copilot-cli`) — Fleetify
//! never sees or stores it. Auth indicators in the catalog surface
//! "Login required" when the user hasn't run `copilot login` yet.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use fleetify_core::process::tokio_command;
use serde_json::Value;
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

use super::acp::AcpClient;
use super::mcp::ensure_stdio_env;
use super::BridgeEvent;
use crate::providers::cli_auth::resolve_copilot_bin;
use crate::services::cli_sessions::spawned::SpawnedPid;

const INIT_TIMEOUT_SECS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopilotPermArgs {
    AllowAll,
    AcceptEdits,
    Ask,
}

fn map_for_copilot(mode: &str) -> CopilotPermArgs {
    match mode {
        "bypassPermissions" | "dontAsk" => CopilotPermArgs::AllowAll,
        // Native Copilot "autopilot" is the autonomous tier → AllowAll.
        "autopilot" => CopilotPermArgs::AllowAll,
        "acceptEdits" => CopilotPermArgs::AcceptEdits,
        // Native Copilot "ask" is the interactive tier → Ask.
        "ask" => CopilotPermArgs::Ask,
        // TODO(phase4): copilot plan mode — the Copilot CLI has no --plan
        // permission flag; "plan" falls through to Ask (safe default) until a
        // native mechanism is discovered.
        _ => CopilotPermArgs::Ask,
    }
}

/// Translate an ACP `session/update` notification payload into a
/// Fleetify `BridgeEvent`. Returns `None` when the update kind doesn't
/// produce a renderer-visible event (e.g., `plan` items we choose to
/// suppress; status-only updates).
///
/// ACP shape:
/// ```json
/// { "sessionId": "...", "update": { "sessionUpdate": "<kind>", ... } }
/// ```
fn translate_session_update(notif: &Value) -> Option<BridgeEvent> {
    let update = notif.get("update")?;
    let kind = update.get("sessionUpdate")?.as_str()?;

    match kind {
        "agent_message_chunk" => {
            let text = update
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(|t| t.as_str())?
                .to_string();
            Some(BridgeEvent::MessageDelta { text })
        }
        "agent_thought_chunk" => {
            let text = update
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(|t| t.as_str())?
                .to_string();
            Some(BridgeEvent::Thinking { text })
        }
        "tool_call" => {
            // `tool_call` is overloaded by ACP: it can be the initial
            // start event (no status / status=pending) OR the terminal
            // completed/failed event (status set). Disambiguate via `status`.
            let tool_id = update.get("toolCallId")?.as_str()?.to_string();
            let status = update.get("status").and_then(|s| s.as_str());
            if status == Some("completed") || status == Some("failed") {
                let is_error = status == Some("failed");
                let output = extract_tool_output(update.get("content"));
                Some(BridgeEvent::ToolEnd {
                    tool_id,
                    output,
                    is_error,
                })
            } else {
                let name = update
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let input = update.get("rawInput").cloned().unwrap_or(Value::Null);
                Some(BridgeEvent::ToolStart {
                    tool_id,
                    name,
                    input,
                })
            }
        }
        "tool_call_update" => {
            let tool_id = update.get("toolCallId")?.as_str()?.to_string();
            let input = update.get("rawInput").cloned().unwrap_or(Value::Null);
            Some(BridgeEvent::ToolUpdate { tool_id, input })
        }
        "available_commands_update" => {
            // Copilot CLI advertises its native slash commands over ACP
            // (verified live: ~33 — compact / plan / review / model / research /
            // skills / security-review / …). Surface them like OpenCode/Grok/
            // Hermes do, so the composer's slash menu offers the live,
            // provider-native set instead of dropping it.
            let commands = update
                .get("availableCommands")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()));
            Some(BridgeEvent::SlashCommands { commands })
        }
        _ => None,
    }
}

fn extract_tool_output(content: Option<&Value>) -> String {
    let Some(arr) = content.and_then(|c| c.as_array()) else {
        return String::new();
    };
    arr.iter()
        .filter_map(|entry| {
            entry
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(|t| t.as_str())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// One selectable Copilot model: `(modelId, displayName)`. Includes the native
/// `auto` ("Let Copilot pick the best model").
type CopilotModel = (String, String);

/// Discover the user's available Copilot models WITHOUT starting a chat turn:
/// spawn `copilot --acp --stdio`, run the ACP handshake, open a throwaway
/// session, read its plan-specific `models.availableModels`, then shut down.
/// Used by the `/agents/{id}/models` discovery endpoint to populate the model
/// picker. Requires `copilot login`; on any error the caller falls back to the
/// static catalog list.
pub async fn list_models(project_path: &str) -> Result<Vec<CopilotModel>> {
    let bin = resolve_copilot_bin().ok_or_else(|| anyhow!("copilot CLI not found"))?;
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

    // npm ships a `.cmd` shim on Windows. It too is spawned as itself: Rust
    // runs it through cmd.exe with the escaping a batch file needs, which a
    // hand-built `cmd /C` skipped (`spawn::argv_for`).
    let mut cmd = tokio_command(&bin);
    cmd.arg("--acp")
        .arg("--stdio")
        .arg(format!("--add-dir={}", cwd))
        .arg("--log-level=warning")
        .current_dir(&cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    lead_a_group(&mut cmd);

    let mut proc =
        super::acp::spawn_agent(&mut cmd).map_err(|e| anyhow!("copilot CLI not found ({e})"))?;
    // Copilot marks the probe's session as one it holds: the sessions
    // listing leaves it out by this process (`cli_sessions::copilot`).
    let _own_process = SpawnedPid::register(proc.id());
    let stdin = proc.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = proc.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    if let Some(stderr) = proc.stderr.take() {
        super::stderr_tail::drain_lines(stderr, |_| {});
    }

    let client = Arc::new(AcpClient::new());
    client.attach(stdout, stdin).await?;
    let caps = serde_json::json!({ "fs": { "readTextFile": false, "writeTextFile": false } });
    // Hang up whatever Copilot answers (signed out, it refuses the session),
    // then end its process tree: the npm install runs it through a `.cmd`
    // shim on Windows (see `end_process_tree`).
    let result = client
        .probe_session(
            caps,
            &cwd,
            std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        )
        .await;
    super::end_process_tree(&mut proc).await;
    Ok(parse_copilot_models(&result?))
}

/// Extract `(modelId, name)` pairs from a Copilot ACP `session/new` result.
/// Prefers the dedicated `models.availableModels` field; falls back to the
/// `configOptions` entry whose `id == "model"`. Empty when neither is present.
fn parse_copilot_models(result: &Value) -> Vec<CopilotModel> {
    if let Some(arr) = result
        .get("models")
        .and_then(|m| m.get("availableModels"))
        .and_then(|v| v.as_array())
    {
        let list: Vec<CopilotModel> = arr
            .iter()
            .filter_map(|m| {
                let id = m.get("modelId").and_then(|v| v.as_str())?;
                let name = m.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                Some((id.to_string(), name.to_string()))
            })
            .collect();
        if !list.is_empty() {
            return list;
        }
    }
    if let Some(opts) = result.get("configOptions").and_then(|v| v.as_array()) {
        for opt in opts {
            if opt.get("id").and_then(|v| v.as_str()) == Some("model") {
                if let Some(arr) = opt.get("options").and_then(|v| v.as_array()) {
                    return arr
                        .iter()
                        .filter_map(|m| {
                            let id = m.get("value").and_then(|v| v.as_str())?;
                            let name = m.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                            Some((id.to_string(), name.to_string()))
                        })
                        .collect();
                }
            }
        }
    }
    Vec::new()
}

/// Serialize discovered Copilot models into the `[{id,label}]` array shape the
/// renderer's `available_models_update` handler expects (mirror of
/// `acp::forks::models_to_json`). `CopilotModel` is `(modelId, name)`.
fn copilot_models_to_json(models: &[CopilotModel]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|(id, name)| serde_json::json!({ "id": id, "label": name }))
            .collect(),
    )
}

/// Start `cmd`'s process in a process group of its own, for
/// `end_process_tree` to end with what it starts: npm's `copilot` runs the
/// program as its child. Windows keeps track of what a process started.
fn lead_a_group(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(not(unix))]
    let _ = cmd;
}

/// The `copilot` a turn runs on.
struct Running {
    proc: Child,
    /// `proc` registered as Fleetify's own while it is kept, so the sessions
    /// listing never takes this session for one open in a terminal
    /// (`cli_sessions::copilot`).
    _own_process: SpawnedPid,
}

pub struct GitHubCopilotBridge {
    pub session_id: String,
    pub project_path: String,
    pub permission_mode: String,
    pub model_name: Option<String>,
    pub effort_level: Option<String>,
    /// Optional MCP config (Fleetify-side shape: `{"mcpServers": {name: {...}}}`).
    pub mcp_config: Option<Value>,
    /// Per-tool allow/deny overlay from `session.tool_overrides`. Keys and
    /// values are lowercased. Empty (the default) means no overrides apply.
    /// For Copilot, `allow` entries emit extra `--allow-tool=<name>` flags at
    /// spawn; `deny` entries cannot be expressed as a spawn flag (Copilot has
    /// no `--deny-tool`) and are silently withheld from `--allow-tool`.
    pub tool_overrides: std::collections::HashMap<String, String>,
    /// The servers attached to the session: what a turn on a server gets,
    /// through the tunnel, and what needs a Copilot that takes http MCP.
    /// The factories set it beside `mcp_config`, which also carries them.
    pub servers: Vec<crate::services::mcp_dispatch::ServerEntry>,

    pub(crate) acp_session_id: Arc<Mutex<Option<String>>>,
    aborted: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Running>>>,
}

impl GitHubCopilotBridge {
    pub fn new(
        session_id: impl Into<String>,
        project_path: impl Into<String>,
        permission_mode: impl Into<String>,
        model_name: Option<String>,
        effort_level: Option<String>,
        mcp_config: Option<Value>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            project_path: project_path.into(),
            permission_mode: permission_mode.into(),
            model_name,
            effort_level,
            mcp_config,
            tool_overrides: std::collections::HashMap::new(),
            servers: Vec::new(),
            acp_session_id: Arc::new(Mutex::new(None)),
            aborted: Arc::new(AtomicBool::new(false)),
            child: Arc::new(Mutex::new(None)),
        }
    }

    /// Build the `copilot --acp --stdio …` argv tail. Pure — no I/O, no
    /// spawn, and no host binary resolution, so the same list feeds a host
    /// spawn and a `docker exec` one.
    ///
    /// `agent_cwd` is the directory copilot should treat as its workspace, in
    /// **its own** filesystem: the host path on the host, the container's path
    /// inside one. It rides `--add-dir`, so passing the host path to a
    /// container would add a directory that does not exist there.
    pub(crate) fn build_args(&self, agent_cwd: &str) -> Vec<String> {
        let mut args: Vec<String> = vec!["--acp".to_string(), "--stdio".to_string()];

        match map_for_copilot(&self.permission_mode) {
            CopilotPermArgs::AllowAll => args.push("--allow-all-tools".to_string()),
            CopilotPermArgs::AcceptEdits => {
                args.push("--allow-tool=write".to_string());
                args.push("--allow-tool=edit".to_string());
            }
            CopilotPermArgs::Ask => {}
        }

        // Apply per-tool overrides: emit `--allow-tool=<name>` for each
        // `allow` entry. Copilot has no `--deny-tool` flag, so `deny` entries
        // simply withhold the allow (tool stays at Copilot's default ask/deny).
        for (tool, decision) in &self.tool_overrides {
            if decision == "allow" {
                args.push(format!("--allow-tool={}", tool));
            }
        }

        args.push(format!("--add-dir={}", agent_cwd));

        if let Some(m) = &self.model_name {
            args.push(format!("--model={}", m));
        }
        if let Some(e) = &self.effort_level {
            args.push(format!("--effort={}", e));
        }

        args.push("--no-ask-user".to_string());
        // NOTE: do NOT pass `--no-banner` — the current Copilot CLI (v1.0.56+)
        // has no such flag and exits with "unknown option '--no-banner'",
        // which closes the ACP stream ("ACP initialize failed"). The banner is
        // off by default in this version (only `--banner` enables it), so
        // there's nothing to suppress.
        args.push("--log-level=warning".to_string());

        args
    }

    /// The host working directory this session spawns in, normalized.
    fn host_cwd(&self) -> String {
        let raw = if self.project_path.is_empty() {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".to_string())
        } else {
            self.project_path.clone()
        };
        fleetify_core::strip_verbatim_prefix(std::path::Path::new(&raw))
            .to_string_lossy()
            .into_owned()
    }

    /// Translate Fleetify's MCP config (`{mcpServers: {name: {...}}}`) into
    /// the ACP `session/new.mcpServers` array shape.
    ///
    /// Delegates to the shared [`mcp_dispatch::to_acp_servers`] so the wire
    /// shape is identical to what the gemini/opencode/grok ACP bridges
    /// send: `env`/`headers` objects become `[{name,value}]` arrays, http/sse
    /// entries are typed via their `url`, and the internal `builtin` marker is
    /// stripped. The previous bespoke mapping emitted `env` as a JSON *object*,
    /// which Copilot's ACP `McpServerStdio` schema rejects with `-32602 Invalid
    /// params` ("env: expected array, received object") — that broke every
    /// dispatch to a Copilot agent once #76 began feeding real fleet MCPs
    /// (whose `env` is an object) through here. `ensure_stdio_env` then
    /// backfills the required `env` array on any stdio entry still lacking one.
    fn translate_mcp_config(&self) -> Value {
        let Some(cfg) = self.mcp_config.as_ref() else {
            return Value::Array(Vec::new());
        };
        let Some(servers) = cfg.get("mcpServers").and_then(|m| m.as_object()) else {
            return Value::Array(Vec::new());
        };
        let map: std::collections::BTreeMap<String, Value> = servers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        ensure_stdio_env(crate::services::mcp_dispatch::to_acp_servers(&map))
    }

    /// The `mcpServers` a session/new or session/load sends for a turn:
    /// none in a container, as the other ACP bridges do. The fleet sidecars
    /// resolve to host paths that don't exist inside and their backend URL
    /// points at the container's own loopback, and the container doesn't
    /// get the internal secret or the user's MCP tokens.
    fn session_mcp_servers(&self, in_container: bool) -> Value {
        if in_container {
            tracing::info!(
                target: "fleetify::container",
                session_id = %self.session_id,
                "MCP servers dropped for this container turn"
            );
            return Value::Array(Vec::new());
        }
        self.translate_mcp_config()
    }

    /// Clone-able view used by the spawned send task. Only Arc + small
    /// Copy/Clone fields — no deep clones.
    fn clone_handle(&self) -> GitHubCopilotBridge {
        GitHubCopilotBridge {
            session_id: self.session_id.clone(),
            project_path: self.project_path.clone(),
            permission_mode: self.permission_mode.clone(),
            model_name: self.model_name.clone(),
            effort_level: self.effort_level.clone(),
            mcp_config: self.mcp_config.clone(),
            tool_overrides: self.tool_overrides.clone(),
            servers: self.servers.clone(),
            acp_session_id: self.acp_session_id.clone(),
            aborted: self.aborted.clone(),
            child: self.child.clone(),
        }
    }

    /// Lazily spawn `copilot --acp --stdio`, run the ACP handshake, and
    /// create (or load) the ACP session. Each `send_message` invocation
    /// spawns a fresh subprocess. If a previous turn already established an
    /// ACP session id, `session/load` is used instead of `session/new` to
    /// resume conversational context.
    async fn cold_start(
        &self,
        tx: mpsc::Sender<BridgeEvent>,
        account_env: Vec<(String, String)>,
        mount_credentials: bool,
    ) -> Result<(Arc<AcpClient>, String)> {
        // Where this turn runs: here, in a container (and what must hold
        // before a container turn is worth spawning: copilot installed
        // inside, a credential that reaches it), or on a server (see
        // `bridges::spawn`).
        let place = super::spawn::place(
            &self.session_id,
            &self.project_path,
            "github-copilot",
            mount_credentials,
        )
        .await?;

        let (mut cmd, in_container, agent_cwd) = match &place {
            // On a server: the binary the turn's check found, in the run's
            // folder, with nothing of this machine's account. `--add-dir`
            // names that folder, which is copilot's own there.
            super::spawn::Place::Server { run, program } => (
                super::spawn::server_command(
                    &self.session_id,
                    run,
                    program,
                    &self.build_args(&run.workdir),
                    &[],
                )
                .await?,
                false,
                run.workdir.clone(),
            ),
            super::spawn::Place::Here(super::spawn::SpawnPlan {
                target,
                in_container,
                preflight,
            }) => {
                let cwd = self.host_cwd();
                // `--add-dir` names a directory in copilot's OWN filesystem,
                // so it follows the boundary rather than the host.
                let agent_cwd = crate::services::container::spawn::agent_workdir(target, &cwd);
                let mut args = self.build_args(&agent_cwd);
                // The flags a container turn needs (empty on the host).
                args.extend(preflight.args.iter().cloned());
                let bin = resolve_copilot_bin().unwrap_or_else(|| "copilot".to_string());

                // Multi-account isolation (no-op for the System account). On
                // Windows Copilot reads %APPDATA%/%LOCALAPPDATA%, relocated by
                // `account_env` — host paths, so they stop at the container
                // boundary.
                let mut envs: Vec<(String, String)> = if *in_container {
                    Vec::new()
                } else {
                    account_env.clone()
                };
                // Credentials that crossed the container boundary. Empty on
                // the host.
                envs.extend(preflight.envs.iter().cloned());

                let cmd = crate::services::container::spawn::command(
                    &crate::services::container::spawn::SpawnRequest {
                        target,
                        provider_id: "github-copilot",
                        host_program: &bin,
                        args: &args,
                        envs: &envs,
                        cwd: &cwd,
                        pipe_stdin: true,
                    },
                )?;
                (cmd, *in_container, agent_cwd)
            }
        };

        let on_server = place.server().is_some();
        lead_a_group(&mut cmd);
        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            if on_server {
                anyhow!("Couldn't start GitHub Copilot CLI on the server ({e}).")
            } else {
                anyhow!(
                    "GitHub Copilot CLI (`copilot`) not found ({e}). Install with \
                     `npm install -g @github/copilot`, then run `copilot login`. \
                     If it's already installed, make sure its bin dir is on PATH \
                     (npm global bin / Homebrew / ~/.local/bin)."
                )
            }
        })?;
        let own_process = SpawnedPid::register(proc.id());

        let stdin = proc.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = proc.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;

        // Drain stderr to prevent pipe back-pressure; surface lines via tracing.
        if let Some(stderr) = proc.stderr.take() {
            super::stderr_tail::drain_lines(stderr, |line| {
                tracing::warn!(target: "copilot_cli", "{line}");
            });
        }

        *self.child.lock().await = Some(Running {
            proc,
            _own_process: own_process,
        });

        // Construct AcpClient (no-arg), then attach the stdio pipes.
        // Mirrors Gemini's `AcpClient::new()` + `client.attach(stdout, stdin)`.
        let acp = Arc::new(AcpClient::new());
        acp.attach(stdout, stdin).await?;

        // Wire the session_update notification handler so that ACP
        // session/update notifications are translated into BridgeEvents
        // and forwarded to the caller's channel. This mirrors Gemini's
        // `client.on_session_update(Arc::new(move |params| { ... }))` call
        // inside send_message.
        let update_tx = tx.clone();
        let aborted_for_handler = self.aborted.clone();
        acp.on_session_update(Arc::new(move |params: Value| {
            let tx = update_tx.clone();
            let aborted = aborted_for_handler.clone();
            Box::pin(async move {
                if aborted.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(ev) = translate_session_update(&params) {
                    let _ = tx.send(ev).await;
                }
            })
        }))
        .await;

        // A read-only server: whatever isn't a read is turned down.
        if place.read_only() {
            acp.deny_writes().await;
        }

        // ACP handshake: initialize. No client file system on a server,
        // whose files aren't here (the agent uses its own tools there).
        let init = tokio::time::timeout(
            Duration::from_secs(INIT_TIMEOUT_SECS),
            acp.initialize(super::acp::fs_capabilities(
                place.fs_root(&self.project_path),
            )),
        )
        .await
        .map_err(|_| anyhow!("ACP initialize timed out after {INIT_TIMEOUT_SECS}s"))?
        .map_err(|e| anyhow!("ACP initialize failed: {e}"))?;

        // Session: new on first turn, load on subsequent. The session/new
        // result carries Copilot's live model catalog (`models.availableModels`),
        // which we forward to the picker; session/load returns no model block, so
        // a resumed turn re-derives the list from the set_config_option response
        // below.
        // The cwd copilot is TOLD about, which is not the one docker got.
        // session/new and session/load name the directory a second time over
        // the protocol; the host path does not exist on copilot's side.
        let cwd = agent_cwd;
        let existing = self.acp_session_id.lock().await.clone();
        // The attached servers' entries go only to a Copilot that advertises
        // http MCP in `initialize`; with servers attached and none, the turn
        // fails saying so. On a server: only the attached servers, through
        // the tunnel.
        let mcp_caps = crate::services::mcp_dispatch::acp_mcp_caps(&init);
        super::mcp::require_http_mcp("GitHub Copilot CLI", !self.servers.is_empty(), &mcp_caps)?;
        let mcp = crate::services::mcp_dispatch::acp_server_entries_for(
            &mcp_caps,
            match place.server() {
                Some(run) => super::mcp::server_acp_servers(&self.servers, run),
                None => self.session_mcp_servers(in_container),
            },
        );
        let mut session_models: Vec<CopilotModel> = Vec::new();
        let mut current_model = self.model_name.clone().unwrap_or_default();
        let session_id = match existing {
            None => {
                // Use the raw call (not the `session_new` helper) so we can read
                // the `models` block and surface it to the renderer's picker.
                let result = acp
                    .call(
                        "session/new",
                        serde_json::json!({ "cwd": cwd, "mcpServers": mcp }),
                    )
                    .await
                    .map_err(|e| anyhow!("session/new failed: {e}"))?;
                session_models = parse_copilot_models(&result);
                if current_model.is_empty() {
                    if let Some(c) = result
                        .get("models")
                        .and_then(|m| m.get("currentModelId"))
                        .and_then(|v| v.as_str())
                    {
                        current_model = c.to_string();
                    }
                }
                let id = result
                    .get("sessionId")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow!("session/new: missing sessionId"))?
                    .to_string();
                *self.acp_session_id.lock().await = Some(id.clone());
                id
            }
            Some(id) => {
                acp.session_load(&id, &cwd, mcp)
                    .await
                    .map_err(|e| anyhow!("session/load failed: {e}"))?;
                id
            }
        };

        // Apply the picked model to the session. `--model` at spawn only takes
        // effect on a FRESH session/new; a resumed session/load keeps its
        // previous model, so the picked model wouldn't stick (the session would
        // stay on whatever it was first created with). Set it explicitly each
        // turn via set_config_option (configId "model"). Best-effort: an invalid
        // id just leaves the current model — never fail the turn over it. The
        // response echoes the updated `configOptions[model].options`, which
        // re-populates the model list for a resumed turn (session/load gave none).
        if let Some(model) = self.model_name.as_deref().filter(|m| !m.is_empty()) {
            if let Ok(resp) = acp
                .call(
                    "session/set_config_option",
                    serde_json::json!({
                        "sessionId": session_id,
                        "configId": "model",
                        "value": model,
                    }),
                )
                .await
            {
                let updated = parse_copilot_models(&resp);
                if !updated.is_empty() {
                    session_models = updated;
                }
            }
        }

        // Emit Init event so the renderer sees a session id.
        let _ = tx
            .send(BridgeEvent::Init {
                session_id: self.session_id.clone(),
                claude_session_id: Some(session_id.clone()),
                model: self.model_name.clone().unwrap_or_default(),
                tools_count: 0,
            })
            .await;

        // Surface Copilot's live model list so the composer picker renders the
        // real per-plan models (Auto / GPT-5 mini / Claude Haiku 4.5 / …) instead
        // of the static catalog, and round-trips a model switch. Skip when empty
        // (a resumed turn with no model pick) — the renderer keeps whatever the
        // first turn already cached for the session.
        if !session_models.is_empty() {
            let _ = tx
                .send(BridgeEvent::AvailableModels {
                    models: copilot_models_to_json(&session_models),
                    current: current_model,
                })
                .await;
        }

        Ok((acp, session_id))
    }

    pub async fn send_message(
        &self,
        msg: &str,
        ctx: super::BridgeContext,
    ) -> Result<mpsc::Receiver<BridgeEvent>> {
        // model_override already applied at construction time; we still need
        // the account HOME override for multi-account isolation.
        let account_env = ctx.account_env.clone();
        let mount_credentials = ctx.container_mount_credentials;
        let (tx, rx) = mpsc::channel::<BridgeEvent>(256);

        let bridge_self = self.clone_handle();
        let bridge_tx = tx.clone();
        let aborted = self.aborted.clone();
        let user_msg = msg.to_string();

        tokio::spawn(async move {
            if aborted.load(Ordering::SeqCst) {
                return;
            }
            let (acp, session_id) = match bridge_self
                .cold_start(bridge_tx.clone(), account_env, mount_credentials)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    let err = e.to_string();
                    let _ = bridge_tx
                        .send(BridgeEvent::sign_in_or_error(
                            "github-copilot",
                            &err,
                            err.clone(),
                        ))
                        .await;
                    let _ = bridge_tx
                        .send(BridgeEvent::Status {
                            status: "done".into(),
                        })
                        .await;
                    return;
                }
            };

            let _ = bridge_tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;

            let prompt = serde_json::json!([{ "type": "text", "text": user_msg }]);
            match acp.session_prompt(&session_id, prompt).await {
                Ok(_) => {
                    let _ = bridge_tx
                        .send(BridgeEvent::Status {
                            status: "done".into(),
                        })
                        .await;
                }
                Err(e) => {
                    let err = e.to_string();
                    let _ = bridge_tx
                        .send(BridgeEvent::sign_in_or_error(
                            "github-copilot",
                            &err,
                            err.clone(),
                        ))
                        .await;
                    let _ = bridge_tx
                        .send(BridgeEvent::Status {
                            status: "done".into(),
                        })
                        .await;
                }
            }
        });

        Ok(rx)
    }

    pub async fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        let running = self.child.lock().await.take();
        let Some(mut running) = running else {
            return;
        };
        if matches!(running.proc.try_wait(), Ok(Some(_))) {
            return;
        }
        // The program that holds the session's lock ends with the launcher,
        // and the launcher stays registered until it has ended.
        if super::end_process_tree(&mut running.proc).await {
            return;
        }
        // It may run on. While its launcher does too, and is registered, the
        // sessions listing can tell that it is Fleetify's.
        tracing::warn!("could not end a Copilot turn's processes");
        self.child.lock().await.get_or_insert(running);
    }
}

#[cfg(test)]
mod tests;
