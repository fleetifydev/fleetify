//! Routing decision, routing failure and router health events.

use super::*;

/// Categorised router failure cause — kept narrow so the cloud can chart
/// trends without churning on free-form strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutingFailureKind {
    Timeout,
    Network,
    Upstream,
    InvalidResponse,
    NotConfigured,
    Auth,
}

impl RoutingFailureKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Network => "network",
            Self::Upstream => "upstream",
            Self::InvalidResponse => "invalid_response",
            Self::NotConfigured => "not_configured",
            Self::Auth => "auth",
        }
    }
}

/// Router liveness states surfaced to cloud telemetry; transitions emit a
/// `router_health_change` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthState {
    Healthy,
    Degraded,
    Unreachable,
}

impl HealthState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Degraded => "degraded",
            Self::Unreachable => "unreachable",
        }
    }
}

// `agent_key` + the three `payload_for_*` helpers below are kept in
// place for when the cloud telemetry ingest learns the new event kinds
// (`routing_decision`, `routing_failure`, `router_health_change`) and we
// switch the public emit_* functions back to the `enqueue_payload`
// path. Right now those emit_* live-call `tracing` to avoid the NACK
// loop, so the helpers look dead to clippy.
#[allow(dead_code)]
fn agent_key(a: AgentKind) -> &'static str {
    match a {
        AgentKind::Claude => "claude-code",
        AgentKind::OpenAI => "openai",
        AgentKind::Gemini => "gemini-api",
        AgentKind::Codex => "codex-cli",
        AgentKind::Kimi => "kimi-code",
        AgentKind::GitHubCopilot => "github-copilot",
    }
}

/// Build the JSON payload for a `routing_decision` event. Pure: no side
/// effects, no privacy guard — `emit_routing_decision` wraps this with
/// `enqueue_payload`.
#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
pub(super) fn payload_for_routing_decision(
    decision_id: &str,
    task_flow: &TaskFlow,
    task_ref: Option<&str>,
    router_source: &str,
    selected_agent: AgentKind,
    selected_model: &str,
    rationale: &str,
    latency_ms: u64,
    fallback_used: bool,
    primary_router_if_fallback: Option<&str>,
    candidates: &[(AgentKind, String)],
    occurred_at: DateTime<Utc>,
) -> Value {
    let flow = match task_flow {
        TaskFlow::Chat { .. } => "chat",
        TaskFlow::Dispatch { .. } => "dispatch",
    };
    let candidates_json: Vec<Value> = candidates
        .iter()
        .map(|(a, m)| json!({ "agent": agent_key(*a), "model": m }))
        .collect();
    json!({
        "kind": "routing_decision",
        "decision_id": decision_id,
        "task_flow": flow,
        "task_ref": task_ref,
        "router_source": router_source,
        "agent": agent_key(selected_agent),
        "model": selected_model,
        "rationale": trunc(Some(rationale), RATIONALE_MAX),
        "latency_ms": latency_ms,
        "fallback_used": fallback_used,
        "primary_router_if_fallback": primary_router_if_fallback,
        "candidates": candidates_json,
        "occurred_at": iso_utc(occurred_at),
    })
}

/// Emit a `routing_decision` event: which router picked which agent/model,
/// why, how fast, and whether a fallback was used.
///
/// **Local-only.** The cloud telemetry ingest currently rejects this
/// `kind` ("Invalid option: expected one of session_start | session_stop |
/// cost | status_change | activity | device_heartbeat") and the outbox
/// would otherwise retry the NACK'd event on every flush — turning the
/// log into an infinite loop. Until the cloud schema picks up the new
/// kinds, we record the decision via `tracing` (always available, no
/// retry loop) and store it in the local `routing_decisions` SQLite
/// table for in-app analytics. The function signature stays unchanged
/// so callers don't need updates when the cloud path lands later.
#[allow(clippy::too_many_arguments)]
pub async fn emit_routing_decision(
    decision_id: &str,
    task_flow: &TaskFlow,
    task_ref: Option<&str>,
    router_source: &str,
    selected_agent: AgentKind,
    selected_model: &str,
    rationale: &str,
    latency_ms: u64,
    fallback_used: bool,
    primary_router_if_fallback: Option<&str>,
    _candidates: &[(AgentKind, String)],
    _occurred_at: DateTime<Utc>,
) -> Result<()> {
    tracing::info!(
        target: "fleetify.routing",
        decision_id = %decision_id,
        task_flow = ?task_flow,
        task_ref = ?task_ref,
        router_source = %router_source,
        agent = ?selected_agent,
        model = %selected_model,
        latency_ms = latency_ms,
        fallback_used = fallback_used,
        primary_router_if_fallback = ?primary_router_if_fallback,
        rationale = %trunc(Some(rationale), RATIONALE_MAX).unwrap_or_default(),
        "routing decision"
    );
    Ok(())
}

#[allow(dead_code)]
pub(super) fn payload_for_routing_failure(
    router_id: &str,
    failure_kind: RoutingFailureKind,
    fell_back_to: Option<&str>,
    user_visible: bool,
    latency_ms: u64,
    error_message: &str,
    occurred_at: DateTime<Utc>,
) -> Value {
    json!({
        "kind": "routing_failure",
        "router_id": router_id,
        "failure_kind": failure_kind.as_str(),
        "fell_back_to": fell_back_to,
        "user_visible": user_visible,
        "latency_ms": latency_ms,
        "error_message": trunc(Some(error_message), ERROR_MAX),
        "occurred_at": iso_utc(occurred_at),
    })
}

/// Emit a `routing_failure` event when a router errors or times out.
/// **Local-only** — see `emit_routing_decision` for the rationale.
pub async fn emit_routing_failure(
    router_id: &str,
    failure_kind: RoutingFailureKind,
    fell_back_to: Option<&str>,
    user_visible: bool,
    latency_ms: u64,
    error_message: &str,
    _occurred_at: DateTime<Utc>,
) -> Result<()> {
    tracing::warn!(
        target: "fleetify.routing",
        router_id = %router_id,
        failure_kind = failure_kind.as_str(),
        fell_back_to = ?fell_back_to,
        user_visible = user_visible,
        latency_ms = latency_ms,
        error_message = %trunc(Some(error_message), ERROR_MAX).unwrap_or_default(),
        "routing failure"
    );
    Ok(())
}

#[allow(dead_code)]
pub(super) fn payload_for_router_health_change(
    router_id: &str,
    from: HealthState,
    to: HealthState,
    occurred_at: DateTime<Utc>,
) -> Value {
    json!({
        "kind": "router_health_change",
        "router_id": router_id,
        "from": from.as_str(),
        "to": to.as_str(),
        "occurred_at": iso_utc(occurred_at),
    })
}
