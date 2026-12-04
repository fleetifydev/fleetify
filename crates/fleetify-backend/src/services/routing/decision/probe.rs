//! Routers that route a call and run it, made to decide: OpenRouter's Auto
//! Router, Requesty's smart routing and a LiteLLM proxy's auto router.
//!
//! None of them returns a recommendation: each picks the model for a request
//! itself and runs it. Each does say which model it ran, in the response's
//! `model` field (e.g. `anthropic/claude-sonnet-5`). So a decision is a
//! probe: the task goes to the router's routing model with a one-token
//! answer, and the `model` that comes back is the pick. It costs the task
//! text's input on that model and one output token.
//!
//! | Router | Endpoint | Routing model (`routing::routing_models`) |
//! |---|---|---|
//! | OpenRouter | `https://openrouter.ai/api/v1` | `openrouter/auto-code`, its Auto Router for coding agents, unless the user names another (`openrouter/auto` routes mixed work) |
//! | Requesty | `https://router.requesty.ai/v1` | the user's routing policy, `policy/<name>`: Requesty has no alias of its own (`smart-task` is an "Invalid model ID") |
//! | LiteLLM | the user's proxy | the auto router its config names, `auto_router` by default |
//!
//! The pick names a vendor and a model, not one of Fleetify's agents:
//! `routing::fleet_pick` runs it on the user's own provider of that vendor
//! when there is one (Claude Code for `anthropic/…`). For the per-session
//! routing ([`DecisionRouter`]), the vendor maps to an [`AgentKind`] among
//! the candidates, or the orchestrator falls back to the built-in router.
//!
//! A probe for a turn of a session names the session to OpenRouter
//! (`x-session-id`): its router then takes the session's turns as one
//! conversation, so they keep to one model and its cache.

use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;

use crate::services::routing::fleet_pick::{canonical_vendor, vendor_of};
use crate::services::routing::traits::{
    AgentCandidate, AgentKind, DecisionRouter, DecisionSource, RouterDecision, RouterError,
    RoutingTask, TaskFlow,
};

/// The most of a task a probe sends: enough to judge it by, little to pay.
const PROBE_CHARS: usize = 6_000;

/// OpenRouter's routing model when the user names none: its Auto Router for
/// coding agents. Fleet's tasks are coding work.
const OPENROUTER_ROUTING_MODEL: &str = "openrouter/auto-code";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    OpenRouter,
    Requesty,
    LiteLLM,
}

pub struct ProbeRouter {
    kind: Kind,
    /// The router's OpenAI-compatible root.
    base: String,
    key: String,
    /// The model id that asks the router to route.
    routing_model: String,
    client: Client,
}

impl ProbeRouter {
    fn with(kind: Kind, base: &str, key: String, routing_model: &str) -> Self {
        let client = fleetify_core::tls::http_client_builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| fleetify_core::tls::http_client());
        Self {
            kind,
            base: base.trim_end_matches('/').to_string(),
            key,
            routing_model: routing_model.to_string(),
            client,
        }
    }

    /// With the routing model the user set for each
    /// (`routing::routing_models`), or its default.
    pub fn openrouter(key: String) -> Self {
        let model = crate::services::routing::routing_models::get("openrouter");
        let model = model.as_deref().unwrap_or(OPENROUTER_ROUTING_MODEL);
        Self::with(Kind::OpenRouter, "https://openrouter.ai/api/v1", key, model)
    }

    /// Requesty routes only by a routing policy of the user's: without one,
    /// a probe is refused here, before it costs a call.
    pub fn requesty(key: String) -> Self {
        let model = crate::services::routing::routing_models::get("requesty").unwrap_or_default();
        Self::with(Kind::Requesty, "https://router.requesty.ai/v1", key, &model)
    }

    /// `proxy_url` is the proxy's root, e.g. `http://localhost:4000`.
    pub fn litellm(key: String, proxy_url: &str) -> Self {
        let base = format!("{}/v1", proxy_url.trim_end_matches('/'));
        let model = crate::services::routing::routing_models::get("litellm");
        let model = model.as_deref().unwrap_or("auto_router");
        Self::with(Kind::LiteLLM, &base, key, model)
    }

    /// The model the router picks for `prompt`, as `vendor/model` in
    /// OpenRouter's vendor names (`anthropic/claude-sonnet-5`).
    pub async fn probe(&self, prompt: &str) -> Result<String, RouterError> {
        self.probe_in(prompt, None).await
    }

    /// [`Self::probe`] for a turn of `session`, which OpenRouter keeps its
    /// session's turns together by.
    pub async fn probe_in(
        &self,
        prompt: &str,
        session: Option<&str>,
    ) -> Result<String, RouterError> {
        if self.routing_model.is_empty() {
            return Err(RouterError::InvalidResponse(
                "no routing policy: create one at https://app.requesty.ai/routing-policies \
                 and enter it (policy/<name>) in Settings → Routers"
                    .into(),
            ));
        }
        let text: String = prompt.chars().take(PROBE_CHARS).collect();
        let mut req = self
            .client
            .post(format!("{}/chat/completions", self.base))
            .bearer_auth(&self.key)
            .json(&json!({
                "model": self.routing_model,
                "messages": [{ "role": "user", "content": text }],
                "max_tokens": 1,
            }));
        if self.kind == Kind::OpenRouter {
            for (name, value) in crate::bridges::openai_compat::attribution_headers("openrouter") {
                req = req.header(*name, *value);
            }
            if let Some(id) = session.filter(|s| !s.is_empty()) {
                req = req.header("x-session-id", id);
            }
        }
        let resp = req
            .send()
            .await
            .map_err(|e| RouterError::Network(e.to_string()))?;
        let status = resp.status();
        if matches!(status.as_u16(), 401 | 403) {
            return Err(RouterError::Auth);
        }
        if !status.is_success() {
            // What the router said, so a refusal reads as its reason.
            let text: String = resp
                .text()
                .await
                .unwrap_or_default()
                .chars()
                .take(300)
                .collect();
            return Err(RouterError::Upstream(format!("{status}: {text}")));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| RouterError::InvalidResponse(e.to_string()))?;
        let model = body
            .get("model")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty() && *m != self.routing_model)
            .ok_or_else(|| {
                RouterError::InvalidResponse("the router named no model it routed to".into())
            })?;
        // A LiteLLM deployment may name the model alone: its vendor comes
        // from its name, as for any model of Fleetify's.
        Ok(match model.split_once('/') {
            Some((vendor, name)) => format!("{}/{name}", canonical_vendor(vendor)),
            None => format!("{}/{model}", vendor_of("", model)),
        })
    }
}

