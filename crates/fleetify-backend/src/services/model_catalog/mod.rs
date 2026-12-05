//! The remote model catalog: the key-less baseline layer of model
//! discovery (docs/MODEL_DISCOVERY.md). Each provider's or agent's
//! curated models come from the Fleetify catalog API, else the jsDelivr
//! origin, else the last copy cached on disk ([`remote`]); a small
//! version pointer tells when the cached lineup is stale and which
//! staged catalog this device is assigned ([`version`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::RwLock;

mod remote;
mod version;

pub(crate) use remote::*;
pub use version::*;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct CatalogModalities {
    #[serde(default)]
    pub(crate) input: Vec<String>,
    #[serde(default)]
    pub(crate) output: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct ProviderModel {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) ctx: Option<String>,
    /// Reasoning-effort lever flag. `None` for live-discovery sources that
    /// don't report it (OpenRouter / Cloudflare) — the renderer then defaults
    /// it false; `Some(_)` when the remote catalog supplies it.
    pub(crate) supports_effort: Option<bool>,
    /// Picker sub-group (Perplexity "Sonar API" / "Agent API"). Catalog-only.
    pub(crate) group: Option<String>,
    /// Small badge next to the model ("Reasoning", "Research", …). Catalog-only.
    pub(crate) note: Option<String>,
    /// Per-model endpoint override (Perplexity Agent → `/v1/agent`). Catalog-only.
    pub(crate) endpoint: Option<String>,
    /// Rich effort descriptor (EffortCapability JSON) from the remote catalog.
    /// Opaque here — passed through verbatim to the renderer. `None` for
    /// live-discovery sources (OpenRouter/Cloudflare) that don't report it.
    pub(crate) effort: Option<serde_json::Value>,
    /// Provider's default model flag (from the remote catalog). `false` unless
    /// the catalog marks this model as the provider's default.
    #[serde(default)]
    pub(crate) default: bool,
    /// Catalog availability switch. `Some(false)` ⇒ the model is retired:
    /// hidden from the picker and rejected at send. `None`/`Some(true)` ⇒
    /// selectable. `#[serde(default)]` so disk-cache files written before this
    /// field existed still deserialize.
    #[serde(default)]
    pub(crate) active: Option<bool>,
    /// Picker sort weight from the catalog — higher floats the model toward the
    /// top of its provider's list (the renderer sorts by it, ties keep order).
    /// `None` ⇒ unweighted (treated as 0). `#[serde(default)]` so older
    /// disk-cache files still deserialize.
    #[serde(default)]
    pub(crate) priority: Option<i64>,
    // Optional so catalogs and disk caches from older versions remain readable.
    #[serde(default)]
    pub(crate) tags: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) tool_call: Option<bool>,
    #[serde(default)]
    pub(crate) reasoning: Option<bool>,
    #[serde(default)]
    pub(crate) modalities: Option<CatalogModalities>,
}

pub(crate) type ProviderModelList = Vec<ProviderModel>;

impl ProviderModel {
    /// Live-discovery constructor: id + label (+ optional ctx), no catalog
    /// metadata. Used by the OpenRouter / Cloudflare parsers whose upstream
    /// payloads carry neither effort flags nor picker groups.
    pub(crate) fn basic(id: String, label: String, ctx: Option<String>) -> Self {
        Self {
            id,
            label,
            ctx,
            supports_effort: None,
            group: None,
            note: None,
            endpoint: None,
            effort: None,
            default: false,
            active: None,
            priority: None,
            tags: None,
            tool_call: None,
            reasoning: None,
            modalities: None,
        }
    }
}

/// `128000 → "128K"`, `1_000_000 → "1M"`, `200000 → "200K"`. Display-only.
pub(crate) fn humanize_context(n: u64) -> String {
    if n >= 1_000_000 {
        let m = n as f64 / 1_000_000.0;
        if (m - m.round()).abs() < 0.05 {
            format!("{}M", m.round() as u64)
        } else {
            format!("{m:.1}M")
        }
    } else if n >= 1_000 {
        format!("{}K", n / 1_000)
    } else {
        n.to_string()
    }
}

/// `resp`'s body as JSON, if it is at most `limit` bytes
/// (`fleetify_core::capped`) and parses.
pub(crate) async fn read_json_capped(resp: reqwest::Response, limit: usize) -> Option<Value> {
    let body = fleetify_core::capped::read_capped(resp, limit).await.ok()?;
    serde_json::from_slice(&body).ok()
}

#[cfg(test)]
mod tests;
