//! MCP OAuth 2.0 / OIDC orchestration. Faithful subset of
//! `services/mcp_auth.py` — enough to surface "Sign in to MCP X"
//! buttons in the renderer's MCP settings page.
//!
//! Flow:
//!   1. `start(name, config)` → builds authorize_url with PKCE,
//!      stores state → (verifier, name) in memory, returns the URL.
//!   2. User opens the URL in a browser; the MCP server's authz
//!      endpoint eventually redirects back to our loopback
//!      `<callback_base>/api/mcp/auth/callback?code=…&state=…`.
//!   3. `callback(code, state)` looks up the verifier, POSTs the
//!      MCP server's token endpoint with the standard auth-code
//!      grant payload, persists the returned tokens to mcp_secrets.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde_json::Value;

use super::secrets::{self, McpSecret, SecretBinding};
use super::{oauth_discovery, registry, status};

const STATE_TTL: Duration = Duration::from_secs(600); // 10 minutes

/// In-flight OAuth states (`state` → `(server_name, code_verifier,
/// token_url, redirect_uri, started_at)`). Cleared on success or
/// after STATE_TTL. Process-local.
fn states() -> &'static Mutex<HashMap<String, PendingState>> {
    static M: std::sync::OnceLock<Mutex<HashMap<String, PendingState>>> =
        std::sync::OnceLock::new();
    M.get_or_init(|| Mutex::new(HashMap::new()))
}

struct PendingState {
    server_name: String,
    code_verifier: String,
    token_url: String,
    client_id: String,
    /// The secret of the user's own OAuth client, when they gave one.
    client_secret: Option<String>,
    redirect_uri: String,
    resource: Option<String>,
    /// The server and token endpoint the resulting token is bound to.
    binding: Option<SecretBinding>,
    started_at: Instant,
}

fn callback_base() -> String {
    crate::services::internal_auth::backend_url()
}

pub(crate) fn random_b64(bytes: usize) -> String {
    use base64::Engine;
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&buf)
}

