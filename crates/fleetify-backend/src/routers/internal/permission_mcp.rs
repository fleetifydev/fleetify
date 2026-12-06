//! The permission prompt: the loopback REST route and the in-process
//! MCP-over-HTTP permission server, with its `ask_user` tool.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{caller_session, check_internal_secret, json_body};
use crate::access::constant_time_eq;
use crate::routers::mcp_http::{self, McpServer, McpToolResult};
use crate::routers::{ApiError, AppState};
use crate::services::remote::{attachments, policy};

#[derive(Deserialize)]
struct PermissionPromptBody {
    caller_session_id: String,
    tool_name: String,
    #[serde(default)]
    input: Value,
}

/// Legacy loopback REST endpoint for permission decisions — a thin
/// wrapper over `decide_permission`. The Claude permission gate now runs
/// in-process over HTTP (see `mcp_permission_post` below); this route is
/// retained as a stable loopback surface and delegates to the same
/// decision logic. Returns the JSON body whose `behavior` field Claude's
/// CLI obeys (`allow` + `updatedInput`, or `deny` + `message`).
pub(super) async fn permission_prompt(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.internal_secret)?;
    let b: PermissionPromptBody = json_body(&body)?;
    let sid = b.caller_session_id.trim();
    let tool = b.tool_name.trim();
    if sid.is_empty() || tool.is_empty() {
        return Err(ApiError::BadRequest(
            "caller_session_id and tool_name are required".into(),
        ));
    }

    Ok(Json(decide_permission(&st, sid, tool, b.input).await))
}

// ── In-process MCP-over-HTTP permission server ──────────────────────────────
//
// Replaces the `fleet-permission-mcp` stdio sidecar. Instead of Claude
// spawning a separate binary that POSTs back to /permission_prompt, Claude
// connects directly to this endpoint as a Streamable-HTTP MCP server. The URL
// (session id as the last path segment) and the `Authorization: Bearer
// <internal_secret>` header are baked into `--mcp-config` by
// `mcp_dispatch::builtin_mcp_config("fleet_permission", …)`. The single
// `permission_prompt` tool runs `decide_permission` — the same WS round-trip
// the stdio shim drove via the REST endpoint above. No binary to build/bundle.

/// Shared permission decision (AskUserQuestion interception + per-session
/// handler lookup + WS round-trip), returning the JSON body whose `behavior`
/// field Claude obeys (`allow`+`updatedInput`, or `deny`+`message`). Mirrors
/// the loopback `permission_prompt` REST handler so both transports agree.
async fn decide_permission(st: &AppState, sid: &str, tool: &str, input: Value) -> Value {
    // AskUserQuestion can't render headlessly, so Claude Code falls back to the
    // permission tool for it in EVERY mode. We hijack that: show the
    // interactive question card and hand the answer back as the tool RESULT.
    // `behavior:"deny"` with the answer as `message` is the verified mechanism.
    if tool.eq_ignore_ascii_case("AskUserQuestion") {
        let ask = {
            let guard = st.ask_registry.lock().await;
            guard.get(sid).cloned()
        };
        let Some(ask) = ask else {
            return json!({
                "behavior": "deny",
                "message": "Fleetify chat is not open for this session — open it to answer questions.",
            });
        };
        let questions = input.get("questions").cloned().unwrap_or_else(|| json!([]));
        let outcome = ask(json!({ "questions": questions }))
            .await
            .unwrap_or_else(|_| json!({ "answered": false }));
        return json!({
            "behavior": "deny",
            "message": format_ask_answer(&outcome),
        });
    }

    // A session that runs on a read-only server stays in plan mode: Claude's
    // ask to leave it is turned down.
    if tool == "ExitPlanMode"
        && crate::services::remote::run::policy_of(sid)
            == Some(crate::services::remote::model::Policy::ReadOnly)
    {
        return json!({
            "behavior": "deny",
            "message": "This server is read only, so this session stays in plan mode.",
        });
    }

    // A server tool (`mcp__server_<slug>__<tool>`): the one-asker rule
    // (R48). Under `ask` the server endpoint asks, so Claude's own ask is
    // approved here; a tool the server's policy doesn't allow is turned down;
    // otherwise the ask goes to the user as any other.
    if policy::split_tool_name(tool).is_some() {
        if let Some(decision) = server_tool_decision(st, sid, tool, &input).await {
            return decision;
        }
    }

    // A tool of one of the user's MCP servers they set to run without
    // asking (`autoApprove`): Claude names it `mcp__<server>__<tool>`.
    if let Some((server, mcp_tool)) = tool
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    {
        if crate::services::mcp::options::auto_approves(server, mcp_tool) {
            return json!({ "behavior": "allow", "updatedInput": input });
        }
    }

    // A running turn registers its permission handler here and removes it
    // when the turn ends; a turn the Fleet dispatched registers its own with
    // `dispatch_prompts`. Either asks every window subscribed to the session.
    // With no turn running there is nowhere to surface the dialog, so default
    // to deny (safer than silently allow).
    let handler = {
        let guard = st.permission_registry.lock().await;
        guard.get(sid).cloned()
    }
    .or_else(|| crate::services::dispatch_prompts::claude_handler(sid));
    let Some(handler) = handler else {
        tracing::warn!(
            target: "perm",
            session_id = %sid,
            tool = %tool,
            "permission_prompt for unregistered session — denying"
        );
        return json!({
            "behavior": "deny",
            "message": "Fleetify chat is not open for this session — open it to approve tools.",
        });
    };

    if handler(tool.to_string(), input.clone()).await {
        json!({ "behavior": "allow", "updatedInput": input })
    } else {
        json!({ "behavior": "deny", "message": "User declined this action." })
    }
}

