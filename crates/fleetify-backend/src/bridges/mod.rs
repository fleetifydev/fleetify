//! Agent bridges. Phase 1d: ClaudeBridge (subprocess `claude
//! --output-format stream-json`). Codex/OpenAI/SDK bridges are
//! Phase 2 (spec II.6). The normalized `BridgeEvent` is the exact wire
//! shape the `/ws/sessions` handler forwards (unchanged React client).

pub mod account_env;
pub mod acp;
pub mod acp_agent;
pub mod agentic_runner;
pub mod antigravity;
pub mod antigravity_sdk;
pub mod claude;
pub mod codex;
pub mod codex_client;
pub mod cursor;
pub mod github_copilot;
pub mod grok_cli;
pub mod hermes;
pub mod interactive;
pub mod kimi;
pub mod openai;
pub mod openai_compat;
pub mod openai_compat_tools;
pub mod opencode;
pub mod permission;
pub mod perplexity;
pub mod pi;
pub mod sse;
pub mod stderr_tail;
pub mod usage;

use std::sync::Arc;

use http::HeaderMap;

/// Per-request override for a bridge. When `None`/empty, the bridge uses
/// its own construction-time defaults (env vars, hardcoded URLs, etc.).
/// Populated by the routing orchestrator (Task 16) when intelligent
/// routing is active.
#[derive(Debug, Clone, Default)]
pub struct BridgeContext {
    /// Overrides the bridge's outbound HTTP base URL.
    /// HTTP bridges apply directly; CLI bridges translate to env vars
    /// (`OPENAI_BASE_URL`, `ANTHROPIC_BASE_URL`, `GEMINI_API_BASE`).
    pub base_url_override: Option<String>,
    /// Extra headers attached to outbound requests. HTTP bridges merge
    /// these into their request builder; CLI bridges currently ignore
    /// (CLIs negotiate their own auth).
    pub extra_headers: HeaderMap,
    /// Overrides the bridge's model selection. HTTP bridges substitute
    /// into the request body; Claude CLI passes via `--model`. The Codex
    /// CLI may not honour runtime model override — flag as a
    /// known limitation but don't block.
    pub model_override: Option<String>,
    /// Multi-account: HOME path for the selected account. Used only where
    /// Fleetify itself writes an agent's files: the Antigravity CLI's folder
    /// trust, in that account's agy settings. The subprocess env comes from
    /// `account_env`. `None` ⇒ System account.
    pub home_override: Option<std::path::PathBuf>,
    /// Env vars to set on the spawned CLI subprocess so it reads the selected
    /// account's credentials — `CLAUDE_CONFIG_DIR=<dir>` for config-dir agents
    /// (claude/codex), or a full HOME/XDG/AppData bundle for the rest. Empty
    /// for System. Resolved by `services::accounts::resolve_env`.
    pub account_env: Vec<(String, String)>,
    /// Multi-account isolation for HTTP providers: which labeled keychain key
    /// to use (`None`/`"system"` ⇒ the legacy/default key). CLI bridges ignore
    /// this (they isolate via `home_override`).
    pub account_id: Option<String>,
    /// Tier B of the container credential strategy: the session opted in to
    /// mounting this provider's own credential directory into the container.
    /// Ignored for host sessions. Defaults to false — it carries a host login
    /// across the boundary, so it is never implicit.
    pub container_mount_credentials: bool,
}

