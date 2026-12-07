//! Base URLs for the Workers AI, Ollama Cloud and local Ollama providers a turn talks to.

use super::*;

/// What a turn on Workers AI says when no Cloudflare account is connected.
pub(super) const CLOUDFLARE_NOT_CONNECTED: &str =
    "Cloudflare not connected — add your account in Settings → Models";

/// Build the account-scoped Workers AI OpenAI-compat base URL.
pub(super) fn cloudflare_base_url_for_account(account_id: &str) -> String {
    format!("https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1")
}

/// Resolve the Workers AI base URL from the Cloudflare account id the Tauri
/// shell pushed into the backend cache (`providers_setup::reload_backend` →
/// `/api/internal/providers/reload`, the same path the API keys ride).
/// Returns `None` when not connected, so callers surface a "connect
/// Cloudflare" error instead of firing a request at an unsubstituted
/// `{account_id}`. Sourced from the cache (not a config file) so it behaves
/// identically in dev and the packaged app, where `FLEETIFY_HOME` is unset.
pub(super) fn cloudflare_base_url() -> Option<String> {
    crate::providers::keys::get_cloudflare_account_id()
        .map(|id| cloudflare_base_url_for_account(&id))
}

/// Resolve the Ollama Cloud base URL: fleet.config.json
/// `providers.ollama_cloud_base_url`, else the documented default.
///
/// `pub(crate)` so discovery (`routers::providers`) resolves the cloud base the
/// same way dispatch does, rather than hard-reading the catalog default.
pub(crate) fn ollama_cloud_base_url_from_cfg() -> String {
    std::env::var("FLEETIFY_HOME")
        .ok()
        .and_then(|home| {
            std::fs::read_to_string(std::path::PathBuf::from(home).join("fleet.config.json")).ok()
        })
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|cfg| {
            cfg.get("providers")
                .and_then(|p| p.get("ollama_cloud_base_url"))
                .and_then(|u| u.as_str())
                .map(String::from)
        })
        .unwrap_or_else(|| "https://ollama.com".to_string())
}

/// Resolve the local Ollama daemon's base URL: fleet.config.json
/// `providers.ollama_base_url`, read as a turn reads it, else `$OLLAMA_HOST`,
/// else the IPv4 loopback default (`fleetify_core::resolve_ollama_base_url`,
/// which says why not `localhost`, the catalog's).
pub(super) fn ollama_base_url_from_cfg() -> String {
    let configured = std::env::var("FLEETIFY_HOME")
        .ok()
        .and_then(|home| {
            std::fs::read_to_string(std::path::PathBuf::from(home).join("fleet.config.json")).ok()
        })
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|cfg| {
            cfg.get("providers")
                .and_then(|p| p.get("ollama_base_url"))
                .and_then(|u| u.as_str())
                .map(String::from)
        });
    fleetify_core::resolve_ollama_base_url(
        configured.as_deref(),
        std::env::var("OLLAMA_HOST").ok().as_deref(),
    )
}
