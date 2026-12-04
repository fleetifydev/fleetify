//! Loopback-only dispatch endpoint used by stdio MCP servers
//! (currently `fleet-dispatch-mcp`) to route a sub-task from one
//! fleet agent to another without going back to the user.
//!
//! Wire surface: `POST /api/internal/dispatch` with
//! `X-Fleet-Internal: <secret>` header (the secret is generated at
//! backend startup and injected into the MCP's env via
//! `ClaudeBridge::build_mcp_config`). JWT auth is skipped — the
//! secret is the only authenticator here. These routes are mounted
//! under `/api/internal`, which the access guard (`crate::access`)
//! asks for no API token, so each handler's secret check is what
//! admits a request.
//!
//! Faithful with the Python `dispatch_mcp.py` flow:
//!   1. Resolve `agent` (UUID or case-insensitive title) → session_id.
//!   2. Verify ownership (target.user_id == caller.user_id).
//!   3. Reject self-dispatch.
//!   4. Persist the task as a `user` message on the target.
//!   5. Spawn the target's bridge in the background (same path as
//!      the staff `[[DISPATCH:]]` token).
//!   6. Return `{ ok, target_session_id, task_dispatched }` to the MCP.
//!
//! `GET` and `POST /api/internal/memory` are the `fleet-memory-mcp`
//! sidecar's way to the caller session's memory (`recall` and `remember`),
//! with the same secret and the caller's session id.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::access::constant_time_eq;
use crate::models::session::Session;
use crate::routers::sessions::{add_session_memory, list_session_memory, MEMORY_LIST_MAX};
use crate::routers::{ApiError, AppState};

pub fn router() -> Router<AppState> {
    // Mounted at `/api/internal` by `http::app`; this router just
    // adds the leaf routes so the final paths are
    // `POST /api/internal/dispatch`,
    // `GET`/`POST /api/internal/memory`,
    // `POST /api/internal/permission_prompt`,
    // `POST /api/internal/routing/reload`, and
    // `POST /api/internal/providers/reload`.
    Router::new()
        .route("/dispatch", post(dispatch))
        .route("/spawn", post(spawn))
        .route("/memory", get(memory_list).post(memory_create))
        .route("/permission_prompt", post(permission_prompt))
        // In-process MCP-over-HTTP permission server. Claude connects here as
        // a Streamable-HTTP MCP server (URL + Bearer baked into --mcp-config
        // by mcp_dispatch::builtin_mcp_config). Replaces the
        // `fleet-permission-mcp` stdio sidecar — no binary to build/bundle.
        .route(
            "/mcp/permission/{sid}",
            post(mcp_permission_post).get(mcp_permission_get),
        )
        .route("/routing/reload", post(routing_reload))
        .route("/routing/test", post(routing_test))
        .route("/providers/reload", post(providers_reload))
        .route("/providers/warm-health", post(providers_warm_health))
        .route("/accounts/http", axum::routing::get(http_accounts))
}

/// The secret check every route here makes: `X-Fleet-Internal` against
/// `secret`, in constant time. Most routes take the internal secret the
/// sidecars hold; the shell-only ones take `AppState::shell_secret`.
fn check_internal_secret(headers: &HeaderMap, secret: &str) -> Result<(), ApiError> {
    let presented = headers
        .get("x-fleet-internal")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !constant_time_eq(presented.as_bytes(), secret.as_bytes()) {
        return Err(ApiError::Forbidden("internal-secret mismatch".into()));
    }
    Ok(())
}

/// A JSON body, parsed once the handler has checked the secret. The routes
/// here take the raw body rather than axum's `Json`, which parsed it before
/// the handler ran: a request without the secret is refused before anything
/// it sent is parsed. A body that isn't the JSON the route takes is a 400.
fn json_body<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body)
        .map_err(|e| ApiError::BadRequest(format!("invalid JSON body: {e}")))
}

/// The caller's session, resolved as `spawn` resolves it: an empty id is a
/// 400, an id no session has a 404.
async fn caller_session(st: &AppState, caller_session_id: &str) -> Result<Session, ApiError> {
    let caller = caller_session_id.trim();
    if caller.is_empty() {
        return Err(ApiError::BadRequest("caller_session_id is required".into()));
    }
    sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(caller)
        .fetch_optional(&st.auth.pool)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("caller session {caller} not found")))
}

/// Body for `POST /api/internal/memory`, the memory sidecar's `remember`.
/// Every field defaults to empty, so a body without one gets the handler's
/// answer, after the secret check, rather than a deserialization error.
#[derive(Deserialize)]
struct MemoryCreateBody {
    /// Caller session id (set from FLEETIFY_SESSION_ID on the MCP side).
    #[serde(default)]
    caller_session_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    content: String,
    /// One of `MEMORY_KINDS`; anything else, empty included, saves `note`.
    #[serde(default)]
    kind: String,
}

/// Query for `GET /api/internal/memory`, the memory sidecar's `recall`.
/// Like [`MemoryCreateBody`], a missing caller id gets the handler's answer.
#[derive(Deserialize)]
struct MemoryListQuery {
    #[serde(default)]
    caller_session_id: String,
    /// At most this many notes, newest first; [`MEMORY_LIST_MAX`] when unset.
    limit: Option<i64>,
}

/// `POST /api/internal/memory` — save a note in the caller session's
/// memory, as `agent`, for the memory sidecar's `remember` tool. The sidecar
/// can't use `POST /api/sessions/{id}/memory`: that needs this run's API
/// token, which only the window holds.
async fn memory_create(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.internal_secret)?;
    let b: MemoryCreateBody = json_body(&body)?;
    let caller = caller_session(&st, &b.caller_session_id).await?;
    let note = add_session_memory(
        &st.auth.pool,
        &caller,
        &b.title,
        &b.content,
        &b.kind,
        "agent",
    )
    .await?;
    Ok(Json(note))
}

/// `GET /api/internal/memory` — the caller session's memory, newest first,
/// for the memory sidecar's `recall` tool: what `GET
/// /api/sessions/{id}/memory` shows the window.
async fn memory_list(
    State(st): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<MemoryListQuery>,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.internal_secret)?;
    let caller = caller_session(&st, &q.caller_session_id).await?;
    let limit = q.limit.unwrap_or(MEMORY_LIST_MAX);
    let notes = list_session_memory(&st.auth.pool, &caller, limit).await?;
    Ok(Json(Value::Array(notes)))
}

/// Query for `GET /api/internal/accounts/http`: the signed-in user's OIDC
/// `sub`, which the shell knows.
#[derive(Deserialize)]
struct HttpAccountsQuery {
    #[serde(default)]
    sub: String,
}

