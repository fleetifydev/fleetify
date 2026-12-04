//! Fleet's picks: the agent and model that run a task Fleet gives out
//! without naming them (a `[[SPAWN]]` with no provider or no model), or a
//! turn of a session on Auto, when the user's routing is on
//! (Settings → Routers).
//!
//! The per-session routing (`persist::resolve_routing_for_turn`) only picks a
//! model inside one session's agent family, from the six agents of
//! `config/agents.toml`. A pick here chooses among everything the user can
//! run now: every signed-in CLI agent and every API provider with a key, each
//! with its models from the model catalog (`providers::catalog_snapshot`).
//! The user's active decision router makes it:
//!
//! - **builtin**: offline. The task's complexity (`intent`) sets how capable
//!   a model it needs, the models' prices rank them, and an agent with its
//!   own harness (a CLI) is preferred for the work. Fleet's track record
//!   (`track_record`), what the user's own turns say about each agent and
//!   model, then moves the pick to a model near that rung whose turns went
//!   clearly better.
//! - **notdiamond**: Not Diamond picks among the candidates' models.
//! - **openrouter**, **requesty**, **litellm**: a probe of the router's own
//!   routing (OpenRouter's Auto Router, Requesty's smart routing, a LiteLLM
//!   proxy's auto router) names a vendor and a model (`decision::probe`).
//!
//! A pick that names a vendor and a model runs on the user's own provider of
//! that vendor when there is one, a CLI agent first (Claude Code for
//! `anthropic/…`), on the same model or the nearest of its family; and
//! through OpenRouter when the user has no provider of that vendor but has an
//! OpenRouter key. Any failure falls back to the built-in pick, which never
//! fails while there is a candidate.
//!
//! The turns of one exchange share a pick: Auto decides once per message of
//! the user's ([`pick_for_turn`], keyed by its `fleet_mission` mission), not
//! again on every follow-up.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::routers::AppState;
use crate::services::metrics::stats::Summary;
use crate::services::routing::decision::notdiamond::NotDiamondRouter;
use crate::services::routing::decision::probe::ProbeRouter;
use crate::services::routing::intent::IntentClassifier;
use crate::services::routing::track_record::{self, Scope, TrackRecord};
use crate::services::routing::traits::{ComplexityHint, RoutingTask, TaskFlow, WorkspaceHints};

/// The picks kept for the exchanges in flight, by mission.
const CACHED_PICKS: usize = 256;

/// One model the user can run now, on one provider.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// The provider (agent) id, e.g. `claude-code`.
    pub tool: String,
    /// The model id as that provider names it.
    pub model: String,
    /// The model's maker, as OpenRouter names it (`anthropic`, `openai`,
    /// `google`, `x-ai`, `moonshotai`, …).
    pub vendor: String,
    /// Input plus output price, USD per million tokens; 0 when unknown.
    pub cost: f64,
    pub reasoning: bool,
    /// A CLI agent: runs the task in its own harness.
    pub cli: bool,
}

/// What a task runs on.
#[derive(Debug, Clone)]
pub struct Pick {
    pub tool: String,
    pub model: String,
    /// The router that made it: `builtin`, `notdiamond` or `openrouter`.
    pub source: &'static str,
    pub rationale: String,
}

