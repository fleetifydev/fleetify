//! Faithful port of `app/services/claude_bridge.py`. `ClaudeBridge` is the
//! desktop's host of the shared Claude Code driver
//! (`fleetify_agents::claude`): the driver parses stream-json, builds the
//! command line's core and reads the turn's output; the bridge adds what is
//! the desktop's own (MCP config and sidecars, the staff and Fleet prompts,
//! the `fleet_permission` route, resume, accounts) and starts the `claude`
//! subprocess.

use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use tokio::process::Child;
use tokio::sync::Mutex;

// The engine reads the effort Claude Code will run at (`engine::bridge_setup`).
pub(crate) use fleetify_agents::claude::effort_to_claude;
#[cfg(test)]
use fleetify_agents::claude::stderr_log_preview;
// Only the stderr-flood test reads it, and that test runs on Unix only.
#[cfg(all(test, unix))]
use fleetify_agents::claude::STDERR_KEEP;
pub use fleetify_agents::claude::{parse_event, sign_in_failure};
use fleetify_agents::claude::{pump, read_stderr_capped, report_failed_exit, ArgsBuilder};

use super::BridgeEvent;

/// The shared driver's parse state, priced with the desktop's table: a
/// `result` that reports a cost of 0 is priced by
/// `services::pricing::calculate_cost`, as `ParseState::new` did before the
/// parser moved. [`parse_event`] takes it through `DerefMut`.
pub struct ParseState(fleetify_agents::claude::ParseState);

impl ParseState {
    pub fn new(our_session_id: impl Into<String>) -> Self {
        Self(
            fleetify_agents::claude::ParseState::new(our_session_id)
                .with_price(crate::services::pricing::calculate_cost),
        )
    }
}

impl std::ops::Deref for ParseState {
    type Target = fleetify_agents::claude::ParseState;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ParseState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// Self-heal an orphaned resume target in a built `claude` argv: replace the
/// `--resume <id>` pair with a single `--continue`. `--continue` resumes the
/// most-recent conversation in the working directory (preserving context),
/// where `--resume <id>` would hard-fail with "No conversation found" when
/// the transcript is gone. No-op (returned unchanged) when the argv has no
/// `--resume`.
fn swap_resume_for_continue(mut cmd: Vec<String>) -> Vec<String> {
    if let Some(i) = cmd.iter().position(|a| a == "--resume") {
        cmd.remove(i); // drop "--resume"
        if i < cmd.len() {
            cmd.remove(i); // drop its <id> value
        }
        cmd.insert(i, "--continue".to_string());
    }
    cmd
}

/// Drop the `--resume <id>` pair entirely, leaving NO resume flag — the turn
/// starts a fresh conversation. Used when the session is running under a
/// different account's `CLAUDE_CONFIG_DIR`: the conversation lives in another
/// account's config dir, so neither `--resume` nor `--continue` (which would
/// grab an unrelated recent conversation) is right; start clean in this account.
fn drop_resume(mut cmd: Vec<String>) -> Vec<String> {
    if let Some(i) = cmd.iter().position(|a| a == "--resume") {
        cmd.remove(i); // drop "--resume"
        if i < cmd.len() {
            cmd.remove(i); // drop its <id> value
        }
    }
    cmd
}

/// What the user is told when a session that has to stay on its CLI
/// conversation finds no transcript of it ([`ResumeDecision::Fail`]).
pub const MISSING_CONVERSATION: &str =
    "The Claude Code conversation for this session wasn't found on this computer.";

/// What a turn does about the conversation it is to resume
/// ([`resume_decision`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeDecision {
    /// Resume it (`--resume <id>`): its transcript is there.
    Keep,
    /// Continue the newest conversation in the folder instead (`--continue`).
    Continue,
    /// Start a new conversation: neither flag.
    Drop,
    /// Fail the turn with [`MISSING_CONVERSATION`], and start no CLI.
    Fail,
}

/// What a turn does about the conversation it is to resume.
///
/// - `present` says the conversation's transcript was found.
/// - `account_scoped` says the turn runs under an account with a config dir
///   of its own, which is where the transcript was looked for. `--continue`
///   would pick up whatever conversation that account had last in the
///   folder, so without a transcript the turn starts a new one.
/// - `keep_upstream` says the session has to stay on this conversation
///   ([`ClaudeBridge::keep_upstream`]). Both ways of going on without the
///   transcript put the session on another conversation, so such a session
///   takes neither.
pub fn resume_decision(present: bool, account_scoped: bool, keep_upstream: bool) -> ResumeDecision {
    if present {
        ResumeDecision::Keep
    } else if keep_upstream {
        ResumeDecision::Fail
    } else if account_scoped {
        ResumeDecision::Drop
    } else {
        ResumeDecision::Continue
    }
}

/// The events of a turn that ends before its CLI is started: the error, then
/// the `done` that closes every turn.
fn failed_turn(error: &str) -> tokio::sync::mpsc::Receiver<BridgeEvent> {
    let events = [
        BridgeEvent::Error {
            error: error.into(),
        },
        BridgeEvent::Status {
            status: "done".into(),
        },
    ];
    // The channel holds them all, so no send waits for the receiver.
    let (tx, rx) = tokio::sync::mpsc::channel(events.len());
    for event in events {
        let _ = tx.try_send(event);
    }
    rx
}

/// The `--mcp-config` file of one turn. It holds the internal secret and
/// saved auth headers, so on Unix only this user can read it (0600, from
/// before its first byte); on Windows the per-user temp directory is
/// private already. Dropping it removes the file: the turn's reader task
/// drops it once the CLI has exited, and a turn that fails before that
/// drops it on the way out.
struct McpConfigFile(PathBuf);

