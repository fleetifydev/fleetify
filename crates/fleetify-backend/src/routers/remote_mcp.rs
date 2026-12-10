//! `/api/internal/mcp/server/{sid}/{connection_id}`: one attached server's
//! tools, served to a session's CLI agent as a Streamable-HTTP MCP server.
//!
//! - **Auth.** `Authorization: Bearer <token>`, where the token is
//!   [`attachments::server_token`] for this session and connection. It is
//!   checked before the body is read; the process-wide internal secret
//!   doesn't open it.
//! - **Policy.** Each request reads the session row, so a change to its
//!   permission mode (plan mode) holds from the next request on. Tools the
//!   policy doesn't allow are neither listed nor run ([`policy::listed`]).
//! - **Asking.** Under `ask`, every write or command call must be approved
//!   by the user. The ask waits in the session's prompts, through the running
//!   turn's scope ([`turn_scope`]), so it reaches every window that follows
//!   the session, open or opened later, and the first answer applies. Stop
//!   and Interrupt deny it. A call made while the session has no turn
//!   running runs nothing.
//! - **Stop.** A call that runs when Stop or Interrupt comes is dropped,
//!   which kills its command on the server at once.
//! - **Logging.** Arguments and results never reach a log; the info line
//!   carries the session, the connection, the tool and the outcome kind.

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use serde_json::{json, Value};

use crate::access::constant_time_eq;
use crate::agentic::workspace::Workspace;
use crate::bridges::permission::{server_prompt, ServerLabel};
use crate::models::session::Session;
use crate::routers::mcp_http::{self, McpServer, McpToolResult};
use crate::routers::AppState;
use crate::services::exec_target::{self, ExecTarget};
use crate::services::remote::attachments::{self, AttachedServer};
use crate::services::remote::policy;
use crate::services::remote::server_tools::{self, ToolEnv, NO_TURN, STOPPED, TOOLS};
use crate::services::turn_scope::{self, TurnScope};

/// Largest request body: a `write_file` or `upload` of the 16 MiB transfer
/// cap, JSON-escaped, with room to spare.
const MAX_BODY: usize = 20 * 1024 * 1024;

const NOT_ALLOWED: &str = "Not allowed.";
const NOT_ATTACHED: &str = "That server isn't attached to this session.";
const UNKNOWN_TOOL: &str = "Unknown tool.";
/// The result of a call the user turned down, or that Stop denied while it
/// waited.
const DENIED: &str = "You didn't allow this.";

/// Mounted under `/api/internal` (through `routers::remote::internal_router`).
pub fn router() -> Router<AppState> {
    Router::new().route(
        "/mcp/server/{sid}/{connection_id}",
        post(server_post).get(server_get),
    )
}

/// Whether `headers` carry this session and connection's bearer token.
fn token_ok(headers: &HeaderMap, secret: &str, sid: &str, connection_id: &str) -> bool {
    let presented = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let expected = attachments::server_token(secret, sid, connection_id);
    !presented.is_empty() && constant_time_eq(presented.as_bytes(), expected.as_bytes())
}

/// The session's own folder on this machine, for `upload` and `download`:
/// its worktree, else its project folder when that is a local path. None
/// when there is no usable one.
fn local_workspace(session: &Session) -> Option<Workspace> {
    let folder = session
        .worktree_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .unwrap_or(&session.project_path);
    if folder.is_empty() || !matches!(exec_target::parse(folder), ExecTarget::Local) {
        return None;
    }
    Workspace::new(folder).ok()
}