/// Tool-dispatch wrapper used by the `/ws/sessions` send flow (parity
/// with chat.py picking ClaudeBridge / SdkBridge / OpenAIBridge / Codex
/// by `session.tool`). Codex is an honest deferred stub (Phase 2
/// follow-up) that emits a clear "not implemented" + done.
#[derive(Clone)]
pub enum AnyBridge {
    Claude(Arc<claude::ClaudeBridge>),
    OpenAI(Arc<openai::OpenAIBridge>),
    Codex(Arc<codex::CodexBridge>),
    /// Shared driver for every OpenAI-compatible cloud provider in the
    /// catalog (DeepSeek, Grok, NVIDIA NIM, Kimi-API, Gemini-API,
    /// Ollama, plus OpenAI itself going forward). Provider id lives on
    /// the inner bridge so we can preserve isolation in error messages
    /// + telemetry without N near-identical enum variants.
    OpenAICompat(Arc<openai_compat::OpenAICompatBridge>),
    /// Perplexity (Sonar) gets its own variant because it ALSO emits
    /// citations / search_results alongside the text delta — bridges
    /// see those as new `BridgeEvent`s, the renderer parks them under
    /// the assistant bubble.
    Perplexity(Arc<perplexity::PerplexityBridge>),
    /// Kimi (Moonshot) Code CLI over ACP (`kimi acp`). Shares the
    /// `AcpClient` with the other ACP bridges; spawns plain `kimi acp`
    /// (no model/approval flags), authenticates out-of-band (`kimi` →
    /// `/login`), and attaches MCP over `session/new`.
    Kimi(Arc<kimi::KimiBridge>),
    /// OpenCode CLI over ACP (`opencode acp`). Shares the `AcpClient` with
    /// the other ACP bridges; skips the ACP `authenticate` step and supports
    /// runtime model switching via `session/set_config_option`.
    OpenCode(Arc<opencode::OpenCodeBridge>),
    /// Hermes Agent over ACP (`hermes acp`). Forked from the OpenCode bridge;
    /// switches models via `session/set_model` and modes via `session/set_mode`,
    /// and prepends a system prompt as a leading text block.
    Hermes(Arc<hermes::HermesBridge>),
    /// Cursor CLI over ACP (`cursor-agent acp`). Forked from the OpenCode
    /// bridge — same live model/config switching + session resume; additionally
    /// answers Cursor's blocking `cursor/ask_question` / `cursor/create_plan`
    /// extension methods (routed to a renderer card via the chat router).
    Cursor(Arc<cursor::CursorBridge>),
    /// Grok Build CLI over ACP (`grok agent stdio`). Forked from the Cursor
    /// bridge — same live model/config switching + session resume. Auth is via
    /// an injected `XAI_API_KEY` env (no ACP `authenticate`); MCP is filtered to
    /// http/sse only (grok rejects stdio MCP entries).
    GrokCli(Arc<grok_cli::GrokCliBridge>),
    /// Antigravity SDK — the Python `google-antigravity` package, driven
    /// from a sidecar process, with API-key auth. The Antigravity CLI
    /// (`agy acp`) runs on [`AnyBridge::AcpAgent`].
    AntigravitySdk(Arc<antigravity_sdk::AntigravitySdkBridge>),
    /// Provider-agnostic agentic runner. Wraps any `ToolAdapter`
    /// (OpenAI-compat today; Anthropic/Gemini-direct/others slot in
    /// without enum churn) and drives the shared `drive_agentic_loop`,
    /// translating `TurnEvent` → `BridgeEvent` so the WS handler stays
    /// untouched. Dispatched by `chat.rs` when the session opts into
    /// tool use via `permission_mode = "acceptEdits"` (Chat-mode tools)
    /// or `"bypassPermissions"` (Autonomous tools).
    Agentic(Arc<agentic_runner::AgenticBridgeRunner>),
    /// GitHub Copilot CLI — ACP bridge (mirrors the other ACP agents).
    /// Spawns `copilot --acp --stdio` and drives the shared AcpClient.
    GitHubCopilot(Arc<github_copilot::GitHubCopilotBridge>),
    /// Every agent that speaks ACP the standard way (Kilo, Cline, Qwen Code,
    /// Goose, Kiro, oh-my-pi, OpenClaw): one bridge, configured per agent by
    /// an `acp_agent::AcpProfile`.
    AcpAgent(Arc<acp_agent::AcpAgentBridge>),
    /// Pi over its own JSONL RPC mode (`pi --mode rpc`): it has no ACP.
    Pi(Arc<pi::PiBridge>),
}

impl AnyBridge {
    pub async fn send_message(
        &self,
        msg: &str,
        ctx: BridgeContext,
    ) -> anyhow::Result<tokio::sync::mpsc::Receiver<BridgeEvent>> {
        match self {
            AnyBridge::Claude(b) => b.send_message(msg, ctx).await,
            AnyBridge::OpenAI(b) => b.send_message(msg, ctx).await,
            AnyBridge::Codex(b) => b.send_message(msg, ctx).await,
            AnyBridge::OpenAICompat(b) => b.send_message(msg, ctx).await,
            AnyBridge::Perplexity(b) => b.send_message(msg, ctx).await,
            AnyBridge::Kimi(b) => b.send_message(msg, ctx).await,
            AnyBridge::OpenCode(b) => b.send_message(msg, ctx).await,
            AnyBridge::Hermes(b) => b.send_message(msg, ctx).await,
            AnyBridge::Cursor(b) => b.send_message(msg, ctx).await,
            AnyBridge::GrokCli(b) => b.send_message(msg, ctx).await,
            AnyBridge::AntigravitySdk(b) => b.send_message(msg, ctx).await,
            AnyBridge::Agentic(b) => b.send_message(msg, ctx).await,
            AnyBridge::GitHubCopilot(b) => b.send_message(msg, ctx).await,
            AnyBridge::AcpAgent(b) => b.send_message(msg, ctx).await,
            AnyBridge::Pi(b) => b.send_message(msg, ctx).await,
        }
    }
    pub async fn abort(&self) {
        match self {
            AnyBridge::Claude(b) => b.abort().await,
            AnyBridge::OpenAI(b) => b.abort().await,
            AnyBridge::Codex(b) => b.abort().await,
            AnyBridge::OpenAICompat(b) => b.abort().await,
            AnyBridge::Perplexity(b) => b.abort().await,
            AnyBridge::Kimi(b) => b.abort().await,
            AnyBridge::OpenCode(b) => b.abort().await,
            AnyBridge::Hermes(b) => b.abort().await,
            AnyBridge::Cursor(b) => b.abort().await,
            AnyBridge::GrokCli(b) => b.abort().await,
            AnyBridge::AntigravitySdk(b) => b.abort().await,
            AnyBridge::Agentic(b) => b.abort().await,
            AnyBridge::GitHubCopilot(b) => b.abort().await,
            AnyBridge::AcpAgent(b) => b.abort().await,
            AnyBridge::Pi(b) => b.abort().await,
        }
    }
    /// claude_session_id (if the agent emitted one in `init`). For
    /// non-Claude bridges this is `None` — no resumable session.
    pub fn claude_session_id(&self) -> Option<String> {
        match self {
            AnyBridge::Claude(b) => b.claude_session_id.clone(),
            AnyBridge::GitHubCopilot(b) => {
                // ACP session id surfaces as `claude_session_id` for renderer parity.
                b.acp_session_id.try_lock().ok().and_then(|g| g.clone())
            }
            _ => None,
        }
    }