/// The models the user can run now, on the providers they can use: signed-in
/// CLI agents and API providers with a key. `only_tool` keeps one provider's.
/// OpenRouter is not a candidate of its own: it runs what a router picks
/// when no provider of the user's makes that model.
pub async fn candidates(st: &AppState, only_tool: Option<&str>) -> Vec<Candidate> {
    let Some(providers) = crate::providers::catalog_snapshot::snapshot_providers() else {
        return Vec::new();
    };
    let scan = match st.agent_scan_cache.get().await {
        Some(scan) => scan,
        None => {
            st.agent_scan_cache
                .set(crate::routers::providers::scan_all_agents().await)
                .await;
            st.agent_scan_cache.get().await.unwrap_or_default()
        }
    };
    let cli_ready = |id: &str| {
        scan.get(id)
            .and_then(|v| v.get("authenticated"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let mut out = Vec::new();
    for (id, provider) in providers {
        if id == "openrouter" || only_tool.is_some_and(|t| t != id) {
            continue;
        }
        let cli = provider.get("kind").and_then(Value::as_str) == Some("cli");
        let usable = if cli {
            cli_ready(id.as_str())
        } else {
            crate::providers::keys::get_key(id).is_some()
        };
        if !usable {
            continue;
        }
        let models = provider.get("models").and_then(Value::as_array);
        for m in models.into_iter().flatten() {
            let flag = |k: &str| m.get(k).and_then(Value::as_bool);
            if flag("active") == Some(false)
                || flag("hidden") == Some(true)
                || flag("tool_call") != Some(true)
            {
                continue;
            }
            let Some(model) = m.get("id").and_then(Value::as_str) else {
                continue;
            };
            let price = |k: &str| {
                m.get("cost")
                    .and_then(|c| c.get(k))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
            };
            out.push(Candidate {
                tool: id.clone(),
                model: model.to_string(),
                vendor: vendor_of(id, model),
                cost: price("input") + price("output"),
                reasoning: flag("reasoning") == Some(true),
                cli,
            });
        }
    }
    out
}

/// The pick for `task` when the user's routing is on; `None` when it is off
/// or the user can run nothing. `only_tool` keeps the pick on one provider:
/// a spawn that names its provider but no model. `session` is the session
/// the pick runs a turn of, when there is one: OpenRouter keeps a session's
/// picks together.
pub async fn pick(
    st: &AppState,
    task: &str,
    only_tool: Option<&str>,
    session: Option<&str>,
) -> Option<Pick> {
    if !st.routing.enabled() {
        return None;
    }
    let cands = candidates(st, only_tool).await;
    if cands.is_empty() {
        return None;
    }
    let started = std::time::Instant::now();
    let router = st.routing.status().decision_id;
    let routed: Result<Option<Pick>, String> = match router.as_str() {
        "notdiamond" => notdiamond(st, task, &cands).await.map(Some),
        "openrouter" | "requesty" | "litellm" => {
            probed(st, &router, task, &cands, only_tool.is_none(), session)
                .await
                .map(Some)
        }
        _ => Ok(None),
    };
    // The built-in pick when the active router is the built-in one, or when
    // the user's router failed: then why goes with it.
    let (pick, failure) = match routed {
        Ok(Some(p)) => (Some(p), None),
        Ok(None) => {
            let record = track_record::get(&st.auth.pool).await;
            (builtin(task, &cands, &record), None)
        }
        Err(why) => {
            let record = track_record::get(&st.auth.pool).await;
            (builtin(task, &cands, &record), Some(why))
        }
    };
    record(
        st,
        &router,
        pick.as_ref(),
        failure.as_deref(),
        &cands,
        started,
    )
    .await;
    pick
}

/// Keeps the pick as a `routing_decisions` row (`task_flow = "fleet_pick"`):
/// what ran, which router chose it and why, and, when the user's router
/// failed, its reason. The row is what tells a router that never answered
/// from one that answered with an agent the user lacks.
async fn record(
    st: &AppState,
    router: &str,
    pick: Option<&Pick>,
    failure: Option<&str>,
    cands: &[Candidate],
    started: std::time::Instant,
) {
    let Some(p) = pick else {
        return;
    };
    let rationale = match failure {
        Some(why) => format!("{router} failed ({why}); built-in: {}", p.rationale),
        None => p.rationale.clone(),
    };
    tracing::info!(
        target: "fleetify.routing",
        tool = %p.tool,
        model = %p.model,
        source = p.source,
        router,
        failure = failure.unwrap_or(""),
        candidates = cands.len(),
        rationale = %rationale,
        "fleet pick"
    );
    let listed: Vec<String> = cands
        .iter()
        .take(60)
        .map(|c| format!("{}:{}", c.tool, c.model))
        .collect();
    let latency = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    if let Err(e) = crate::services::routing::persist::insert_routing_decision(
        &st.auth.pool,
        &uuid::Uuid::new_v4().to_string(),
        "fleet_pick",
        None,
        &p.tool,
        &p.model,
        p.source,
        &rationale,
        latency,
        failure.is_some(),
        failure.map(|_| router),
        &serde_json::to_string(&listed).unwrap_or_default(),
        chrono::Utc::now().timestamp(),
    )
    .await
    {
        tracing::warn!(target: "fleetify.routing", error = %e, "could not keep a fleet pick");
    }
}

/// [`pick`] for a turn of `session_id` on Auto, made once per message of the
/// user's: its follow-ups and its reports turns run on the same pick.
pub async fn pick_for_turn(st: &AppState, session_id: &str, task: &str) -> Option<Pick> {
    let mission = crate::services::fleet_mission::turn_mission(session_id);
    if let Some(m) = mission {
        if let Some(p) = cache().lock().unwrap_or_else(|e| e.into_inner()).get(&m) {
            return Some(p.clone());
        }
    }
    let p = pick(st, task, None, Some(session_id)).await?;
    if let Some(m) = mission {
        let mut picks = cache().lock().unwrap_or_else(|e| e.into_inner());
        if picks.len() >= CACHED_PICKS {
            // Missions only grow: the smallest ids are the oldest.
            let mut ids: Vec<u64> = picks.keys().copied().collect();
            ids.sort_unstable();
            for id in ids.into_iter().take(CACHED_PICKS / 2) {
                picks.remove(&id);
            }
        }
        picks.insert(m, p.clone());
    }
    Some(p)
}

fn cache() -> &'static Mutex<HashMap<u64, Pick>> {
    static PICKS: OnceLock<Mutex<HashMap<u64, Pick>>> = OnceLock::new();
    PICKS.get_or_init(Default::default)
}

// ── The routers ──

/// What a model with too few turns to judge is taken to succeed at: a decent
/// model, not yet proven. A record's own figure replaces it: the lower bound
/// of its success rate's 95% Wilson interval, so a record from few turns
/// counts for less.
const UNPROVEN: f64 = 0.6;

/// How much better than the ladder's pick a model's record must be to take
/// its place.
const MARGIN: f64 = 0.1;

/// Records closer than this are even: then the cheaper turn wins, then the
/// quicker one, then the lower price.
const EVEN: f64 = 0.03;

/// How many rungs from the ladder's pick, either way, a model with a better
/// record may stand: about a sixth of the ladder, at least one. The record
/// moves a pick near its rung, never across the ladder.
fn reach(rungs: usize) -> usize {
    (rungs / 6).max(1)
}

/// A task's complexity, as the built-in pick reads it (`intent`).
pub(crate) fn complexity(task: &str) -> ComplexityHint {
    IntentClassifier.classify(&routing_task(task))
}

/// The built-in pick. The task's complexity sets where on the price ladder
/// its model sits, among the CLI agents when there are any. Then the track
/// record: a model near that rung takes the pick when the user's turns on it
/// went clearly better than on the ladder's.
fn builtin(task: &str, cands: &[Candidate], record: &TrackRecord) -> Option<Pick> {
    let hint = complexity(task);
    let mut pool: Vec<&Candidate> = if cands.iter().any(|c| c.cli) {
        cands.iter().filter(|c| c.cli).collect()
    } else {
        cands.iter().collect()
    };
    if pool.is_empty() {
        return None;
    }
    pool.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    let at = match hint {
        ComplexityHint::Trivial => 0.0,
        ComplexityHint::Simple => 0.35,
        ComplexityHint::Medium => 0.65,
        ComplexityHint::Complex => 1.0,
    };
    let mut ladder = ((pool.len() - 1) as f64 * at).round() as usize;
    // Complex work wants a model that reasons: the most capable one that does.
    let wants_reasoning = matches!(hint, ComplexityHint::Complex);
    if wants_reasoning && !pool[ladder].reasoning {
        if let Some(r) = pool.iter().rposition(|c| c.reasoning) {
            ladder = r;
        }
    }
    let proof = |i: usize| record.of(hint, &pool[i].tool, &pool[i].model);
    let score = |i: usize| {
        proof(i)
            .and_then(|(s, _)| s.success)
            .map_or(UNPROVEN, |r| r.low)
    };
    let reasoning_only = wants_reasoning && pool[ladder].reasoning;
    let near =
        ladder.saturating_sub(reach(pool.len()))..=(ladder + reach(pool.len())).min(pool.len() - 1);
    let better: Vec<usize> = near
        .filter(|&i| i != ladder && (!reasoning_only || pool[i].reasoning))
        .filter(|&i| score(i) > score(ladder) + MARGIN)
        .collect();
    let top = better
        .iter()
        .map(|&i| score(i))
        .fold(f64::NEG_INFINITY, f64::max);
    let chosen = better
        .into_iter()
        .filter(|&i| score(i) >= top - EVEN)
        .min_by(|&a, &b| {
            cost_per_turn(proof(a))
                .total_cmp(&cost_per_turn(proof(b)))
                .then_with(|| usual_ms(proof(a)).total_cmp(&usual_ms(proof(b))))
                .then_with(|| pool[a].cost.total_cmp(&pool[b].cost))
        })
        .unwrap_or(ladder);
    let c = pool[chosen];
    let named = |i: usize| format!("{} {}", pool[i].tool, pool[i].model);
    let rationale = if chosen == ladder {
        format!(
            "a {hint:?} task, on the price ladder of {} models: {} {}",
            pool.len(),
            named(chosen),
            said(proof(chosen), hint)
        )
    } else {
        format!(
            "a {hint:?} task, on the price ladder of {} models: {} {}, so it went to {}, near it, \
             which {}",
            pool.len(),
            named(ladder),
            said(proof(ladder), hint),
            named(chosen),
            said(proof(chosen), hint)
        )
    };
    Some(Pick {
        tool: c.tool.clone(),
        model: c.model.clone(),
        source: "builtin",
        rationale,
    })
}

/// A model's cost per turn in its record; unknown sorts last.
fn cost_per_turn(proof: Option<(&Summary, Scope)>) -> f64 {
    proof
        .and_then(|(s, _)| s.cost_per_turn)
        .unwrap_or(f64::INFINITY)
}

/// A model's usual active turn time in its record; unknown sorts last.
fn usual_ms(proof: Option<(&Summary, Scope)>) -> f64 {
    proof
        .and_then(|(s, _)| s.turn_ms)
        .map_or(f64::INFINITY, |d| d.p50)
}

/// What a model's record says, for a pick's rationale.
fn said(proof: Option<(&Summary, Scope)>, hint: ComplexityHint) -> String {
    match proof.and_then(|(s, scope)| Some((s.success?, scope))) {
        Some((r, Scope::Class)) => format!("ended well in {} of its {} {hint:?} turns", r.k, r.n),
        Some((r, Scope::Overall)) => format!("ended well in {} of its {} turns", r.k, r.n),
        None => "has too few turns to judge it by".to_string(),
    }
}

/// Not Diamond's pick among the candidates' models, in its provider names.
async fn notdiamond(st: &AppState, task: &str, cands: &[Candidate]) -> Result<Pick, String> {
    // As the orchestrator builds it: the base URL a card keeps is the
    // service's root, not the model router's.
    let (key, _) = st
        .routing
        .credential("notdiamond")
        .ok_or("its key isn't in the routing setup")?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    for c in cands {
        if let Some(pair) = nd_pair(c) {
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
    }
    let (provider, model) = NotDiamondRouter::new(key)
        .select(task, &pairs)
        .await
        .map_err(|e| e.to_string())?;
    let chosen = cands
        .iter()
        .filter(|c| nd_pair(c).is_some_and(|p| p.0 == provider && p.1 == model))
        .max_by_key(|c| c.cli)
        .ok_or_else(|| format!("it picked {provider}/{model}, which no candidate matches"))?;
    Ok(Pick {
        tool: chosen.tool.clone(),
        model: chosen.model.clone(),
        source: "notdiamond",
        rationale: format!("Not Diamond picked {provider}/{model}"),
    })
}

/// The pick a router that routes and runs a call (`router`: OpenRouter,
/// Requesty or LiteLLM) makes for `task`, run on the user's own provider of
/// its vendor; or, for OpenRouter, through OpenRouter (`may_run_there`) when
/// they have none. `session`: the session the pick is for, when there is one.
async fn probed(
    st: &AppState,
    router: &str,
    task: &str,
    cands: &[Candidate],
    may_run_there: bool,
    session: Option<&str>,
) -> Result<Pick, String> {
    let (key, base_url) = st
        .routing
        .credential(router)
        .ok_or("its key isn't in the routing setup")?;
    let (probe, source) = match router {
        "openrouter" => (ProbeRouter::openrouter(key), "openrouter"),
        "requesty" => (ProbeRouter::requesty(key), "requesty"),
        _ => (
            ProbeRouter::litellm(key, base_url.as_deref().unwrap_or("http://localhost:4000")),
            "litellm",
        ),
    };
    let routed = probe
        .probe_in(task, session)
        .await
        .map_err(|e| e.to_string())?;
    let (vendor, model) = routed
        .split_once('/')
        .ok_or_else(|| format!("it named {routed}, with no vendor"))?;
    if let Some(c) = native(vendor, model, cands) {
        return Ok(Pick {
            tool: c.tool.clone(),
            model: c.model.clone(),
            source,
            rationale: format!("{router} picked {routed}; it runs on {}", c.tool),
        });
    }
    if may_run_there
        && router == "openrouter"
        && crate::providers::keys::get_key("openrouter").is_some()
    {
        return Ok(Pick {
            tool: "openrouter".to_string(),
            model: routed.clone(),
            source: "openrouter",
            rationale: format!("OpenRouter picked {routed}; no provider of yours makes it"),
        });
    }
    Err(format!(
        "it picked {routed}, and no provider of yours makes it"
    ))
}

/// The user's own provider of `vendor`'s `model`: a CLI agent first, then
/// the same model, then the nearest of its family by name.
fn native<'a>(vendor: &str, model: &str, cands: &'a [Candidate]) -> Option<&'a Candidate> {
    let want = norm(model);
    cands.iter().filter(|c| c.vendor == vendor).max_by_key(|c| {
        let have = norm(&c.model);
        (c.cli, have == want, shared_prefix(&have, &want))
    })
}

// ── Names ──

/// Whether `tool` is an HTTP provider, whose calls a gateway may take; a CLI
/// agent calls its own service.
pub(crate) fn is_http_provider(tool: &str) -> bool {
    crate::providers::CATALOG
        .iter()
        .any(|p| p.id == tool && p.kind != crate::providers::ProviderKind::Cli)
}

fn routing_task(task: &str) -> RoutingTask {
    RoutingTask {
        flow: TaskFlow::Dispatch {
            task_id: "fleet-pick".to_string(),
        },
        user_prompt: task.to_string(),
        conversation_history: None,
        workspace_context: WorkspaceHints::default(),
        user_hint: None,
        allowed_agents: Vec::new(),
        budget_remaining: None,
    }
}

/// A vendor name as another router writes it, in OpenRouter's names
/// (`xai` → `x-ai`, `mistral` → `mistralai`).
pub(crate) fn canonical_vendor(vendor: &str) -> String {
    match vendor.to_ascii_lowercase().as_str() {
        "xai" | "grok" => "x-ai".to_string(),
        "mistral" => "mistralai".to_string(),
        "moonshot" => "moonshotai".to_string(),
        "meta" => "meta-llama".to_string(),
        "zai" | "zhipu" => "z-ai".to_string(),
        "alibaba" => "qwen".to_string(),
        "google-ai-studio" | "vertex" | "gemini" => "google".to_string(),
        other => other.to_string(),
    }
}

/// The maker of `model`, as OpenRouter names it.
pub(crate) fn vendor_of(provider: &str, model: &str) -> String {
    if let Some((vendor, _)) = model.split_once('/') {
        return canonical_vendor(vendor);
    }
    let m = model.to_ascii_lowercase();
    let by_name = [
        ("claude", "anthropic"),
        ("gpt", "openai"),
        ("codex", "openai"),
        ("o1", "openai"),
        ("o3", "openai"),
        ("o4", "openai"),
        ("gemini", "google"),
        ("gemma", "google"),
        ("grok", "x-ai"),
        ("kimi", "moonshotai"),
        ("moonshot", "moonshotai"),
        ("deepseek", "deepseek"),
        ("mistral", "mistralai"),
        ("devstral", "mistralai"),
        ("codestral", "mistralai"),
        ("magistral", "mistralai"),
        ("qwen", "qwen"),
        ("glm", "z-ai"),
        ("llama", "meta-llama"),
    ];
    if let Some((_, vendor)) = by_name.iter().find(|(prefix, _)| m.starts_with(prefix)) {
        return (*vendor).to_string();
    }
    match provider {
        "anthropic" | "claude-code" => "anthropic",
        "openai" | "codex-cli" => "openai",
        "gemini-api" | "antigravity-cli" | "antigravity-sdk" => "google",
        "grok" => "x-ai",
        "kimi-api" | "kimi-code" => "moonshotai",
        "deepseek" => "deepseek",
        "mistral" => "mistralai",
        other => other,
    }
    .to_string()
}

/// A candidate as Not Diamond names it: its provider name, and the model in
/// its catalog's form (dotted versions for the newer Claudes). `None` for a
/// vendor Not Diamond doesn't route to.
fn nd_pair(c: &Candidate) -> Option<(String, String)> {
    let provider = match c.vendor.as_str() {
        "anthropic" => "anthropic",
        "openai" => "openai",
        "google" => "google",
        "mistralai" => "mistral",
        "x-ai" => "xai",
        "deepseek" => "deepseek",
        _ => return None,
    };
    let model = c.model.rsplit('/').next().unwrap_or(&c.model);
    let model = if provider == "anthropic" {
        dotted_version(model)
    } else {
        model.to_string()
    };
    Some((provider.to_string(), model))
}

/// `claude-sonnet-4-6` → `claude-sonnet-4.6`: the last two numbers of a
/// version joined by a dot, as Not Diamond's catalog writes them.
pub(crate) fn dotted_version(model: &str) -> String {
    let parts: Vec<&str> = model.split('-').collect();
    let n = parts.len();
    if n >= 3
        && parts[n - 1].chars().all(|c| c.is_ascii_digit())
        && parts[n - 2].chars().all(|c| c.is_ascii_digit())
        && parts[n - 1].len() <= 2
    {
        return format!("{}.{}", parts[..n - 1].join("-"), parts[n - 1]);
    }
    model.to_string()
}

/// A model id compared across providers: lowercase, no vendor, dots as
/// dashes (`anthropic/claude-sonnet-4.6` and `claude-sonnet-4-6` meet).
pub(crate) fn norm(model: &str) -> String {
    model
        .rsplit('/')
        .next()
        .unwrap_or(model)
        .to_ascii_lowercase()
        .replace('.', "-")
}

fn shared_prefix(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}