/// Loopback-only: list the signed-in user's HTTP provider accounts (the ones
/// whose API key lives in the OS keychain), and the unclaimed ones every user
/// sees (`accounts::list`). The Tauri shell calls this during
/// `reload_backend` to learn which `(provider_id, account_id)` keychain
/// entries to read and push back as labeled keys. Returns metadata only — no
/// secrets (the shell already holds the keychain). No `sub`, or one no user
/// here has, lists nothing: another user's accounts never go into the key
/// cache.
async fn http_accounts(
    State(st): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HttpAccountsQuery>,
) -> Result<Json<Value>, ApiError> {
    // Shell-only: the sidecars' secret doesn't open it.
    check_internal_secret(&headers, &st.shell_secret)?;
    let sub = q.sub.trim();
    let user_id: Option<String> = if sub.is_empty() {
        None
    } else {
        sqlx::query_scalar("SELECT id FROM users WHERE external_sub = ?")
            .bind(sub)
            .fetch_optional(&st.auth.pool)
            .await?
    };
    let Some(user_id) = user_id else {
        return Ok(Json(json!({ "accounts": [] })));
    };
    let rows = sqlx::query_as::<_, crate::models::account::Account>(
        "SELECT * FROM accounts WHERE kind = 'http' AND (user_id = ? OR user_id IS NULL)",
    )
    .bind(&user_id)
    .fetch_all(&st.auth.pool)
    .await?;
    // The default ("main") account lives in the per-provider override table, not
    // the account row's is_default column — read it so labeled-key resolution
    // honours the user's main pick.
    let mut accounts: Vec<Value> = Vec::with_capacity(rows.len());
    for a in rows {
        let default_id: Option<String> = sqlx::query_scalar(
            "SELECT account_id FROM provider_default_account \
             WHERE provider_id = ? AND user_id = ? LIMIT 1",
        )
        .bind(&a.provider_id)
        .bind(&user_id)
        .fetch_optional(&st.auth.pool)
        .await
        .ok()
        .flatten();
        accounts.push(json!({
            "provider_id": a.provider_id,
            "account_id": a.id,
            "is_default": default_id.as_deref() == Some(a.id.as_str()),
        }));
    }
    Ok(Json(json!({ "accounts": accounts })))
}

/// Hot-reload hook for provider state. The Tauri shell walks the OS
/// keychain after every `providers_*` mutation, builds a `{provider_id:
/// api_key}` map, and POSTs it here so the in-process bridge dispatch
/// can read fresh credentials on the very next chat turn. Empty body
/// (or no `keys` field) is accepted as a no-op ping — keeps the wire
/// format flexible for future fields.
async fn providers_reload(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    // Shell-only: the sidecars' secret doesn't open it.
    check_internal_secret(&headers, &st.shell_secret)?;
    // An empty body is a ping.
    let body: Option<Value> = if body.is_empty() {
        None
    } else {
        Some(json_body(&body)?)
    };
    if let Some(v) = body {
        if let Some(obj) = v.get("keys").and_then(|k| k.as_object()) {
            let map: std::collections::HashMap<String, String> = obj
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect();
            let count = map.len();
            crate::providers::keys::set_keys(map);
            tracing::info!(
                target: "fleet-backend",
                count = count,
                "providers reload: cache hydrated"
            );
        }
        // Multi-account labeled keys (one entry per (provider_id, account_id)).
        // Present-but-empty array ⇒ clear the account-key cache. Absent field
        // leaves it untouched, so legacy single-key reloads keep working.
        if let Some(arr) = v.get("account_keys") {
            let labeled: Vec<crate::providers::keys::LabeledKey> =
                serde_json::from_value(arr.clone()).unwrap_or_default();
            let count = labeled.len();
            crate::providers::keys::set_account_keys(labeled);
            tracing::info!(
                target: "fleet-backend",
                count = count,
                "providers reload: account-key cache hydrated"
            );
        }
        // Cloudflare Workers AI account id (non-secret) rides the same reload
        // as the keys. Present-but-null ⇒ clear (disconnected); an absent
        // field leaves the cached value untouched.
        if let Some(cf) = v.get("cloudflare_account_id") {
            crate::providers::keys::set_cloudflare_account_id(cf.as_str().map(String::from));
        }
    }
    Ok(Json(
        json!({ "ok": true, "cached_keys": crate::providers::keys::len() }),
    ))
}