impl McpConfigFile {
    /// Writes `config` to a new `fleetify-mcp-<uuid>.json` in `dir`.
    fn create_in(dir: &Path, config: &Value) -> std::io::Result<Self> {
        let path = dir.join(format!("fleetify-mcp-{}.json", uuid::Uuid::new_v4()));
        let mut options = std::fs::OpenOptions::new();
        // A new file only: never one that exists, nor one a link points at.
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        // Ours from here, so a failed write removes it too.
        let created = Self(path);
        std::io::Write::write_all(&mut file, config.to_string().as_bytes())?;
        Ok(created)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for McpConfigFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(target: "claude-code", "removing the turn's MCP config failed: {e}");
            }
        }
    }
}

/// What the model is told about the `ask_user` tool that replaces
/// AskUserQuestion.
const ASK_USER_PROMPT: &str = "When you need the user to choose between options or clarify an \
     ambiguous decision, call the `ask_user` tool \
     (mcp__fleet_permission__ask_user) with a `questions` array (1-4 \
     questions, each with question/header/options[label+description]). \
     NEVER use AskUserQuestion — it is disabled here. `ask_user` renders \
     an interactive card in the app and returns the user's selection.";

/// Claude's MCP tool timeouts (ms) for a session whose MCP tools wait on the
/// user (`fleet_permission`'s `ask_user` and `permission_prompt`, an attached
/// server's tool under the `ask` policy): a day, so a tool waiting on the
/// user's answer isn't cut off. It sets both of the CLI's limits: the whole
/// call (`MCP_TOOL_TIMEOUT`) and the silence within it
/// (`CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT`, five minutes by default), since a
/// tool waiting on the user sends nothing until the answer comes.
const SERVER_MCP_TOOL_TIMEOUT_MS: u64 = 86_400_000;

/// Drives the `claude` subprocess. `--mcp-config` injection is Phase 4.
pub struct ClaudeBridge {
    pub session_id: String,
    pub project_path: String,
    pub claude_session_id: Option<String>,
    /// The session has to stay on the conversation `claude_session_id`
    /// names: it mirrors a CLI session of the user's
    /// (`cli_sessions::is_terminal_linked`). A turn then resumes that
    /// conversation or fails ([`resume_decision`]), and leaves the name the
    /// user gave it alone ([`ClaudeBridge::build_command`]). Off by default.
    pub keep_upstream: bool,
    pub permission_mode: String,
    pub effort: String,
    pub model_name: Option<String>,
    pub session_title: Option<String>,
    pub system_prompt: Option<String>,
    pub session_mode: String,
    /// Staff agent (`Session.title == "Staff Agent"`) gets a constrained
    /// tool set (Agent / WebSearch / WebFetch) + the Fleet text-protocol
    /// dispatch system prompt. Non-staff agents get the full tool set
    /// plus the `fleet_dispatch` MCP so they can route subtasks via
    /// `mcp__fleet_dispatch__dispatch_to_agent`. See
    /// `build_mcp_config` for the MCP filtering.
    pub is_staff: bool,
    /// The named sub-agents the staff agent's `Agent` tool may hand work to,
    /// as the JSON `--agents` takes. Only a staff bridge passes them; `None`:
    /// none.
    pub staff_agents: Option<String>,
    /// Builtin template id (e.g. `"reverse_engineering"`). When set,
    /// the template's `extra_mcp_servers` opt the session into extra
    /// stdio MCPs (`fleet_reveng` etc.) beyond the baseline
    /// memory+dispatch. Matches `Session.agent_template`.
    pub agent_template: Option<String>,
    /// When set, this bridge mounts `fleet_permission` (an in-process
    /// MCP-over-HTTP server on the backend, NOT a sidecar binary) and
    /// passes `--permission-prompt-tool mcp__fleet_permission__permission_prompt`
    /// so the CLI routes every tool prompt through Fleetify's WS dialog
    /// instead of stalling in headless mode. Storing the handler here is
    /// informational only — the actual lookup at prompt time happens via
    /// the AppState `permission_registry` keyed by `session_id`.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Disable the built-in AskUserQuestion (it can't render headlessly and its
    /// `--permission-prompt-tool` hook was removed in Claude Code 2.1.x) and
    /// route interactive questions to the in-process `ask_user` MCP tool
    /// (served by `fleet_permission`). Independent of `permission_handler` —
    /// staff agents ask the user too, with no per-tool approval dialog.
    pub ask_user_enabled: bool,
    /// The MCP entries of the servers attached to the session (none for
    /// staff or a container turn), mounted as `server_<slug>`. With any, a
    /// server tool under the `ask` policy waits on the user inside its MCP
    /// call, so the CLI's MCP tool timeouts are raised to a day
    /// ([`SERVER_MCP_TOOL_TIMEOUT_MS`]).
    pub servers: Vec<crate::services::mcp_dispatch::ServerEntry>,
    /// What the model is told about the attached servers
    /// (`services::remote::context`), appended to the system prompt with
    /// their MCP entries; empty for none.
    pub servers_prompt: String,
    /// A side question (`engine::side_question`): one throwaway answer with
    /// no tools at all (`--tools ""`), none of the MCP servers
    /// (`--strict-mcp-config`), nothing saved to disk
    /// (`--no-session-persistence`) and no `--name`. Off by default.
    pub side_question: bool,
    child: Arc<Mutex<Option<Child>>>,
    aborted: Arc<std::sync::atomic::AtomicBool>,
}

