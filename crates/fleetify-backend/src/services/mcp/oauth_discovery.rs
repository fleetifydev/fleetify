//! MCP OAuth auto-discovery (RFC 9728 + RFC 8414) and dynamic client
//! registration (RFC 7591) for remote MCP servers that ship no manual
//! `oauth` block. Given the 401 `WWW-Authenticate` challenge (or just the
//! server URL), resolve the authorize/token endpoints and register a public
//! PKCE client so the existing PKCE flow can run.

use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::Value;

const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// Resolved OAuth config for a server, ready to persist into its registry
/// `oauth` block and drive the PKCE flow.
#[derive(Debug, Clone)]
pub struct DiscoveredOauth {
    pub authorize_url: String,
    pub token_url: String,
    pub client_id: String,
    pub scopes: Option<String>,
    pub resource: String,
}

/// Run discovery + DCR. `server_url` is the MCP server URL; `www_authenticate`
/// is the raw 401 challenge (may carry `resource_metadata="..."`);
/// `redirect_uri` is the loopback callback we register. `user_added` is
/// whether the user added the server themselves (rather than a plugin):
/// only then may it, and the endpoints its metadata names, use plain http,
/// and only to this computer (`checked_url`).
pub async fn discover(
    server_url: &str,
    www_authenticate: Option<&str>,
    redirect_uri: &str,
    user_added: bool,
) -> Result<DiscoveredOauth> {
    let client = oauth_client();
    checked_url(server_url, user_added)?;

    // 1. Protected Resource Metadata (RFC 9728).
    let prm_url = www_authenticate
        .and_then(resource_metadata_from_challenge)
        .or_else(|| default_prm_url(server_url))
        .ok_or_else(|| anyhow!("could not determine protected-resource-metadata URL"))?;
    checked_url(&prm_url, user_added)?;
    let prm = get_json(&client, &prm_url)
        .await
        .map_err(|e| anyhow!("protected-resource-metadata ({prm_url}): {e}"))?;
    // RFC 9728 §3.3: the metadata must describe this server. Accepting
    // another `resource` would have the sign-in ask for a token meant for it.
    let resource = match prm.get("resource").and_then(|v| v.as_str()) {
        Some(r) if resource_matches(r, server_url) => r.to_string(),
        Some(r) => {
            return Err(anyhow!(
                "protected-resource metadata names the resource {r}, not this server ({server_url})"
            ))
        }
        None => server_url.to_string(),
    };
    let as_url = prm
        .get("authorization_servers")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("no authorization_servers in protected-resource-metadata"))?
        .to_string();
    checked_url(&as_url, user_added)?;

    // 2. Authorization Server Metadata (RFC 8414).
    let asm = fetch_as_metadata(&client, &as_url).await?;
    // RFC 8414 §3.3: the metadata must be the authorization server's own.
    let issuer = asm
        .get("issuer")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("AS metadata missing issuer"))?;
    if issuer.trim_end_matches('/') != as_url.trim_end_matches('/') {
        return Err(anyhow!(
            "AS metadata names the issuer {issuer}, not the authorization server {as_url}"
        ));
    }
    let endpoint = |key: &str| -> Result<String> {
        let url = asm
            .get(key)
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("AS metadata missing {key}"))?;
        checked_url(url, user_added)?;
        Ok(url.to_string())
    };
    let authorize_url = endpoint("authorization_endpoint")?;
    let token_url = endpoint("token_endpoint")?;
    let scopes = prm
        .get("scopes_supported")
        .or_else(|| asm.get("scopes_supported"))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|s| !s.is_empty());

    // 3. Dynamic Client Registration (RFC 7591).
    let client_id = match asm.get("registration_endpoint").and_then(|v| v.as_str()) {
        Some(reg) => {
            checked_url(reg, user_added)?;
            register_client(&client, reg, redirect_uri).await?
        }
        None => {
            return Err(anyhow!(
                "authorization server has no registration_endpoint (a manual client_id is required)"
            ))
        }
    };

    Ok(DiscoveredOauth {
        authorize_url,
        token_url,
        client_id,
        scopes,
        resource,
    })
}

/// A URL discovery may use: https, or plain http to this computer for a
/// server the user added (a local development server). A plugin's server
/// gets no such exception, and nothing else (another scheme, a plain-http
/// host elsewhere) is ever fetched.
pub(crate) fn checked_url(raw: &str, user_added: bool) -> Result<url::Url> {
    let u = url::Url::parse(raw).map_err(|e| anyhow!("invalid URL {raw:?}: {e}"))?;
    match u.scheme() {
        "https" => Ok(u),
        "http" if user_added && is_loopback(&u) => Ok(u),
        "http" if user_added => Err(anyhow!(
            "{raw} must use https (plain http is allowed only to this computer)"
        )),
        _ => Err(anyhow!("{raw} must use https")),
    }
}

