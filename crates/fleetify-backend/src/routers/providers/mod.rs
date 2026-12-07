//! Faithful port of `app/routers/providers.py` — model catalog and
//! provider/CLI scan (claude/codex CLI presence + auth indicators,
//! ollama HTTP probe, env-key inventory).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use fleetify_core::process::tokio_command;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::providers::cli_auth;
use crate::routers::AppState;

use crate::services::model_catalog::{
    fetch_remote_catalog, humanize_context, read_json_capped, ProviderModel, ProviderModelList,
};
use crate::services::provider_caches::with_sign_in_verdicts;
pub use crate::services::provider_caches::{AgentScanCache, HealthSnapshot, HttpHealthCache};

mod agent_models;
mod catalog;
mod cloudflare;
mod provider_models;
mod scan;

pub use agent_models::*;
pub use catalog::*;
use cloudflare::*;
use provider_models::*;
pub use scan::*;

// The catalog version and rollout moved to services::model_catalog; the old
// paths stay for callers outside this module.
pub use crate::services::model_catalog::{
    active_catalog_version, device_rollout_bucket, revalidate_remote_catalog, CatalogRevalidation,
    CatalogVersion,
};

#[derive(Deserialize)]
struct ScanQuery {
    #[serde(default)]
    refresh: Option<u8>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/models", get(list_models))
        .route("/providers/scan", get(scan_providers))
        .route("/providers/catalog", get(providers_catalog))
        .route("/providers/health", get(http_health))
        .route("/agents/scan", get(scan_agents_cached))
        .route("/agents/{id}/auth", get(agent_auth_status))
        .route("/agents/{id}/models", get(list_agent_models))
        .route("/providers/{id}/models", get(provider_models_route))
        .route(
            "/providers/ollama/suggestions",
            get(list_ollama_suggestions),
        )
        .route("/providers/cloudflare/verify", post(cloudflare_verify))
        .route("/providers/catalog/revalidate", post(revalidate_catalog))
}

use crate::providers::capabilities;

// ── Dynamic per-agent model discovery ──────────────────────────────────
// OpenCode, Grok Build and the other ACP agents source their model catalog
// at runtime, not from the static `ProviderSpec::default_models`. This
// endpoint surfaces that catalog to the composer's model picker BEFORE a chat
// session has cold-started, so the picker isn't limited to the curated
// CLI_MODELS fallback. Strategy is
// per-agent (mirrors `scan_probe_for`): OpenCode via the cheap `opencode
// models` CLI (no auth; ids already match the ACP session); the ACP agents via
// a short ACP `session/new` probe (the only source whose ids match what the
// bridge applies via `set_config_option`). Results are TTL-cached so opening
// the picker repeatedly doesn't re-spawn the agent.

#[derive(Deserialize)]
struct ModelsQuery {
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    refresh: Option<u8>,
}

/// `?cached=1` on the model discovery routes (the renderer's startup
/// preload): answer at once with any list already known, one an earlier start
/// kept on disk included, and refresh it behind the answer. An extractor of
/// its own beside [`ModelsQuery`].
#[derive(Deserialize)]
struct CachedQuery {
    #[serde(default)]
    cached: Option<u8>,
}

impl CachedQuery {
    fn on(&self) -> bool {
        self.cached == Some(1)
    }
}

#[cfg(test)]
mod tests;