    /// Switch the live session's model, returning the refreshed model list as
    /// a `[{id, label}]` array. Only OpenCode supports mid-session switching
    /// today (its ACP `session/set_config_option`); other bridges error so
    /// the caller can surface a clear message.
    pub async fn set_model(&self, model_id: &str) -> anyhow::Result<Value> {
        match self {
            AnyBridge::OpenCode(b) => {
                let models = b.set_model(model_id).await?;
                Ok(opencode::models_to_json(&models))
            }
            AnyBridge::Cursor(b) => {
                let models = b.set_model(model_id).await?;
                Ok(cursor::models_to_json(&models))
            }
            AnyBridge::GrokCli(b) => {
                let models = b.set_model(model_id).await?;
                Ok(grok_cli::models_to_json(&models))
            }
            AnyBridge::Hermes(b) => {
                let models = b.set_model(model_id).await?;
                Ok(hermes::models_to_json(&models))
            }
            AnyBridge::AcpAgent(b) => {
                let models = b.set_model(model_id).await?;
                Ok(acp_agent::models_to_json(&models))
            }
            AnyBridge::Pi(b) => {
                let models = b.set_model(model_id).await?;
                Ok(pi::models_to_json(&models))
            }
            _ => Err(anyhow::anyhow!(
                "mid-session model switching is not supported for this agent"
            )),
        }
    }

    /// Set an arbitrary live-session config option (e.g. `effort`, `mode`).
    /// OpenCode-only today; returns the refreshed model list as `[{id,label}]`.
    pub async fn set_config(&self, config_id: &str, value: &str) -> anyhow::Result<Value> {
        match self {
            AnyBridge::OpenCode(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(opencode::models_to_json(&models))
            }
            AnyBridge::Cursor(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(cursor::models_to_json(&models))
            }
            AnyBridge::GrokCli(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(grok_cli::models_to_json(&models))
            }
            AnyBridge::Hermes(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(hermes::models_to_json(&models))
            }
            AnyBridge::AcpAgent(b) => {
                let models = b.set_config(config_id, value).await?;
                Ok(acp_agent::models_to_json(&models))
            }
            _ => Err(anyhow::anyhow!(
                "live config switching is not supported for this agent"
            )),
        }
    }
}

use serde_json::{json, Value};

/// Parse a session's `tool_overrides` JSON string into a normalized
/// tool-name → decision map (keys + values lowercased). Returns an empty
/// map on absent/invalid input — a bad override must never break dispatch.
pub fn parse_tool_overrides(raw: Option<&str>) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let Some(s) = raw else { return map };
    if let Ok(serde_json::Value::Object(obj)) = serde_json::from_str::<serde_json::Value>(s) {
        for (k, v) in obj {
            if let Some(decision) = v.as_str() {
                map.insert(k.to_lowercase(), decision.to_lowercase());
            }
        }
    }
    map
}

/// The ACP tool kind an override key stands for: the key itself when it is
/// a kind, else the kind of the agent tool it names (the matrix vocabulary in
/// `capabilities::tool_matrix`). MCP keys name no kind.
fn override_kind(key: &str) -> Option<&'static str> {
    Some(match key {
        "read" => "read",
        "edit" | "write" => "edit",
        "delete" => "delete",
        "move" => "move",
        "search" | "glob" | "grep" => "search",
        "execute" | "bash" | "shell" => "execute",
        "fetch" | "webfetch" | "websearch" => "fetch",
        _ => return None,
    })
}

