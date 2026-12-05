//! Not Diamond DecisionRouter — POSTs to the documented v2 endpoint:
//!   https://api.notdiamond.ai/v2/modelRouter/modelSelect
//!
//! Request shape (verified against docs.notdiamond.ai/reference):
//!   {
//!     "messages": [ { "role": "user", "content": "…" } ],
//!     "llm_providers": [
//!       { "provider": "anthropic", "model": "claude-sonnet-4-6" },
//!       { "provider": "openai",    "model": "gpt-5-mini" }
//!     ],
//!     "tradeoff": "cost" | "latency" | null      // default = quality
//!   }
//!
//! Response shape:
//!   {
//!     "providers": [ { "provider": "anthropic", "model": "claude-sonnet-4-6" } ],
//!     "session_id": "…"
//!   }
//!
//! Not Diamond returns `providers` as an ARRAY ordered by best-match. We
//! consume `providers[0]` as the chosen provider/model pair and (when the
//! array has more entries) treat the tail as routing-recommended fallbacks.

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;

use crate::services::routing::traits::{
    AgentCandidate, AgentKind, DecisionRouter, DecisionSource, RouterDecision, RouterError,
    RoutingTask,
};

const DEFAULT_BASE_URL: &str = "https://api.notdiamond.ai/v2/modelRouter";

#[derive(Clone)]
pub struct NotDiamondRouter {
    client: Client,
    base_url: String,
    api_key: String,
}

#[derive(Serialize)]
struct MessageRef<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct LlmProvider<'a> {
    provider: &'a str,
    model: &'a str,
}

#[derive(Serialize)]
struct ModelSelectRequest<'a> {
    messages: Vec<MessageRef<'a>>,
    llm_providers: Vec<LlmProvider<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tradeoff: Option<&'a str>,
}

#[derive(Deserialize, Debug)]
struct ProviderModel {
    provider: String,
    model: String,
}

#[derive(Deserialize, Debug)]
struct ModelSelectResponse {
    /// v2 returns `providers` as an ordered array. Older responses may have
    /// used a flat `{provider, model}` shape — `provider`/`model` here let
    /// us fall back to that path if the API ever serves it.
    #[serde(default)]
    providers: Vec<ProviderModel>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
}

impl NotDiamondRouter {
    /// Not Diamond's pick for `prompt` among `pairs` of (provider, model),
    /// in its own provider names (`anthropic`, `openai`, `google`, …). For
    /// Auto routing, whose candidates aren't [`AgentKind`]s.
    pub async fn select(
        &self,
        prompt: &str,
        pairs: &[(String, String)],
    ) -> Result<(String, String), RouterError> {
        if pairs.is_empty() {
            return Err(RouterError::NotConfigured);
        }
        let req = ModelSelectRequest {
            messages: vec![MessageRef {
                role: "user",
                content: prompt,
            }],
            llm_providers: pairs
                .iter()
                .map(|(provider, model)| LlmProvider {
                    provider: provider.as_str(),
                    model: model.as_str(),
                })
                .collect(),
            tradeoff: Some("cost"),
        };
        let resp = self
            .client
            .post(format!("{}/modelSelect", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&req)
            .send()
            .await
            .map_err(|e| RouterError::Network(e.to_string()))?;
        if !resp.status().is_success() {
            let status = resp.status();
            if status.as_u16() == 401 || status.as_u16() == 403 {
                return Err(RouterError::Auth);
            }
            return Err(RouterError::Upstream(status.to_string()));
        }
        let body: ModelSelectResponse = resp
            .json()
            .await
            .map_err(|e| RouterError::InvalidResponse(e.to_string()))?;
        if let Some(first) = body.providers.first() {
            return Ok((first.provider.clone(), first.model.clone()));
        }
        match (body.provider, body.model) {
            (Some(p), Some(m)) => Ok((p, m)),
            _ => Err(RouterError::InvalidResponse(
                "Not Diamond named no provider and model".into(),
            )),
        }
    }

    pub fn new(api_key: String) -> Self {
        Self::with_base_url(api_key, DEFAULT_BASE_URL.to_string())
    }

    pub fn with_base_url(api_key: String, base_url: String) -> Self {
        let client = fleetify_core::tls::http_client_builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_else(|_| fleetify_core::tls::http_client());
        Self {
            client,
            base_url,
            api_key,
        }
    }
}

fn provider_prefix(a: AgentKind) -> &'static str {
    match a {
        AgentKind::Claude => "anthropic",
        AgentKind::OpenAI => "openai",
        AgentKind::Gemini => "google",
        AgentKind::Codex => "openai",
        // Not Diamond doesn't currently support Kimi as a routing target.
        // Returning the openai-compat prefix means the router will at
        // least round-trip with a sane provider family for telemetry.
        AgentKind::Kimi => "openai",
        // GitHub Copilot is not a routing target (locally-run).
        // Returning the openai-compat prefix for telemetry.
        AgentKind::GitHubCopilot => "openai",
    }
}

