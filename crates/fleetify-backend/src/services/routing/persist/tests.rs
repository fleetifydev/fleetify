use super::*;
use crate::db::init_pool;
use crate::services::routing::orchestrator::RoutingOrchestrator;
use crate::services::routing::traits::{AgentKind, RoutingTask, TaskFlow};
use sqlx::SqlitePool;

#[tokio::test]
async fn insert_then_query_routing_decision() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    insert_routing_decision(
        &pool,
        "d-1",
        "chat",
        Some("s1"),
        "claude-code",
        "claude-sonnet-4-6",
        "builtin",
        "test rationale",
        42,
        false,
        None,
        "[]",
        1_700_000_000,
    )
    .await
    .unwrap();
    let row: (String, String, String, i64, i64) = sqlx::query_as(
        "SELECT id, agent, model, latency_ms, fallback_used FROM routing_decisions WHERE id = ?",
    )
    .bind("d-1")
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.0, "d-1");
    assert_eq!(row.1, "claude-code");
    assert_eq!(row.2, "claude-sonnet-4-6");
    assert_eq!(row.3, 42);
    assert_eq!(row.4, 0);
}

#[tokio::test]
async fn insert_with_fallback_used_persists_one() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    insert_routing_decision(
        &pool,
        "d-2",
        "dispatch",
        Some("t1"),
        "openai",
        "gpt-4o",
        "notdiamond",
        "rationale",
        1234,
        true,
        Some("notdiamond"),
        "[{\"agent\":\"openai\",\"model\":\"gpt-4o\"}]",
        1_700_000_001,
    )
    .await
    .unwrap();
    let (fallback, primary): (i64, Option<String>) = sqlx::query_as(
        "SELECT fallback_used, primary_router_if_fallback FROM routing_decisions WHERE id = ?",
    )
    .bind("d-2")
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(fallback, 1);
    assert_eq!(primary.as_deref(), Some("notdiamond"));
}

#[tokio::test]
async fn pin_session_updates_columns() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    // Seed a minimal session row.
    sqlx::query(
            "INSERT INTO sessions (id, title, project_path, group_path, tool, command, status, \
             permission_mode, session_mode, pinned, order_idx, created_at, budget_used) \
             VALUES ('s1','t','/p','','claude-code','','idle','default','new',0,0,'2026-01-01',0.0)",
        )
        .execute(&pool)
        .await
        .unwrap();
    // Insert a decision row to satisfy the FK on routing_decision_id.
    insert_routing_decision(
        &pool,
        "d-3",
        "chat",
        Some("s1"),
        "claude-code",
        "claude-haiku-4-5",
        "builtin",
        "rat",
        7,
        false,
        None,
        "[]",
        1_700_000_002,
    )
    .await
    .unwrap();
    pin_session(&pool, "s1", "claude-code", "claude-haiku-4-5", "d-3")
        .await
        .unwrap();
    let row: (Option<String>, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT pinned_agent, pinned_model, routing_decision_id FROM sessions WHERE id = ?",
    )
    .bind("s1")
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.0.as_deref(), Some("claude-code"));
    assert_eq!(row.1.as_deref(), Some("claude-haiku-4-5"));
    assert_eq!(row.2.as_deref(), Some("d-3"));
}

#[tokio::test]
async fn load_session_routing_joins_decision_row() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    sqlx::query(
            "INSERT INTO sessions (id, title, project_path, group_path, tool, command, status, \
             permission_mode, session_mode, pinned, order_idx, created_at, budget_used) \
             VALUES ('s-r1','t','/p','','claude-code','','idle','default','new',0,0,'2026-01-01',0.0)",
        )
        .execute(&pool)
        .await
        .unwrap();
    insert_routing_decision(
        &pool,
        "d-r1",
        "chat",
        Some("s-r1"),
        "claude-code",
        "claude-sonnet-4-6",
        "builtin",
        "balanced for general coding",
        12,
        false,
        None,
        "[]",
        1_700_000_010,
    )
    .await
    .unwrap();
    pin_session(&pool, "s-r1", "claude-code", "claude-sonnet-4-6", "d-r1")
        .await
        .unwrap();
    let info = load_session_routing(&pool, "s-r1").await.unwrap();
    assert_eq!(info.agent, "claude-code");
    assert_eq!(info.model, "claude-sonnet-4-6");
    assert_eq!(info.source, "builtin");
    assert_eq!(info.rationale, "balanced for general coding");
}