/// Live reload of the routing orchestrator from a fresh `RoutingSetup`
/// composed by the Tauri IPC layer (after the user connects / disconnects
/// / activates a router). Without this endpoint, the orchestrator would
/// only see new routers after a backend restart — the user's selection
/// in Settings → Routers would be a no-op until they relaunched the app.
async fn routing_reload(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    // Shell-only: the sidecars' secret doesn't open it.
    check_internal_secret(&headers, &st.shell_secret)?;
    let setup: crate::services::routing::setup::RoutingSetup = json_body(&body)?;

    st.routing.reload_from_setup(setup);
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct RoutingTestBody {
    id: String,
}

/// Whether the connected router `id` answers with the key it was set up
/// with: its own health check, which Settings → Routers runs once a router
/// is connected. Shell-only, as the reload is.
async fn routing_test(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    check_internal_secret(&headers, &st.shell_secret)?;
    let b: RoutingTestBody = json_body(&body)?;
    Ok(Json(match st.routing.test_router(&b.id).await {
        Ok(_) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    }))
}

#[derive(Deserialize)]
struct DispatchBody {
    /// Caller session id (set from FLEETIFY_SESSION_ID on the MCP side).
    caller_session_id: String,
    /// Target agent — exact UUID or case-insensitive title.
    agent: String,
    /// Task body. The target sees it verbatim as a `user` message.
    task: String,
}

/// Body for `POST /api/internal/spawn` — the `spawn_agent` MCP tool's
/// semi-structured args. Resolved server-side; required fields must resolve.
#[derive(Deserialize)]
struct SpawnBody {
    caller_session_id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    project_path: Option<String>,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    permission_mode: Option<String>,
    #[serde(default)]
    agent_template: Option<String>,
    #[serde(default)]
    task: Option<String>,
    /// Git worktree isolation — default OFF (work directly in the folder).
    #[serde(default)]
    use_worktree: Option<bool>,
}

/// `POST /api/internal/spawn` — create a new agent on behalf of a worker
/// (the `spawn_agent` MCP tool). Resolves the semi-structured args; a gap-free
/// spec creates the session, otherwise returns a structured error the worker
/// can react to. Enforces the K3 permission clamp (spawned mode ≤ caller's).
async fn spawn(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let presented = headers
        .get("x-fleet-internal")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !constant_time_eq(presented.as_bytes(), st.internal_secret.as_bytes()) {
        return Err(ApiError::Forbidden("internal-secret mismatch".into()));
    }
    let b: SpawnBody = json_body(&body)?;

    let SpawnBody {
        caller_session_id,
        title,
        project_path,
        tool,
        model,
        permission_mode,
        agent_template,
        task,
        use_worktree,
    } = b;
    let caller = caller_session_id.trim();
    if caller.is_empty() {
        return Err(ApiError::BadRequest("caller_session_id is required".into()));
    }

    let caller_row: Option<Session> =
        sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(caller)
            .fetch_optional(&st.auth.pool)
            .await?;
    let Some(caller_row) = caller_row else {
        return Err(ApiError::NotFound(format!(
            "caller session {caller} not found"
        )));
    };

    let raw = crate::services::spawn::RawSpawn {
        title,
        project: project_path,
        tool,
        model,
        perm: permission_mode,
        template: agent_template,
        effort: None,
        task,
        worktree: use_worktree,
    };
    let known =
        crate::services::spawn::known_project_paths(&st.auth.pool, caller_row.user_id.as_deref())
            .await;
    let mut resolved = crate::services::spawn::resolve(&raw, &known);
    if !resolved.gaps.is_empty() {
        let fields: Vec<String> = resolved.gaps.iter().map(|g| g.field.clone()).collect();
        return Err(ApiError::BadRequest(format!(
            "spawn spec incomplete; unresolved fields: {}",
            fields.join(", ")
        )));
    }

    // K3 permission clamp: the spawned agent may not run with more
    // permissions than the caller. A mode ranks by the provider it runs on,
    // so the provider is picked here rather than inside `create`.
    if resolved.spec.tool.is_none() {
        resolved.spec.tool = Some(crate::services::spawn::auto_pick_tool(&st).await);
    }
    crate::services::permission_clamp::check_spawn(
        &caller_row,
        resolved.spec.tool.as_deref().unwrap_or("claude-code"),
        resolved
            .spec
            .permission_mode
            .as_deref()
            .unwrap_or("default"),
        resolved.spec.project_path.as_deref(),
    )
    .map_err(ApiError::Forbidden)?;

    let session = crate::services::spawn::create(
        &st,
        caller_row.user_id.as_deref(),
        &resolved.spec,
        Some(caller),
        crate::services::dispatch_exec::Requester::Agent,
    )
    .await
    .map_err(|e| ApiError::BadRequest(e.to_string()))?;

    Ok(Json(json!({ "ok": true, "session_id": session.id })))
}

async fn dispatch(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    // Auth: only the loopback secret. Constant-time string compare so a
    // timing attack against a known-prefix can't probe the secret.
    let presented = headers
        .get("x-fleet-internal")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !constant_time_eq(presented.as_bytes(), st.internal_secret.as_bytes()) {
        return Err(ApiError::Forbidden("internal-secret mismatch".into()));
    }
    let b: DispatchBody = json_body(&body)?;

    // Resolve + guard + spawn now live in services::dispatch_exec so the Fleet
    // Hub delegation can reuse the exact same path. This endpoint is a thin
    // secret-gated wrapper that maps DispatchError → ApiError.
    let spec = crate::services::dispatch_exec::DispatchSpec {
        agent_ref: b.agent.trim().to_string(),
        task: b.task.trim().to_string(),
    };
    if b.caller_session_id.trim().is_empty() || spec.agent_ref.is_empty() || spec.task.is_empty() {
        return Err(ApiError::BadRequest(
            "caller_session_id, agent, and task are required".into(),
        ));
    }

    // The caller's agent asked through the fleet dispatch tool, so the
    // permission clamp applies.
    let (target, _join) = crate::services::dispatch_exec::dispatch_one(
        &st,
        b.caller_session_id.trim(),
        &spec,
        crate::services::dispatch_exec::Requester::Agent,
    )
    .await
    .map_err(|e| {
        use crate::services::dispatch_exec::DispatchError as DE;
        match e {
            DE::CallerNotFound => ApiError::NotFound(format!(
                "caller session {} not found",
                b.caller_session_id.trim()
            )),
            DE::TargetNotFound(r) => ApiError::NotFound(format!("no session matches {r:?}")),
            DE::SelfDispatch => ApiError::BadRequest("cannot dispatch to self".into()),
            DE::Cycle(m) => ApiError::BadRequest(format!("dispatch cycle detected: {m}")),
            DE::DepthExceeded(n) => ApiError::BadRequest(format!(
                "dispatch chain too deep ({n} hops, max {})",
                crate::session_manager::SessionManager::MAX_DISPATCH_CHAIN_DEPTH,
            )),
            DE::PermissionClamp(m) => ApiError::Forbidden(m),
        }
    })?;

    Ok(Json(json!({
        "ok": true,
        "target_session_id": target.id,
        "task_dispatched": spec.task,
    })))
}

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
async fn permission_prompt(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let presented = headers
        .get("x-fleet-internal")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !constant_time_eq(presented.as_bytes(), st.internal_secret.as_bytes()) {
        return Err(ApiError::Forbidden("internal-secret mismatch".into()));
    }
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

/// One MCP JSON-RPC message → its reply, or `None` for notifications (no `id`).
async fn mcp_permission_dispatch(st: &AppState, sid: &str, msg: &Value) -> Option<Value> {
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let id = msg.get("id").cloned()?; // notifications get no response
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    let reply = match method {
        "initialize" => json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "protocolVersion": params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("2025-06-18"),
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "fleet-permission", "version": env!("CARGO_PKG_VERSION") }
            }
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0", "id": id,
            "result": { "tools": [ permission_prompt_tool(), ask_user_tool() ] }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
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
                        decide_permission(st, sid, tool, input).await
                    };
                    // Claude reads the decision from the first text content block.
                    json!({ "jsonrpc": "2.0", "id": id, "result": {
                        "content": [{ "type": "text", "text": decision.to_string() }],
                        "isError": false
                    }})
                }
                "ask_user" => {
                    let questions = args.get("questions").cloned().unwrap_or_else(|| json!([]));
                    let answer = run_ask_user(st, sid, questions).await;
                    json!({ "jsonrpc": "2.0", "id": id, "result": {
                        "content": [{ "type": "text", "text": answer }],
                        "isError": false
                    }})
                }
                other => json!({ "jsonrpc": "2.0", "id": id, "result": {
                    "content": [{ "type": "text", "text": format!("unknown tool: {other}") }],
                    "isError": true
                }}),
            }
        }
        other => json!({
            "jsonrpc": "2.0", "id": id,
            "error": { "code": -32601, "message": format!("method not handled: {other}") }
        }),
    };
    Some(reply)
}

/// POST half of the Streamable-HTTP MCP server — handles initialize /
/// tools/list / tools/call / ping (single message or JSON-RPC batch).
async fn mcp_permission_post(
    State(st): State<AppState>,
    Path(sid): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !mcp_bearer_ok(&headers, &st.internal_secret) {
        return (StatusCode::FORBIDDEN, "internal-secret mismatch").into_response();
    }
    let Ok(parsed) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "invalid json-rpc body").into_response();
    };
    let is_batch = parsed.is_array();
    let msgs = if is_batch {
        parsed.as_array().cloned().unwrap_or_default()
    } else {
        vec![parsed]
    };
    let mut replies = Vec::new();
    for m in &msgs {
        if let Some(r) = mcp_permission_dispatch(&st, &sid, m).await {
            replies.push(r);
        }
    }
    if replies.is_empty() {
        return StatusCode::ACCEPTED.into_response(); // notifications only
    }
    let payload = if is_batch {
        Value::Array(replies)
    } else {
        replies.into_iter().next().unwrap_or(Value::Null)
    };
    (
        axum::response::AppendHeaders([("mcp-session-id", "fleet-permission")]),
        Json(payload),
    )
        .into_response()
}