fn agent_from_provider(p: &str) -> Option<AgentKind> {
    match p {
        "anthropic" => Some(AgentKind::Claude),
        "openai" => Some(AgentKind::OpenAI),
        "google" => Some(AgentKind::Gemini),
        _ => None,
    }
}

#[async_trait]
impl DecisionRouter for NotDiamondRouter {
    fn id(&self) -> &'static str {
        "notdiamond"
    }
    fn display_name(&self) -> &'static str {
        "Not Diamond"
    }

    async fn health_check(&self) -> Result<(), RouterError> {
        // Not Diamond doesn't advertise a `/health` endpoint; the cheapest
        // way to validate creds is a no-op call to a model-listing endpoint.
        // We just do a lightweight credential probe: a HEAD on the base URL
        // accepts the bearer and 4xx-es on a bad key without billing the
        // user for a routing call.
        let resp = self
            .client
            .get("https://api.notdiamond.ai/v2/models")
            .bearer_auth(&self.api_key)
            .send()
            .await
            .map_err(|e| RouterError::Network(e.to_string()))?;
        if resp.status().is_success() {
            Ok(())
        } else if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
            Err(RouterError::Auth)
        } else {
            Err(RouterError::Upstream(resp.status().to_string()))
        }
    }

    async fn recommend(
        &self,
        task: &RoutingTask,
        candidates: &[AgentCandidate],
    ) -> Result<RouterDecision, RouterError> {
        // Flatten the per-agent tier lists into Not Diamond's required
        // `llm_providers: [{provider, model}]` shape.
        let mut providers: Vec<LlmProvider> = Vec::new();
        for c in candidates {
            let prefix = provider_prefix(c.agent);
            for tier in &c.tiers {
                providers.push(LlmProvider {
                    provider: prefix,
                    model: tier,
                });
            }
        }
        if providers.is_empty() {
            return Err(RouterError::NotConfigured);
        }

        let req = ModelSelectRequest {
            messages: vec![MessageRef {
                role: "user",
                content: &task.user_prompt,
            }],
            llm_providers: providers,
            tradeoff: Some("cost"),
        };

        let resp = self
            .client
            .post(format!("{}/modelSelect", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&req)
            .send()
            .await
            .map_err(|e| RouterError::Network(e.to_string()))?;

        if !resp.status().is_success() {
            let status = resp.status();
            if status.as_u16() == 401 || status.as_u16() == 403 {
                return Err(RouterError::Auth);
            }
            return Err(RouterError::Upstream(status.to_string()));
        }

        let body: ModelSelectResponse = resp
            .json()
            .await
            .map_err(|e| RouterError::InvalidResponse(e.to_string()))?;

        // Prefer the new `providers[]` array form, fall back to flat fields
        // for robustness against schema drift.
        let (chosen_provider, chosen_model) = if let Some(first) = body.providers.first() {
            (first.provider.clone(), first.model.clone())
        } else if let (Some(p), Some(m)) = (body.provider.clone(), body.model.clone()) {
            (p, m)
        } else {
            return Err(RouterError::InvalidResponse(
                "Not Diamond response missing both providers[] and provider/model fields".into(),
            ));
        };

        let agent = agent_from_provider(&chosen_provider).ok_or_else(|| {
            RouterError::InvalidResponse(format!("unknown provider {chosen_provider}"))
        })?;

        // Fallback chain: prefer Not Diamond's own ordering when it gave us
        // more than one entry; otherwise synthesise from the candidate list.
        let mut fallback: Vec<(AgentKind, String)> = Vec::new();
        if body.providers.len() > 1 {
            for entry in body.providers.iter().skip(1) {
                if let Some(a) = agent_from_provider(&entry.provider) {
                    fallback.push((a, entry.model.clone()));
                }
            }
        } else {
            fallback = candidates
                .iter()
                .flat_map(|c| c.tiers.iter().map(move |t| (c.agent, t.clone())))
                .filter(|(_, m)| *m != chosen_model)
                .collect();
        }

        Ok(RouterDecision {
            agent,
            model: chosen_model,
            rationale: format!(
                "Not Diamond selection (session={})",
                body.session_id.unwrap_or_default()
            ),
            source: DecisionSource::NotDiamond,
            fallback_chain: fallback,
        })
    }
}

#[cfg(test)]
mod tests;
