//! Hosted gateways that speak the OpenAI API: OpenRouter, Requesty, Vercel AI
//! Gateway, Portkey and Cloudflare AI Gateway.
//!
//! Each one takes the calls of Fleetify's HTTP providers in place of the
//! provider's own URL. They differ in three things: the key's header, how
//! they name the upstream, and how they name models.
//!
//! | Gateway | Key | Upstream named by | Model |
//! |---|---|---|---|
//! | OpenRouter | `Authorization` | the model | `anthropic/claude-sonnet-4.6` |
//! | Requesty | `Authorization` | the model | `anthropic/claude-sonnet-4-6` |
//! | Vercel | `Authorization` | the model | `anthropic/claude-sonnet-4-6` |
//! | Portkey | `x-portkey-api-key` | `x-portkey-provider` | as the provider names it |
//! | Cloudflare | `cf-aig-authorization` | the model (`/compat`) | `anthropic/claude-sonnet-4-6` |
//!
//! OpenRouter, Requesty and Vercel bill the call themselves. Portkey and
//! Cloudflare pass it on with the provider's own key, which the bridge
//! still sends in `Authorization`.
//!
//! The vendor of a model comes from its name (`routing::fleet_pick`), and
//! each gateway's vendor names are best effort; a model id that already
//! names its vendor (`x/y`) is kept as it is.
//!
//! Only HTTP providers go through a gateway; a CLI agent calls its own
//! service.

use async_trait::async_trait;
use http::{HeaderMap, HeaderName, HeaderValue};
use reqwest::Client;
use std::time::Duration;

use crate::services::routing::fleet_pick::{dotted_version, vendor_of};
use crate::services::routing::traits::{ProviderKind, ProxyGateway, RouterError};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    OpenRouter,
    Requesty,
    Vercel,
    Portkey,
    Cloudflare,
}

#[derive(Clone)]
pub struct CompatGateway {
    style: Style,
    base: String,
    key: String,
    client: Client,
}

impl CompatGateway {
    fn with(style: Style, base: &str, key: String) -> Self {
        let client = fleetify_core::tls::http_client_builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_else(|_| fleetify_core::tls::http_client());
        Self {
            style,
            base: base.trim_end_matches('/').to_string(),
            key,
            client,
        }
    }

    pub fn openrouter(key: String) -> Self {
        Self::with(Style::OpenRouter, "https://openrouter.ai/api/v1", key)
    }

    pub fn requesty(key: String) -> Self {
        Self::with(Style::Requesty, "https://router.requesty.ai/v1", key)
    }

    pub fn vercel(key: String) -> Self {
        Self::with(Style::Vercel, "https://ai-gateway.vercel.sh/v1", key)
    }

    pub fn portkey(key: String) -> Self {
        Self::with(Style::Portkey, "https://api.portkey.ai/v1", key)
    }

    /// `gateway_url` is the gateway's own root, as Cloudflare shows it:
    /// `https://gateway.ai.cloudflare.com/v1/<account>/<gateway>`.
    pub fn cloudflare(key: String, gateway_url: &str) -> Self {
        Self::with(Style::Cloudflare, gateway_url, key)
    }

    fn header(h: &mut HeaderMap, name: &'static str, value: &str) {
        if let Ok(v) = HeaderValue::from_str(value) {
            h.insert(HeaderName::from_static(name), v);
        }
    }
}

/// The upstream of a call, as Portkey names it.
fn portkey_provider(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Anthropic => "anthropic",
        ProviderKind::Google => "google",
        ProviderKind::OpenAI | ProviderKind::OpenAICompatible => "openai",
    }
}

