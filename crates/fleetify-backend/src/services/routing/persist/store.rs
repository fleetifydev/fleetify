//! The `routing_decisions` rows, the session pins, and the mapping between
//! the routing `AgentKind` and the tool ids sessions are stored with.

use sqlx::SqlitePool;

use crate::services::routing::traits::DecisionSource;

/// Insert a routing decision row. `ts` is Unix epoch seconds.
#[allow(clippy::too_many_arguments)]
pub async fn insert_routing_decision(
    pool: &SqlitePool,
    id: &str,
    task_flow: &str,
    task_ref: Option<&str>,
    agent: &str,
    model: &str,
    source: &str,
    rationale: &str,
    latency_ms: i64,
    fallback_used: bool,
    primary_router_if_fallback: Option<&str>,
    candidates_json: &str,
    ts: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO routing_decisions \
         (id, ts, task_flow, task_ref, agent, model, source, rationale, \
          latency_ms, fallback_used, primary_router_if_fallback, candidates_json) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(ts)
    .bind(task_flow)
    .bind(task_ref)
    .bind(agent)
    .bind(model)
    .bind(source)
    .bind(rationale)
    .bind(latency_ms)
    .bind(if fallback_used { 1_i64 } else { 0_i64 })
    .bind(primary_router_if_fallback)
    .bind(candidates_json)
    .execute(pool)
    .await
    .map(|_| ())
}

/// Pin a session to (agent, model) and link the originating decision.
pub async fn pin_session(
    pool: &SqlitePool,
    session_id: &str,
    agent: &str,
    model: &str,
    decision_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE sessions \
         SET pinned_agent = ?, pinned_model = ?, routing_decision_id = ? \
         WHERE id = ?",
    )
    .bind(agent)
    .bind(model)
    .bind(decision_id)
    .bind(session_id)
    .execute(pool)
    .await
    .map(|_| ())
}

/// Map the routing `AgentKind` enum to the `session.tool` string we
/// persist (and that chat.rs's bridge dispatch expects). `Codex` shares
/// the OpenAI tool family in the existing chat router, but for the
/// `agent` column on routing_decisions we record the routing-level
/// identity so the analytics distinguish them.
pub fn agent_kind_to_str(a: crate::services::routing::traits::AgentKind) -> &'static str {
    use crate::services::routing::traits::AgentKind;
    match a {
        AgentKind::Claude => "claude-code",
        AgentKind::OpenAI => "openai",
        // Google family: only the HTTP `gemini-api` provider remains (the
        // gemini-CLI agent was removed).
        AgentKind::Gemini => "gemini-api",
        AgentKind::Codex => "codex-cli",
        AgentKind::Kimi => "kimi-code",
        AgentKind::GitHubCopilot => "github-copilot",
    }
}

/// Inverse of [`agent_kind_to_str`]. Returns `None` for unrecognised
/// strings so the caller decides whether to fall back to a default.
pub fn str_to_agent_kind(s: &str) -> Option<crate::services::routing::traits::AgentKind> {
    use crate::services::routing::traits::AgentKind;
    match s {
        // Accept the legacy "claude" id — persisted pins/overrides predate
        // the "claude" → "claude-code" rename.
        "claude" | "claude-code" => Some(AgentKind::Claude),
        "openai" => Some(AgentKind::OpenAI),
        "gemini-api" => Some(AgentKind::Gemini),
        "codex-cli" => Some(AgentKind::Codex),
        "kimi-code" => Some(AgentKind::Kimi),
        "github-copilot" => Some(AgentKind::GitHubCopilot),
        _ => None,
    }
}

/// Existing session pin record. All-None when nothing is pinned yet.
#[derive(Debug, Clone, Default)]
pub struct SessionPin {
    pub agent: Option<String>,
    pub model: Option<String>,
    pub decision_id: Option<String>,
}

/// Session routing snapshot — the pinned (agent, model) plus the
/// decision row's source + rationale joined in. Returned by the
/// `GET /api/sessions/:id/routing` endpoint so the chat header can
/// render a "Auto-routed → claude-sonnet-4-6" chip with the rationale
/// on hover. None of these fields is optional at the row level: the
/// row only exists when the session has been pinned AND a decision
/// row exists (LEFT JOIN allows the rationale-less case but we
/// require pinned_agent/pinned_model to be set on the session itself).
#[derive(Debug, Clone)]
pub struct SessionRoutingInfo {
    pub agent: String,
    pub model: String,
    /// `pinned` when the user manually overrode, otherwise the
    /// decision router id (`builtin`, `notdiamond`, `weave`, …).
    pub source: String,
    /// Human-readable explanation from the routing decision. Empty
    /// when the session has no `routing_decision_id` (manual pin
    /// path — the user clicked an agent in the picker).
    pub rationale: String,
}

/// Read the pinning columns for a session in a single query so we don't
/// have to extend the existing `Session` struct (which derives `FromRow`
/// against `SELECT *`). Returns the default (all-None) if the row is
/// missing — callers already validated ownership earlier in the flow.
pub async fn load_session_pin(pool: &SqlitePool, session_id: &str) -> SessionPin {
    let row: Option<(Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT pinned_agent, pinned_model, routing_decision_id FROM sessions WHERE id = ?",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    match row {
        Some((agent, model, decision_id)) => SessionPin {
            agent,
            model,
            decision_id,
        },
        None => SessionPin::default(),
    }
}

/// JOIN `sessions` against `routing_decisions` to surface the rationale.
/// Returns `None` when the session has no `pinned_agent` (i.e. nothing has
/// been routed or manually pinned yet). When the decision row is missing
/// (e.g. legacy session with manual pin pre-routing), `source` falls back
/// to `"pinned"` and `rationale` to an empty string.
pub async fn load_session_routing(
    pool: &SqlitePool,
    session_id: &str,
) -> Option<SessionRoutingInfo> {
    // (pinned_agent, pinned_model, source, rationale) — all nullable because
    // the LEFT JOIN can produce NULLs for the decision-row columns. Pulled
    // into a `type` alias purely to keep clippy::type_complexity quiet.
    type Row = (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT s.pinned_agent, s.pinned_model, rd.source, rd.rationale \
         FROM sessions s \
         LEFT JOIN routing_decisions rd ON s.routing_decision_id = rd.id \
         WHERE s.id = ? AND s.pinned_agent IS NOT NULL AND s.pinned_model IS NOT NULL",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    match row {
        Some((Some(agent), Some(model), source, rationale)) => Some(SessionRoutingInfo {
            agent,
            model,
            source: source.unwrap_or_else(|| "pinned".into()),
            rationale: rationale.unwrap_or_default(),
        }),
        _ => None,
    }
}

pub fn decision_source_to_str(s: DecisionSource) -> &'static str {
    match s {
        DecisionSource::BuiltIn => "builtin",
        DecisionSource::NotDiamond => "notdiamond",
        DecisionSource::OpenRouter => "openrouter",
        DecisionSource::Requesty => "requesty",
        DecisionSource::LiteLLM => "litellm",
        DecisionSource::Weave => "weave",
        DecisionSource::Inworld => "inworld",
        DecisionSource::Manual => "manual",
        DecisionSource::Pinned => "pinned",
    }
}
