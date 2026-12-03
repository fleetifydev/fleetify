//! axum routers = the FastAPI router surface. Phase 1c: sessions /
//! messages / events. AppState carries auth + the SessionManager.

pub mod accounts;
pub mod auth;
pub mod browser;
pub mod chat;
pub mod cli_sessions;
pub mod docker;
pub mod events;
pub mod fleet;
pub mod fs;
pub mod groups;
pub mod internal;
pub mod library;
pub mod marketplace;
pub mod mcp;
pub mod mcp_http;
pub mod messages;
pub mod plugins;
pub mod prompt;
pub mod prompts;
pub mod providers;
pub mod remote;
mod remote_live;
mod remote_mcp;
pub mod routing;
pub mod runtime;
pub mod sessions;
pub mod usage;
pub mod user;
pub mod workflows;
pub mod workspace;

use axum::extract::FromRef;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};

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
    /// session_id → live PermissionHandler. Populated by chat.rs WS
    /// handler when a session opens (currently used only by Claude —
    /// Codex/Gemini bridge their approval hooks in-process). Consumed
    /// by the in-process permission MCP server (and the legacy
    /// /permission_prompt loopback), which calls the handler so the WS
    /// dialog round-trip stays the single source of truth across bridges.
    pub permission_registry: std::sync::Arc<
        tokio::sync::Mutex<
            std::collections::HashMap<String, crate::bridges::permission::PermissionHandler>,
        >,
    >,
    /// session_id → live AskUserQuestion handler. Populated by chat.rs
    /// when a Claude session's WS opens. Consumed by the fleet-permission
    /// loopback (`/api/internal/permission_prompt`): when Claude calls the
    /// built-in `AskUserQuestion` tool (which can't render headlessly), the
    /// loopback routes to this handler instead of the yes/no permission
    /// flow — it ships the question card to the renderer, awaits the user's
    /// selection, and returns it as the tool result. Returns a JSON outcome
    /// (`{answered, answers:[…]}`), not a bool, hence a separate registry.
    pub ask_registry: std::sync::Arc<
        tokio::sync::Mutex<std::collections::HashMap<String, crate::bridges::acp::RequestHandler>>,
    >,
    /// session_id → how to ask the user of that session's open chat about a
    /// server tool (`ApprovalRoute::ask_server_tool`). Registered by
    /// chat.rs on every non-staff `send`, removed when that chat closes.
    /// Consumed by the per-attachment server MCP endpoint
    /// (`routers::remote_mcp`); no entry means no chat to ask in.
    pub approval_routes: std::sync::Arc<
        tokio::sync::Mutex<
            std::collections::HashMap<String, crate::bridges::permission::ApprovalRoute>,
        >,
    >,
    /// CLI agent scan result, primed at backend startup and refreshed
    /// on install / manual ?refresh=1 hits. See routers::providers.
    pub agent_scan_cache: crate::routers::providers::AgentScanCache,
    /// HTTP provider health snapshots, primed at backend startup by the
    /// Tauri warm-up hook. Read by `/api/providers/health`; invalidated
    /// by `providers_test_connection` IPC after a manual Test. See
    /// routers::providers::HttpHealthCache.
    pub http_health_cache: crate::routers::providers::HttpHealthCache,
    /// Saved servers' live connections (one ssh master each), their states,
    /// and the ssh questions waiting for the user.
    pub remote: std::sync::Arc<crate::services::remote::RemoteManager>,
}

impl FromRef<AppState> for AuthState {
    fn from_ref(s: &AppState) -> AuthState {
        s.auth.clone()
    }
}

/// Router error → HTTP, mirroring the Python `HTTPException` codes.
#[derive(Debug)]
pub enum ApiError {
    NotFound(String),
    Forbidden(String),
    BadRequest(String),
    Conflict(serde_json::Value),
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, m).into_response(),
            ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, m).into_response(),
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m).into_response(),
            ApiError::Conflict(v) => (StatusCode::CONFLICT, axum::Json(v)).into_response(),
            ApiError::Internal(m) => {
                // The one place every 500 passes: without this line a failed
                // request left no trace in the log.
                tracing::error!(target: "fleet-backend", error = %m, "request failed (500)");
                (StatusCode::INTERNAL_SERVER_ERROR, m).into_response()
            }
        }
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        ApiError::Internal(format!("db error: {e}"))
    }
}
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError::Internal(e.to_string())
    }
}
impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        ApiError::Internal(format!("json error: {e}"))
    }
}

/// The `sh` script the SSH and container file browsers run to list a
/// folder, one `name<TAB>directory|file<TAB>size` line per entry.
/// `cd_target` is already shell-quoted. It globs instead of looping over
/// `$(ls -A)`, which split names with spaces into bogus entries, and
/// prints the tabs itself: GNU and busybox `stat -c` print `\t` as two
/// characters, so every line failed to parse and Linux hosts and
/// containers listed nothing.
pub(crate) fn list_dir_script(cd_target: &str) -> String {
    format!(
        "cd {cd_target} 2>/dev/null || exit 1; \
        for f in .* *; do \
          case \"$f\" in .|..) continue;; esac; \
          [ -e \"$f\" ] || [ -L \"$f\" ] || continue; \
          if [ -d \"$f\" ]; then printf '%s\\tdirectory\\t0\\n' \"$f\"; continue; fi; \
          s=$(stat -c %s -- \"$f\" 2>/dev/null || stat -f %z -- \"$f\" 2>/dev/null || echo 0); \
          printf '%s\\tfile\\t%s\\n' \"$f\" \"$s\"; \
        done"
    )
}

/// Parse [`list_dir_script`]'s output: folders first, then files, each
/// group by name, case-insensitively. Files carry their size.
pub(crate) fn parse_dir_listing(out: &str) -> Vec<Value> {
    let mut entries: Vec<(bool, String, Value)> = out
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let (name, kind, size) = (parts.next()?, parts.next()?, parts.next()?);
            if name.is_empty() || name == "." || name == ".." {
                return None;
            }
            let folder = kind.to_lowercase().contains("directory");
            let entry = if folder {
                json!({ "name": name, "type": "folder", "size": null })
            } else {
                let size: i64 = size.trim().parse().unwrap_or(0);
                json!({ "name": name, "type": "file", "size": size })
            };
            Some((folder, name.to_lowercase(), entry))
        })
        .collect();
    entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    entries.into_iter().map(|(_, _, e)| e).collect()
}
