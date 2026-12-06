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
//! Only `type: "http"` (Streamable HTTP) servers go through it for now:
//! `sse`, `ws` and stdio servers keep the direct path. A user can keep a
//! server off the gateway with `"gateway": false` in its config.

use std::collections::BTreeMap;

use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

use super::registry;
use crate::services::internal_auth;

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

/// Whether the server `name` with config `cfg` goes through the gateway: a
/// Streamable-HTTP server that isn't one of Fleetify's built-ins, whose
/// config doesn't say `"gateway": false`, and whose name can sit in a URL
/// path (`[A-Za-z0-9_-]{1,64}`).
pub fn routes_through_gateway(name: &str, cfg: &Value) -> bool {
    cfg.get("type").and_then(Value::as_str) == Some("http")
        && cfg.get("builtin").and_then(Value::as_bool) != Some(true)
        && cfg.get("gateway").and_then(Value::as_bool) != Some(false)
        && registry::is_valid_server_name(name)
}

/// `map` with every server that goes through the gateway pointed at it.
/// Such an entry keeps only its type, the gateway URL and the session's
/// token, so none of the server's own headers reach the agent. Every other
/// entry is left as it is.
pub fn reroute(map: BTreeMap<String, Value>, session_id: &str) -> BTreeMap<String, Value> {
    map.into_iter()
        .map(|(name, cfg)| {
            if !routes_through_gateway(&name, &cfg) {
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
    if crate::services::extensions::plugins::state::disabled_mcp_names().contains(name) {
        return None;
    }
    Some(cfg)
}
