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
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::{mpsc, Mutex};

use super::acp::AcpClient;
use super::BridgeEvent;

const INIT_TIMEOUT_SECS: u64 = 30;

/// Resolve the standalone GitHub Copilot CLI binary (`copilot`, installed via
/// `npm install -g @github/copilot`). Tries PATH first — the `which` crate
/// honours Windows PATHEXT, so it finds the `.cmd`/`.ps1` shims npm writes —
/// then the common install dirs a GUI-launched process's minimal PATH
/// frequently misses (npm global bin, Homebrew, `~/.local/bin`, and the winget
/// shim dir). Returns an absolute path, or `None` when not installed. Shared by
/// the bridge spawn and `routers::providers` scan detection so they agree
/// (mirrors `cursor::resolve_cursor_bin`).
pub fn resolve_copilot_bin() -> Option<String> {
    // 1. PATH (PATHEXT-aware on Windows via the `which` crate).
    if let Ok(p) = which::which("copilot") {
        return Some(p.to_string_lossy().into_owned());
    }
    // 2. Off-PATH install locations a GUI process's minimal PATH often lacks.
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            let npm = std::path::Path::new(&appdata).join("npm");
            for f in ["copilot.cmd", "copilot.ps1", "copilot.exe", "copilot"] {
                candidates.push(npm.join(f));
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let winget = std::path::Path::new(&local)
                .join("Microsoft")
                .join("WinGet");
            // winget's shim dir (present only when it links the package).
            candidates.push(winget.join("Links").join("copilot.exe"));
            // `winget install GitHub.Copilot` drops the real exe under
            // WinGet\Packages\GitHub.Copilot_<hash>\copilot.exe and does NOT
            // always create a Links shim (verified on a live install), so scan
            // the package dir directly. The `<hash>` suffix varies, hence the
            // prefix match + a one-level descent (winget sometimes nests by
            // version).
            if let Ok(entries) = std::fs::read_dir(winget.join("Packages")) {
                for entry in entries.flatten() {
                    if !entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("GitHub.Copilot")
                    {
                        continue;
                    }
                    let dir = entry.path();
                    candidates.push(dir.join("copilot.exe"));
                    if let Ok(sub) = std::fs::read_dir(&dir) {
                        for s in sub.flatten() {
                            candidates.push(s.path().join("copilot.exe"));
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        for base in ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"] {
            candidates.push(std::path::Path::new(base).join("copilot"));
        }
        if let Ok(home) = std::env::var("HOME") {
            let h = std::path::Path::new(&home);
            candidates.push(h.join(".local").join("bin").join("copilot"));
            candidates.push(h.join(".npm-global").join("bin").join("copilot"));
            candidates.push(h.join("node_modules").join(".bin").join("copilot"));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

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
            // Hermes/Cursor do, so the composer's slash menu offers the live,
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

    // npm ships a `.cmd` shim on Windows; run it via `cmd /C`. winget's `.exe`
    // and Unix binaries spawn directly.
    let mut cmd = if cfg!(windows) && bin.to_ascii_lowercase().ends_with(".cmd") {
        let mut c = tokio_command("cmd");
        c.arg("/C").arg(&bin);
        c
    } else {
        tokio_command(&bin)
    };
    cmd.arg("--acp")
        .arg("--stdio")
        .arg(format!("--add-dir={}", cwd))
        .arg("--log-level=warning")
        .current_dir(&cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let mut proc =
        super::acp::spawn_agent(&mut cmd).map_err(|e| anyhow!("copilot CLI not found ({e})"))?;
    let stdin = proc.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = proc.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    if let Some(stderr) = proc.stderr.take() {
        tokio::spawn(async move {
            let mut r = BufReader::new(stderr).lines();
            while let Ok(Some(_)) = r.next_line().await {}
        });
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

/// Backfill an empty `env` array on every **stdio** entry (one with a
/// `command`) that lacks it. Copilot's ACP `McpServerStdio` schema makes
/// `env` a REQUIRED array — an entry that omits it (or, before the
/// `to_acp_servers` switch, supplied it as an object) makes the whole
/// `session/new` fail with `-32602 Invalid params`. Mirrors the identical
/// helper in the gemini/opencode/cursor ACP bridges. http/sse entries (no
/// `command`) pass through untouched.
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
/// renderer's `available_models_update` handler expects (mirror of Cursor's
/// `models_to_json`). `CopilotModel` is `(modelId, name)`.
fn copilot_models_to_json(models: &[CopilotModel]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|(id, name)| serde_json::json!({ "id": id, "label": name }))
            .collect(),
    )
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

    pub(crate) acp_session_id: Arc<Mutex<Option<String>>>,
    aborted: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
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
    /// shape is identical to what the gemini/opencode/cursor ACP bridges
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
    ) -> Result<(Arc<AcpClient>, String)> {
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

        let cwd = self.host_cwd();
        // `--add-dir` names a directory in copilot's OWN filesystem, so it
        // follows the boundary rather than the host.
        let agent_cwd = crate::services::container::spawn::agent_workdir(&target, &cwd);
        let args = self.build_args(&agent_cwd);
        let bin = resolve_copilot_bin().unwrap_or_else(|| "copilot".to_string());

        // Multi-account isolation (no-op for the System account). On Windows
        // Copilot reads %APPDATA%/%LOCALAPPDATA%, relocated by `account_env` —
        // host paths, so they stop at the container boundary.
        let envs: Vec<(String, String)> = if in_container {
            Vec::new()
        } else {
            account_env.clone()
        };

        let mut cmd = crate::services::container::spawn::command(
            &crate::services::container::spawn::SpawnRequest {
                target: &target,
                provider_id: "github-copilot",
                host_program: &bin,
                args: &args,
                envs: &envs,
                cwd: &cwd,
                pipe_stdin: true,
            },
        )?;

        let mut proc = super::acp::spawn_agent(&mut cmd).map_err(|e| {
            anyhow!(
                "GitHub Copilot CLI (`copilot`) not found ({e}). Install with \
                 `npm install -g @github/copilot`, then run `copilot login`. \
                 If it's already installed, make sure its bin dir is on PATH \
                 (npm global bin / Homebrew / ~/.local/bin)."
            )
        })?;

        let stdin = proc.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = proc.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;

        // Drain stderr to prevent pipe back-pressure; surface lines via tracing.
        if let Some(stderr) = proc.stderr.take() {
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    tracing::warn!(target: "copilot_cli", "{line}");
                }
            });
        }

        *self.child.lock().await = Some(proc);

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

        // ACP handshake: initialize.
        let init = tokio::time::timeout(
            Duration::from_secs(INIT_TIMEOUT_SECS),
            acp.initialize(serde_json::json!({
                "fs": { "readTextFile": true, "writeTextFile": true }
            })),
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
        // http MCP in `initialize`.
        let mcp = crate::services::mcp_dispatch::acp_server_entries_for(
            &crate::services::mcp_dispatch::acp_mcp_caps(&init),
            self.session_mcp_servers(in_container),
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
        let (tx, rx) = mpsc::channel::<BridgeEvent>(256);

        let bridge_self = self.clone_handle();
        let bridge_tx = tx.clone();
        let aborted = self.aborted.clone();
        let user_msg = msg.to_string();

        tokio::spawn(async move {
            if aborted.load(Ordering::SeqCst) {
                return;
            }
            let (acp, session_id) =
                match bridge_self.cold_start(bridge_tx.clone(), account_env).await {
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
        if let Some(mut child) = self.child.lock().await.take() {
            let _ = child.kill().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_for_copilot_bypass_permissions_returns_allow_all() {
        assert_eq!(
            map_for_copilot("bypassPermissions"),
            CopilotPermArgs::AllowAll
        );
    }
    #[test]
    fn map_for_copilot_dont_ask_returns_allow_all() {
        assert_eq!(map_for_copilot("dontAsk"), CopilotPermArgs::AllowAll);
    }
    #[test]
    fn map_for_copilot_accept_edits_returns_accept_edits() {
        assert_eq!(map_for_copilot("acceptEdits"), CopilotPermArgs::AcceptEdits);
    }
    #[test]
    fn map_for_copilot_default_returns_ask() {
        assert_eq!(map_for_copilot("default"), CopilotPermArgs::Ask);
    }
    #[test]
    fn map_for_copilot_unknown_returns_ask() {
        assert_eq!(map_for_copilot("nonsense"), CopilotPermArgs::Ask);
    }

    #[test]
    fn map_for_copilot_native_autopilot_equals_bypass_permissions() {
        // Copilot's native "autopilot" mode is the autonomous tier —
        // same result as bypassPermissions.
        assert_eq!(map_for_copilot("autopilot"), CopilotPermArgs::AllowAll);
        assert_eq!(
            map_for_copilot("autopilot"),
            map_for_copilot("bypassPermissions")
        );
    }

    #[test]
    fn map_for_copilot_native_ask_equals_default() {
        // Copilot's native "ask" mode is the interactive tier — same result
        // as the wildcard default.
        assert_eq!(map_for_copilot("ask"), CopilotPermArgs::Ask);
        assert_eq!(map_for_copilot("ask"), map_for_copilot("default"));
    }

    #[test]
    fn copilot_models_to_json_emits_id_label_array() {
        let models = vec![
            ("auto".to_string(), "Auto".to_string()),
            ("gpt-5-mini".to_string(), "GPT-5 mini".to_string()),
        ];
        assert_eq!(
            copilot_models_to_json(&models),
            serde_json::json!([
                { "id": "auto", "label": "Auto" },
                { "id": "gpt-5-mini", "label": "GPT-5 mini" }
            ])
        );
        assert_eq!(copilot_models_to_json(&[]), serde_json::json!([]));
    }

    #[test]
    fn translate_mcp_config_emits_env_as_array_for_copilot_acp() {
        // Copilot's ACP `McpServerStdio` schema requires `env` to be an
        // array of {name,value}; an object yields `-32602 Invalid params`
        // (verified live against copilot 1.0.57: zod "env: expected array,
        // received object"). This is the dispatch-to-Copilot regression —
        // #76 began feeding real fleet MCPs (env is an object) into the old
        // bespoke translator. The shared `to_acp_servers` emits the right
        // shape (env object → [{name,value}] array, `builtin` stripped).
        let cfg = serde_json::json!({
            "mcpServers": {
                "fleet_memory": {
                    "type": "stdio",
                    "command": "/path/fleet-memory-mcp",
                    "args": [],
                    "env": { "FLEETIFY_SESSION_ID": "sess-1" },
                    "builtin": true
                }
            }
        });
        let b = GitHubCopilotBridge::new("s", "/tmp", "default", None, None, Some(cfg));
        let out = b.translate_mcp_config();
        let arr = out.as_array().expect("mcpServers must be an array");
        assert_eq!(arr.len(), 1);
        let e = &arr[0];
        assert_eq!(e["name"], "fleet_memory");
        assert_eq!(e["command"], "/path/fleet-memory-mcp");
        let env = e["env"]
            .as_array()
            .expect("env MUST be an array of {name,value} — copilot -32602s on an object");
        assert_eq!(env[0]["name"], "FLEETIFY_SESSION_ID");
        assert_eq!(env[0]["value"], "sess-1");
        // Internal `builtin` marker must never reach the ACP wire.
        assert!(e.get("builtin").is_none());
    }

    #[test]
    fn a_container_turn_sends_no_mcp_servers() {
        let cfg = serde_json::json!({
            "mcpServers": {
                "fleet_memory": crate::services::mcp_dispatch::builtin_mcp_config("fleet_memory", "s").unwrap(),
                "notion": { "type": "http", "url": "https://x/mcp", "headers": { "Authorization": "Bearer t" } }
            }
        });
        let b = GitHubCopilotBridge::new("s", "/tmp", "default", None, None, Some(cfg));
        assert_eq!(b.session_mcp_servers(true), serde_json::json!([]));
        assert_eq!(
            b.session_mcp_servers(false).as_array().map(Vec::len),
            Some(2),
            "on the host the servers stay"
        );
    }

    #[test]
    fn translate_mcp_config_none_is_empty_array() {
        let b = GitHubCopilotBridge::new("s", "/tmp", "default", None, None, None);
        assert_eq!(b.translate_mcp_config(), serde_json::json!([]));
    }

    #[test]
    fn ensure_stdio_env_backfills_only_envless_stdio() {
        let input = json!([
            { "name": "a", "command": "node", "args": ["x"] }, // stdio, no env → add []
            { "name": "b", "command": "node", "args": [], "env": [{"name":"K","value":"v"}] }, // keep
            { "name": "c", "type": "http", "url": "http://x", "headers": [] }, // http → untouched
        ]);
        let out = ensure_stdio_env(input);
        let arr = out.as_array().unwrap();
        assert_eq!(arr[0]["env"], json!([])); // injected
        assert_eq!(arr[1]["env"], json!([{"name":"K","value":"v"}])); // preserved
        assert!(arr[2].get("env").is_none()); // http untouched
        assert_eq!(ensure_stdio_env(json!({})), json!({})); // non-array passthrough
    }

    fn dummy_bridge(mode: &str, model: Option<&str>, effort: Option<&str>) -> GitHubCopilotBridge {
        GitHubCopilotBridge::new(
            "s1",
            "/tmp/proj",
            mode,
            model.map(String::from),
            effort.map(String::from),
            None,
        )
    }

    fn cmd_args(b: &GitHubCopilotBridge) -> Vec<String> {
        b.build_args("/tmp/proj")
    }

    #[test]
    fn build_args_default_mode_emits_core_flags() {
        let b = dummy_bridge("default", None, None);
        let args = cmd_args(&b);
        assert!(args.iter().any(|a| a == "--acp"));
        assert!(args.iter().any(|a| a == "--stdio"));
        assert!(args.iter().any(|a| a == "--no-ask-user"));
        // `--no-banner` is NOT a valid flag in the current Copilot CLI — it
        // must not be passed (it closes the ACP stream).
        assert!(!args.iter().any(|a| a == "--no-banner"));
        assert!(args.iter().any(|a| a.starts_with("--add-dir=")));
        // Ask mode: no allow-all-tools.
        assert!(!args.iter().any(|a| a == "--allow-all-tools"));
    }

    #[test]
    fn build_args_bypass_permissions_adds_allow_all_tools() {
        let b = dummy_bridge("bypassPermissions", None, None);
        let args = cmd_args(&b);
        assert!(args.iter().any(|a| a == "--allow-all-tools"));
    }

    #[test]
    fn build_args_accept_edits_adds_write_and_edit() {
        let b = dummy_bridge("acceptEdits", None, None);
        let args = cmd_args(&b);
        assert!(args.iter().any(|a| a == "--allow-tool=write"));
        assert!(args.iter().any(|a| a == "--allow-tool=edit"));
        assert!(!args.iter().any(|a| a == "--allow-all-tools"));
    }

    #[test]
    fn build_args_model_override_appends_model_flag() {
        let b = dummy_bridge("default", Some("gpt-5.3-codex"), None);
        let args = cmd_args(&b);
        assert!(args.iter().any(|a| a == "--model=gpt-5.3-codex"));
    }

    #[test]
    fn build_args_no_model_omits_model_flag() {
        let b = dummy_bridge("default", None, None);
        let args = cmd_args(&b);
        assert!(!args.iter().any(|a| a.starts_with("--model=")));
    }

    #[test]
    fn build_args_effort_level_appends_effort_flag() {
        let b = dummy_bridge("default", None, Some("high"));
        let args = cmd_args(&b);
        assert!(args.iter().any(|a| a == "--effort=high"));
    }

    #[test]
    fn build_args_tool_overrides_allow_emits_allow_tool_flag() {
        // An `allow` override for "shell" should emit `--allow-tool=shell`.
        let mut b = dummy_bridge("default", None, None);
        b.tool_overrides = super::super::parse_tool_overrides(Some(r#"{"shell":"allow"}"#));
        let args = cmd_args(&b);
        assert!(
            args.iter().any(|a| a == "--allow-tool=shell"),
            "expected --allow-tool=shell in {:?}",
            args
        );
    }

    #[test]
    fn build_args_tool_overrides_deny_does_not_emit_allow_tool() {
        // A `deny` override must NOT emit --allow-tool (Copilot has no --deny-tool).
        let mut b = dummy_bridge("default", None, None);
        b.tool_overrides = super::super::parse_tool_overrides(Some(r#"{"shell":"deny"}"#));
        let args = cmd_args(&b);
        assert!(
            !args.iter().any(|a| a == "--allow-tool=shell"),
            "deny override must not emit --allow-tool=shell in {:?}",
            args
        );
    }

    #[test]
    fn build_args_tool_overrides_allow_multiple_tools() {
        let mut b = dummy_bridge("default", None, None);
        b.tool_overrides = super::super::parse_tool_overrides(Some(
            r#"{"shell":"allow","write":"allow","read":"deny"}"#,
        ));
        let args = cmd_args(&b);
        // allow entries get a flag each.
        assert!(args.iter().any(|a| a == "--allow-tool=shell"));
        assert!(args.iter().any(|a| a == "--allow-tool=write"));
        // deny entry does NOT get a flag.
        assert!(!args.iter().any(|a| a == "--allow-tool=read"));
    }

    use serde_json::json;

    #[test]
    fn translate_agent_message_chunk_emits_message_delta() {
        let notif = json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "Hello world" }
            }
        });
        let ev = translate_session_update(&notif).expect("should emit event");
        assert!(matches!(ev, BridgeEvent::MessageDelta { ref text } if text == "Hello world"));
    }

    #[test]
    fn translate_available_commands_emits_slash_commands() {
        // Copilot advertises its native slash commands over ACP — surface them.
        let notif = json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "available_commands_update",
                "availableCommands": [
                    { "name": "compact", "description": "Summarize history" },
                    { "name": "review", "description": "Review changes" }
                ]
            }
        });
        let ev = translate_session_update(&notif).expect("should emit event");
        match ev {
            BridgeEvent::SlashCommands { commands } => {
                let names: Vec<&str> = commands
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|c| c.get("name").and_then(|n| n.as_str()))
                    .collect();
                assert_eq!(names, vec!["compact", "review"]);
            }
            _ => panic!("expected SlashCommands"),
        }
    }

    #[test]
    fn translate_agent_thought_chunk_emits_thinking() {
        let notif = json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "agent_thought_chunk",
                "content": { "type": "text", "text": "thinking..." }
            }
        });
        let ev = translate_session_update(&notif).expect("should emit event");
        assert!(matches!(ev, BridgeEvent::Thinking { ref text } if text == "thinking..."));
    }

    #[test]
    fn translate_tool_call_emits_tool_start() {
        let notif = json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc1",
                "title": "view",
                "rawInput": { "path": "README.md" }
            }
        });
        let ev = translate_session_update(&notif).expect("should emit event");
        match ev {
            BridgeEvent::ToolStart {
                tool_id,
                name,
                input,
            } => {
                assert_eq!(tool_id, "tc1");
                assert_eq!(name, "view");
                assert_eq!(input["path"], "README.md");
            }
            other => panic!("expected ToolStart, got {:?}", other),
        }
    }

    #[test]
    fn translate_tool_call_update_emits_tool_update() {
        let notif = json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc1",
                "rawInput": { "path": "src/main.rs" }
            }
        });
        let ev = translate_session_update(&notif).expect("should emit event");
        assert!(matches!(ev, BridgeEvent::ToolUpdate { ref tool_id, .. } if tool_id == "tc1"));
    }

    #[test]
    fn translate_tool_call_finished_success_emits_tool_end_ok() {
        let notif = json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc1",
                "status": "completed",
                "content": [{ "type": "content", "content": { "type": "text", "text": "file body" } }]
            }
        });
        let ev = translate_session_update(&notif).expect("should emit event");
        match ev {
            BridgeEvent::ToolEnd {
                tool_id,
                output,
                is_error,
            } => {
                assert_eq!(tool_id, "tc1");
                assert!(output.contains("file body"));
                assert!(!is_error);
            }
            _ => panic!("expected ToolEnd success"),
        }
    }

    #[test]
    fn translate_tool_call_failed_emits_tool_end_is_error() {
        let notif = json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc1",
                "status": "failed",
                "content": [{ "type": "content", "content": { "type": "text", "text": "boom" } }]
            }
        });
        let ev = translate_session_update(&notif).expect("should emit event");
        assert!(matches!(ev, BridgeEvent::ToolEnd { is_error: true, .. }));
    }

    #[test]
    fn translate_unknown_kind_returns_none() {
        let notif = json!({
            "sessionId": "s1",
            "update": { "sessionUpdate": "completely_unknown_kind" }
        });
        assert!(translate_session_update(&notif).is_none());
    }

    #[test]
    fn translate_mcp_config_none_returns_empty_array() {
        let b = dummy_bridge("default", None, None);
        let result = b.translate_mcp_config();
        assert!(result.as_array().unwrap().is_empty());
    }

    #[test]
    fn translate_mcp_config_single_server_translates_command_args_env() {
        let mut b = dummy_bridge("default", None, None);
        b.mcp_config = Some(json!({
            "mcpServers": {
                "github": {
                    "command": "github-mcp",
                    "args": ["--token", "x"],
                    "env": { "GITHUB_TOKEN": "secret" }
                }
            }
        }));
        let result = b.translate_mcp_config();
        let arr = result.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["name"], "github");
        assert_eq!(arr[0]["command"], "github-mcp");
        assert_eq!(arr[0]["args"][0], "--token");
        // env: source object → ACP `[{name,value}]` array (Copilot rejects an
        // object with -32602). See `translate_mcp_config_emits_env_as_array_*`.
        assert_eq!(arr[0]["env"][0]["name"], "GITHUB_TOKEN");
        assert_eq!(arr[0]["env"][0]["value"], "secret");
    }

    #[test]
    fn translate_mcp_config_missing_optional_fields_uses_defaults() {
        let mut b = dummy_bridge("default", None, None);
        b.mcp_config = Some(json!({
            "mcpServers": {
                "barebones": { "command": "barebones-mcp" }
            }
        }));
        let result = b.translate_mcp_config();
        let arr = result.as_array().unwrap();
        assert_eq!(arr[0]["command"], "barebones-mcp");
        // env is backfilled to an empty ARRAY (not object) so the stdio entry
        // satisfies Copilot's `McpServerStdio` schema even when the source
        // registry entry omitted `env`.
        assert_eq!(arr[0]["env"], json!([]));
    }

    #[tokio::test]
    async fn send_message_returns_err_when_copilot_binary_missing() {
        // Skip when copilot is installed on this host (manual E2E covers
        // the happy path separately).
        if which::which("copilot").is_ok() {
            eprintln!("skipping: copilot binary present on this host");
            return;
        }
        let b = dummy_bridge("default", None, None);
        let ctx = super::super::BridgeContext::default();
        // send_message returns Ok(Receiver) eagerly even when the spawn will
        // fail; the failure surfaces as a BridgeEvent::Error on the channel.
        let mut rx = b
            .send_message("hello", ctx)
            .await
            .expect("rx should be returned eagerly");
        let mut saw_error = false;
        while let Some(ev) = rx.recv().await {
            if let BridgeEvent::Error { error } = &ev {
                assert!(
                    error.to_lowercase().contains("copilot")
                        || error.to_lowercase().contains("not found"),
                    "expected friendly copilot error, got: {error}"
                );
                saw_error = true;
            }
        }
        assert!(
            saw_error,
            "expected an Error BridgeEvent when copilot is missing"
        );
    }

    // Live probe (manual): exercises the real `list_models` against an
    // installed + logged-in Copilot CLI. Run with:
    //   cargo test -p fleetify-backend --lib list_models_live_probe -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "live: needs `copilot login`"]
    async fn list_models_live_probe() {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string());
        let result = super::list_models(&home).await;
        eprintln!("=== list_models result: {result:?} ===");
    }

    // Live root-cause regression for the picker showing the *static* catalog:
    // before the AvailableModels-emit fix, cold_start surfaced no live model
    // list to the composer picker. Drives a real turn and asserts the bridge
    // emits an AvailableModels event carrying Copilot's per-plan models.
    //   cargo test -p fleetify-backend --lib cold_start_emits_available_models_live -- --ignored --nocapture
    #[tokio::test]
    #[ignore = "live: needs `copilot login`"]
    async fn cold_start_emits_available_models_live() {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string());
        let bridge = GitHubCopilotBridge::new("probe-session", home, "default", None, None, None);
        let ctx = super::super::BridgeContext::default();
        let mut rx = bridge
            .send_message("hi", ctx)
            .await
            .expect("rx should be returned");
        let mut available: Option<Value> = None;
        while let Some(ev) = rx.recv().await {
            match &ev {
                BridgeEvent::AvailableModels { models, current } => {
                    eprintln!("=== AvailableModels: current={current:?} models={models} ===");
                    available = Some(models.clone());
                    bridge.abort().await;
                    break;
                }
                BridgeEvent::Status { status } if status == "done" => break,
                _ => {}
            }
        }
        let models = available.expect("cold_start must emit an AvailableModels event");
        let arr = models.as_array().expect("models must be a JSON array");
        assert!(!arr.is_empty(), "model list must be non-empty");
        assert!(
            arr.iter()
                .all(|m| m.get("id").and_then(|v| v.as_str()).is_some()
                    && m.get("label").and_then(|v| v.as_str()).is_some()),
            "every model must carry string id + label"
        );
    }
}