/// The decision for Claude's ask about server tool `tool` of session `sid`
/// per [`policy::bridge_ask`], with the session's permission mode read now;
/// `None` to put it to the user as any other ask.
async fn server_tool_decision(
    st: &AppState,
    sid: &str,
    tool: &str,
    input: &Value,
) -> Option<Value> {
    let session = caller_session(st, sid).await.ok()?;
    let servers = match attachments::load_for_session(
        &st.auth.pool,
        sid,
        session.user_id.as_deref(),
    )
    .await
    {
        Ok(servers) => servers,
        Err(e) => {
            tracing::warn!(target: "perm", session_id = %sid, "attached servers unreadable: {e}");
            return None;
        }
    };
    let plan = policy::plan_mode(Some(session.permission_mode.as_str()));
    let (server, class) = policy::server_of_request(&servers, tool, input)?;
    match policy::bridge_ask(server.connection.policy, plan, class) {
        policy::BridgeAsk::AutoApprove => {
            Some(json!({ "behavior": "allow", "updatedInput": input }))
        }
        policy::BridgeAsk::Deny => Some(json!({
            "behavior": "deny",
            "message": policy::read_only_refusal(&server.connection.name, plan),
        })),
        policy::BridgeAsk::PassThrough => None,
    }
}

/// The single tool this MCP server advertises.
fn permission_prompt_tool() -> Value {
    json!({
        "name": "permission_prompt",
        "description": "Internal — invoked by Claude CLI via --permission-prompt-tool. Surfaces a per-tool approval prompt to the Fleetify user and returns allow/deny. Not meant for the model to call directly.",
        "inputSchema": {
            "type": "object",
            "properties": { "tool_name": { "type": "string" }, "input": { "type": "object" } },
            "required": ["tool_name", "input"]
        }
    })
}

/// Model-facing interactive-question tool — the headless-safe replacement for
/// Claude Code's built-in AskUserQuestion (which errors out, and whose
/// `--permission-prompt-tool` hook was removed in 2.1.x). The model calls it
/// directly; we render the card and return the user's pick as the tool result.
fn ask_user_tool() -> Value {
    json!({
        "name": "ask_user",
        "description": "Ask the Fleetify user to choose between options or clarify an ambiguous decision. Renders an interactive multiple-choice card in the app and returns the user's selection as text. Use this instead of AskUserQuestion, which is disabled.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "description": "1-4 questions; each has a question, a short header, and 2-4 options.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "question": { "type": "string" },
                            "header": { "type": "string" },
                            "multiSelect": { "type": "boolean" },
                            "options": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "label": { "type": "string" },
                                        "description": { "type": "string" }
                                    },
                                    "required": ["label"]
                                }
                            }
                        },
                        "required": ["question", "header", "options"]
                    }
                }
            },
            "required": ["questions"]
        }
    })
}

/// Surface the interactive question card via the session's `ask_registry` and
/// return the user's selection as plain text (the model reads it as the tool
/// result). Shares the WS round-trip + `format_ask_answer` rendering with the
/// legacy AskUserQuestion interception in `decide_permission`.
async fn run_ask_user(st: &AppState, sid: &str, questions: Value) -> String {
    let ask = {
        let guard = st.ask_registry.lock().await;
        guard.get(sid).cloned()
    };
    let Some(ask) = ask else {
        return "Fleetify chat is not open for this session, so the question could not be shown. Proceed with your best judgment.".to_string();
    };
    let questions = if questions.is_array() {
        questions
    } else {
        json!([])
    };
    let outcome = ask(json!({ "questions": questions }))
        .await
        .unwrap_or_else(|_| json!({ "answered": false }));
    format_ask_answer(&outcome)
}