/// A vendor (OpenRouter's names) as `style` names it.
fn vendor_name(style: Style, vendor: &str) -> String {
    let name = match (style, vendor) {
        (Style::Requesty | Style::Vercel, "x-ai") => "xai",
        (Style::Requesty | Style::Vercel, "mistralai") => "mistral",
        (Style::Requesty, "moonshotai") => "moonshot",
        (Style::Vercel, "qwen") => "alibaba",
        (Style::Vercel, "z-ai") => "zai",
        (Style::Vercel | Style::Requesty, "meta-llama") => "meta",
        (Style::Cloudflare, "google") => "google-ai-studio",
        (Style::Cloudflare, "x-ai") => "grok",
        (Style::Cloudflare, "mistralai") => "mistral",
        (_, other) => other,
    };
    name.to_string()
}

#[async_trait]
impl ProxyGateway for CompatGateway {
    fn id(&self) -> &'static str {
        match self.style {
            Style::OpenRouter => "openrouter",
            Style::Requesty => "requesty",
            Style::Vercel => "vercel",
            Style::Portkey => "portkey",
            Style::Cloudflare => "cloudflare",
        }
    }

    fn display_name(&self) -> &'static str {
        match self.style {
            Style::OpenRouter => "OpenRouter",
            Style::Requesty => "Requesty",
            Style::Vercel => "Vercel AI Gateway",
            Style::Portkey => "Portkey",
            Style::Cloudflare => "Cloudflare AI Gateway",
        }
    }

    fn base_url(&self, _provider: ProviderKind) -> Option<String> {
        Some(match self.style {
            // The OpenAI-compatible endpoint of the gateway.
            Style::Cloudflare => format!("{}/compat", self.base),
            _ => self.base.clone(),
        })
    }

    fn extra_headers(&self) -> HeaderMap {
        let mut h = HeaderMap::new();
        let bearer = format!("Bearer {}", self.key);
        match self.style {
            Style::OpenRouter => {
                Self::header(&mut h, "authorization", &bearer);
                for (name, value) in
                    crate::bridges::openai_compat::attribution_headers("openrouter")
                {
                    if let (Ok(n), Ok(v)) = (
                        HeaderName::from_bytes(name.as_bytes()),
                        HeaderValue::from_str(value),
                    ) {
                        h.insert(n, v);
                    }
                }
            }
            Style::Requesty | Style::Vercel => Self::header(&mut h, "authorization", &bearer),
            Style::Portkey => Self::header(&mut h, "x-portkey-api-key", &self.key),
            Style::Cloudflare => Self::header(&mut h, "cf-aig-authorization", &bearer),
        }
        h
    }

    fn headers_for(&self, provider: ProviderKind) -> HeaderMap {
        let mut h = self.extra_headers();
        if self.style == Style::Portkey {
            Self::header(&mut h, "x-portkey-provider", portkey_provider(provider));
        }
        h
    }

    fn model_id(&self, _provider: ProviderKind, model: &str) -> Option<String> {
        if model.contains('/') || self.style == Style::Portkey {
            return None;
        }
        let vendor = vendor_of("", model);
        let name = vendor_name(self.style, &vendor);
        Some(match self.style {
            // OpenRouter writes the newer Claude versions with a dot.
            Style::OpenRouter if vendor == "anthropic" => {
                format!("{name}/{}", dotted_version(model))
            }
            _ => format!("{name}/{model}"),
        })
    }

    async fn health_check(&self) -> Result<(), RouterError> {
        // A call the key opens and a bad key is refused on: OpenRouter's key
        // record, the model lists elsewhere. Cloudflare's gateway has no
        // such call: one it doesn't refuse counts as reachable.
        let url = match self.style {
            Style::OpenRouter => format!("{}/key", self.base),
            Style::Cloudflare => self.base.clone(),
            _ => format!("{}/models", self.base),
        };
        let mut req = self.client.get(url);
        for (name, value) in self.extra_headers().iter() {
            req = req.header(name, value);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| RouterError::Network(e.to_string()))?;
        let status = resp.status();
        if matches!(status.as_u16(), 401 | 403) {
            return Err(RouterError::Auth);
        }
        if status.is_success() || self.style == Style::Cloudflare {
            Ok(())
        } else {
            Err(RouterError::Upstream(status.to_string()))
        }
    }
}
