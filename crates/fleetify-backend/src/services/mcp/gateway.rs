//! The MCP gateway: agents reach the user's remote MCP servers through the
//! backend instead of directly.
//!
//! A session's spawn map points each eligible server at
//! `{backend}/api/internal/mcp/gw/{session}/{server}` with a token minted for
//! that session only. The relay there (`routers::internal::mcp_gateway`)
//! forwards each request to the server's real URL with its current
//! credential, refreshing an OAuth token as it expires. So a session can
//! outlive a token, and no agent holds a server's credential.
//!
//! Remote servers go through it: Streamable HTTP (`type: "http"`) is
//! relayed request by request; the older HTTP+SSE transport (`"sse"`) and
//! WebSocket (`"ws"`) through a per-session bridge (`super::bridge`). Agents
//! always speak Streamable HTTP to the gateway. Stdio servers keep the
//! direct path. A user can keep a
//! server off the gateway with `"gateway": false` in its config, except a
//! server signed in through a built-in provider (`auth: {provider}`, such as
//! the Google connectors): only the gateway holds its credential.

use std::collections::BTreeMap;

use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

use super::{auth, options, providers, registry, spawn_config};
use crate::services::internal_auth;

/// Server-config keys only Fleetify reads, never passed to an agent: `auth`
/// (a built-in provider's sign-in), `description`, `gateway`, and the
/// options in [`options`].
const FLEET_ONLY_KEYS: [&str; 7] = [
    "auth",
    "description",
    "gateway",
    "headersHelper",
    "disabled",
    "autoApprove",
    "mcpb",
];

/// What a session's token signs, before the session id.
const TOKEN_CONTEXT: &str = "fleet-mcp-gateway:";