impl ClaudeBridge {
    pub fn new(session_id: impl Into<String>, project_path: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            project_path: project_path.into(),
            claude_session_id: None,
            keep_upstream: false,
            permission_mode: "default".into(),
            effort: String::new(),
            model_name: None,
            session_title: None,
            system_prompt: None,
            session_mode: "new".into(),
            is_staff: false,
            staff_agents: None,
            agent_template: None,
            permission_handler: None,
            ask_user_enabled: false,
            servers: Vec::new(),
            servers_prompt: String::new(),
            side_question: false,
            child: Arc::new(Mutex::new(None)),
            aborted: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// Attach a Fleetify permission handler. The bridge then injects
    /// the `fleet_permission` stdio MCP into `--mcp-config` and passes
    /// `--permission-prompt-tool` so the CLI routes prompts through
    /// it. Builder shape matches Gemini/Codex bridges.
    pub fn with_permission_handler(
        mut self,
        handler: super::permission::PermissionHandler,
    ) -> Self {
        self.permission_handler = Some(handler);
        self
    }

    /// Faithful `_build_command`. `mcp_config_path`, when set, becomes
    /// `--mcp-config <path>` so the agent spawns the configured MCP
    /// servers alongside its built-in tools.
    ///
    /// The prompt is not part of the argv: `send_message` writes it to the
    /// CLI's stdin. As the last argument, a message that starts with `-` (a
    /// pasted bullet list) was parsed as an unknown option and failed the
    /// turn, and a long one could pass the OS limit on argument length.
    ///
    /// Staff path (`is_staff = true`) maps to two extra flags faithful
    /// to `sdk_bridge.py:240-265`:
    ///   • `--allowedTools <names>` — constrain claude to `Agent`,
    ///     `WebSearch`, `WebFetch` + the `mcp__fleet_memory__*` names
    ///     (Python's `allowed = ["Agent","WebSearch","WebFetch"] + mcp_tool_names`).
    ///   • `--agents <json>` — register the named sub-agents of
    ///     [`ClaudeBridge::staff_agents`], when there are any, so the
    ///     `Agent` tool can hand work to them.
    pub fn build_command(&self, mcp_config_path: Option<&str>) -> Vec<String> {
        let mut c = ArgsBuilder::new();
        // Container sessions can mount neither the stdio sidecars (their
        // paths resolve to host `.exe` files) nor the HTTP loopbacks
        // (`127.0.0.1` inside a container is the container, not us), so
        // no MCP config is reachable. Derived from `project_path` rather
        // than passed in, so there is exactly one source of truth.
        let target = crate::services::exec_target::parse(&self.project_path);
        let in_container = matches!(
            target,
            crate::services::exec_target::ExecTarget::Container { .. }
        );
        // On a server the config holds only what the tunnel reaches
        // (`server_mcp_config`): none of the fleet sidecars.
        let on_server = matches!(target, crate::services::exec_target::ExecTarget::Ssh { .. });
        let effective_mcp_path = mcp_config_path.filter(|_| !in_container);
        if let Some(id) = &self.claude_session_id {
            c.resume(id);
        } else if self.session_mode == "continue" || self.session_mode == "resume" {
            c.continue_latest();
        }
        if let Some(m) = &self.model_name {
            c.model(m);
        }
        // `--name` renames the CLI session to the row's title. A session
        // that mirrors one of the user's own keeps the name they gave it in
        // their terminal.
        if self.side_question {
            c.push("--tools".to_string());
            c.push(String::new());
            c.push("--strict-mcp-config".to_string());
            c.push("--no-session-persistence".to_string());
        }
        if let Some(t) = self
            .session_title
            .as_ref()
            .filter(|_| !self.keep_upstream && !self.side_question)
        {
            c.name(t);
        }
        if let Some(sp) = &self.system_prompt {
            c.system_prompt(sp);
        }
        if self.is_staff {
            // Whitelist Agent + research tools + the mounted mcp_memory
            // tool names. Fleet's dispatch is not a tool — staff does NOT
            // mount `fleet_dispatch`, so its tool name is intentionally
            // absent from this list.
            let mut allowed: Vec<String> =
                vec!["Agent".into(), "WebSearch".into(), "WebFetch".into()];
            // Only advertise fleet tools whose server is actually mounted.
            // In a container none are: the stdio sidecars resolve to host
            // `.exe` paths that do not exist inside, so `build_mcp_config`
            // returns None and `--mcp-config` is never passed. Advertising
            // them anyway is how the model ends up calling a server that
            // never started, and the failure reads as a hallucinated tool.
            if effective_mcp_path.is_some() && !on_server {
                for name in self.mcp_tool_names() {
                    allowed.push(name.to_string());
                }
            }
            c.push("--allowedTools");
            c.push(allowed.join(","));
            if let Some(agents) = &self.staff_agents {
                c.push("--agents");
                c.push(agents);
            }
        }
        if let Some(path) = effective_mcp_path {
            // `=` form prevents the claude CLI from variadic-slurping
            // subsequent positional args. `--mcp-config <configs...>`
            // would otherwise consume the trailing prompt as a second
            // MCP path (`C:\<cwd>\<message>` → "MCP config file not
            // found" error). Using `=` pins exactly one value.
            c.push(format!("--mcp-config={path}"));
        }
        if in_container {
            // With no MCP config there is no permission tool, so a
            // non-bypass mode would leave the CLI waiting on a prompt
            // nothing can answer — a hang rather than an error. The
            // container is itself the isolation boundary, which is what
            // makes bypassing acceptable here.
            c.skip_permissions();
        } else {
            // Always named, `default` included: the driver's
            // `permission_mode` says why.
            c.permission_mode(&self.permission_mode);
        }
        // Point the CLI at the fleet_permission MCP tool in EVERY mode
        // (when a handler is wired + an mcp config exists). In default
        // mode every gated tool round-trips through the renderer dialog.
        // In bypass/acceptEdits the mode flag above auto-allows ordinary
        // tools so they never hit this tool — but `AskUserQuestion` CANNOT
        // run headlessly, so the CLI falls back to the permission tool for
        // it regardless of mode. That's our hook: the fleet_permission
        // loopback intercepts AskUserQuestion and returns the user's chosen
        // answer (see internal.rs::permission_prompt). Empirically verified
        // that `--dangerously-skip-permissions` + `--permission-prompt-tool`
        // coexist and only AskUserQuestion reaches the tool under bypass.
        if self.permission_handler.is_some() && effective_mcp_path.is_some() {
            c.permission_prompt_tool("mcp__fleet_permission__permission_prompt");
        }
        // Claude Code 2.1.x removed `--permission-prompt-tool` AND can't render
        // the built-in AskUserQuestion headlessly (it errors out). Disable it
        // and route the model to our in-process `ask_user` MCP tool, which
        // renders the interactive card in Fleetify and blocks for the answer.
        // Wired whenever fleet_permission is mounted — staff and non-staff alike.
        //
        // Everything appended to the system prompt rides one
        // `--append-system-prompt`: the ask_user instruction, then the
        // attached servers (mounted only with the MCP config).
        let mut appended: Vec<&str> = Vec::new();
        if self.ask_user_enabled && effective_mcp_path.is_some() {
            c.push("--disallowedTools");
            c.push("AskUserQuestion");
            appended.push(ASK_USER_PROMPT);
        }
        if effective_mcp_path.is_some() && !self.servers_prompt.is_empty() {
            appended.push(&self.servers_prompt);
        }
        if !appended.is_empty() {
            c.push("--append-system-prompt");
            c.push(appended.join("\n\n"));
        }
        c.effort(&self.effort, self.model_name.as_deref().unwrap_or(""));
        c.finish()
    }

    /// Build a `--mcp-config` JSON blob for this spawn.
    ///
    /// Faithful with sdk_bridge.py: the user-facing
    /// `~/.fleetify/mcp_servers.json` registry stores ONLY the MCPs
    /// the user explicitly added (http/sse/stdio). The Fleet built-in
    /// stdio servers (`fleet_memory`, `fleet_dispatch`,
    /// `fleet_reveng`) are NEVER persisted there — they're spliced
    /// in-process here, per spawn, just like sdk_bridge.py wires them
    /// at session-create time. That keeps the renderer's MCP list
    /// clean (no auto-injected defaults the user can't remove) and
    /// matches the Python original byte-for-byte.
    ///
    /// Role / template gating, same as `sdk_bridge.py:294-357`:
    ///   • `fleet_memory`   — always mounted (staff + non-staff).
    ///   • `fleet_dispatch` — non-staff only.
    ///   • `fleet_reveng`   — only when `agent_template == "reverse_engineering"`.
    ///
    /// Per-server isolation around the splice: one malformed user
    /// entry can't drop the whole `mcpServers` map and turn every
    /// advertised tool name into a hallucination.
    pub fn build_mcp_config(&self) -> Option<serde_json::Value> {
        let mut map = crate::services::mcp_dispatch::build_session_map(
            &self.session_id,
            self.is_staff,
            self.agent_template.as_deref(),
            &self.servers,
        );
        // Splice in fleet_permission whenever a handler is wired — in
        // ALL modes. Default mode uses it for every gated tool; bypass/
        // acceptEdits use it only as the fallback path for AskUserQuestion
        // (which can't run headlessly), so the interactive question card
        // works regardless of permission mode. The MCP is keyed by
        // FLEETIFY_SESSION_ID, so each spawn has its own prompt routing.
        // Also mount it for `ask_user_enabled` (staff orchestrator asks the
        // user without a per-tool permission dialog) — the same in-process
        // server advertises both `permission_prompt` and `ask_user`.
        if self.permission_handler.is_some() || self.ask_user_enabled {
            if let Some(cfg) = crate::services::mcp_dispatch::builtin_mcp_config(
                "fleet_permission",
                &self.session_id,
            ) {
                map.insert("fleet_permission".into(), cfg);
            }
        }
        tracing::info!(
            target: "claude-code",
            session_id = %self.session_id,
            is_staff = self.is_staff,
            agent_template = self.agent_template.as_deref().unwrap_or(""),
            mcp_mounted = ?map.keys().collect::<Vec<_>>(),
            "mcp_config built",
        );
        if map.is_empty() {
            return None;
        }
        let mut servers = serde_json::Map::new();
        for (k, v) in map {
            servers.insert(k, v);
        }
        Some(serde_json::json!({ "mcpServers": servers }))
    }

    /// The `--mcp-config` of a turn on a server, staged there: what the
    /// agent reaches through the tunnel at `base`. That is
    /// `fleet_permission`, with the session's permission token, and the
    /// attached servers. Nothing from the user's registry and no stdio
    /// sidecars: their commands and loopback URLs are this machine's, and
    /// their tokens would land on the server. `None` without a tunnel.
    fn server_mcp_config(&self, base: Option<&str>) -> Option<Value> {
        let base = base?;
        let mut map = crate::services::mcp_dispatch::servers_via(&self.servers, base);
        if self.permission_handler.is_some() || self.ask_user_enabled {
            map.insert(
                "fleet_permission".into(),
                crate::services::mcp_dispatch::permission_entry_at(&self.session_id, base),
            );
        }
        if map.is_empty() {
            return None;
        }
        Some(serde_json::json!({ "mcpServers": map }))
    }

    /// Which `mcp__<server>__<tool>` names should this session's system
    /// prompt advertise? Drives a future `allowed_tools` whitelist (staff
    /// path) and is the canonical answer to "is the tool actually
    /// mounted?" — keeping this aligned with `build_mcp_config` is the
    /// fix for the "Searched the web for mcp__fleet_dispatch__…"
    /// fallback: if a tool name appears in the prompt but the MCP
    /// didn't mount, claude does ToolSearch.
    pub fn mcp_tool_names(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> = vec![
            "mcp__fleet_memory__remember",
            "mcp__fleet_memory__recall",
            "mcp__fleet_memory__dump_session_memory",
        ];
        if self.ask_user_enabled {
            // Must be allow-listed so the model-facing interactive-question
            // tool doesn't hit a permission gate (the staff agent has no
            // dialog, so an un-allowed MCP call hard-fails with "not granted").
            names.push("mcp__fleet_permission__ask_user");
        }
        if !self.is_staff {
            names.push("mcp__fleet_dispatch__dispatch_to_agent");
            names.push("mcp__fleet_dispatch__list_agents");
            names.push("mcp__fleet_dispatch__send_message");
            names.extend([
                "mcp__fleet_browser__navigate",
                "mcp__fleet_browser__read_page",
                "mcp__fleet_browser__click",
                "mcp__fleet_browser__fill",
                "mcp__fleet_browser__inspect",
                "mcp__fleet_browser__back",
                "mcp__fleet_browser__forward",
                "mcp__fleet_browser__reload",
                "mcp__fleet_browser__screenshot",
                "mcp__fleet_browser__eval",
            ]);
        }
        if crate::services::templates::resolve(self.agent_template.as_deref())
            .is_some_and(|t| t.extra_mcp_servers.iter().any(|s| s == "fleet_reveng"))
        {
            names.extend([
                "mcp__fleet_reveng__fetch_url",
                "mcp__fleet_reveng__discover_assets",
                "mcp__fleet_reveng__find_endpoints",
                "mcp__fleet_reveng__save_asset",
            ]);
        }
        names
    }

    /// Spawn + stream parsed events over an mpsc receiver (faithful
    /// `send_message`: status running → events → stderr-on-error → status done).
    pub async fn send_message(
        &self,
        message: &str,
        ctx: super::BridgeContext,
    ) -> anyhow::Result<tokio::sync::mpsc::Receiver<BridgeEvent>> {
        // The MCP servers (the built-ins and the user's registry) go to
        // claude in a per-turn temp file (McpConfigFile): readable by this
        // user alone, and removed once the turn's CLI process has exited.
        // Where this turn actually runs. `Unsupported` fails the turn with
        // the reason rather than falling through to a local spawn — an
        // `ssh://` path is also a valid POSIX path, so falling through is
        // how a session silently runs in the wrong directory.
        let target = crate::services::exec_target::parse(&self.project_path);
        if let crate::services::exec_target::ExecTarget::Unsupported(reason) = &target {
            anyhow::bail!("{reason}");
        }
        let in_container = matches!(
            target,
            crate::services::exec_target::ExecTarget::Container { .. }
        );
        // A turn on a server: the context its check registered, and the
        // CLI's path there. The agent starts through the connection, with
        // nothing of this machine's account, routing or MCP registry.
        let server = super::spawn::server_context(&self.session_id, &target, "claude-code")?;
        let on_server = server.is_some();
        let tunnel_base = server.as_ref().and_then(|(run, _)| run.tunnel_base());
        // Everything that must hold before a container turn is worth
        // spawning: the CLI is actually installed there (cached — the
        // picker's answer goes stale the moment the container is stopped or
        // replaced, but re-asking uncached cost a docker round trip on every
        // single message), a credential can reach it, and the flags the
        // container makes necessary are known. Refusing here names the fix;
        // the alternative is the CLI's own opaque failure mid-stream. A
        // server turn's check did this already.
        let preflight = if on_server {
            crate::services::container::spawn::Preflight::default()
        } else {
            crate::services::container::spawn::preflight(
                &target,
                "claude-code",
                ctx.container_mount_credentials,
            )
            .await?
        };
        // Skipped entirely in a container: the stdio sidecars resolve to
        // host `.exe` paths and the HTTP loopbacks point at 127.0.0.1,
        // which inside a container is the container. Writing a temp file
        // the CLI could never read is pure waste. On a server the config
        // is staged there with the run, mode 0600 (`server_mcp_config`).
        // A side question mounts none (`--strict-mcp-config`).
        let run_id = crate::services::remote::agent_run::new_run_id();
        let mut staged: Vec<(&'static str, Vec<u8>)> = Vec::new();
        let mut mcp_config: Option<McpConfigFile> = None;
        let mcp_cfg_path: Option<String> = match &server {
            Some((run, _)) => self.server_mcp_config(tunnel_base.as_deref()).map(|value| {
                staged.push(("mcp.json", value.to_string().into_bytes()));
                crate::services::remote::agent_run::staged_path(&run.home, &run_id, "mcp.json")
            }),
            None if in_container || self.side_question => None,
            None => {
                mcp_config = match self.build_mcp_config() {
                    Some(value) => match McpConfigFile::create_in(&std::env::temp_dir(), &value) {
                        Ok(file) => Some(file),
                        Err(e) => {
                            tracing::warn!(target: "claude-code", "mcp_config write failed: {e}; running without MCPs");
                            None
                        }
                    },
                    None => None,
                };
                mcp_config
                    .as_ref()
                    .map(|file| file.path().to_string_lossy().into_owned())
            }
        };
        let mut cmd = self.build_command(mcp_cfg_path.as_deref());
        // Self-heal an orphaned `--resume` target. If the stored Claude
        // conversation no longer exists on disk (cwd changed, `~/.claude`
        // cleared, or the id was persisted before its transcript was durably
        // written), `claude --resume <id>` hard-fails with "No conversation
        // found with session ID" and the turn produces nothing — and because
        // the turn fails, no fresh id replaces the stale one, so the session
        // stays wedged forever. Detect the missing transcript up front and
        // swap `--resume <id>` for `--continue`, which resumes the most-recent
        // conversation in this cwd (keeping context) instead of erroring. The
        // healed turn emits a valid session id via its init event, which
        // chat.rs persists over the stale one.
        // A session that has to stay on its conversation (`keep_upstream`)
        // is the exception: nothing is healed, and its turn fails with the
        // reason instead (`resume_decision`).
        // Host-only. In a container the transcript lives inside the
        // container, so the `~/.claude/projects/` lookup below would
        // always report "missing" and wrongly self-heal a perfectly good
        // --resume into --continue. Let the CLI be the authority on
        // whether its own conversation exists. The same holds on a server.
        if let Some(id) = self
            .claude_session_id
            .as_deref()
            .filter(|_| !in_container && !on_server)
        {
            // Multi-account: when a `CLAUDE_CONFIG_DIR` override is active the
            // conversation must be checked under THAT account's config dir, not
            // the default `~/.claude` — otherwise a transcript that exists under
            // System looks present and `--resume` hard-fails in the other
            // account. When it's genuinely absent there, drop `--resume` (fresh
            // start in this account) rather than `--continue` (which would grab
            // an unrelated recent conversation from the other account).
            let claude_config_dir = ctx
                .account_env
                .iter()
                .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
                .map(|(_, v)| std::path::PathBuf::from(v));
            let (present, account_scoped) = match &claude_config_dir {
                Some(dir) => (
                    crate::services::claude_history::resume_conversation_exists_in(
                        dir,
                        &self.project_path,
                        id,
                    ),
                    true,
                ),
                None => (
                    crate::services::claude_history::resume_conversation_exists(
                        &self.project_path,
                        id,
                    ),
                    false,
                ),
            };
            match resume_decision(present, account_scoped, self.keep_upstream) {
                ResumeDecision::Keep => {}
                ResumeDecision::Drop => {
                    tracing::warn!(
                        target: "fleetify::bridges::claude",
                        session = %self.session_id,
                        stale_claude_session_id = %id,
                        config_dir = ?claude_config_dir,
                        "claude resume target not in this account's config dir — starting fresh in the selected account"
                    );
                    cmd = drop_resume(cmd);
                }
                ResumeDecision::Continue => {
                    tracing::warn!(
                        target: "fleetify::bridges::claude",
                        session = %self.session_id,
                        stale_claude_session_id = %id,
                        "claude resume target missing on disk — self-healing with --continue (context preserved)"
                    );
                    cmd = swap_resume_for_continue(cmd);
                }
                // The session mirrors a CLI conversation of the user's, and
                // either heal would move it to another one. The turn fails
                // with the reason and the id stays, so the session works
                // again once the transcript is back.
                ResumeDecision::Fail => {
                    tracing::warn!(
                        target: "fleetify::bridges::claude",
                        session = %self.session_id,
                        claude_session_id = %id,
                        config_dir = ?claude_config_dir,
                        "claude resume target missing on disk, and the session stays on its conversation — failing the turn"
                    );
                    return Ok(failed_turn(MISSING_CONVERSATION));
                }
            }
        }
        // Apply ctx.model_override by injecting `--model <m>` into the
        // argv. We append (rather than replace any pre-existing
        // `--model` produced by build_command) — claude CLI accepts a
        // repeated flag and uses the last value, so this gives the
        // routing override precedence over the bridge's default.
        if let Some(ref m) = ctx.model_override {
            cmd.push("--model".into());
            cmd.push(m.clone());
        }
        // Flags the container makes necessary — for claude that is
        // `--dangerously-skip-permissions`, and only when the container does
        // NOT run as root (the CLI rejects it as root). Empty for a host turn.
        cmd.extend(preflight.args.iter().cloned());
        self.aborted
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let cwd_raw = if self.project_path.is_empty() {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".into())
        } else {
            self.project_path.clone()
        };
        // Strip Windows verbatim (`\\?\`) prefix defensively — several
        // CLI agents choke on it (claude-code on Windows is more tolerant
        // than most, but PATH-resolution and CLAUDE.md auto-discovery can
        // still misbehave with `\\?\`).
        let cwd = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&cwd_raw));

        // Every env pair is collected BEFORE the command is built. In
        // container mode they have to become `-e` flags inside the argv,
        // which means they must be known before the argv exists — setting
        // them on the Command afterwards would attach them to the docker
        // CLI process instead of to the process inside the container. That
        // failure is silent (the agent just runs without its proxy auth),
        // which makes it the worst one available here.
        let mut envs: Vec<(String, String)> = Vec::new();
        // Multi-account isolation: point HOME (and XDG/Windows equivalents) at
        // the selected account's private dir so `claude` reads that account's
        // `~/.claude` credentials. No-op for the System account. Skipped in a
        // container — those are host paths, and the container has its own HOME.
        // Skipped on a server too, which has its own.
        if !in_container && !on_server {
            envs.extend(ctx.account_env.iter().cloned());
        }
        // Credentials that crossed the boundary (Tier A of the container
        // credential strategy). Empty for a host turn, where the account env
        // above already points claude at the right `~/.claude`.
        envs.extend(preflight.envs.iter().cloned());
        // On a server: the API key it gets from this machine (§9.4), when
        // the server's toggle allows it and the CLI isn't signed in there.
        // It travels inside the run's 0600 launch script only.
        if let Some((run, _)) = &server {
            envs.extend(run.forwarded_env.iter().cloned());
        }
        if in_container {
            // Tags this turn's processes inside the container, so Stop kills
            // them and nothing else (`lifecycle::kill_in_container`). Not a
            // secret: the session id.
            envs.push(("FLEETIFY_SESSION_ID".to_string(), self.session_id.clone()));
        }
        // A server session uses no router (the turn clears these too): no
        // proxy URL or proxy key reaches the server.
        if let Some(url) = ctx.base_url_override.as_ref().filter(|_| !on_server) {
            envs.push(("ANTHROPIC_BASE_URL".to_string(), url.clone()));
        }
        // On a server the attached servers are mounted only through the
        // tunnel.
        let servers_mounted = !self.servers.is_empty()
            && if on_server {
                tunnel_base.is_some()
            } else {
                !in_container
            };
        // `fleet_permission` rides every MCP config of a session that asks
        // (`build_mcp_config`, `server_mcp_config`). Its `ask_user` and
        // `permission_prompt` wait for the user inside the call, which the
        // CLI's default tool timeout cut at a minute: Fleet's question timed
        // out while the user was still reading it. The call is silent while
        // it waits, so the CLI's idle limit, which cut it at five minutes, is
        // raised as well.
        let asks_mounted =
            mcp_cfg_path.is_some() && (self.permission_handler.is_some() || self.ask_user_enabled);
        if servers_mounted || asks_mounted {
            envs.push((
                "MCP_TOOL_TIMEOUT".to_string(),
                SERVER_MCP_TOOL_TIMEOUT_MS.to_string(),
            ));
            envs.push((
                "CLAUDE_CODE_MCP_TOOL_IDLE_TIMEOUT".to_string(),
                SERVER_MCP_TOOL_TIMEOUT_MS.to_string(),
            ));
        }
        // Forward proxy auth headers to claude-code via its
        // `ANTHROPIC_CUSTOM_HEADERS` env var (newline-separated
        // `Name: Value` pairs — claude-code attaches each one to its
        // outbound HTTP requests). This is what makes proxies like Weave
        // and LiteLLM work for Claude turns: their gateways inject an
        // auth header (`X-Weave-Router-Key`, `Authorization`) into
        // `ctx.extra_headers`, and routing those to the upstream is
        // the whole point of activating a proxy. Headers whose
        // name/value can't be rendered as a clean ASCII line are
        // skipped defensively (claude-code rejects the whole env if
        // it can't parse a line).
        let mut forwarded_header_names: Vec<String> = Vec::new();
        if !ctx.extra_headers.is_empty() && !on_server {
            let mut lines: Vec<String> = Vec::new();
            for (name, value) in ctx.extra_headers.iter() {
                let Ok(v) = value.to_str() else { continue };
                if v.contains('\n') || v.contains('\r') {
                    continue;
                }
                lines.push(format!("{}: {}", name.as_str(), v));
                forwarded_header_names.push(name.as_str().to_string());
            }
            if !lines.is_empty() {
                envs.push(("ANTHROPIC_CUSTOM_HEADERS".to_string(), lines.join("\n")));
            }
        }

        // Local → `[claude, …]`. Container → `docker exec -i -w <dir>
        // -e K=V … <id> claude …`. Unsupported was already rejected above.
        //
        // This used to be built inline here; it is the shared helper now, so
        // claude is on the same path as the other nine bridges rather than
        // being the one provider with its own container branch. The argv is
        // byte-identical either way — `spawn::tests::
        // claude_container_argv_matches_the_pre_refactor_shape` pins it.
        //
        // Server → the run's ssh (`remote::run::spawn_agent`): the argv, the
        // env and the MCP config are staged there in 0600 files, and the run
        // stops with the turn.
        let mut command = match &server {
            Some((run, program)) => {
                crate::services::remote::run::spawn_agent(
                    &self.session_id,
                    crate::services::remote::agent_run::AgentLaunch {
                        run_id: &run_id,
                        program,
                        args: &cmd[1..],
                        envs: &envs,
                        workdir: &run.workdir,
                        path: Some(&run.path),
                        files: std::mem::take(&mut staged),
                    },
                )
                .await?
            }
            None => crate::services::container::spawn::command(
                &crate::services::container::spawn::SpawnRequest {
                    target: &target,
                    provider_id: "claude-code",
                    host_program: &cmd[0],
                    args: &cmd[1..],
                    envs: &envs,
                    cwd: &cwd.to_string_lossy(),
                    // `claude -p` with no prompt argument reads the prompt
                    // from stdin, which is where it goes (see
                    // `build_command`).
                    pipe_stdin: true,
                },
            )?,
        };
        // Fleetify may itself run inside a Claude Code session (started from
        // its terminal, say). The turn is a print-mode run of Fleetify's all
        // the same, and must not take on that session's entrypoint. In a
        // container this changes nothing: only the `-e` pairs reach the CLI.
        crate::services::cli_sessions::spawned::clear_session_env(&mut command);
        // One-line dispatch log so the user can grep `claude bridge spawn`
        // in their terminal and see exactly what got fired off: which model
        // claude-code will request, whether a proxy is in front of
        // Anthropic, and which auth headers the proxy attached. Header
        // VALUES are intentionally omitted — names only (sufficient to spot
        // a misnamed-header bug like the Weave `x-weave-auth` regression).
        // A server turn's folder names a server path: it stays out of the log.
        let project_logged = if on_server {
            "(server)"
        } else {
            self.project_path.as_str()
        };
        tracing::info!(
            target: "fleetify::bridges::claude",
            session = %self.session_id,
            project = %project_logged,
            model_override = ?ctx.model_override,
            base_url_override = ?ctx.base_url_override,
            proxy_headers = ?forwarded_header_names,
            "claude bridge spawn"
        );
        let mut child = command.spawn()?;
        // Claude Code lists a running `claude -p` like a session in one of
        // the user's terminals. This one is Fleetify's own, and says so
        // until it has exited, so the listing of sessions open elsewhere
        // leaves it out. In a container the child is the `docker exec`
        // client, and the CLI behind it has a process id of its own; on a
        // server it is the local ssh.
        let own_process = crate::services::cli_sessions::spawned::SpawnedPid::register(
            child.id().filter(|_| !in_container && !on_server),
        );
        // Graceful instead of .expect("piped stdout"): a missing stdout pipe
        // (e.g. Windows handle/pipe exhaustion when ~100 child processes are
        // live under a heavy fleet) fails THIS turn with a surfaced error
        // instead of panicking the bridge task and — under panic=abort —
        // taking the whole backend (and all other agents) down with it.
        let stdout = child.stdout.take().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "claude bridge: child stdout pipe missing",
            )
        })?;
        let stderr = child.stderr.take();
        // Hand over the prompt and close stdin, which tells the CLI the
        // prompt is complete. From a task: a prompt bigger than the pipe
        // buffer would otherwise block here until the CLI reads it.
        if let Some(mut stdin) = child.stdin.take() {
            let prompt = message.to_string();
            let session = self.session_id.clone();
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                if let Err(e) = stdin.write_all(prompt.as_bytes()).await {
                    // The CLI exited before reading it (bad flag, no auth):
                    // its own error is what the turn reports.
                    tracing::warn!(
                        target: "fleetify::bridges::claude",
                        session = %session,
                        error = %e,
                        "could not write the prompt to claude's stdin"
                    );
                }
            });
        }
        *self.child.lock().await = Some(child);

        let (tx, rx) = tokio::sync::mpsc::channel::<BridgeEvent>(256);
        let our_id = self.session_id.clone();
        let child_h = self.child.clone();
        let aborted = self.aborted.clone();
        // Latency probe: time from this spawn to the first event the CLI emits
        // (the per-turn cold-start the Latency audit flagged as the dominant
        // actual-latency term). Logged once per turn.
        let spawn_t = std::time::Instant::now();

        tokio::spawn(async move {
            let _ = tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;
            // Drain stderr while the CLI runs. Read only after it exited, a
            // CLI that writes more than a pipe buffer there blocks on the
            // full pipe, never closes stdout, and the turn hangs.
            let stderr_task = stderr.map(|pipe| tokio::spawn(read_stderr_capped(pipe)));
            let mut st = ParseState::new(our_id);
            let reached_eof = pump(stdout, &mut st, &tx, &aborted, spawn_t, None).await;
            // Take the child out rather than waiting under the lock, which
            // `abort` needs. If we stopped reading before EOF (Stop, a read
            // error), nobody drains stdout any more: kill it instead of
            // waiting on a CLI that may block on a full pipe.
            let child = child_h.lock().await.take();
            let code = match child {
                Some(mut c) => {
                    if !reached_eof {
                        let _ = c.start_kill();
                    }
                    c.wait().await.ok().and_then(|s| s.code())
                }
                None => None,
            };
            // The CLI has exited: its MCP config goes now, and its process
            // id is no longer Fleetify's.
            drop(mcp_config);
            drop(own_process);
            // On a server, ssh's own errors name the host: logged at debug.
            report_failed_exit(code, st.login_required, stderr_task, &tx, on_server).await;
            let _ = tx
                .send(BridgeEvent::Status {
                    status: "done".into(),
                })
                .await;
        });

        Ok(rx)
    }

    pub async fn abort(&self) {
        self.aborted
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // In a container the child we hold is the host `docker exec` CLIENT.
        // Killing it does NOT stop the process on the other side — docker
        // exec does not propagate client death — so Stop used to leave the
        // agent running, and billing. Kill inside first, then the client.
        // On a server the child is the local ssh, and killing it leaves the
        // agent there to the watchdog: the run's kill goes first.
        match crate::services::exec_target::parse(&self.project_path) {
            crate::services::exec_target::ExecTarget::Container { id, .. } => {
                crate::services::container::lifecycle::kill_in_container(&id, &self.session_id)
                    .await;
            }
            crate::services::exec_target::ExecTarget::Ssh { .. } => {
                crate::services::remote::run::stop_runs(&self.session_id);
            }
            _ => {}
        }
        if let Some(c) = self.child.lock().await.as_mut() {
            let _ = c.start_kill();
        }
    }
}

#[cfg(test)]
mod tests;
