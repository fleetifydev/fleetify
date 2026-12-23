//! The routing, providers and git attribution sections of the config.

use super::*;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RoutingConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_decision_router")]
    pub active_decision_router: String,
    #[serde(default = "default_proxy_gateway")]
    pub active_proxy_gateway: String,
    #[serde(default)]
    pub connected_routers: HashMap<String, ConnectedRouter>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ConnectedRouter {
    pub connected: bool,
    #[serde(default)]
    pub metadata: serde_json::Value,
}

fn default_decision_router() -> String {
    "builtin".into()
}
fn default_proxy_gateway() -> String {
    "none-proxy".into()
}

impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            active_decision_router: default_decision_router(),
            active_proxy_gateway: default_proxy_gateway(),
            connected_routers: HashMap::new(),
        }
    }
}

/// Read the `"routing"` section from a config Value, defaulting when absent or invalid.
pub fn routing_from(cfg: &Value) -> RoutingConfig {
    cfg.get("routing")
        .and_then(|v| serde_json::from_value::<RoutingConfig>(v.clone()).ok())
        .unwrap_or_default()
}

/// Replace the `"routing"` section in a config Value.
pub fn routing_set(cfg: &mut Value, routing: &RoutingConfig) {
    let val = serde_json::to_value(routing).unwrap_or_else(|_| json!({}));
    match cfg {
        Value::Object(map) => {
            map.insert("routing".into(), val);
        }
        _ => {
            *cfg = json!({ "routing": val });
        }
    }
}

/// Per-user provider state — which API providers the user has connected,
/// which models from each provider are enabled in the picker, plus the
/// Ollama base URL and the active CLI-agent shortlist.
///
/// Secrets do NOT live here — they're in the OS keychain under
/// `Fleetify-Provider-<id>`. This struct only carries non-secret state
/// (booleans, model id lists, the Ollama URL, the enabled-agents list)
/// so it can be JSON-serialized into `fleet.config.json` without
/// surfacing a credential on disk.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct ProvidersConfig {
    /// provider_id → connected. `true` means a keychain entry exists and
    /// the renderer should show a green pill. Disconnect clears the entry
    /// here AND in the keychain so the two stay in sync.
    #[serde(default)]
    pub connected: HashMap<String, bool>,
    /// provider_id → list of model ids enabled in the chat composer's
    /// picker. Empty list ⇒ provider's `default_models` are all enabled.
    /// The Settings UI writes it; the composer's model picker reads it.
    #[serde(default)]
    pub enabled_models: HashMap<String, Vec<String>>,
    /// Ollama base URL. `None` ⇒ falls back to `$OLLAMA_HOST`, then
    /// `http://127.0.0.1:11434`.
    /// User can point this at a LAN box (`http://192.168.1.50:11434`) so
    /// the desktop client uses a beefier remote rig for inference.
    #[serde(default)]
    pub ollama_base_url: Option<String>,
    /// Active CLI agents — the shortlist shown in Settings → Agents'
    /// "Active" section + the New Agent dialog. Onboarding writes the
    /// user's first picks here; Settings reads + edits.
    #[serde(default)]
    pub enabled_agents: Vec<String>,
    /// Cloudflare account id for the `cloudflare-workers-ai` provider.
    /// Substituted into the account-scoped Workers AI base URL at dispatch
    /// (backend `cloudflare_base_url_from_cfg`). `None` ⇒ not connected; the
    /// renderer shows the "Connect" card. Not a secret (the token lives in
    /// the OS keychain), so it round-trips in `fleet.config.json`.
    #[serde(default)]
    pub cloudflare_account_id: Option<String>,
    /// Ollama Cloud base URL. `None` ⇒ falls back to `https://ollama.com`.
    /// Editable for forward-compat / self-hosted gateways. Not a secret (the
    /// key lives in the OS keychain), so it round-trips in fleet.config.json.
    #[serde(default)]
    pub ollama_cloud_base_url: Option<String>,
}

/// Read the `"providers"` section from a config Value. Defaults when
/// absent OR when the existing section is malformed (parity with
/// `routing_from`'s defensive parse).
pub fn providers_from(cfg: &Value) -> ProvidersConfig {
    cfg.get("providers")
        .and_then(|v| serde_json::from_value::<ProvidersConfig>(v.clone()).ok())
        .unwrap_or_default()
}

/// Replace the `"providers"` section in a config Value.
pub fn providers_set(cfg: &mut Value, providers: &ProvidersConfig) {
    let val = serde_json::to_value(providers).unwrap_or_else(|_| json!({}));
    match cfg {
        Value::Object(map) => {
            map.insert("providers".into(), val);
        }
        _ => {
            *cfg = json!({ "providers": val });
        }
    }
}

/// Whether the commits and pull requests the app makes credit Fleetify (a
/// `Co-Authored-By` trailer and a PR footer). Settings → General →
/// Attribution writes the flat `gitAttribution` key; absent or non-boolean
/// means on, the default.
pub fn git_attribution_from(cfg: &Value) -> bool {
    cfg.get("gitAttribution")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}
