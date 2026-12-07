//! [`resolve_routing_for_turn`]: the agent and model a chat turn runs on.

use std::sync::Arc;

use sqlx::SqlitePool;

use super::store::{
    agent_kind_to_str, decision_source_to_str, insert_routing_decision, load_session_pin,
    pin_session, str_to_agent_kind,
};
use crate::services::routing::orchestrator::RoutingOrchestrator;
use crate::services::routing::traits::{AgentKind, ProviderKind, RoutingTask, TaskFlow};

/// Outcome of [`resolve_routing_for_turn`] / [`resolve_routing_for_dispatch`].
/// Carries the (agent, model) the bridge should use plus the decision id to
/// attach to downstream telemetry (`emit_cost`'s `routing_decision_id`
/// argument).
#[derive(Debug, Clone)]
pub struct RoutingResolution {
    /// Agent we're operating as for this turn. Either the session's
    /// existing pin, the manual `session.tool` value, or the routing
    /// orchestrator's pick.
    pub agent: AgentKind,
    /// Model tier for this turn. Bridges receive this via
    /// `BridgeContext::model_override`.
    pub model: String,
    /// Routing decisions table id, if any. `None` when routing is
    /// disabled and the session has no prior decision.
    pub decision_id: Option<String>,
    /// Set when the resolution wrote a fresh row to `routing_decisions`
    /// AND pinned the session. Used in tests to assert side effects.
    pub freshly_routed: bool,
    /// Proxy gateway base URL override, if the active proxy gateway is
    /// not the direct gateway. Populated only by dispatch flow today —
    /// the chat-turn helper computes this separately because callers
    /// derive the provider family from the routed agent.
    pub base_url_override: Option<String>,
    /// Headers attached by the proxy gateway. Empty when `base_url_override`
    /// is `None`.
    pub extra_headers: http::HeaderMap,
    /// For **Auto**: the `session.tool` the bridge must dispatch — the
    /// execution route resolved from the user's active providers (e.g.
    /// `codex` / `gemini-api` / `anthropic`), which can differ from `agent`'s
    /// default tool string. `None` on the manual / dispatch paths (the caller
    /// derives the tool from `agent`).
    pub tool_override: Option<String>,
}