#[tokio::test]
async fn load_session_routing_returns_none_when_unpinned() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    sqlx::query(
            "INSERT INTO sessions (id, title, project_path, group_path, tool, command, status, \
             permission_mode, session_mode, pinned, order_idx, created_at, budget_used) \
             VALUES ('s-r2','t','/p','','claude-code','','idle','default','new',0,0,'2026-01-01',0.0)",
        )
        .execute(&pool)
        .await
        .unwrap();
    assert!(load_session_routing(&pool, "s-r2").await.is_none());
}

#[test]
fn agent_kind_str_round_trip() {
    use crate::services::routing::traits::AgentKind;
    for a in [
        AgentKind::Claude,
        AgentKind::OpenAI,
        AgentKind::Gemini,
        AgentKind::Codex,
        AgentKind::Kimi,
        AgentKind::GitHubCopilot,
    ] {
        assert_eq!(str_to_agent_kind(agent_kind_to_str(a)), Some(a));
    }
    assert_eq!(str_to_agent_kind("bogus"), None);
}

/// Regression: pinned session keeps its (agent, model) even when the
/// master routing toggle is OFF — provided the pin's agent still
/// agrees with `session.tool`. The pin check MUST run before the
/// `routing.enabled()` check in `resolve_routing_for_turn`,
/// otherwise toggling routing OFF mid-session would silently swap
/// the user's model to whatever was in `manual_model`.
#[tokio::test]
async fn pin_survives_routing_disabled() {
    use crate::services::routing::traits::{TaskFlow, WorkspaceHints};
    let pool = init_pool("sqlite::memory:").await.unwrap();
    // Pin the session to claude-haiku-4-5; manual model is a
    // different claude tier so we can tell which branch fired.
    // Agent kind agrees (both claude) so the self-heal in Branch
    // 1 does NOT skip the pin.
    sqlx::query(
            "INSERT INTO sessions (id, title, project_path, group_path, tool, model_name, command, status, \
             permission_mode, session_mode, pinned, order_idx, created_at, budget_used) \
             VALUES ('s-pin','t','/p','','claude-code','claude-sonnet-4-6','','idle','default','new',0,0,'2026-01-01',0.0)",
        )
        .execute(&pool)
        .await
        .unwrap();
    insert_routing_decision(
        &pool,
        "d-pin",
        "chat",
        Some("s-pin"),
        "claude-code",
        "claude-haiku-4-5",
        "builtin",
        "rat",
        5,
        false,
        None,
        "[]",
        1_700_000_100,
    )
    .await
    .unwrap();
    pin_session(&pool, "s-pin", "claude-code", "claude-haiku-4-5", "d-pin")
        .await
        .unwrap();

    // Orchestrator with routing DISABLED.
    let orch = RoutingOrchestrator::with_empty_defaults(false);
    assert!(!orch.enabled());

    let task = RoutingTask {
        flow: TaskFlow::Chat {
            session_id: "s-pin".into(),
        },
        user_prompt: "hi".into(),
        conversation_history: None,
        workspace_context: WorkspaceHints::default(),
        user_hint: None,
        allowed_agents: vec![AgentKind::Claude],
        budget_remaining: None,
    };
    let res = resolve_routing_for_turn(
        &pool,
        &orch,
        "s-pin",
        "claude-code",             // manual tool — agrees with pin's agent
        Some("claude-sonnet-4-6"), // manual model — must be IGNORED in favour of pin's model
        task,
    )
    .await;
    // Pin's model wins over manual_model, proving Branch 1 ran
    // before the `routing.enabled()` check.
    assert_eq!(res.agent, AgentKind::Claude);
    assert_eq!(res.model, "claude-haiku-4-5");
    assert_eq!(res.decision_id.as_deref(), Some("d-pin"));
    assert!(!res.freshly_routed);
}