/// The token that opens the gateway for `session_id`, and only for it:
/// lowercase hex of HMAC-SHA256 over the session id, keyed with the
/// backend's internal secret. The secret is new at each backend start, so
/// a token from an earlier run opens nothing.
pub fn session_token(session_id: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(internal_auth::internal_secret().as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(TOKEN_CONTEXT.as_bytes());
    mac.update(session_id.as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Whether `presented` is `session_id`'s token, compared in constant time.
pub fn token_ok(session_id: &str, presented: &str) -> bool {
    !presented.is_empty()
        && crate::access::constant_time_eq(
            presented.as_bytes(),
            session_token(session_id).as_bytes(),
        )
}

/// Where a session reaches `server` through the gateway.
pub fn gateway_url(session_id: &str, server: &str) -> String {
    format!(
        "{}/api/internal/mcp/gw/{session_id}/{server}",
        internal_auth::backend_url()
    )
}

/// The built-in auth provider a server signs in through
/// (`auth: {provider: "google"}`), if any.
fn provider(cfg: &Value) -> Option<&str> {
    cfg.pointer("/auth/provider").and_then(Value::as_str)
}

/// The definition of `cfg`'s provider, when this build knows it.
fn provider_def(cfg: &Value) -> Option<&'static providers::ProviderDef> {
    provider(cfg).and_then(providers::get)
}

/// Whether the server `name` with config `cfg` goes through the gateway: a
/// Streamable-HTTP server that isn't one of Fleetify's built-ins, whose
/// config doesn't say `"gateway": false` (a provider's server always does),
/// and whose name can sit in a URL path (`[A-Za-z0-9_-]{1,64}`).
pub fn routes_through_gateway(name: &str, cfg: &Value) -> bool {
    matches!(
        cfg.get("type").and_then(Value::as_str),
        Some("http" | "sse" | "ws")
    ) && cfg.get("builtin").and_then(Value::as_bool) != Some(true)
        && (provider(cfg).is_some() || cfg.get("gateway").and_then(Value::as_bool) != Some(false))
        && registry::is_valid_server_name(name)
}

/// `map` with every server that goes through the gateway pointed at it.
/// Such an entry keeps only its type, the gateway URL and the session's
/// token, so none of the server's own headers reach the agent. Every other
/// entry is left as it is.
pub fn reroute(map: BTreeMap<String, Value>, session_id: &str) -> BTreeMap<String, Value> {
    map.into_iter()
        .map(|(name, mut cfg)| {
            if !routes_through_gateway(&name, &cfg) {
                // `${VAR}` in a server the user added; then keys only
                // Fleetify reads stay here: an agent's config parser may
                // refuse a key it doesn't know.
                options::expand_env(&name, &mut cfg);
                if let Some(obj) = cfg.as_object_mut() {
                    for key in FLEET_ONLY_KEYS {
                        obj.remove(key);
                    }
                }
                return (name, cfg);
            }
            let entry = json!({
                "type": "http",
                "url": gateway_url(session_id, &name),
                "headers": {
                    "Authorization": format!("Bearer {}", session_token(session_id)),
                },
            });
            (name, entry)
        })
        .collect()
}

/// The registry config the gateway forwards `name`'s requests with, as it
/// is now: `None` when the server is gone, no longer goes through the
/// gateway, or belongs to a plugin that is turned off.
pub fn upstream_config(name: &str) -> Option<Value> {
    let cfg = registry::get(name)?;
    if !routes_through_gateway(name, &cfg) {
        return None;
    }
    if options::is_disabled(&cfg)
        || crate::services::extensions::plugins::state::disabled_mcp_names().contains(name)
    {
        return None;
    }
    Some(cfg)
}

/// `cfg` with the server's current credential in its `headers`, refreshed
/// first when it is about to expire: a provider's token (only for its own
/// hosts), or the server's own OAuth sign-in (only for the origin it was
/// issued for).
pub async fn credential_cfg(server: &str, cfg: &Value) -> Value {
    match (provider(cfg), provider_def(cfg)) {
        (Some(_), Some(def)) => {
            providers::ensure_fresh(def).await;
            let mut obj = cfg.as_object().cloned().unwrap_or_default();
            if let Some(token) = cfg
                .get("url")
                .and_then(Value::as_str)
                .and_then(|url| providers::token_for(def, url))
            {
                let mut headers = obj
                    .get("headers")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                headers.insert(
                    "Authorization".into(),
                    Value::String(format!("Bearer {token}")),
                );
                obj.insert("headers".into(), Value::Object(headers));
            }
            Value::Object(obj)
        }
        // A provider this build doesn't know: no credential.
        (Some(_), None) => cfg.clone(),
        (None, _) => {
            auth::ensure_fresh(server).await;
            let mut cred = spawn_config::splice_for_probe(server, cfg);
            options::expand_env(server, &mut cred);
            if let Some(extra) = options::helper_headers(server, cfg).await {
                if let Some(obj) = cred.as_object_mut() {
                    let mut headers = obj
                        .get("headers")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    headers.extend(extra);
                    obj.insert("headers".into(), Value::Object(headers));
                }
            }
            cred
        }
    }
}

/// Renew the credential after the server refused it. Whether there is a new
/// one to try.
pub async fn refresh_after_401(server: &str, cfg: &Value) -> bool {
    match (provider(cfg), provider_def(cfg)) {
        // A service that isn't connected has no token to renew.
        (Some(_), Some(def)) => {
            providers::is_connected(cfg) && providers::refresh(def).await.is_ok()
        }
        (Some(_), None) => false,
        (None, _) => matches!(auth::refresh(server).await, Ok(true)),
    }
}

/// What to tell the user when the server still refuses its credential.
pub fn sign_in_hint(server: &str, cfg: &Value) -> String {
    match provider(cfg) {
        Some(_) => format!(
            "{server} needs connecting again: choose Connect on its plugin's page in Plugins, or Authenticate in Settings → MCP"
        ),
        None => format!("{server} needs you to sign in again: Settings → MCP"),
    }
}