/// `Authorization: Bearer <internal_secret>` check. Claude forwards the
/// configured `--mcp-config` headers on every request to the server.
fn mcp_bearer_ok(headers: &HeaderMap, secret: &str) -> bool {
    let presented = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let token = presented.strip_prefix("Bearer ").unwrap_or(presented);
    constant_time_eq(token.as_bytes(), secret.as_bytes())
}

/// The `fleet_permission` server for one session: `permission_prompt` (the
/// `--permission-prompt-tool` gate) and `ask_user`.
struct PermissionMcp<'a> {
    st: &'a AppState,
    sid: &'a str,
}

#[async_trait::async_trait]
impl McpServer for PermissionMcp<'_> {
    fn name(&self) -> &str {
        "fleet-permission"
    }

    async fn list_tools(&self) -> Vec<Value> {
        vec![permission_prompt_tool(), ask_user_tool()]
    }

    async fn call_tool(&self, name: &str, args: Value) -> McpToolResult {
        match name {
            "permission_prompt" => {
                let tool = args
                    .get("tool_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let input = args.get("input").cloned().unwrap_or_else(|| json!({}));
                let decision = if tool.is_empty() {
                    json!({ "behavior": "deny", "message": "tool_name is required" })
                } else {
                    decide_permission(self.st, self.sid, tool, input).await
                };
                // Claude reads the decision from the first text content block.
                McpToolResult::ok(decision.to_string())
            }
            "ask_user" => {
                let questions = args.get("questions").cloned().unwrap_or_else(|| json!([]));
                McpToolResult::ok(run_ask_user(self.st, self.sid, questions).await)
            }
            other => McpToolResult::error(format!("unknown tool: {other}")),
        }
    }
}

/// POST half of the Streamable-HTTP MCP server — handles initialize /
/// tools/list / tools/call / ping (single message or JSON-RPC batch).
pub(super) async fn mcp_permission_post(
    State(st): State<AppState>,
    Path(sid): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !mcp_bearer_ok(&headers, &st.internal_secret) {
        return (StatusCode::FORBIDDEN, "internal-secret mismatch").into_response();
    }
    serve_permission_post(&st, &sid, body).await
}

/// GET half — the optional server→client SSE channel. We never push; keep it
/// open with keep-alives. All tool replies travel on the POST responses.
pub(super) async fn mcp_permission_get(
    State(st): State<AppState>,
    Path(sid): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !mcp_bearer_ok(&headers, &st.internal_secret) {
        return (StatusCode::FORBIDDEN, "internal-secret mismatch").into_response();
    }
    serve_permission_get(&st, &sid).await
}

/// The permission server's answer to a `POST` for session `sid`, once the
/// caller is authenticated: here with the internal secret, on the tunnel
/// (`routers::remote_tunnel`) with the session's permission token.
pub(crate) async fn serve_permission_post(st: &AppState, sid: &str, body: Bytes) -> Response {
    let server = PermissionMcp { st, sid };
    mcp_http::handle_post(&body, &server).await
}

/// The permission server's answer to a `GET` for session `sid`, once the
/// caller is authenticated ([`serve_permission_post`]).
pub(crate) async fn serve_permission_get(_st: &AppState, _sid: &str) -> Response {
    mcp_http::handle_get()
}

/// Render the renderer's AskUserQuestion answer into the plain-text result
/// Claude Code feeds back to the model. Outcome shape (set by the WS
/// `ask_user_question_response` arm):
///   `{ "answered": bool, "answers": [ { "header"|"question", "selected": ["label", …] } ] }`
pub(super) fn format_ask_answer(outcome: &Value) -> String {
    let answered = outcome
        .get("answered")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    if !answered {
        return "The user skipped the question without answering.".into();
    }
    let answers = outcome.get("answers").and_then(|x| x.as_array());
    let Some(answers) = answers else {
        return "The user answered, but no selection was captured.".into();
    };
    let mut lines = Vec::new();
    for a in answers {
        let label = a
            .get("header")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| a.get("question").and_then(|x| x.as_str()))
            .unwrap_or("Answer");
        let selected: Vec<String> = a
            .get("selected")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let value = if selected.is_empty() {
            "(no selection)".to_string()
        } else {
            selected.join(", ")
        };
        lines.push(format!("{label}: {value}"));
    }
    if lines.is_empty() {
        return "The user answered, but no selection was captured.".into();
    }
    format!("The user answered:\n{}", lines.join("\n"))
}
