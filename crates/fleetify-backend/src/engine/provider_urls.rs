//! Base URLs for the Workers AI, Ollama and Ollama Cloud providers a turn talks to.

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

/// The Ollama server a turn talks to: the address the user saved, else
/// `$OLLAMA_HOST`, else the loopback default. The saved one comes from the
/// cache the shell fills, like the Cloudflare account id above.
///
/// `pub(crate)` so the provider scan probes the server the turns go to.
pub(crate) fn ollama_base_url() -> String {
    fleetify_core::resolve_ollama_base_url(
        crate::providers::keys::get_ollama_base_url().as_deref(),
        std::env::var("OLLAMA_HOST").ok().as_deref(),
    )
}

/// Resolve the Ollama Cloud base URL: the saved
/// `providers.ollama_cloud_base_url`, from the same cache, else the
/// documented default.
///
/// `pub(crate)` so discovery (`routers::providers`) resolves the cloud base the
/// same way dispatch does, rather than hard-reading the catalog default.
pub(crate) fn ollama_cloud_base_url_from_cfg() -> String {
    crate::providers::keys::get_ollama_cloud_base_url()
        .unwrap_or_else(|| "https://ollama.com".to_string())
}