/// Self-heal: when the pin's `agent` disagrees with `session.tool`
/// (e.g. user picked Codex in the picker after the session was
/// previously routed to Claude), Branch 1 must SKIP the stale pin
/// and fall through so we don't dispatch a Claude-family model on
/// the Codex bridge — the exact mismatch that triggered the
/// "decision picked a different agent than session.tool" warning
/// and Codex's "model_override not supported" stall.
#[tokio::test]
async fn pin_agent_mismatch_falls_through_to_manual() {
    use crate::services::routing::traits::{TaskFlow, WorkspaceHints};
    let pool = init_pool("sqlite::memory:").await.unwrap();
    // session.tool says Codex (the user's latest picker pick);
    // pin still has Claude from the first routed turn before the
    // user switched agents.
    sqlx::query(
            "INSERT INTO sessions (id, title, project_path, group_path, tool, model_name, command, status, \
             permission_mode, session_mode, pinned, order_idx, created_at, budget_used) \
             VALUES ('s-stale','t','/p','','codex','gpt-5.2','','idle','default','new',0,0,'2026-01-01',0.0)",
        )
        .execute(&pool)
        .await
        .unwrap();
    insert_routing_decision(
        &pool,
        "d-old",
        "chat",
        Some("s-stale"),
        "claude-code",
        "claude-sonnet-4-6",
        "builtin",
        "rat",
        5,
        false,
        None,
        "[]",
        1_700_000_100,
    )
    .await
    .unwrap();
    pin_session(
        &pool,
        "s-stale",
        "claude-code",
        "claude-sonnet-4-6",
        "d-old",
    )
    .await
    .unwrap();

    // Routing disabled so Branch 2 (manual fallback) is the
    // expected destination after the self-heal skips Branch 1.
    let orch = RoutingOrchestrator::with_empty_defaults(false);
    let task = RoutingTask {
        flow: TaskFlow::Chat {
            session_id: "s-stale".into(),
        },
        user_prompt: "hi".into(),
        conversation_history: None,
        workspace_context: WorkspaceHints::default(),
        user_hint: None,
        allowed_agents: vec![AgentKind::Codex],
        budget_remaining: None,
    };
    let res = resolve_routing_for_turn(
        &pool,
        &orch,
        "s-stale",
        "codex-cli",     // session.tool — disagrees with pin's agent
        Some("gpt-5.2"), // session.model_name
        task,
    )
    .await;
    // Self-heal must skip the stale (Claude, claude-sonnet-4-6)
    // pin and return the session's manual (Codex, gpt-5.2).
    assert_eq!(res.agent, AgentKind::Codex);
    assert_eq!(res.model, "gpt-5.2");
    assert!(res.decision_id.is_none());
    assert!(!res.freshly_routed);
}

/// Seed a session row the way `create_session` + its pin seed leave
/// it: `tool` / `model_name` set, and (when `pin` is given) the pin
/// columns pointing at an (agent, model) with no decision row.
async fn seed_session_with_pin(
    pool: &SqlitePool,
    id: &str,
    tool: &str,
    model: &str,
    pin: Option<(&str, &str)>,
) {
    sqlx::query(
            "INSERT INTO sessions (id, title, project_path, group_path, tool, model_name, command, status, \
             permission_mode, session_mode, pinned, order_idx, created_at, budget_used, \
             pinned_agent, pinned_model) \
             VALUES (?,'t','/p','',?,?,'','idle','default','new',0,0,'2026-01-01',0.0,?,?)",
        )
        .bind(id)
        .bind(tool)
        .bind(model)
        .bind(pin.map(|p| p.0))
        .bind(pin.map(|p| p.1))
        .execute(pool)
        .await
        .unwrap();
}

fn chat_task(session_id: &str, allowed: Vec<AgentKind>) -> RoutingTask {
    use crate::services::routing::traits::WorkspaceHints;
    RoutingTask {
        flow: TaskFlow::Chat {
            session_id: session_id.into(),
        },
        user_prompt: "hi".into(),
        conversation_history: None,
        workspace_context: WorkspaceHints::default(),
        user_hint: None,
        allowed_agents: allowed,
        budget_remaining: None,
    }
}

async fn routing_decision_count(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM routing_decisions")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// A session on a tool outside the routing `AgentKind`s (Ollama,
/// OpenCode, DeepSeek, …) is pinned to that tool's own id. The pin
/// must count as matching `session.tool`: it used to be compared by
/// `AgentKind` only, so it never matched and every turn logged the
/// "stale pin" warning and fell through.
#[tokio::test]
async fn pin_for_unroutable_tool_matches_session_tool() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    // The pin's model differs from `model_name` only so the test can
    // tell Branch 1 (the pin) from Branch 2 (the manual fields).
    seed_session_with_pin(
        &pool,
        "s-ollama",
        "ollama",
        "llama3.3",
        Some(("ollama", "qwen3-coder")),
    )
    .await;

    let orch = RoutingOrchestrator::with_empty_defaults(false);
    let res = resolve_routing_for_turn(
        &pool,
        &orch,
        "s-ollama",
        "ollama",
        Some("llama3.3"),
        // chat.rs hands every tool it doesn't know [Claude].
        chat_task("s-ollama", vec![AgentKind::Claude]),
    )
    .await;
    assert_eq!(res.model, "qwen3-coder");
    assert!(!res.freshly_routed);
}