/// `POST`: one JSON-RPC message or a batch, for this attachment. Also
/// mounted on the tunnel (`routers::remote_tunnel`), as it is.
pub(crate) async fn server_post(
    State(st): State<AppState>,
    Path((sid, connection_id)): Path<(String, String)>,
    req: Request,
) -> Response {
    if !token_ok(req.headers(), &st.internal_secret, &sid, &connection_id) {
        return (StatusCode::FORBIDDEN, NOT_ALLOWED).into_response();
    }
    let Ok(body) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "Request too large.").into_response();
    };

    let session = match sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&sid)
        .fetch_optional(&st.auth.pool)
        .await
    {
        Ok(Some(session)) => session,
        Ok(None) => return (StatusCode::NOT_FOUND, NOT_ATTACHED).into_response(),
        Err(e) => {
            tracing::warn!(
                target: "remote",
                session_id = %sid,
                "server mcp: session unreadable: {e}"
            );
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let servers = match attachments::load_for_session(
        &st.auth.pool,
        &sid,
        session.user_id.as_deref(),
    )
    .await
    {
        Ok(servers) => servers,
        Err(e) => {
            tracing::warn!(
                target: "remote",
                session_id = %sid,
                "server mcp: attachments unreadable: {e}"
            );
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let Some(server) = servers
        .into_iter()
        .find(|s| s.connection.id == connection_id)
    else {
        return (StatusCode::NOT_FOUND, NOT_ATTACHED).into_response();
    };

    let mcp = ServerMcp {
        mcp_name: format!("server_{}", server.slug),
        plan: policy::plan_mode(Some(session.permission_mode.as_str())),
        local: local_workspace(&session),
        st: &st,
        sid: &sid,
        server,
        scope: turn_scope::current(&sid),
    };
    mcp_http::handle_post(&body, &mcp).await
}

/// `GET`: the keep-alive SSE channel.
pub(crate) async fn server_get(
    State(st): State<AppState>,
    Path((sid, connection_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if !token_ok(&headers, &st.internal_secret, &sid, &connection_id) {
        return (StatusCode::FORBIDDEN, NOT_ALLOWED).into_response();
    }
    mcp_http::handle_get()
}

/// One attached server's tools for one request.
struct ServerMcp<'a> {
    st: &'a AppState,
    sid: &'a str,
    server: AttachedServer,
    /// `server_<slug>`, the name the agent knows this MCP server by.
    mcp_name: String,
    /// The session is in plan mode, as of this request.
    plan: bool,
    local: Option<Workspace>,
    /// The session's running turn, as of this request: calls ask in its
    /// prompts and end with it.
    scope: Option<TurnScope>,
}

impl ServerMcp<'_> {
    /// The info line for one call: no arguments, no results.
    fn log_call(&self, tool: &str, outcome: &str) {
        tracing::info!(
            target: "remote",
            session_id = %self.sid,
            connection_id = %self.server.connection.id,
            tool = %tool,
            outcome,
            "server tool call"
        );
    }

    /// Ask the user about this call in the turn's prompts, and wait for the
    /// answer; `Err` with the refusal unless they approved it.
    async fn ask(&self, scope: &TurnScope, tool: &str, args: &Value) -> Result<(), McpToolResult> {
        let label = ServerLabel::from(&self.server);
        let spec = server_prompt(&label, &format!("mcp__{}__{tool}", self.mcp_name), args);
        let approved = scope
            .ask(spec)
            .await
            .is_some_and(|answer| answer["approved"] == true);
        if approved {
            Ok(())
        } else {
            self.log_call(tool, "denied");
            Err(McpToolResult::error(DENIED))
        }
    }
}

#[async_trait::async_trait]
impl McpServer for ServerMcp<'_> {
    fn name(&self) -> &str {
        &self.mcp_name
    }

    async fn list_tools(&self) -> Vec<Value> {
        let policy = self.server.connection.policy;
        let probe = self.st.remote.last_probe(&self.server.connection.id).await;
        TOOLS
            .iter()
            .filter(|t| policy::class_of(t).is_some_and(|c| policy::listed(policy, self.plan, c)))
            .filter_map(|t| server_tools::tool_def(t, &self.server, probe.as_ref()))
            .map(|d| {
                json!({
                    "name": d.name,
                    "description": d.description,
                    "inputSchema": d.input_schema,
                })
            })
            .collect()
    }

    async fn call_tool(&self, name: &str, args: Value) -> McpToolResult {
        let Some(class) = policy::class_of(name) else {
            self.log_call(name, "unknown");
            return McpToolResult::error(UNKNOWN_TOOL);
        };
        let policy = self.server.connection.policy;
        if !policy::listed(policy, self.plan, class) {
            self.log_call(name, "read_only");
            return McpToolResult::error(policy::read_only_refusal(
                &self.server.connection.name,
                self.plan,
            ));
        }
        let Some(scope) = self.scope.as_ref().filter(|scope| !scope.is_halted()) else {
            self.log_call(name, "no_turn");
            return McpToolResult::error(NO_TURN);
        };
        if policy::must_ask(policy, self.plan, class) {
            if let Err(refusal) = self.ask(scope, name, &args).await {
                return refusal;
            }
        }
        let env = ToolEnv {
            mgr: &self.st.remote,
            server: &self.server,
            local: self.local.as_ref(),
        };
        // Stop and Interrupt end the call: dropping it kills its command on
        // the server.
        let outcome = tokio::select! {
            biased;
            () = scope.halted() => {
                self.log_call(name, "stopped");
                return McpToolResult::error(STOPPED);
            }
            outcome = server_tools::call(&env, name, &args) => outcome,
        };
        self.log_call(name, if outcome.is_error { "error" } else { "ok" });
        McpToolResult {
            text: outcome.text,
            is_error: outcome.is_error,
        }
    }
}
