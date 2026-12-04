//! OpenRouter as a decision router.
//!
//! OpenRouter's Auto Router (`openrouter/auto`) picks the model for a
//! request itself and runs it: it returns no recommendation. It does say
//! which model it ran, in the response's `model` field (e.g.
//! `anthropic/claude-sonnet-5`). So a decision is a probe: the task goes to
//! `openrouter/auto` with a one-token answer, and the `model` that comes
//! back is the pick. It costs the task text's input on that model and one
//! output token, and no router fee.
//!
//! The pick names a vendor and a model, not one of Fleetify's agents:
//! `routing::fleet_pick` runs it on the user's own provider of that vendor
//! when there is one (Claude Code for `anthropic/…`), and on OpenRouter
//! itself otherwise. For the legacy per-session routing ([`DecisionRouter`]),
//! the vendor maps to an [`AgentKind`] among the candidates, or the
//! orchestrator falls back to the built-in router.

use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;

use crate::services::routing::traits::{
    AgentCandidate, AgentKind, DecisionRouter, DecisionSource, RouterDecision, RouterError,
    RoutingTask,
};

const BASE_URL: &str = "https://openrouter.ai/api/v1";
/// The model id of OpenRouter's Auto Router.
const AUTO_MODEL: &str = "openrouter/auto";
/// The most of a task a probe sends: enough to judge it by, little to pay.
const PROBE_CHARS: usize = 6_000;

pub struct OpenRouterRouter {
    client: Client,
    api_key: String,
}

impl OpenRouterRouter {
    pub fn new(api_key: String) -> Self {
        let client = fleetify_core::tls::http_client_builder()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| fleetify_core::tls::http_client());
        Self { client, api_key }
    }

    /// The model OpenRouter's Auto Router picks for `prompt`, as
    /// `vendor/model` (e.g. `anthropic/claude-sonnet-5`).
    pub async fn probe(&self, prompt: &str) -> Result<String, RouterError> {
        let text: String = prompt.chars().take(PROBE_CHARS).collect();
        let mut req = self
            .client
            .post(format!("{BASE_URL}/chat/completions"))
            .bearer_auth(&self.api_key)
            .json(&json!({
                "model": AUTO_MODEL,
                "messages": [{ "role": "user", "content": text }],
                "max_tokens": 1,
            }));
        for (name, value) in crate::bridges::openai_compat::attribution_headers("openrouter") {
            req = req.header(*name, *value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| RouterError::Network(e.to_string()))?;
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(RouterError::Auth);
        }
        if !status.is_success() {
            return Err(RouterError::Upstream(status.to_string()));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| RouterError::InvalidResponse(e.to_string()))?;
        body.get("model")
            .and_then(Value::as_str)
            .filter(|m| m.contains('/') && *m != AUTO_MODEL)
            .map(str::to_string)
            .ok_or_else(|| {
                RouterError::InvalidResponse("OpenRouter named no model it routed to".into())
            })
    }
}

/// The agent family of an OpenRouter vendor, for the legacy routing.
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
impl DecisionRouter for OpenRouterRouter {
    fn id(&self) -> &'static str {
        "openrouter"
    }
    fn display_name(&self) -> &'static str {
        "OpenRouter"
    }

    async fn recommend(
        &self,
        task: &RoutingTask,
        candidates: &[AgentCandidate],
    ) -> Result<RouterDecision, RouterError> {
        if candidates.is_empty() {
            return Err(RouterError::NotConfigured);
        }
        let routed = self.probe(&task.user_prompt).await?;
        let (vendor, model) = routed.split_once('/').unwrap_or(("", routed.as_str()));
        let agent = agent_of_vendor(vendor, candidates)
            .ok_or_else(|| RouterError::InvalidResponse(format!("no candidate runs {routed}")))?;
        Ok(RouterDecision {
            agent,
            model: model.replace('.', "-"),
            rationale: format!("OpenRouter's Auto Router picked {routed}"),
            source: DecisionSource::OpenRouter,
            fallback_chain: Vec::new(),
        })
    }

    async fn health_check(&self) -> Result<(), RouterError> {
        // The key's own record: free, and refused for a bad key.
        let resp = self
            .client
            .get(format!("{BASE_URL}/key"))
            .bearer_auth(&self.api_key)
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