/// Decision for an ACP permission request (`tool_call` is its `toolCall`)
/// under an overrides map: `Some(true)` forces allow, `Some(false)` forces
/// deny, `None` leaves it to the mode.
///
/// An allow applies through the request's `kind` only. The title and name
/// are the agent's own words, so matching them would let the agent pick which
/// allow applies. A deny applies through the kind or a title or name equal to
/// the denied tool, since refusing is always safe, and wins over an allow.
pub fn acp_override_decision(
    overrides: &std::collections::HashMap<String, String>,
    tool_call: Option<&Value>,
) -> Option<bool> {
    let field = |k: &str| {
        tool_call
            .and_then(|c| c.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase()
    };
    let kind = field("kind");
    let names = [field("title"), field("name")];
    let by_kind = |key: &str| !kind.is_empty() && override_kind(key) == Some(kind.as_str());
    let by_name = |key: &str| names.iter().any(|n| !n.is_empty() && n == key);
    let decided = |want: &str, matches: &dyn Fn(&str) -> bool| {
        overrides
            .iter()
            .any(|(key, decision)| decision == want && matches(key))
    };
    if decided("deny", &|key| by_kind(key) || by_name(key)) {
        return Some(false);
    }
    if decided("allow", &by_kind) {
        return Some(true);
    }
    None
}

/// Expand Windows `%VAR%` references using `lookup` (injected for testability).
/// Unknown / unterminated vars are left verbatim; `%%` collapses to a literal
/// `%`. Registry PATH values are `REG_EXPAND_SZ`, which `winreg` returns
/// unexpanded, so the canonical PATH must be expanded before use.
#[cfg(windows)]
fn expand_windows_vars(s: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let name = &after[..j];
                match (name.is_empty(), lookup(name)) {
                    (true, _) => out.push('%'), // "%%" → literal %
                    (false, Some(v)) => out.push_str(&v),
                    (false, None) => {
                        // Unknown var: keep the literal `%NAME%`.
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[j + 1..];
            }
            None => {
                // No closing `%` — emit the remainder verbatim.
                out.push('%');
                out.push_str(after);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Assemble the canonical PATH: `node_dir` (if known) first, then Machine then
/// User entries, trimmed, with empty + case-insensitive-duplicate segments
/// dropped. Pure so the assembly is unit-testable without the registry.
#[cfg(windows)]
fn clean_path(machine: &str, user: &str, node_dir: Option<&str>) -> String {
    let mut seen = std::collections::HashSet::<String>::new();
    let mut out: Vec<String> = Vec::new();
    for raw in node_dir
        .into_iter()
        .chain(machine.split(';'))
        .chain(user.split(';'))
    {
        let e = raw.trim();
        if e.is_empty() {
            continue;
        }
        if seen.insert(e.to_ascii_lowercase()) {
            out.push(e.to_string());
        }
    }
    out.join(";")
}

/// The PATH a *fresh* process gets: the Machine + User registry `Path`,
/// env-expanded, deduped, with Node's own directory ensured present. `None`
/// when both registry reads fail.
#[cfg(windows)]
fn canonical_windows_path() -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;
    let read = |root, sub: &str| -> String {
        RegKey::predef(root)
            .open_subkey(sub)
            .ok()
            .and_then(|k| k.get_value::<String, _>("Path").ok())
            .unwrap_or_default()
    };
    let machine = read(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
    );
    let user = read(HKEY_CURRENT_USER, "Environment");
    if machine.is_empty() && user.is_empty() {
        return None;
    }
    let lookup = |k: &str| std::env::var(k).ok();
    let machine = expand_windows_vars(&machine, lookup);
    let user = expand_windows_vars(&user, lookup);
    let node_dir = which::which("node")
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_string_lossy().into_owned()));
    Some(clean_path(&machine, &user, node_dir.as_deref()))
}

/// Hand a spawned CLI agent the user's *canonical* PATH (the Machine + User
/// registry PATH a fresh terminal gets) instead of the runtime PATH our deep
/// launch chain (npm → cross-env → tauri → cargo) bloats to ~17k chars / ~180
/// entries on a dev box. The agents' npm `.cmd` shims — and the agents' own
/// internal `chcp` / shell-outs — run under cmd.exe, which truncates a PATH
/// over 8191 chars and drops `node` / `git`, killing the agent at startup
/// ("ACP stream closed: 'node' is not recognized"). The canonical PATH (~2.5k
/// chars) carries node + System32 + git within the limit. No-op on non-Windows
/// (no cmd.exe PATH-length truncation) and when the registry read fails (the
/// child then keeps the inherited PATH — prior behaviour).
pub fn apply_clean_path(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        if let Some(path) = canonical_windows_path() {
            cmd.env("PATH", path);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Normalized event (parity with `ClaudeBridgeEvent`). `to_json()` is the
/// exact `{type, …}` envelope sent over the chat WebSocket.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeEvent {
    Status {
        status: String,
    },
    Init {
        session_id: String,
        claude_session_id: Option<String>,
        model: String,
        tools_count: usize,
    },
    MessageDelta {
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolStart {
        tool_id: String,
        name: String,
        input: Value,
    },
    ToolUpdate {
        tool_id: String,
        input: Value,
    },
    ToolEnd {
        tool_id: String,
        output: String,
        is_error: bool,
    },
    Cost {
        usage: Value,
        cost_usd: f64,
        model: String,
    },
    Error {
        error: String,
    },
    CompactBoundary {
        compact_metadata: Value,
    },
    /// Web citation emitted by search-grounded providers (Perplexity
    /// Sonar). Renderer renders these as a CitationCard under the
    /// assistant bubble; multiple Citation events accumulate into the
    /// same card client-side.
    Citation {
        url: String,
        title: Option<String>,
        snippet: Option<String>,
    },
    /// Richer search-result row from providers that surface them
    /// separately from citations (Perplexity's `search_results` field).
    /// Carries an explicit title + optional date so the card can render
    /// "Article — Site — 2026-01-01" rows.
    SearchResult {
        url: String,
        title: String,
        snippet: Option<String>,
        date: Option<String>,
    },
    /// The agentic loop's permission gate is asking the user to approve
    /// a write/shell tool that the session's mode flagged as Ask. The
    /// renderer shows an inline approve/deny dialog tied to `call_id`;
    /// clicking either button POSTs back to
    /// `/api/chat/permission_response`, which resolves the gate's
    /// pending oneshot and the loop continues. `tool_name` + `input`
    /// are included so the dialog can summarise the action.
    PermissionRequest {
        call_id: String,
        tool_name: String,
        input: Value,
    },
    /// Live, per-session model catalog surfaced by an agent that sources its
    /// models at runtime rather than from the static provider catalog
    /// (OpenCode). `models` is an array of `{id, label}`; `current` is the
    /// active model id. The renderer renders these in the composer's model
    /// picker and round-trips a `model_switch` command to change them.
    AvailableModels {
        models: Value,
        current: String,
    },
    /// Slash commands the agent advertises at runtime (OpenCode's
    /// `available_commands_update`). `commands` is an array of
    /// `{name, description}`; the composer merges them into its slash menu.
    SlashCommands {
        commands: Value,
    },
    /// The bridge needs the user to complete an external sign-in
    /// flow before it can produce a reply. The shell intercepts
    /// this event to open `url` in the OS browser (flipping
    /// `opened_in_browser` to true on success), then forwards it
    /// to the renderer which renders an info card. The bridge
    /// itself always emits `opened_in_browser: false`.
    AuthRequired {
        /// Logical provider id for routing (`"antigravity"` for now;
        /// future bridges can reuse this variant).
        provider: String,
        /// The exact URL the user should visit. Forwarded verbatim
        /// to the renderer so the "Open sign-in" fallback button
        /// can use it when shell-open failed.
        url: String,
        /// Set true by the shell layer after a successful OS-browser
        /// open. Bridge always emits false.
        opened_in_browser: bool,
    },
    /// The agent can't answer because it isn't signed in, and recovery is a
    /// sign-in outside the chat (not an in-chat OOB code like `AuthRequired`):
    /// the agent's login command, or an API key for the Antigravity SDK.
    /// Emitted instead of `Error` (or, for Claude Code, instead of the
    /// "Not logged in · Please run /login" reply). The renderer shows a
    /// sign-in card for the provider and re-sends the user's prompt once the
    /// sign-in succeeds.
    LoginRequired {
        /// Catalog id of the CLI agent (`"claude-code"`, `"grok-build"`, …):
        /// selects the login command (`cli_auth::login_spec`) and branding.
        provider: String,
        /// What the agent said, when it said something (shown on the card).
        detail: Option<String>,
    },
    /// How the agent's account is billed and how much of its plan's usage windows it has used
    /// (see `bridges::usage`). On a subscription the windows are what runs out, not dollars;
    /// the renderer shows them instead of an API-priced cost. Any field may be absent.
    /// What the session runs with, as its agent starts it: the CLI's version, the permission mode,
    /// its MCP servers and their status, and the tools, skills, plugins and sub-agents it has.
    Env {
        detail: Value,
    },
    /// How the turn went: how long it took (`duration_ms`, `api_ms`, `ttft_ms`), how many model
    /// calls (`turns`), why it stopped (`stop_reason`), permissions it was denied (`denied`: tool
    /// names), and its tokens per model (`models`: [{model, input, output, cache_read,
    /// cache_write, web_searches}]). Fields an agent does not report are absent.
    TurnStats {
        detail: Value,
    },
    /// What the agent is going through right now that is not a step of its own: an API retry
    /// (`retry` {attempt, max, delay_ms, error, status}), compacting its conversation
    /// (`compacting`, then `compacted` {ok}), a model switch (`fallback` {from, to}), or its
    /// thinking so far (`thinking` {tokens}). `idle` clears it. Without this the agent looks frozen.
    Live {
        kind: String,
        detail: Value,
    },
    /// How full the session's context window is after the turn: the last request's tokens
    /// (what the model holds now) against the model's window. Near the top the agent compacts.
    Context {
        used: u64,
        window: u64,
    },
    Usage {
        /// the agent (`"claude"`, `"codex"`)
        provider: String,
        /// `"subscription"` or `"api"`, when the agent said
        billing: Option<String>,
        /// the subscription's plan, when known
        plan: Option<String>,
        /// `[{id, used, resets_at, status, minutes, overage}]`
        windows: Value,
    },
}

/// End `child` and everything it started. On Windows an agent installed as a
/// `.cmd` shim runs as cmd → powershell → node, and killing cmd (all that
/// `kill_on_drop` does) leaves the rest running. Closing the agent's stdin
/// should end it, and does from a console process, but inside the app Cursor's
/// node lived on until the app quit. `taskkill /T` ends the whole tree while
/// cmd still ties it together. Elsewhere the child is the agent itself.
pub(crate) async fn end_process_tree(child: &mut tokio::process::Child) {
    #[cfg(windows)]
    if let Some(pid) = child.id() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let _ = fleetify_core::process::tokio_command(format!(r"{root}\System32\taskkill.exe"))
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await;
    }
    let _ = child.start_kill();
}

/// The sign-in verdict of a turn so far, after one more event: `Some(false)`
/// once the agent has asked for a sign-in (that wins, even after output: a
/// session can lapse mid-turn), else `Some(true)` once the model answered.
pub fn turn_sign_in(verdict: Option<bool>, ev: &BridgeEvent) -> Option<bool> {
    match (verdict, ev.sign_in_evidence()) {
        (Some(false), _) => Some(false),
        (verdict, None) => verdict,
        (_, evidence) => evidence,
    }
}

impl BridgeEvent {
    /// What this event says about the agent's sign-in: `Some(false)` when it
    /// asks for one, `Some(true)` when the model is answering (a signed-out
    /// agent never gets that far), else `None`. `Init` says nothing: Claude
    /// Code announces a session before it finds out it's signed out.
    pub fn sign_in_evidence(&self) -> Option<bool> {
        match self {
            BridgeEvent::LoginRequired { .. } => Some(false),
            BridgeEvent::MessageDelta { .. }
            | BridgeEvent::Thinking { .. }
            | BridgeEvent::ToolStart { .. } => Some(true),
            _ => None,
        }
    }

    /// The event for an agent that failed with `err`: a sign-in card when the
    /// agent says it isn't signed in (`acp::is_sign_in_error`), else
    /// `fallback` as an error.
    pub fn sign_in_or_error(provider: &str, err: &str, fallback: String) -> Self {
        if acp::is_sign_in_error(err) {
            BridgeEvent::LoginRequired {
                provider: provider.to_string(),
                detail: Some(err.to_string()),
            }
        } else {
            BridgeEvent::Error { error: fallback }
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            BridgeEvent::Status { status } => json!({"type": "status", "status": status}),
            BridgeEvent::Init {
                session_id,
                claude_session_id,
                model,
                tools_count,
            } => json!({
                "type": "init", "session_id": session_id,
                "claude_session_id": claude_session_id, "model": model,
                "tools_count": tools_count
            }),
            BridgeEvent::MessageDelta { text } => {
                json!({"type": "message_delta", "delta": {"type": "text", "text": text}})
            }
            BridgeEvent::Thinking { text } => json!({"type": "thinking", "text": text}),
            BridgeEvent::ToolStart {
                tool_id,
                name,
                input,
            } => {
                json!({"type": "tool_start", "tool_id": tool_id, "name": name, "input": input})
            }
            BridgeEvent::ToolUpdate { tool_id, input } => {
                json!({"type": "tool_update", "tool_id": tool_id, "input": input})
            }
            BridgeEvent::ToolEnd {
                tool_id,
                output,
                is_error,
            } => json!({
                "type": "tool_end", "tool_id": tool_id, "output": output, "is_error": is_error
            }),
            BridgeEvent::Cost {
                usage,
                cost_usd,
                model,
            } => {
                json!({"type": "cost", "usage": usage, "cost_usd": cost_usd, "model": model})
            }
            BridgeEvent::Error { error } => json!({"type": "error", "error": error}),
            BridgeEvent::Env { detail } => json!({"type": "env", "env": detail}),
            BridgeEvent::TurnStats { detail } => {
                let mut v = detail.clone();
                if let Value::Object(ref mut m) = v {
                    m.insert("type".into(), json!("turn_stats"));
                }
                v
            }
            BridgeEvent::Live { kind, detail } => {
                json!({"type": "live", "kind": kind, "detail": detail})
            }
            BridgeEvent::Context { used, window } => {
                json!({"type": "context", "used": used, "window": window})
            }
            BridgeEvent::Usage {
                provider,
                billing,
                plan,
                windows,
            } => {
                json!({"type": "usage", "provider": provider, "billing": billing, "plan": plan, "windows": windows})
            }
            BridgeEvent::CompactBoundary { compact_metadata } => {
                json!({"type": "compact_boundary", "compact_metadata": compact_metadata})
            }
            BridgeEvent::Citation {
                url,
                title,
                snippet,
            } => json!({
                "type": "citation",
                "url": url,
                "title": title,
                "snippet": snippet,
            }),
            BridgeEvent::SearchResult {
                url,
                title,
                snippet,
                date,
            } => json!({
                "type": "search_result",
                "url": url,
                "title": title,
                "snippet": snippet,
                "date": date,
            }),
            BridgeEvent::PermissionRequest {
                call_id,
                tool_name,
                input,
            } => json!({
                "type": "permission_request",
                // `id` (not `call_id`) on the wire so the renderer reuses
                // its existing PermissionRequest store entry + dialog
                // component shape from the CLI-MCP flow. Backend keeps
                // `call_id` internally for clarity.
                "id": call_id,
                "tool_name": tool_name,
                "input": input,
            }),
            BridgeEvent::AvailableModels { models, current } => json!({
                "type": "available_models_update",
                "models": models,
                "current_model": current,
            }),
            BridgeEvent::SlashCommands { commands } => json!({
                "type": "slash_commands_update",
                "commands": commands,
            }),
            BridgeEvent::AuthRequired {
                provider,
                url,
                opened_in_browser,
            } => json!({
                "type": "auth_required",
                "provider": provider,
                "url": url,
                "opened_in_browser": opened_in_browser,
            }),
            BridgeEvent::LoginRequired { provider, detail } => {
                let mut v = json!({
                    "type": "login_required",
                    "provider": provider,
                });
                if let Some(d) = detail {
                    v["detail"] = json!(d);
                }
                v
            }
        }
    }
}

impl serde::Serialize for BridgeEvent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_required_serialises_to_wire_shape() {
        let ev = BridgeEvent::LoginRequired {
            provider: "grok-build".into(),
            detail: None,
        };
        assert_eq!(
            ev.to_json(),
            serde_json::json!({"type": "login_required", "provider": "grok-build"})
        );
        let ev = BridgeEvent::LoginRequired {
            provider: "claude-code".into(),
            detail: Some("Not logged in · Please run /login".into()),
        };
        assert_eq!(
            ev.to_json(),
            serde_json::json!({
                "type": "login_required",
                "provider": "claude-code",
                "detail": "Not logged in · Please run /login",
            })
        );
    }

    /// A Windows system program by absolute path. Other tests pad PATH past
    /// cmd's limit while they run, so nothing here may depend on it.
    #[cfg(windows)]
    fn system32(program: &str) -> String {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        format!(r"{root}\System32\{program}")
    }

    /// How many `ping`s to `addr` are running (Windows).
    #[cfg(windows)]
    fn pings_to(addr: &str) -> usize {
        let query = format!(
            "@(Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object {{ $_.CommandLine -match '{}' }}).Count",
            addr.replace('.', "\\.")
        );
        let out =
            fleetify_core::process::command(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
                .args(["-NoProfile", "-Command", &query])
                .output()
                .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .unwrap_or(0)
    }

    /// Poll `done` until it holds or `secs` of wall-clock time pass.
    #[cfg(windows)]
    async fn within(secs: u64, done: impl Fn() -> bool) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        while std::time::Instant::now() < deadline {
            if done() {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        done()
    }

    /// An agent installed as a `.cmd` shim runs as cmd → powershell → node.
    /// Killing cmd, which is what kill_on_drop does, leaves the rest running.
    #[cfg(windows)]
    #[tokio::test]
    async fn ending_a_process_takes_everything_it_started() {
        // The grandchild pings an address no other test uses, so it can be
        // told apart from every other process on the machine, for far longer
        // than the test waits.
        let addr = format!("127.13.{}.7", std::process::id() % 250);
        // Unquoted: Rust escapes inner quotes as `\"`, which cmd doesn't read,
        // and a System32 path has no spaces.
        let ping = system32("PING.EXE");
        let mut child = fleetify_core::process::tokio_command(system32("cmd.exe"))
            .args(["/C", &format!("{ping} -n 600 {addr} >NUL")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        assert!(
            within(15, || pings_to(&addr) > 0).await,
            "cmd never started the grandchild"
        );

        end_process_tree(&mut child).await;
        let gone = within(5, || pings_to(&addr) == 0).await;
        if !gone {
            // Don't leave it running for ten minutes after a failure.
            let _ = fleetify_core::process::command(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
                .args([
                    "-NoProfile",
                    "-Command",
                    &format!(
                        "Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object {{ $_.CommandLine -match '{}' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}",
                        addr.replace('.', "\\.")
                    ),
                ])
                .output();
        }
        assert!(gone, "the grandchild outlived its process tree");
    }

    #[test]
    fn a_turns_sign_in_verdict_comes_from_what_the_agent_did() {
        let init = BridgeEvent::Init {
            session_id: "s1".into(),
            claude_session_id: None,
            model: "m".into(),
            tools_count: 0,
        };
        let asked = BridgeEvent::LoginRequired {
            provider: "claude-code".into(),
            detail: Some("Not logged in \u{b7} Please run /login".into()),
        };
        let answered = BridgeEvent::MessageDelta { text: "hi".into() };
        let thought = BridgeEvent::Thinking { text: "hm".into() };
        let done = BridgeEvent::Status {
            status: "done".into(),
        };
        let verdict = |evs: &[&BridgeEvent]| evs.iter().fold(None, |v, e| turn_sign_in(v, e));

        // Claude Code announces its session before it finds out it's signed out.
        assert_eq!(verdict(&[&init, &asked, &done]), Some(false));
        assert_eq!(verdict(&[&init, &answered, &done]), Some(true));
        assert_eq!(verdict(&[&init, &thought]), Some(true));
        // Grok's session can lapse mid-turn: the request to sign in wins.
        assert_eq!(verdict(&[&answered, &asked]), Some(false));
        // A turn that never reached the model says nothing either way.
        assert_eq!(verdict(&[&init, &done]), None);
    }

    // ── canonical PATH assembly (Windows: see apply_clean_path) ──────────────

    #[cfg(windows)]
    #[test]
    fn clean_path_puts_node_first_dedupes_and_drops_empties() {
        let machine = r"C:\Windows\System32;C:\Windows;C:\Program Files\Git\cmd";
        let user = r"C:\Windows\System32;;C:\Users\me\AppData\Roaming\npm"; // dup + empty
        let out = clean_path(machine, user, Some(r"C:\Program Files\nodejs"));
        let parts: Vec<&str> = out.split(';').collect();
        assert_eq!(parts[0], r"C:\Program Files\nodejs"); // node guaranteed first
                                                          // System32 appears once despite being in both Machine and User.
        assert_eq!(
            parts
                .iter()
                .filter(|p| p.eq_ignore_ascii_case(r"C:\Windows\System32"))
                .count(),
            1
        );
        assert!(!parts.iter().any(|p| p.is_empty())); // empty segment dropped
        assert!(parts.contains(&r"C:\Program Files\Git\cmd")); // real entries kept
        assert!(parts.contains(&r"C:\Users\me\AppData\Roaming\npm"));
    }

    #[cfg(windows)]
    #[test]
    fn clean_path_does_not_duplicate_node_already_present() {
        let out = clean_path(
            r"C:\Program Files\nodejs;C:\Windows\System32",
            "",
            Some(r"C:\Program Files\nodejs"),
        );
        assert_eq!(
            out.split(';')
                .filter(|p| p.eq_ignore_ascii_case(r"C:\Program Files\nodejs"))
                .count(),
            1
        );
    }

    #[cfg(windows)]
    #[test]
    fn expand_windows_vars_expands_known_keeps_unknown_and_literal_percent() {
        let lookup = |k: &str| match k {
            "SystemRoot" => Some(r"C:\Windows".to_string()),
            _ => None,
        };
        assert_eq!(
            expand_windows_vars(r"%SystemRoot%\System32;%NOPE%\x", lookup),
            r"C:\Windows\System32;%NOPE%\x"
        );
        assert_eq!(expand_windows_vars("100%% done", lookup), "100% done");
        assert_eq!(expand_windows_vars("no vars", lookup), "no vars");
    }

    // ── parse_tool_overrides ─────────────────────────────────────────────────

    #[test]
    fn parse_tool_overrides_valid_json_returns_lowercased_map() {
        let raw = r#"{"bash":"deny","Read":"allow","WebFetch":"ask"}"#;
        let m = parse_tool_overrides(Some(raw));
        assert_eq!(m.get("bash").map(String::as_str), Some("deny"));
        assert_eq!(m.get("read").map(String::as_str), Some("allow"));
        assert_eq!(m.get("webfetch").map(String::as_str), Some("ask"));
        // Original-case keys are gone (lowercased on insert).
        assert!(!m.contains_key("Read"));
    }

    #[test]
    fn parse_tool_overrides_invalid_json_returns_empty() {
        assert!(parse_tool_overrides(Some("{ THIS IS NOT VALID JSON")).is_empty());
    }

    #[test]
    fn parse_tool_overrides_none_returns_empty() {
        assert!(parse_tool_overrides(None).is_empty());
    }

    #[test]
    fn parse_tool_overrides_empty_string_returns_empty() {
        assert!(parse_tool_overrides(Some("")).is_empty());
    }

    // ── acp_override_decision ────────────────────────────────────────────────

    fn overrides(raw: &str) -> std::collections::HashMap<String, String> {
        parse_tool_overrides(Some(raw))
    }

    fn call(title: &str, kind: &str) -> Value {
        json!({"toolCallId": "c", "title": title, "kind": kind})
    }

    /// An allow applies through the request's kind, never through the title
    /// or name the agent chose.
    #[test]
    fn an_allow_applies_through_the_kind_only() {
        let m = overrides(r#"{"read":"allow","Shell":"allow"}"#);
        assert_eq!(
            acp_override_decision(&m, Some(&call("cat x", "read"))),
            Some(true)
        );
        assert_eq!(
            acp_override_decision(&m, Some(&call("ls", "execute"))),
            Some(true)
        );
        // A shell call titled "read" is still a shell call, and one the agent
        // calls "read" without a kind gets no allow.
        let m = overrides(r#"{"read":"allow"}"#);
        assert_eq!(
            acp_override_decision(&m, Some(&call("read", "execute"))),
            None
        );
        assert_eq!(
            acp_override_decision(&m, Some(&json!({"title": "read"}))),
            None
        );
        assert_eq!(
            acp_override_decision(&m, Some(&json!({"name": "read"}))),
            None
        );
        // Each matrix name stands for its kind.
        for (key, kind) in [
            ("bash", "execute"),
            ("edit", "edit"),
            ("Write", "edit"),
            ("glob", "search"),
            ("grep", "search"),
            ("webfetch", "fetch"),
            ("WebFetch", "fetch"),
            ("websearch", "fetch"),
        ] {
            let m = overrides(&format!(r#"{{"{key}":"allow"}}"#));
            assert_eq!(
                acp_override_decision(&m, Some(&call("x", kind))),
                Some(true),
                "{key}"
            );
        }
        // An MCP allow has no kind to match, so it allows nothing.
        let m = overrides(r#"{"Mcp":"allow","mcp_tool":"allow"}"#);
        assert_eq!(
            acp_override_decision(&m, Some(&call("mcp_tool", "other"))),
            None
        );
    }

    /// A deny applies through the kind, or through a title or name equal to
    /// the denied tool, since refusing is always safe.
    #[test]
    fn a_deny_applies_through_the_kind_or_a_name() {
        let m = overrides(r#"{"shell":"deny","mcp_tool":"deny"}"#);
        assert_eq!(
            acp_override_decision(&m, Some(&call("ls", "execute"))),
            Some(false)
        );
        assert_eq!(
            acp_override_decision(&m, Some(&json!({"name": "mcp_tool"}))),
            Some(false)
        );
        assert_eq!(
            acp_override_decision(&m, Some(&call("SHELL", "other"))),
            Some(false)
        );
        // A deny wins over an allow for the same call.
        let m = overrides(r#"{"bash":"allow","Shell":"deny"}"#);
        assert_eq!(
            acp_override_decision(&m, Some(&call("ls", "execute"))),
            Some(false)
        );
    }

    #[test]
    fn ask_absent_or_no_call_falls_through() {
        let m = overrides(r#"{"read":"ask"}"#);
        assert_eq!(acp_override_decision(&m, Some(&call("x", "read"))), None);
        assert_eq!(
            acp_override_decision(&overrides("{}"), Some(&call("x", "read"))),
            None
        );
        assert_eq!(
            acp_override_decision(&overrides(r#"{"read":"allow"}"#), None),
            None
        );
    }

    #[test]
    fn auth_required_serializes_with_snake_case_tag() {
        let ev = BridgeEvent::AuthRequired {
            provider: "antigravity".into(),
            url: "https://accounts.google.com/o/oauth2/auth?foo=1".into(),
            opened_in_browser: false,
        };
        let s = serde_json::to_string(&ev).unwrap();
        let v: serde_json::Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["type"], "auth_required");
        assert_eq!(v["provider"], "antigravity");
        assert_eq!(v["url"], "https://accounts.google.com/o/oauth2/auth?foo=1");
        assert_eq!(v["opened_in_browser"], false);
    }
}

#[cfg(test)]
mod any_bridge_tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn any_bridge_github_copilot_variant_exists() {
        let bridge = Arc::new(github_copilot::GitHubCopilotBridge::new(
            "test-session",
            "/tmp/test-project",
            "default",
            None,
            None,
            None,
        ));
        let any = AnyBridge::GitHubCopilot(bridge);
        assert!(any.claude_session_id().is_none());
    }
}

/// Refuse a non-host execution target for a bridge that cannot run anywhere
/// but the host, surfacing the provider's own reason.
///
/// Used by the Antigravity SDK bridge, which does substantial host-side work
/// around the spawn (a sidecar, config written next to the agent), so it
/// cannot simply be wrapped in `docker exec`.
/// Failing here names the reason and the fix; failing at the spawn produces
/// an opaque OS error instead.
pub(crate) fn refuse_non_host_target(project_path: &str) -> anyhow::Result<()> {
    use crate::services::exec_target::{parse, ExecTarget};
    match parse(project_path) {
        ExecTarget::Local => Ok(()),
        ExecTarget::Unsupported(reason) => anyhow::bail!("{reason}"),
        ExecTarget::Container { .. } => {
            // Provider id is not threaded down here, and the caller is the
            // Antigravity SDK, so read the reason off the CLI entry: the
            // SDK's is equivalent and the CLI's is the stricter of the two.
            let reason = match crate::services::container::spec_for("antigravity-cli")
                .map(|s| s.support)
            {
                Some(crate::services::container::ContainerSupport::Unsupported(r)) => r,
                _ => {
                    "This agent can't run inside a container. Switch the session to a local folder."
                }
            };
            anyhow::bail!("{reason}")
        }
    }
}