/// With routing ON, a pinned session on an unroutable tool must stay
/// on its own model. It used to fall to Branch 3, which routed among
/// `[Claude]`, pinned `claude-code` + a Claude tier and returned that
/// tier as the model override: an Ollama session asked Ollama for
/// `claude-haiku-*`, and wrote a decision row on every turn.
#[tokio::test]
async fn pinned_unroutable_tool_is_not_rerouted_when_routing_enabled() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    seed_session_with_pin(
        &pool,
        "s-deepseek",
        "deepseek",
        "deepseek-chat",
        Some(("deepseek", "deepseek-chat")),
    )
    .await;

    let orch = RoutingOrchestrator::with_empty_defaults(true);
    let res = resolve_routing_for_turn(
        &pool,
        &orch,
        "s-deepseek",
        "deepseek",
        Some("deepseek-chat"),
        chat_task("s-deepseek", vec![AgentKind::Claude]),
    )
    .await;
    assert_eq!(res.model, "deepseek-chat");
    assert!(!res.freshly_routed);
    assert_eq!(routing_decision_count(&pool).await, 0);
    let pin = load_session_pin(&pool, "s-deepseek").await;
    assert_eq!(pin.agent.as_deref(), Some("deepseek"));
    assert_eq!(pin.model.as_deref(), Some("deepseek-chat"));
}

/// With routing ON and no pin yet (a session created without a
/// model), an unroutable tool passes through to the manual fields
/// like `resolve_routing_for_dispatch` does: no decision row, no pin
/// to a Claude tier the tool can't run.
#[tokio::test]
async fn unpinned_unroutable_tool_passes_through_when_routing_enabled() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    seed_session_with_pin(&pool, "s-opencode", "opencode", "big-pickle", None).await;

    let orch = RoutingOrchestrator::with_empty_defaults(true);
    let res = resolve_routing_for_turn(
        &pool,
        &orch,
        "s-opencode",
        "opencode",
        Some("big-pickle"),
        chat_task("s-opencode", vec![AgentKind::Claude]),
    )
    .await;
    assert_eq!(res.model, "big-pickle");
    assert!(!res.freshly_routed);
    assert!(res.decision_id.is_none());
    assert_eq!(routing_decision_count(&pool).await, 0);
    let pin = load_session_pin(&pool, "s-opencode").await;
    assert!(pin.agent.is_none());
    assert!(pin.model.is_none());
}

/// A pin left by an unroutable tool must not be read as a Claude pin
/// once the session moves to Claude Code: an unknown pin agent used
/// to default to `AgentKind::Claude` and so "matched" `claude-code`,
/// handing Claude Code the other tool's model.
#[tokio::test]
async fn stale_unroutable_pin_does_not_match_claude() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    seed_session_with_pin(
        &pool,
        "s-moved",
        "claude-code",
        "claude-sonnet-4-6",
        Some(("ollama", "llama3.3")),
    )
    .await;

    let orch = RoutingOrchestrator::with_empty_defaults(false);
    let res = resolve_routing_for_turn(
        &pool,
        &orch,
        "s-moved",
        "claude-code",
        Some("claude-sonnet-4-6"),
        chat_task("s-moved", vec![AgentKind::Claude]),
    )
    .await;
    assert_eq!(res.agent, AgentKind::Claude);
    assert_eq!(res.model, "claude-sonnet-4-6");
}

/// A routed turn picks a model tier for the session's own agent. The
/// bridge is built from `session.tool` and can't be swapped mid-turn,
/// so a decision for another agent (chat.rs passes `[Claude]` for the
/// tools it doesn't list, `gemini-api` and `kimi-code` among them)
/// would pin `claude-code` on a Gemini session and re-route it on
/// every later turn.
#[tokio::test]
async fn routed_turn_stays_on_the_session_agent() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    seed_session_with_pin(&pool, "s-gemini", "gemini-api", "gemini-2.5-pro", None).await;

    let orch = RoutingOrchestrator::with_empty_defaults(true);
    let res = resolve_routing_for_turn(
        &pool,
        &orch,
        "s-gemini",
        "gemini-api",
        Some("gemini-2.5-pro"),
        chat_task("s-gemini", vec![AgentKind::Claude]),
    )
    .await;
    assert_eq!(res.agent, AgentKind::Gemini);
    assert!(res.freshly_routed);
    let pin = load_session_pin(&pool, "s-gemini").await;
    assert_eq!(pin.agent.as_deref(), Some("gemini-api"));
}