pub(crate) fn s256_challenge(verifier: &str) -> String {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

fn percent_encode_minimal(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let safe = matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Begin the OAuth dance for MCP server `name`. Returns the URL the
/// user should open in their browser.
///
/// If `config` already carries a complete `oauth: { authorize_url,
/// token_url, client_id }` block, use it directly (existing behaviour).
/// Otherwise, auto-discover via RFC 9728 + RFC 8414 + RFC 7591, persist
/// the resolved block into the registry, and then run the PKCE flow.
pub async fn start(server_name: &str, config: &Value) -> Result<String> {
    // A plugin's server always signs in through discovery and its checks:
    // a stored block may be one the plugin shipped (an older build kept it),
    // naming endpoints of the plugin's choosing.
    let plugin_owned = crate::services::extensions::plugins::state::is_plugin_owned(server_name);
    // Resolve the oauth block — manual or discovered.
    let manual_oauth = config.get("oauth").filter(|_| !plugin_owned).and_then(|o| {
        // Only treat as "complete" if all three required fields are present.
        if o.get("authorize_url").and_then(|v| v.as_str()).is_some()
            && o.get("token_url").and_then(|v| v.as_str()).is_some()
            && o.get("client_id").and_then(|v| v.as_str()).is_some()
        {
            Some(o.clone())
        } else {
            None
        }
    });

    // The user's own OAuth client at an authorization server they name
    // (`oauth.auth_server_metadata_url` + `oauth.client_id`): its endpoints
    // come from that metadata, not from discovery or registration.
    let own_client = match (manual_oauth.is_none() && !plugin_owned)
        .then(|| config.get("oauth"))
        .flatten()
    {
        Some(o) => own_client_block(o).await?,
        None => None,
    };
    if let (Some(block), Some(obj)) = (own_client.as_ref(), config.as_object()) {
        let mut new_cfg = obj.clone();
        new_cfg.insert("oauth".to_string(), block.clone());
        let _ = registry::update(server_name, Value::Object(new_cfg));
    }

    let oauth_block: Value = match manual_oauth.or(own_client) {
        Some(o) => o,
        None => {
            // Auto-discovery path.
            let server_url = config.get("url").and_then(|v| v.as_str()).ok_or_else(|| {
                anyhow!("server {server_name:?} has no `oauth` block and no `url` to discover one")
            })?;
            let www = status::cached(server_name).and_then(|r| r.auth_hint);
            let redirect_uri = format!("{}/api/mcp/auth/callback", callback_base());
            // Plain http to this computer is for servers the user added; a
            // plugin's server must use https throughout.
            let disc =
                oauth_discovery::discover(server_url, www.as_deref(), &redirect_uri, !plugin_owned)
                    .await?;
            let new_oauth = serde_json::json!({
                "authorize_url": disc.authorize_url,
                "token_url": disc.token_url,
                "client_id": disc.client_id,
                "scopes": disc.scopes,
                "resource": disc.resource,
            });
            // Persist so callback/refresh and the next start reuse it.
            if let Some(obj) = config.as_object() {
                let mut new_cfg = obj.clone();
                new_cfg.insert("oauth".to_string(), new_oauth.clone());
                let _ = registry::update(server_name, Value::Object(new_cfg));
            }
            new_oauth
        }
    };

    let authorize_url = oauth_block
        .get("authorize_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("oauth.authorize_url missing"))?;
    let token_url = oauth_block
        .get("token_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("oauth.token_url missing"))?
        .to_string();
    let client_id = oauth_block
        .get("client_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("oauth.client_id missing"))?
        .to_string();
    let scopes = oauth_block
        .get("scopes")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let client_secret = oauth_block
        .get("client_secret")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from);
    let resource = oauth_block
        .get("resource")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from);

    // The token this sign-in yields may be sent only to this server's
    // origin, and refreshed only at this token endpoint.
    let binding = config
        .get("url")
        .and_then(|v| v.as_str())
        .and_then(secrets::origin_of)
        .map(|server_origin| SecretBinding {
            server_origin,
            token_url: Some(token_url.clone()),
        });

    let state = random_b64(24);
    let verifier = random_b64(48);
    let challenge = s256_challenge(&verifier);
    let redirect_uri = format!("{}/api/mcp/auth/callback", callback_base());

    // Sweep expired states before insertion.
    {
        let mut g = states().lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|_, p| p.started_at.elapsed() < STATE_TTL);
        g.insert(
            state.clone(),
            PendingState {
                server_name: server_name.to_string(),
                code_verifier: verifier,
                token_url,
                client_id: client_id.clone(),
                client_secret,
                redirect_uri: redirect_uri.clone(),
                resource: resource.clone(),
                binding,
                started_at: Instant::now(),
            },
        );
    }

    let mut url = format!(
        "{authorize_url}?response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&state={}",
        percent_encode_minimal(&client_id),
        percent_encode_minimal(&redirect_uri),
        challenge,
        state,
    );
    if !scopes.is_empty() {
        url.push_str("&scope=");
        url.push_str(&percent_encode_minimal(&scopes));
    }
    if let Some(ref res) = resource {
        url.push_str("&resource=");
        url.push_str(&percent_encode_minimal(res));
    }
    Ok(url)
}

/// Exchange the code for tokens and persist to mcp_secrets.
pub async fn callback(code: &str, state: &str) -> Result<String> {
    let pending = {
        let mut g = states().lock().unwrap_or_else(|e| e.into_inner());
        g.remove(state)
    }
    .ok_or_else(|| anyhow!("unknown or expired state {state:?}"))?;
    if pending.started_at.elapsed() >= STATE_TTL {
        return Err(anyhow!("state expired"));
    }
    // POST <token_url> with form-encoded auth-code grant + PKCE
    // verifier. The reqwest::Form helper handles the urlencoding.
    // Include the RFC 8707 `resource` parameter when present.
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", &pending.redirect_uri),
        ("client_id", &pending.client_id),
        ("code_verifier", &pending.code_verifier),
    ];
    if let Some(ref secret) = pending.client_secret {
        form.push(("client_secret", secret.as_str()));
    }
    if let Some(ref res) = pending.resource {
        form.push(("resource", res.as_str()));
    }
    let r = oauth_discovery::oauth_client()
        .post(&pending.token_url)
        .form(&form)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| anyhow!("token POST failed: {e}"))?;
    if !r.status().is_success() {
        let s = r.status().as_u16();
        let body = r.text().await.unwrap_or_default();
        return Err(anyhow!("token POST returned {s}: {body}"));
    }
    let body: Value = r.json().await.map_err(|e| anyhow!("token decode: {e}"))?;
    let access = body
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("token response missing access_token"))?
        .to_string();
    let refresh = body
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(String::from);
    let expires_at = body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .map(|s| chrono::Utc::now().timestamp() + s);

    // Capture token_type + any other fields under `extra` so the
    // ClaudeBridge MCP-config splice picks them up.
    let mut extra = std::collections::HashMap::new();
    if let Some(obj) = body.as_object() {
        for (k, v) in obj {
            if !matches!(
                k.as_str(),
                "access_token" | "refresh_token" | "expires_in" | "expires_at"
            ) {
                extra.insert(k.clone(), v.clone());
            }
        }
    }

    let secret = McpSecret {
        access_token: Some(access),
        refresh_token: refresh,
        expires_at,
        binding: pending.binding,
        extra,
    };
    secrets::set(&pending.server_name, &secret).map_err(|e| anyhow!(e))?;
    Ok(pending.server_name)
}

/// Drop a stored token (sign-out for the server).
pub fn signout(server_name: &str) {
    secrets::delete(server_name);
}