/// GET half — the optional server→client SSE channel. We never push; keep it
/// open with keep-alives. All tool replies travel on the POST responses.
async fn mcp_permission_get(
    State(st): State<AppState>,
    Path(_sid): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !mcp_bearer_ok(&headers, &st.internal_secret) {
        return (StatusCode::FORBIDDEN, "internal-secret mismatch").into_response();
    }
    let stream = futures_util::stream::pending::<Result<Event, std::convert::Infallible>>();
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// Render the renderer's AskUserQuestion answer into the plain-text result
/// Claude Code feeds back to the model. Outcome shape (set by the WS
/// `ask_user_question_response` arm):
///   `{ "answered": bool, "answers": [ { "header"|"question", "selected": ["label", …] } ] }`
fn format_ask_answer(outcome: &Value) -> String {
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

async fn providers_warm_health(
    State(st): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    // Shell-only: the sidecars' secret doesn't open it.
    check_internal_secret(&headers, &st.shell_secret)?;
    crate::services::providers_health::warm_all(&st.http_health_cache).await;
    let cached = st.http_health_cache.get().await.unwrap_or_default();
    Ok(Json(json!({ "ok": true, "warmed": cached.len() })))
}

#[allow(dead_code)]
fn _silence_unused_status_code(_: StatusCode) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthConfig, AuthState};
    use crate::db::init_pool;
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::Arc;
    use tower::ServiceExt;

    #[test]
    fn format_ask_answer_single_question() {
        let outcome = json!({
            "answered": true,
            "answers": [{"header":"Color","question":"Pick a color","selected":["Green"]}],
        });
        assert_eq!(
            super::format_ask_answer(&outcome),
            "The user answered:\nColor: Green"
        );
    }

    #[test]
    fn format_ask_answer_multi_select_and_fallback_to_question() {
        let outcome = json!({
            "answered": true,
            "answers": [{"question":"Pick toppings","selected":["A","B"]}],
        });
        // No header → falls back to the question text; multi-select joins.
        assert_eq!(
            super::format_ask_answer(&outcome),
            "The user answered:\nPick toppings: A, B"
        );
    }

    #[test]
    fn format_ask_answer_skipped() {
        let outcome = json!({ "answered": false });
        assert_eq!(
            super::format_ask_answer(&outcome),
            "The user skipped the question without answering."
        );
    }

    /// The shell's secret in every test app.
    const SHELL_SECRET: &str = "shell-secret";

    async fn build_app(
        secret: &str,
    ) -> (
        axum::Router,
        sqlx::SqlitePool,
        &'static crate::session_manager::SessionManager,
    ) {
        let state = build_state(secret).await;
        let (pool, sm) = (state.auth.pool.clone(), state.sm);
        let app = axum::Router::new()
            .nest("/api/internal", router())
            .with_state(state);
        (app, pool, sm)
    }

    /// The state behind [`build_app`], with its two seeded sessions.
    async fn build_state(secret: &str) -> AppState {
        let pool = init_pool("sqlite::memory:").await.unwrap();
        // Insert two sessions owned by the same user so the ownership
        // scoping inside dispatch() resolves the target.
        for (id, title) in [
            ("aaaaaaaa-0000-0000-0000-000000000001", "Caller"),
            ("bbbbbbbb-0000-0000-0000-000000000002", "Backend Agent"),
        ] {
            sqlx::query(
                "INSERT INTO sessions \
                 (id,title,project_path,group_path,tool,command,status,\
                  use_worktree,permission_mode,session_mode,pinned,order_idx,\
                  budget_used,created_at,user_id) \
                 VALUES (?,?,?,'','claude-code','','idle',1,'default','new',0,0,0.0,?,?)",
            )
            .bind(id)
            .bind(title)
            .bind(format!("/tmp/{id}"))
            .bind(chrono::Utc::now().to_rfc3339())
            .bind("user-1")
            .execute(&pool)
            .await
            .unwrap();
        }
        let cfg = Arc::new(crate::config::AppConfig::load(None).expect("config/default.toml"));
        let auth_cfg = Arc::new(AuthConfig::from_env());
        let jwks = crate::auth::default_jwks_cache(&auth_cfg.jwks_url);
        // Per-test SessionManager so dispatch_chain state from one
        // test doesn't bleed into another. Box::leak gives us the
        // `&'static` lifetime AppState demands without sharing the
        // process-wide singleton across the test suite.
        let sm: &'static crate::session_manager::SessionManager =
            Box::leak(Box::new(crate::session_manager::SessionManager::for_tests()));
        let routing = crate::services::routing::RoutingOrchestrator::with_empty_defaults(false);
        AppState {
            auth: AuthState {
                pool: pool.clone(),
                cfg: auth_cfg,
                jwks,
            },
            app_cfg: cfg,
            sm,
            internal_secret: Arc::new(secret.to_string()),
            shell_secret: Arc::new(SHELL_SECRET.to_string()),
            routing,
            permission_registry: Arc::new(
                tokio::sync::Mutex::new(std::collections::HashMap::new()),
            ),
            ask_registry: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            agent_scan_cache: crate::routers::providers::AgentScanCache::default(),
            http_health_cache: crate::routers::providers::HttpHealthCache::default(),
            session_rt: crate::test_support::session_rt().await,
        }
    }

    #[tokio::test]
    async fn mcp_permission_rejects_missing_bearer() {
        let (app, _pool, _sm) = build_app("sek").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/mcp/permission/aaaaaaaa-0000-0000-0000-000000000001")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 403, "missing Bearer must 403");
    }

    #[tokio::test]
    async fn mcp_permission_initialize_and_tools_list() {
        let (app, _pool, _sm) = build_app("sek").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/mcp/permission/sid1")
            .header("content-type", "application/json")
            .header("authorization", "Bearer sek")
            .body(Body::from(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
            ))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["result"]["serverInfo"]["name"], "fleet-permission");

        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/mcp/permission/sid1")
            .header("content-type", "application/json")
            .header("authorization", "Bearer sek")
            .body(Body::from(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["result"]["tools"][0]["name"], "permission_prompt");
        assert_eq!(
            v["result"]["tools"][1]["name"], "ask_user",
            "ask_user must be advertised so the model can call it instead of the disabled AskUserQuestion"
        );
    }

    #[tokio::test]
    async fn mcp_permission_ask_user_unregistered_session_falls_back() {
        // No chat WS open for the session → ask_user returns graceful guidance
        // text (not an error), so the turn keeps going.
        let (app, _pool, _sm) = build_app("sek").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/mcp/permission/sid-no-chat")
            .header("content-type", "application/json")
            .header("authorization", "Bearer sek")
            .body(Body::from(
                r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"ask_user","arguments":{"questions":[{"question":"x?","header":"h","options":[{"label":"a"}]}]}}}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["result"]["isError"], false);
        let text = v["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            text.contains("not open"),
            "expected chat-not-open fallback, got: {text}"
        );
    }

    #[tokio::test]
    async fn mcp_permission_tools_call_unregistered_session_denies() {
        let (app, _pool, _sm) = build_app("sek").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/mcp/permission/unregistered-sid")
            .header("content-type", "application/json")
            .header("authorization", "Bearer sek")
            .body(Body::from(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"permission_prompt","arguments":{"tool_name":"Write","input":{"file_path":"/tmp/x"}}}}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        // The decision is JSON-stringified inside the first text content block.
        let text = v["result"]["content"][0]["text"].as_str().unwrap();
        let decision: Value = serde_json::from_str(text).unwrap();
        assert_eq!(decision["behavior"], "deny");
    }

    #[tokio::test]
    async fn dispatch_rejects_missing_or_wrong_secret() {
        let (app, _pool, _sm) = build_app("correct-secret").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/dispatch")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"caller_session_id":"aaaaaaaa-0000-0000-0000-000000000001",
                   "agent":"Backend Agent","task":"x"}"#,
            ))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 403, "missing header must 403");

        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/dispatch")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", "wrong")
            .body(Body::from(
                r#"{"caller_session_id":"aaaaaaaa-0000-0000-0000-000000000001",
                   "agent":"Backend Agent","task":"x"}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 403, "wrong header must 403");
    }

    #[tokio::test]
    async fn dispatch_refuses_self_dispatch() {
        let (app, _pool, _sm) = build_app("s").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/dispatch")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", "s")
            .body(Body::from(
                r#"{"caller_session_id":"aaaaaaaa-0000-0000-0000-000000000001",
                   "agent":"Caller","task":"loop"}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 400);
    }

    #[tokio::test]
    async fn dispatch_persists_user_message_on_target_and_returns_session_id() {
        let (app, pool, _sm) = build_app("s").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/dispatch")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", "s")
            .body(Body::from(
                r#"{"caller_session_id":"aaaaaaaa-0000-0000-0000-000000000001",
                   "agent":"Backend Agent","task":"do the thing"}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(
            v["target_session_id"],
            "bbbbbbbb-0000-0000-0000-000000000002"
        );
        // User message landed on the target.
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT role, content FROM messages WHERE session_id = ?")
                .bind("bbbbbbbb-0000-0000-0000-000000000002")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "user");
        assert!(rows[0].1.contains("do the thing"));
    }

    #[tokio::test]
    async fn dispatch_returns_404_for_unknown_agent_ref() {
        let (app, _pool, _sm) = build_app("s").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/dispatch")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", "s")
            .body(Body::from(
                r#"{"caller_session_id":"aaaaaaaa-0000-0000-0000-000000000001",
                   "agent":"NonexistentAgent","task":"x"}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 404);
    }

    #[tokio::test]
    async fn dispatch_refuses_when_target_already_in_caller_chain() {
        // Set up the caller's chain so it already references the
        // target — the endpoint must refuse with a cycle error.
        let (app, _pool, sm) = build_app("s").await;
        sm.set_dispatch_chain(
            "aaaaaaaa-0000-0000-0000-000000000001",
            vec![
                "ffffffff-0000-0000-0000-000000000099".into(),
                "bbbbbbbb-0000-0000-0000-000000000002".into(), // target — must refuse
            ],
        );
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/dispatch")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", "s")
            .body(Body::from(
                r#"{"caller_session_id":"aaaaaaaa-0000-0000-0000-000000000001",
                   "agent":"Backend Agent","task":"cycle"}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 400);
    }

    #[tokio::test]
    async fn dispatch_refuses_when_chain_at_max_depth() {
        let (app, _pool, sm) = build_app("s").await;
        // Pad the chain to MAX so depth check fires before cycle check.
        let max = crate::session_manager::SessionManager::MAX_DISPATCH_CHAIN_DEPTH;
        let chain: Vec<String> = (0..max)
            .map(|i| format!("cccccccc-0000-0000-0000-{i:012}"))
            .collect();
        sm.set_dispatch_chain("aaaaaaaa-0000-0000-0000-000000000001", chain);
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/dispatch")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", "s")
            .body(Body::from(
                r#"{"caller_session_id":"aaaaaaaa-0000-0000-0000-000000000001",
                   "agent":"Backend Agent","task":"deep"}"#,
            ))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 400);
    }

    /// Point a seeded session at `tool` in `mode`, with Codex's sandbox
    /// override and the container columns when given.
    async fn set_permissions(
        pool: &sqlx::SqlitePool,
        id: &str,
        tool: &str,
        mode: &str,
        sandbox: Option<&str>,
        container: Option<&str>,
    ) {
        sqlx::query(
            "UPDATE sessions SET tool = ?, permission_mode = ?, sandbox = ?, \
             exec_mode = ?, container_id = ? WHERE id = ?",
        )
        .bind(tool)
        .bind(mode)
        .bind(sandbox)
        .bind(if container.is_some() {
            "docker-attach"
        } else {
            "host"
        })
        .bind(container)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    }

    fn dispatch_to_backend_agent(task: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/api/internal/dispatch")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", "s")
            .body(Body::from(
                json!({
                    "caller_session_id": CALLER,
                    "agent": "Backend Agent",
                    "task": task,
                })
                .to_string(),
            ))
            .unwrap()
    }

    /// The target of a dispatch may not run with more permissions than the
    /// agent that sent it, whatever provider either one uses. Refused before
    /// anything lands on the target.
    #[tokio::test]
    async fn dispatch_refuses_a_target_that_runs_with_more_permissions() {
        for (case, tool, mode, sandbox, container) in [
            (
                "claude bypass",
                "claude-code",
                "bypassPermissions",
                None,
                None,
            ),
            ("kimi yolo", "kimi-code", "yolo", None, None),
            (
                "copilot autopilot",
                "github-copilot",
                "autopilot",
                None,
                None,
            ),
            ("codex never", "codex-cli", "never", None, None),
            (
                "codex plan without its read-only sandbox",
                "codex-cli",
                "plan",
                Some("danger-full-access"),
                None,
            ),
            (
                "claude in a container skips its prompts",
                "claude-code",
                "default",
                None,
                Some("c0ffee"),
            ),
            (
                "a mode no provider has",
                "claude-code",
                "everything",
                None,
                None,
            ),
        ] {
            let (app, pool, _sm) = build_app("s").await;
            set_permissions(&pool, OTHER, tool, mode, sandbox, container).await;
            let resp = app
                .oneshot(dispatch_to_backend_agent("escalate"))
                .await
                .unwrap();
            assert_eq!(resp.status(), 403, "{case}");
            let rows: Vec<(String,)> =
                sqlx::query_as("SELECT id FROM messages WHERE session_id = ?")
                    .bind(OTHER)
                    .fetch_all(&pool)
                    .await
                    .unwrap();
            assert!(rows.is_empty(), "{case}: nothing may land on the target");
        }
    }

    /// Set columns on a seeded session with one `UPDATE … SET <assignments>`.
    async fn update_session(pool: &sqlx::SqlitePool, id: &str, assignments: &str) {
        sqlx::query(&format!("UPDATE sessions SET {assignments} WHERE id = ?"))
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
    }

    /// What a dispatched turn really does counts: a docker session gets its
    /// container before the turn even when none is recorded yet, and a
    /// per-tool allow runs that tool without asking.
    #[tokio::test]
    async fn dispatch_ranks_the_container_and_tool_overrides_a_turn_will_use() {
        for (case, assignments) in [
            (
                "claude in a docker-run session with no container yet",
                "exec_mode = 'docker-run', container_id = NULL",
            ),
            (
                "cursor asking, with its shell allowed",
                "tool = 'cursor-cli', permission_mode = 'ask', \
                 tool_overrides = '{\"Shell\":\"allow\"}'",
            ),
            (
                "opencode planning, with edits allowed",
                "tool = 'opencode', permission_mode = 'plan', \
                 tool_overrides = '{\"edit\":\"allow\"}'",
            ),
        ] {
            let (app, pool, _sm) = build_app("s").await;
            // The caller asks; the target would edit or run without asking.
            update_session(&pool, OTHER, assignments).await;
            let caller = if case.starts_with("opencode") {
                "permission_mode = 'default'"
            } else {
                "permission_mode = 'acceptEdits'"
            };
            update_session(&pool, CALLER, caller).await;
            let resp = app
                .oneshot(dispatch_to_backend_agent("escalate"))
                .await
                .unwrap();
            assert_eq!(resp.status(), 403, "{case}");
        }
    }

    /// A spawn ranks the new agent where its project runs: a project that is
    /// a container marker makes a docker-attach session, where Claude skips
    /// its prompts. A `default` caller can't spawn one.
    #[tokio::test]
    async fn spawn_ranks_a_project_in_a_container() {
        let (app, pool, _sm) = build_app("s").await;
        // The caller knows the container's project from a session of its own.
        update_session(
            &pool,
            OTHER,
            "project_path = 'docker://c0ffee/work', exec_mode = 'docker-attach', \
             container_id = 'c0ffee'",
        )
        .await;
        let spawn = |project: &str| {
            Request::builder()
                .method("POST")
                .uri("/api/internal/spawn")
                .header("content-type", "application/json")
                .header("X-Fleet-Internal", "s")
                .body(Body::from(
                    json!({
                        "caller_session_id": CALLER,
                        "project_path": project,
                        "tool": "claude-code",
                        "permission_mode": "default",
                        "task": "go",
                    })
                    .to_string(),
                ))
                .unwrap()
        };
        let resp = app
            .clone()
            .oneshot(spawn("docker://c0ffee/work"))
            .await
            .unwrap();
        assert_eq!(resp.status(), 403, "into the container");
        let made: Vec<(String,)> =
            sqlx::query_as("SELECT id FROM sessions WHERE project_path = ? AND id <> ?")
                .bind("docker://c0ffee/work")
                .bind(OTHER)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert!(made.is_empty(), "no agent was created");
    }

    /// A dispatch the user approved in the Fleet Hub isn't clamped: the
    /// caller session is only its anchor. The same dispatch asked for by the
    /// caller's agent is refused.
    #[tokio::test]
    async fn a_dispatch_the_user_approved_is_not_clamped() {
        use crate::services::dispatch_exec::{
            dispatch_one, DispatchError, DispatchSpec, Requester,
        };
        let state = build_state("s").await;
        set_permissions(
            &state.auth.pool,
            OTHER,
            "claude-code",
            "bypassPermissions",
            None,
            None,
        )
        .await;
        let spec = DispatchSpec {
            agent_ref: OTHER.to_string(),
            task: "go".to_string(),
        };
        let refused = dispatch_one(&state, CALLER, &spec, Requester::Agent).await;
        assert!(
            matches!(refused, Err(DispatchError::PermissionClamp(_))),
            "{refused:?}"
        );
        let (target, run) = dispatch_one(&state, CALLER, &spec, Requester::User)
            .await
            .expect("the user approved it");
        // Stop the turn before it runs: on this single-threaded runtime the
        // spawned run hasn't been polled yet, so no agent starts.
        run.abort();
        assert_eq!(target.id, OTHER);
    }

    /// A caller on the routing sentinel ranks as the lowest tool it routes
    /// to, and a caller in a mode its provider doesn't list ranks low: neither
    /// reaches a bypass target.
    #[tokio::test]
    async fn a_caller_on_auto_or_an_unknown_mode_cannot_dispatch_up() {
        for (case, tool, mode) in [
            ("auto in default", "auto", "default"),
            ("a mode claude doesn't list", "claude-code", "everything"),
        ] {
            let (app, pool, _sm) = build_app("s").await;
            set_permissions(&pool, CALLER, tool, mode, None, None).await;
            set_permissions(&pool, OTHER, "claude-code", "bypassPermissions", None, None).await;
            let resp = app
                .oneshot(dispatch_to_backend_agent("escalate"))
                .await
                .unwrap();
            assert_eq!(resp.status(), 403, "{case}");
        }
    }

    const CALLER: &str = "aaaaaaaa-0000-0000-0000-000000000001";
    /// A session on another project than [`CALLER`]'s.
    const OTHER: &str = "bbbbbbbb-0000-0000-0000-000000000002";

    /// `POST /api/internal/memory` with `body`, and `secret` in
    /// `X-Fleet-Internal` unless it is `None`.
    fn memory_post(secret: Option<&str>, body: Value) -> Request<Body> {
        let mut req = Request::builder()
            .method("POST")
            .uri("/api/internal/memory")
            .header("content-type", "application/json");
        if let Some(secret) = secret {
            req = req.header("X-Fleet-Internal", secret);
        }
        req.body(Body::from(body.to_string())).unwrap()
    }

    /// `GET /api/internal/memory` with `query`, and `secret` in
    /// `X-Fleet-Internal` unless it is `None`.
    fn memory_get(secret: Option<&str>, query: &[(&str, &str)]) -> Request<Body> {
        let mut pairs = url::form_urlencoded::Serializer::new(String::new());
        for (name, value) in query {
            pairs.append_pair(name, value);
        }
        let mut req = Request::builder()
            .method("GET")
            .uri(format!("/api/internal/memory?{}", pairs.finish()));
        if let Some(secret) = secret {
            req = req.header("X-Fleet-Internal", secret);
        }
        req.body(Body::empty()).unwrap()
    }

    async fn json_body(resp: Response) -> Value {
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    /// Every saved note: session, project, title, content, kind, author.
    async fn memory_rows(
        pool: &sqlx::SqlitePool,
    ) -> Vec<(String, Option<String>, String, String, String, String)> {
        sqlx::query_as(
            "SELECT session_id, project_path, title, content, kind, created_by \
             FROM session_memory",
        )
        .fetch_all(pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn memory_saved_through_the_internal_route_lands_in_the_callers_session() {
        let (app, pool, _sm) = build_app("s").await;
        let resp = app
            .clone()
            .oneshot(memory_post(
                Some("s"),
                json!({
                    "caller_session_id": CALLER,
                    "title": "Use sqlx",
                    "content": "The session store is SQLite.",
                    "kind": "decision",
                }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let saved = json_body(resp).await;
        assert_eq!(saved["title"], "Use sqlx");
        assert_eq!(saved["kind"], "decision");
        assert_eq!(saved["created_by"], "agent", "an agent's remember call");

        assert_eq!(
            memory_rows(&pool).await,
            [(
                CALLER.to_string(),
                Some(format!("/tmp/{CALLER}")),
                "Use sqlx".to_string(),
                "The session store is SQLite.".to_string(),
                "decision".to_string(),
                "agent".to_string(),
            )],
            "the note belongs to the caller's session and project"
        );

        let resp = app
            .clone()
            .oneshot(memory_get(Some("s"), &[("caller_session_id", CALLER)]))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let notes = json_body(resp).await;
        let notes = notes.as_array().expect("an array of notes");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["id"], saved["id"]);
        assert_eq!(notes[0]["content"], "The session store is SQLite.");
        assert_eq!(notes[0]["from_other_session"], false);

        // A session on another project doesn't see it.
        let resp = app
            .oneshot(memory_get(Some("s"), &[("caller_session_id", OTHER)]))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(json_body(resp).await, json!([]));
    }

    #[tokio::test]
    async fn memory_saved_by_one_session_is_recalled_by_a_later_one_on_the_project() {
        let (app, pool, _sm) = build_app("s").await;
        let resp = app
            .clone()
            .oneshot(memory_post(
                Some("s"),
                json!({ "caller_session_id": CALLER, "title": "t", "content": "c" }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);

        let later = "cccccccc-0000-0000-0000-000000000003";
        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,\
              use_worktree,permission_mode,session_mode,pinned,order_idx,\
              budget_used,created_at,user_id) \
             VALUES (?,'Later',?,'','claude-code','','idle',1,'default','new',0,0,0.0,?,'user-1')",
        )
        .bind(later)
        .bind(format!("/tmp/{CALLER}"))
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();

        let resp = app
            .oneshot(memory_get(Some("s"), &[("caller_session_id", later)]))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let notes = json_body(resp).await;
        assert_eq!(notes.as_array().map(Vec::len), Some(1), "{notes}");
        assert_eq!(notes[0]["title"], "t");
        assert_eq!(notes[0]["from_other_session"], true);
    }

    #[tokio::test]
    async fn memory_recall_returns_the_newest_notes_up_to_the_limit() {
        let (app, pool, _sm) = build_app("s").await;
        for (i, title) in ["first", "second", "third"].into_iter().enumerate() {
            sqlx::query(
                "INSERT INTO session_memory \
                 (id,session_id,project_path,title,content,kind,created_at,created_by) \
                 VALUES (?,?,?,?,'c','note',?,'user')",
            )
            .bind(format!("note-{i}"))
            .bind(CALLER)
            .bind(format!("/tmp/{CALLER}"))
            .bind(title)
            .bind(format!("2026-01-01T00:00:0{i}Z"))
            .execute(&pool)
            .await
            .unwrap();
        }
        let resp = app
            .oneshot(memory_get(
                Some("s"),
                &[("caller_session_id", CALLER), ("limit", "2")],
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let notes = json_body(resp).await;
        let titles: Vec<&str> = notes
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, ["third", "second"]);
    }

    #[tokio::test]
    async fn memory_routes_refuse_a_missing_or_wrong_secret() {
        let (app, pool, _sm) = build_app("correct-secret").await;
        let note = json!({ "caller_session_id": CALLER, "title": "t", "content": "c" });
        for secret in [None, Some("wrong")] {
            let resp = app
                .clone()
                .oneshot(memory_post(secret, note.clone()))
                .await
                .unwrap();
            assert_eq!(resp.status(), 403, "POST with secret {secret:?}");
            let resp = app
                .clone()
                .oneshot(memory_get(secret, &[("caller_session_id", CALLER)]))
                .await
                .unwrap();
            assert_eq!(resp.status(), 403, "GET with secret {secret:?}");
        }
        assert!(memory_rows(&pool).await.is_empty(), "a refused POST saved");
    }

    #[tokio::test]
    async fn memory_routes_refuse_an_unknown_or_empty_caller() {
        let (app, pool, _sm) = build_app("s").await;
        for (caller, status) in [("", 400), ("   ", 400), ("no-such-session", 404)] {
            let resp = app
                .clone()
                .oneshot(memory_post(
                    Some("s"),
                    json!({ "caller_session_id": caller, "title": "t", "content": "c" }),
                ))
                .await
                .unwrap();
            assert_eq!(resp.status(), status, "POST for caller {caller:?}");
            let resp = app
                .clone()
                .oneshot(memory_get(Some("s"), &[("caller_session_id", caller)]))
                .await
                .unwrap();
            assert_eq!(resp.status(), status, "GET for caller {caller:?}");
        }
        // No caller at all.
        let resp = app
            .clone()
            .oneshot(memory_post(
                Some("s"),
                json!({ "title": "t", "content": "c" }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), 400, "POST without a caller");
        let resp = app.oneshot(memory_get(Some("s"), &[])).await.unwrap();
        assert_eq!(resp.status(), 400, "GET without a caller");
        assert!(memory_rows(&pool).await.is_empty(), "a refused POST saved");
    }

    #[tokio::test]
    async fn memory_save_needs_a_title_and_content() {
        let (app, pool, _sm) = build_app("s").await;
        for note in [
            json!({ "caller_session_id": CALLER, "title": "  ", "content": "c" }),
            json!({ "caller_session_id": CALLER, "title": "t", "content": "" }),
            json!({ "caller_session_id": CALLER }),
        ] {
            let resp = app
                .clone()
                .oneshot(memory_post(Some("s"), note.clone()))
                .await
                .unwrap();
            assert_eq!(resp.status(), 400, "{note}");
        }
        assert!(memory_rows(&pool).await.is_empty(), "a refused POST saved");
    }

    #[tokio::test]
    async fn warm_health_writes_cache_for_every_keyed_provider() {
        use crate::routers::providers::{HealthSnapshot, HttpHealthCache};
        crate::providers::keys::_reset_for_tests();
        let mut keys = std::collections::HashMap::new();
        keys.insert("openai".to_string(), "sk-stub-openai".to_string());
        keys.insert("gemini-api".to_string(), "stub-gemini-key".to_string());
        crate::providers::keys::set_keys(keys);

        let cache = HttpHealthCache::default();
        crate::services::providers_health::warm_all(&cache).await;
        let snap = cache.get().await.expect("cache populated");
        assert!(snap.contains_key("openai"));
        assert!(snap.contains_key("gemini-api"));
        // Providers with no key written as NoKey explicitly.
        assert!(matches!(snap.get("deepseek"), Some(HealthSnapshot::NoKey)));
    }

    /// The routes only the shell calls, and a body each accepts.
    const SHELL_ROUTES: [(&str, &str, &str); 4] = [
        ("POST", "/api/internal/providers/reload", "{}"),
        (
            "POST",
            "/api/internal/routing/reload",
            r#"{"enabled":false,"active_decision_router":"","active_proxy_gateway":"","resolved":{}}"#,
        ),
        ("POST", "/api/internal/providers/warm-health", ""),
        ("GET", "/api/internal/accounts/http", ""),
    ];

    async fn status_of(
        app: &axum::Router,
        method: &str,
        uri: &str,
        body: &str,
        secret: &str,
    ) -> u16 {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", secret)
            .body(Body::from(body.to_string()))
            .unwrap();
        app.clone().oneshot(req).await.unwrap().status().as_u16()
    }

    #[tokio::test]
    async fn the_shell_routes_refuse_the_sidecar_secret() {
        let (app, _pool, _sm) = build_app("sidecar-secret").await;
        for (method, uri, body) in SHELL_ROUTES {
            assert_eq!(
                status_of(&app, method, uri, body, "sidecar-secret").await,
                403,
                "{uri} must refuse the secret the sidecars hold"
            );
            // Past the check the warm-up would probe providers over the
            // network, so it is only checked for refusing.
            if uri.ends_with("/warm-health") {
                continue;
            }
            assert_eq!(
                status_of(&app, method, uri, body, SHELL_SECRET).await,
                200,
                "{uri} takes the shell's secret"
            );
        }
    }

    #[tokio::test]
    async fn the_sidecar_routes_refuse_the_shell_secret() {
        let (app, _pool, _sm) = build_app("sidecar-secret").await;
        let uri = "/api/internal/memory?caller_session_id=";
        assert_eq!(status_of(&app, "GET", uri, "", SHELL_SECRET).await, 403);
        // Past the check, the empty caller id is the answer.
        assert_eq!(status_of(&app, "GET", uri, "", "sidecar-secret").await, 400);
    }

    #[tokio::test]
    async fn providers_reload_rejects_missing_or_wrong_secret() {
        let (app, _pool, _sm) = build_app("correct-secret").await;
        // Missing header.
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/providers/reload")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 403, "missing header must 403");
        // Wrong header value.
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/providers/reload")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", "wrong")
            .body(Body::from("{}"))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 403, "wrong header must 403");
    }

    #[tokio::test]
    async fn providers_reload_acks_with_correct_secret() {
        let (app, _pool, _sm) = build_app("s").await;
        let req = Request::builder()
            .method("POST")
            .uri("/api/internal/providers/reload")
            .header("content-type", "application/json")
            .header("X-Fleet-Internal", SHELL_SECRET)
            .body(Body::from("{}"))
            .unwrap();
        let resp = app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["ok"], true);
    }

    /// The routes that take a JSON body.
    const BODY_ROUTES: [&str; 6] = [
        "/api/internal/dispatch",
        "/api/internal/spawn",
        "/api/internal/memory",
        "/api/internal/permission_prompt",
        "/api/internal/routing/reload",
        "/api/internal/providers/reload",
    ];

    #[tokio::test]
    async fn a_request_without_the_secret_is_refused_before_its_body_is_parsed() {
        let (app, _pool, _sm) = build_app("s").await;
        for uri in BODY_ROUTES {
            for secret in [None, Some("wrong")] {
                let mut req = Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/json");
                if let Some(secret) = secret {
                    req = req.header("X-Fleet-Internal", secret);
                }
                let resp = app
                    .clone()
                    .oneshot(req.body(Body::from("{not json")).unwrap())
                    .await
                    .unwrap();
                assert_eq!(resp.status(), 403, "{uri}, secret {secret:?}");
            }
            // With the route's secret (the shell's for the reloads), the
            // same body is the caller's mistake.
            let secret = if uri.ends_with("/reload") {
                SHELL_SECRET
            } else {
                "s"
            };
            let req = Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .header("X-Fleet-Internal", secret)
                .body(Body::from("{not json"))
                .unwrap();
            let resp = app.clone().oneshot(req).await.unwrap();
            assert_eq!(resp.status(), 400, "{uri} with the secret");
        }
    }

    #[tokio::test]
    async fn memory_from_another_users_session_on_the_project_is_not_recalled() {
        let (app, pool, _sm) = build_app("s").await;
        // Another user's session on the caller's project, with a note.
        let theirs = "dddddddd-0000-0000-0000-000000000004";
        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,\
              use_worktree,permission_mode,session_mode,pinned,order_idx,\
              budget_used,created_at,user_id) \
             VALUES (?,'Theirs',?,'','claude-code','','idle',1,'default','new',0,0,0.0,?,'user-2')",
        )
        .bind(theirs)
        .bind(format!("/tmp/{CALLER}"))
        .bind(chrono::Utc::now().to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
        let resp = app
            .clone()
            .oneshot(memory_post(
                Some("s"),
                json!({ "caller_session_id": theirs, "title": "theirs", "content": "c" }),
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);

        let resp = app
            .oneshot(memory_get(Some("s"), &[("caller_session_id", CALLER)]))
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(json_body(resp).await, json!([]));
    }

    async fn http_accounts_for(app: &axum::Router, query: &str) -> Value {
        let req = Request::builder()
            .method("GET")
            .uri(format!("/api/internal/accounts/http{query}"))
            .header("X-Fleet-Internal", SHELL_SECRET)
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), 200);
        json_body(resp).await
    }

    #[tokio::test]
    async fn the_http_account_list_is_the_signed_in_users() {
        let (app, pool, _sm) = build_app("s").await;
        for (id, sub) in [("user-1", "sub-1"), ("user-2", "sub-2")] {
            sqlx::query(
                "INSERT INTO users (id,name,email,external_sub,created_at) VALUES (?,NULL,NULL,?,?)",
            )
            .bind(id)
            .bind(sub)
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(&pool)
            .await
            .unwrap();
        }
        for (id, user) in [
            ("acc-mine", Some("user-1")),
            ("acc-theirs", Some("user-2")),
            ("acc-legacy", None),
        ] {
            sqlx::query(
                "INSERT INTO accounts (id,user_id,provider_id,label,kind,home_dir,is_default,created_at) \
                 VALUES (?,?,'openai','L','http',NULL,0,'2026-01-01T00:00:00Z')",
            )
            .bind(id)
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        }
        // The other user's main account for the provider isn't the caller's.
        sqlx::query(
            "INSERT INTO provider_default_account (user_id,provider_id,account_id) \
             VALUES ('user-2','openai','acc-legacy')",
        )
        .execute(&pool)
        .await
        .unwrap();

        let listed = http_accounts_for(&app, "?sub=sub-1").await;
        let mut ids: Vec<(&str, bool)> = listed["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a["account_id"].as_str().unwrap(),
                    a["is_default"].as_bool().unwrap(),
                )
            })
            .collect();
        ids.sort();
        assert_eq!(ids, [("acc-legacy", false), ("acc-mine", false)]);

        // Nobody named, or nobody this backend knows: nothing.
        for query in ["", "?sub=", "?sub=sub-unknown"] {
            assert_eq!(
                http_accounts_for(&app, query).await,
                json!({ "accounts": [] }),
                "{query}"
            );
        }
    }
}