fn is_loopback(u: &url::Url) -> bool {
    match u.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Whether a protected-resource document's `resource` names the server at
/// `server_url`: the same origin, and the server's path or one above it
/// (servers commonly name their origin rather than the endpoint path).
pub(crate) fn resource_matches(resource: &str, server_url: &str) -> bool {
    let (Ok(r), Ok(s)) = (url::Url::parse(resource), url::Url::parse(server_url)) else {
        return false;
    };
    if !matches!(r.origin(), url::Origin::Tuple(..)) || r.origin() != s.origin() {
        return false;
    }
    let rp = r.path().trim_end_matches('/');
    let sp = s.path().trim_end_matches('/');
    rp.is_empty() || sp == rp || sp.starts_with(&format!("{rp}/"))
}

/// The client for OAuth discovery, registration and token requests. It
/// follows no redirect: each URL it fetches was checked, and a redirect
/// would carry the request (a code, a refresh token) somewhere unchecked.
pub(crate) fn oauth_client() -> reqwest::Client {
    fleetify_core::tls::http_client_builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("a client with prebuilt TLS settings builds")
}

/// The largest metadata or registration answer read: the server is
/// third-party.
const METADATA_MAX_BYTES: usize = 64 * 1024;

/// `resp`'s body as JSON, if it is at most [`METADATA_MAX_BYTES`].
async fn json_capped(resp: reqwest::Response) -> Result<Value> {
    let body = fleetify_core::capped::read_capped(resp, METADATA_MAX_BYTES).await?;
    Ok(serde_json::from_slice(&body)?)
}

async fn get_json(client: &reqwest::Client, url: &str) -> Result<Value> {
    let resp = client.get(url).timeout(HTTP_TIMEOUT).send().await?;
    if !resp.status().is_success() {
        return Err(anyhow!("HTTP {}", resp.status().as_u16()));
    }
    json_capped(resp).await
}

/// The authorization-server metadata at `url` itself (a user-given
/// metadata URL, not a base to append a well-known path to).
pub async fn metadata_at(url: &str) -> Result<Value> {
    get_json(&oauth_client(), url).await
}

/// RFC 8414: try `/.well-known/oauth-authorization-server`, then fall back to
/// `/.well-known/openid-configuration`.
async fn fetch_as_metadata(client: &reqwest::Client, as_url: &str) -> Result<Value> {
    let base = as_url.trim_end_matches('/');
    for wk in [
        "/.well-known/oauth-authorization-server",
        "/.well-known/openid-configuration",
    ] {
        if let Ok(v) = get_json(client, &format!("{base}{wk}")).await {
            return Ok(v);
        }
    }
    Err(anyhow!(
        "could not fetch authorization-server metadata from {as_url}"
    ))
}

/// RFC 7591 dynamic client registration as a public client (PKCE, no secret).
async fn register_client(
    client: &reqwest::Client,
    registration_endpoint: &str,
    redirect_uri: &str,
) -> Result<String> {
    let body = serde_json::json!({
        "client_name": "Fleetify",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let resp = client
        .post(registration_endpoint)
        .json(&body)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| anyhow!("client registration request failed: {e}"))?;
    if !resp.status().is_success() {
        let code = resp.status().as_u16();
        let txt = resp.text().await.unwrap_or_default();
        return Err(anyhow!("client registration returned {code}: {txt}"));
    }
    let v: Value = json_capped(resp)
        .await
        .map_err(|e| anyhow!("registration decode: {e}"))?;
    v.get("client_id")
        .and_then(|c| c.as_str())
        .map(String::from)
        .ok_or_else(|| anyhow!("registration response missing client_id"))
}

/// Parse `resource_metadata="<url>"` out of a `WWW-Authenticate` header.
pub(crate) fn resource_metadata_from_challenge(www_authenticate: &str) -> Option<String> {
    let needle = "resource_metadata=";
    let start = www_authenticate.find(needle)? + needle.len();
    let rest = www_authenticate[start..].trim_start_matches('"');
    let end = rest.find('"').unwrap_or(rest.len());
    let url = rest[..end].to_string();
    if url.is_empty() {
        None
    } else {
        Some(url)
    }
}

/// RFC 9728 default protected-resource-metadata URL for a server URL:
/// `https://host/.well-known/oauth-protected-resource` (+ path suffix).
/// Parses the origin by hand (scheme + host[:port]) to avoid adding a
/// new `url` dependency (reqwest uses it internally but doesn't publicly
/// re-export `Url` in our feature set).
pub(crate) fn default_prm_url(server_url: &str) -> Option<String> {
    let (scheme, after_scheme) = server_url.split_once("://")?;
    // Drop any ?query / #fragment before splitting authority from path — the
    // well-known segment goes between the authority and the path, and neither
    // a query nor a fragment belongs in the metadata URL (RFC 9728 §3.1).
    let after_scheme = after_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(after_scheme);
    // Everything up to the first '/' is host[:port]; the rest is the path.
    let (host_port, path) = match after_scheme.split_once('/') {
        Some((h, p)) => (h, format!("/{p}")),
        None => (after_scheme, String::new()),
    };
    if host_port.is_empty() {
        return None;
    }
    let origin = format!("{scheme}://{host_port}");
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        Some(format!("{origin}/.well-known/oauth-protected-resource"))
    } else {
        Some(format!(
            "{origin}/.well-known/oauth-protected-resource{path}"
        ))
    }
}

#[cfg(test)]
mod tests;