/// The agent family of a vendor, for the per-session routing.
fn agent_of_vendor(vendor: &str, candidates: &[AgentCandidate]) -> Option<AgentKind> {
    let wanted: &[AgentKind] = match vendor {
        "anthropic" => &[AgentKind::Claude],
        "openai" => &[AgentKind::Codex, AgentKind::OpenAI],
        "google" => &[AgentKind::Gemini],
        "moonshotai" => &[AgentKind::Kimi],
        _ => &[],
    };
    wanted
        .iter()
        .copied()
        .find(|a| candidates.iter().any(|c| c.agent == *a))
}

#[async_trait]
impl DecisionRouter for ProbeRouter {
    fn id(&self) -> &'static str {
        match self.kind {
            Kind::OpenRouter => "openrouter",
            Kind::Requesty => "requesty",
            Kind::LiteLLM => "litellm",
        }
    }

    fn display_name(&self) -> &'static str {
        match self.kind {
            Kind::OpenRouter => "OpenRouter",
            Kind::Requesty => "Requesty",
            Kind::LiteLLM => "LiteLLM",
        }
    }

    async fn recommend(
        &self,
        task: &RoutingTask,
        candidates: &[AgentCandidate],
    ) -> Result<RouterDecision, RouterError> {
        if candidates.is_empty() {
            return Err(RouterError::NotConfigured);
        }
        let session = match &task.flow {
            TaskFlow::Chat { session_id } => Some(session_id.as_str()),
            TaskFlow::Dispatch { .. } => None,
        };
        let routed = self.probe_in(&task.user_prompt, session).await?;
        let (vendor, model) = routed.split_once('/').unwrap_or(("", routed.as_str()));
        let agent = agent_of_vendor(vendor, candidates)
            .ok_or_else(|| RouterError::InvalidResponse(format!("no candidate runs {routed}")))?;
        Ok(RouterDecision {
            agent,
            model: model.replace('.', "-"),
            rationale: format!("{} picked {routed}", self.display_name()),
            source: match self.kind {
                Kind::OpenRouter => DecisionSource::OpenRouter,
                Kind::Requesty => DecisionSource::Requesty,
                Kind::LiteLLM => DecisionSource::LiteLLM,
            },
            fallback_chain: Vec::new(),
        })
    }

    async fn health_check(&self) -> Result<(), RouterError> {
        // A call the key opens, free, that a bad key is refused on.
        let url = match self.kind {
            Kind::OpenRouter => format!("{}/key", self.base),
            Kind::Requesty | Kind::LiteLLM => format!("{}/models", self.base),
        };
        let resp = self
            .client
            .get(url)
            .bearer_auth(&self.key)
            .send()
            .await
            .map_err(|e| RouterError::Network(e.to_string()))?;
        if resp.status().is_success() {
            Ok(())
        } else if matches!(resp.status().as_u16(), 401 | 403) {
            Err(RouterError::Auth)
        } else {
            Err(RouterError::Upstream(resp.status().to_string()))
        }
    }
}