/// Per-turn routing decision. Three branches, evaluated in this order:
/// 1. Session has BOTH `pinned_agent` and `pinned_model` set → reuse them.
///    No `route()` call, no DB write. `decision_id` carries the session's
///    existing `routing_decision_id` if any. **This branch runs FIRST,
///    regardless of `routing.enabled()`** — toggling the master switch
///    OFF mid-session must not "unpin" an already-routed session, or the
///    user would see their agent/model swap to the manual fields under
///    them. The pin is per-session sticky; the master toggle only gates
///    *new* routing decisions.
/// 2. No pin, and the orchestrator is disabled or `manual_tool` isn't a
///    routable agent → use the caller-supplied `manual_tool` + `manual_model`
///    (`session.tool` / `session.model_name`). No DB write.
/// 3. Orchestrator enabled and session has no pin → call `route()`, insert
///    a `routing_decisions` row, UPDATE the session's `pinned_*` columns,
///    emit a `routing_decision` telemetry event, return the new id.
///
/// Only the tools [`str_to_agent_kind`] knows are routed. Any other
/// `manual_tool` (opencode, hermes-agent, ollama, deepseek, …) keeps its pin or
/// its manual model and never reaches branch 3; `agent` is then
/// `AgentKind::Claude` as a stand-in, since the type has no variant for it.
pub async fn resolve_routing_for_turn(
    pool: &SqlitePool,
    routing: &Arc<RoutingOrchestrator>,
    session_id: &str,
    manual_tool: &str,
    manual_model: Option<&str>,
    task: RoutingTask,
) -> RoutingResolution {
    let pin = load_session_pin(pool, session_id).await;

    // Branch 1: existing pin — sticky for the session lifetime.
    // MUST be checked before `routing.enabled()`: a session pinned by an
    // earlier routed turn keeps its (agent, model) even if the user
    // toggles auto-routing OFF mid-session. Unit-tested by
    // `pin_survives_routing_disabled` below.
    //
    // Self-heal guard: when the user manually flips `session.tool`
    // through the picker, `update_session` refreshes the pin to match
    // (see routers/sessions.rs). Rows that predate that fix — or any
    // path that bypasses the PATCH (legacy data, direct SQL, future
    // bug) — can leave the pin's `agent` pointing at a DIFFERENT
    // bridge family than `session.tool`. Returning that stale pin
    // makes chat.rs build the bridge from session.tool but apply a
    // model from a different agent family (e.g. claude-sonnet-4-6 on
    // the Codex bridge), which Codex / Antigravity CLI silently
    // refuse (TOML-only model config). Treat any agent-mismatched pin
    // as missing so we fall through to Branch 2 (routing off ⇒ honor
    // manual_tool/manual_model) or Branch 3 (route fresh) and pin the
    // correct identity on the way out.
    //
    // "Agrees" is by tool id first, by `AgentKind` second. Most tools
    // have no `AgentKind` (opencode, hermes-agent, ollama, deepseek, …) and
    // their sessions are pinned to the tool's own id, so comparing kinds
    // alone never matched them; and an unknown pin agent must not default
    // to Claude here, or another tool's model would pass for a Claude pin.
    // The kind comparison keeps the legacy "claude" id matching
    // "claude-code".
    let manual_kind = str_to_agent_kind(manual_tool);
    if let (Some(agent_str), Some(model)) = (pin.agent.as_deref(), pin.model.as_deref()) {
        let pin_kind = str_to_agent_kind(agent_str);
        if agent_str == manual_tool || (pin_kind.is_some() && pin_kind == manual_kind) {
            return RoutingResolution {
                // No `AgentKind` for the tool: Claude stands in, as in
                // Branch 2. The bridge is built from `session.tool`.
                agent: pin_kind.unwrap_or(AgentKind::Claude),
                model: model.to_string(),
                decision_id: pin.decision_id,
                freshly_routed: false,
                base_url_override: None,
                extra_headers: http::HeaderMap::new(),
                tool_override: None,
            };
        }
        tracing::warn!(
            target: "fleet-backend",
            session_id = %session_id,
            pinned_agent = agent_str,
            session_tool = manual_tool,
            "routing: pin agent disagrees with session.tool — ignoring stale pin and re-resolving"
        );
    }

    // Branch 2: orchestrator master toggle off AND no pin → pass through
    // to the user's manual selection. (A pinned session does NOT reach
    // this branch — see comment on Branch 1.)
    //
    // A tool with no `AgentKind` passes through as well, as it does in
    // `resolve_routing_for_dispatch`: the routers only know model tiers
    // for the routable agents, so routing it would hand (say) an Ollama
    // session a Claude tier as its model override.
    let manual_agent = match manual_kind {
        Some(kind) if routing.enabled() => kind,
        _ => {
            return RoutingResolution {
                agent: manual_kind.unwrap_or(AgentKind::Claude),
                model: manual_model.unwrap_or_default().to_string(),
                decision_id: None,
                freshly_routed: false,
                base_url_override: None,
                extra_headers: http::HeaderMap::new(),
                tool_override: None,
            };
        }
    };

    // Branch 3: route now, persist, pin.
    //
    // The decision picks a model tier for the session's own agent: the
    // bridge is built from `session.tool` and can't be swapped mid-turn,
    // so a pick for another agent would be pinned, mismatch
    // `session.tool` on the next turn and be routed all over again.
    let task = RoutingTask {
        allowed_agents: vec![manual_agent],
        ..task
    };
    let outcome = routing.route(&task, &[]).await;
    let decision_id = uuid::Uuid::new_v4().to_string();
    let agent_str = agent_kind_to_str(outcome.decision.agent);
    let source_str = decision_source_to_str(outcome.decision.source);
    let candidates: Vec<(AgentKind, String)> = outcome.decision.fallback_chain.clone();
    let candidates_json = serde_json::to_string(
        &candidates
            .iter()
            .map(|(a, m)| serde_json::json!({ "agent": agent_kind_to_str(*a), "model": m }))
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".into());
    let now = chrono::Utc::now();
    let ts = now.timestamp();
    let (task_flow_str, task_ref) = match &task.flow {
        TaskFlow::Chat { session_id } => ("chat", Some(session_id.as_str())),
        TaskFlow::Dispatch { task_id } => ("dispatch", Some(task_id.as_str())),
    };

    if let Err(e) = insert_routing_decision(
        pool,
        &decision_id,
        task_flow_str,
        task_ref,
        agent_str,
        &outcome.decision.model,
        source_str,
        &outcome.decision.rationale,
        outcome.latency_ms as i64,
        outcome.fallback_used,
        outcome.primary_router_id.as_deref(),
        &candidates_json,
        ts,
    )
    .await
    {
        tracing::warn!(
            target: "fleet-backend",
            error = %e,
            "routing: failed to persist routing_decisions row"
        );
    }
    if let Err(e) = pin_session(
        pool,
        session_id,
        agent_str,
        &outcome.decision.model,
        &decision_id,
    )
    .await
    {
        tracing::warn!(
            target: "fleet-backend",
            error = %e,
            "routing: failed to pin session"
        );
    }

    // Telemetry emit — fire-and-forget. The outbox swallows errors when
    // not initialised (NOAUTH mode) so this is safe to call unconditionally.
    let _ = crate::services::telemetry::emit_routing_decision(
        &decision_id,
        &task.flow,
        task_ref,
        source_str,
        outcome.decision.agent,
        &outcome.decision.model,
        &outcome.decision.rationale,
        outcome.latency_ms,
        outcome.fallback_used,
        outcome.primary_router_id.as_deref(),
        &candidates,
        now,
    )
    .await;

    RoutingResolution {
        agent: outcome.decision.agent,
        model: outcome.decision.model,
        decision_id: Some(decision_id),
        freshly_routed: true,
        base_url_override: None,
        extra_headers: http::HeaderMap::new(),
        tool_override: None,
    }
}

/// Map an `AgentKind` to its outbound `ProviderKind` for proxy gateway
/// lookups. Codex shares OpenAI's wire format, so it lands on the OpenAI
/// proxy entry. Exposed at the module level so the dispatch helper and
/// chat router can both translate without duplicating the match.
pub fn provider_kind_for(agent: AgentKind) -> ProviderKind {
    match agent {
        AgentKind::Claude => ProviderKind::Anthropic,
        AgentKind::OpenAI | AgentKind::Codex => ProviderKind::OpenAI,
        AgentKind::Gemini => ProviderKind::Google,
        AgentKind::Kimi => ProviderKind::OpenAICompatible,
        AgentKind::GitHubCopilot => ProviderKind::OpenAICompatible,
    }
}
