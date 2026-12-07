use super::*;
use crate::auth::{AuthConfig, AuthState};
use crate::db::init_pool;
use axum::body::Body;
use axum::http::Request;
use axum::response::Response;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

#[test]
fn format_ask_answer_single_question() {
    let outcome = json!({
        "answered": true,
        "answers": [{"header":"Color","question":"Pick a color","selected":["Green"]}],
    });
    assert_eq!(
        super::permission_mcp::format_ask_answer(&outcome),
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
        super::permission_mcp::format_ask_answer(&outcome),
        "The user answered:\nPick toppings: A, B"
    );
}

#[test]
fn format_ask_answer_skipped() {
    let outcome = json!({ "answered": false });
    assert_eq!(
        super::permission_mcp::format_ask_answer(&outcome),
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
        permission_registry: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        ask_registry: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        agent_scan_cache: crate::routers::providers::AgentScanCache::default(),
        http_health_cache: crate::routers::providers::HttpHealthCache::default(),
        remote: crate::services::remote::RemoteManager::new(
            pool.clone(),
            crate::services::remote::RemoteManagerConfig::for_tests(),
        ),
        session_rt: crate::test_support::session_rt().await,
        intelligence: crate::intelligence::installed(),
        session_backends: Default::default(),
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
        let rows: Vec<(String,)> = sqlx::query_as("SELECT id FROM messages WHERE session_id = ?")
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
    use crate::services::dispatch_exec::{dispatch_one, DispatchError, DispatchSpec, Requester};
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

async fn status_of(app: &axum::Router, method: &str, uri: &str, body: &str, secret: &str) -> u16 {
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