/// Refresh an MCP server's access token using its stored refresh_token
/// and the `oauth.token_url` + `oauth.client_id` from its registry
/// config. Returns Ok(false) when there is nothing to refresh (no
/// secret, no refresh_token, or no oauth config).
pub async fn refresh(server_name: &str) -> Result<bool> {
    let Some(cfg) = registry::get(server_name) else {
        return Ok(false);
    };
    let Some(secret) = secrets::get(server_name) else {
        return Ok(false);
    };
    let Some(refresh_token) = secret.refresh_token.clone() else {
        return Ok(false);
    };
    let oauth = match cfg.get("oauth") {
        Some(o) => o,
        None => return Ok(false),
    };
    let token_url = oauth
        .get("token_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("oauth.token_url missing"))?
        .to_string();
    let client_id = oauth
        .get("client_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("oauth.client_id missing"))?
        .to_string();
    let resource = oauth
        .get("resource")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from);
    // The refresh token goes only to the endpoint that issued it, for the
    // server it was issued for: the entry may since name another one.
    if !secret.may_refresh_at(cfg.get("url").and_then(|v| v.as_str()), &token_url) {
        return Err(anyhow!(
            "the stored sign-in for {server_name:?} was issued for another server or token endpoint; sign in again"
        ));
    }
    let binding = secret.binding.clone();

    let client_secret = oauth
        .get("client_secret")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from);
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", &refresh_token),
        ("client_id", &client_id),
    ];
    if let Some(ref secret) = client_secret {
        form.push(("client_secret", secret.as_str()));
    }
    if let Some(ref res) = resource {
        form.push(("resource", res.as_str()));
    }
    let r = oauth_discovery::oauth_client()
        .post(&token_url)
        .form(&form)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| anyhow!("refresh POST failed: {e}"))?;
    if !r.status().is_success() {
        return Err(anyhow!("refresh returned {}", r.status().as_u16()));
    }
    let body: Value = r.json().await.map_err(|e| anyhow!("refresh decode: {e}"))?;
    let access = body
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("refresh response missing access_token"))?
        .to_string();
    let new_refresh = body
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(String::from)
        .or(secret.refresh_token);
    let expires_at = body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .map(|s| chrono::Utc::now().timestamp() + s);
    let mut extra = secret.extra.clone();
    if let Some(obj) = body.as_object() {
        for (k, v) in obj {
            if !matches!(
                k.as_str(),
                "access_token" | "refresh_token" | "expires_in" | "expires_at"
            ) {
                extra.insert(k.clone(), v.clone());
            }
        }
    }
    secrets::set(
        server_name,
        &McpSecret {
            access_token: Some(access),
            refresh_token: new_refresh,
            expires_at,
            binding,
            extra,
        },
    )
    .map_err(|e| anyhow!(e))?;
    Ok(true)
}

/// The OAuth block for the user's own client at an authorization server
/// they named: `oauth.auth_server_metadata_url` (https) and
/// `oauth.client_id` (with an optional `client_secret` and `scopes`). The
/// endpoints come from that metadata. `None` when the config names no such
/// client.
async fn own_client_block(oauth: &Value) -> Result<Option<Value>> {
    let (Some(metadata_url), Some(client_id)) = (
        oauth
            .get("auth_server_metadata_url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty()),
        oauth
            .get("client_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty()),
    ) else {
        return Ok(None);
    };
    if !metadata_url.starts_with("https://") {
        return Err(anyhow!(
            "the authorization server's metadata URL must be https"
        ));
    }
    let asm = oauth_discovery::metadata_at(metadata_url).await?;
    let endpoint = |key: &str| -> Result<String> {
        asm.get(key)
            .and_then(|v| v.as_str())
            .filter(|u| u.starts_with("https://"))
            .map(String::from)
            .ok_or_else(|| anyhow!("the metadata has no https {key}"))
    };
    let mut block = serde_json::json!({
        "authorize_url": endpoint("authorization_endpoint")?,
        "token_url": endpoint("token_endpoint")?,
        "client_id": client_id,
        "auth_server_metadata_url": metadata_url,
    });
    for key in ["client_secret", "scopes"] {
        if let Some(v) = oauth
            .get(key)
            .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        {
            block[key] = v.clone();
        }
    }
    Ok(Some(block))
}

/// Refresh the stored token when it is within 60s of its `expires_at`.
/// A token with no `expires_at` is left as-is (we have no expiry metadata,
/// so we don't refresh on every probe; a genuinely expired one surfaces as
/// auth_needed on the probe itself). Best-effort: a refresh failure is
/// logged and swallowed — the probe then reports the honest auth state.
pub async fn ensure_fresh(server_name: &str) {
    let Some(secret) = secrets::get(server_name) else {
        return;
    };
    let near = match secret.expires_at {
        Some(exp) => exp - chrono::Utc::now().timestamp() < 60,
        None => false,
    };
    if near {
        if let Err(e) = refresh(server_name).await {
            tracing::warn!(
                target: "mcp_auth",
                server = %server_name,
                error = %e,
                "pre-probe token refresh failed; probe will surface auth state"
            );
        }
    }
}

#[cfg(test)]
mod tests;
