//! What a turn's caller can override in a bridge.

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
    /// copying this provider's sign-in file into the container.
    /// Ignored for host sessions. Defaults to false — it carries a host login
    /// across the boundary, so it is never implicit.
    pub container_mount_credentials: bool,
}
