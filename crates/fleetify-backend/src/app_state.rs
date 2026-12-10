//! The state every HTTP and WebSocket handler receives.

use axum::extract::FromRef;

use crate::auth::AuthState;
use crate::services::routing::RoutingOrchestrator;
use crate::session_manager::SessionManager;

#[derive(Clone)]
pub struct AppState {
    pub auth: AuthState,
    pub app_cfg: std::sync::Arc<crate::config::AppConfig>,
    pub sm: &'static SessionManager,
    /// One-shot loopback secret shared between the in-process backend
    /// and its child stdio MCP servers (fleet-memory-mcp /
    /// fleet-dispatch-mcp / fleet-reveng-mcp). Generated at startup
    /// and injected into the MCPs' env via ClaudeBridge's
    /// build_mcp_config. Lets `POST /api/internal/dispatch` skip JWT
    /// auth without exposing the user's bearer to a subprocess. Not
    /// routed past localhost — anything off-loopback ignores it.
    pub internal_secret: std::sync::Arc<String>,
    /// The secret for the routes only the app's shell calls
    /// (`/api/internal/routing/reload`, `providers/reload`,
    /// `providers/warm-health`, `accounts/http`): they swap keys and
    /// gateways. Never handed to a sidecar, so a sidecar's secret doesn't
    /// open them. See `services::internal_auth::shell_secret`.
    pub shell_secret: std::sync::Arc<String>,
    /// Provider router orchestrator. Holds the active DecisionRouter +
    /// ProxyGateway registries and the master `enabled` toggle. Chat /
    /// dispatch flows consult this on every turn (when enabled) to pick
    /// (agent, model) and resolve proxy base URLs / headers.
    pub routing: std::sync::Arc<RoutingOrchestrator>,
    /// session_id → live PermissionHandler. A running turn registers it
    /// and removes it when the turn ends (currently used only by Claude —
    /// Codex/Gemini bridge their approval hooks in-process). Consumed
    /// by the in-process permission MCP server (and the legacy
    /// /permission_prompt loopback), which calls the handler so the
    /// session's prompts stay the single source of truth across bridges.
    pub permission_registry: std::sync::Arc<
        tokio::sync::Mutex<
            std::collections::HashMap<String, crate::bridges::permission::PermissionHandler>,
        >,
    >,
    /// session_id → live AskUserQuestion handler. A running turn registers
    /// it and removes it when the turn ends. Consumed by the fleet-permission
    /// loopback (`/api/internal/permission_prompt`): when Claude calls the
    /// built-in `AskUserQuestion` tool (which can't render headlessly), the
    /// loopback routes to this handler instead of the yes/no permission
    /// flow — it ships the question card to the renderer, awaits the user's
    /// selection, and returns it as the tool result. Returns a JSON outcome
    /// (`{answered, answers:[…]}`), not a bool, hence a separate registry.
    pub ask_registry: std::sync::Arc<
        tokio::sync::Mutex<std::collections::HashMap<String, crate::bridges::acp::RequestHandler>>,
    >,
    /// CLI agent scan result, primed at backend startup and refreshed
    /// on install / manual ?refresh=1 hits. See services::provider_caches.
    pub agent_scan_cache: crate::services::provider_caches::AgentScanCache,
    /// HTTP provider health snapshots, primed at backend startup by the
    /// Tauri warm-up hook. Read by `/api/providers/health`; invalidated
    /// by `providers_test_connection` IPC after a manual Test. See
    /// services::provider_caches::HttpHealthCache.
    pub http_health_cache: crate::services::provider_caches::HttpHealthCache,
    /// Saved servers' live connections (one ssh master each), their states,
    /// and the ssh questions waiting for the user.
    pub remote: std::sync::Arc<crate::services::remote::RemoteManager>,
    /// Every session's turn, queue of sends and prompts, with their event
    /// log. A turn belongs to it, not to the connection that started it:
    /// connections subscribe to a session and send it commands.
    pub session_rt: std::sync::Arc<fleetify_session_runtime::Supervisor>,
    /// Fleet's logic, or the build without it: every decision or prompt of
    /// Fleet's goes through it ([`crate::intelligence`]).
    pub intelligence: std::sync::Arc<dyn crate::intelligence::FleetIntelligence>,
    /// The other places whose sessions the app shows read-only, consulted
    /// only for a session ID of theirs ([`crate::session_backends`]).
    pub session_backends: crate::session_backends::SessionBackends,
}

impl FromRef<AppState> for AuthState {
    fn from_ref(s: &AppState) -> AuthState {
        s.auth.clone()
    }
}
