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
mod tests {
    use super::*;

    #[test]
    fn parses_resource_metadata_from_challenge() {
        let h = r#"Bearer resource_metadata="https://mcp.x/.well-known/oauth-protected-resource", error="invalid_token""#;
        assert_eq!(
            resource_metadata_from_challenge(h).as_deref(),
            Some("https://mcp.x/.well-known/oauth-protected-resource")
        );
        assert!(resource_metadata_from_challenge("Bearer error=\"invalid_token\"").is_none());
    }

    #[test]
    fn default_prm_url_inserts_well_known_after_host() {
        assert_eq!(
            default_prm_url("https://mcp.neon.tech/mcp").as_deref(),
            Some("https://mcp.neon.tech/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(
            default_prm_url("https://mcp.x").as_deref(),
            Some("https://mcp.x/.well-known/oauth-protected-resource")
        );
        // Query / fragment must be stripped (they belong to neither the
        // authority nor the metadata path).
        assert_eq!(
            default_prm_url("https://mcp.x/mcp?foo=bar").as_deref(),
            Some("https://mcp.x/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(
            default_prm_url("https://mcp.x:8443?q=1").as_deref(),
            Some("https://mcp.x:8443/.well-known/oauth-protected-resource")
        );
        assert!(default_prm_url("not-a-url").is_none());
    }

    #[tokio::test]
    async fn discover_resolves_endpoints_and_registers_client() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};
        let server = MockServer::start().await;
        let base = server.uri();

        // RFC 9728 protected resource metadata → points back at this server as the AS.
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-protected-resource/mcp"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "resource": format!("{base}/mcp"),
                "authorization_servers": [base],
                "scopes_supported": ["read", "write"]
            })))
            .mount(&server)
            .await;
        // RFC 8414 AS metadata.
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-authorization-server"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "issuer": base,
                "authorization_endpoint": format!("{base}/authorize"),
                "token_endpoint": format!("{base}/token"),
                "registration_endpoint": format!("{base}/register")
            })))
            .mount(&server)
            .await;
        // RFC 7591 dynamic client registration.
        Mock::given(method("POST"))
            .and(path("/register"))
            .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
                "client_id": "dyn-client-123"
            })))
            .mount(&server)
            .await;

        let challenge =
            format!("Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\"");
        let d = discover(
            &format!("{base}/mcp"),
            Some(&challenge),
            "http://127.0.0.1:8765/cb",
            /* user_added */ true,
        )
        .await
        .unwrap();
        assert_eq!(d.client_id, "dyn-client-123");
        assert_eq!(d.authorize_url, format!("{base}/authorize"));
        assert_eq!(d.token_url, format!("{base}/token"));
        assert_eq!(d.resource, format!("{base}/mcp"));
        assert_eq!(d.scopes.as_deref(), Some("read write"));
    }

    #[test]
    fn urls_must_be_https_except_loopback_for_a_server_the_user_added() {
        assert!(checked_url("https://auth.example/x", false).is_ok());
        assert!(checked_url("https://auth.example/x", true).is_ok());
        assert!(checked_url("http://auth.example/x", true).is_err());
        for local in [
            "http://127.0.0.1:9/x",
            "http://localhost:9/x",
            "http://[::1]:9/x",
        ] {
            assert!(checked_url(local, true).is_ok(), "{local}");
            assert!(
                checked_url(local, false).is_err(),
                "{local} for a plugin's server"
            );
        }
        assert!(checked_url("http://169.254.169.254/latest", true).is_err());
        assert!(checked_url("file:///etc/passwd", true).is_err());
        assert!(checked_url("not a url", true).is_err());
    }

    #[test]
    fn resource_must_name_this_server() {
        let server = "https://mcp.example/mcp";
        for ok in [
            "https://mcp.example/mcp",
            "https://mcp.example/mcp/",
            "https://mcp.example",
            "https://mcp.example/",
        ] {
            assert!(resource_matches(ok, server), "{ok}");
        }
        for bad in [
            "https://other.example/mcp",
            "https://mcp.example/other",
            "https://mcp.example/mc",
            "http://mcp.example/mcp",
            "https://mcp.example:8443/mcp",
            "not a url",
        ] {
            assert!(!resource_matches(bad, server), "{bad}");
        }
    }

    /// Mount metadata on a mock server for `/mcp`: the protected-resource
    /// document `prm`, and AS metadata `asm` at the server's own origin.
    async fn mock_metadata(
        server: &wiremock::MockServer,
        prm: serde_json::Value,
        asm: serde_json::Value,
    ) {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, ResponseTemplate};
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-protected-resource/mcp"))
            .respond_with(ResponseTemplate::new(200).set_body_json(prm))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-authorization-server"))
            .respond_with(ResponseTemplate::new(200).set_body_json(asm))
            .mount(server)
            .await;
        Mock::given(method("POST"))
            .and(path("/register"))
            .respond_with(
                ResponseTemplate::new(201).set_body_json(serde_json::json!({ "client_id": "c" })),
            )
            .mount(server)
            .await;
    }

    fn endpoints(base: &str) -> serde_json::Value {
        serde_json::json!({
            "issuer": base,
            "authorization_endpoint": format!("{base}/authorize"),
            "token_endpoint": format!("{base}/token"),
            "registration_endpoint": format!("{base}/register")
        })
    }

    /// Regression: a server's metadata could name another resource, so the
    /// sign-in asked for a token meant for that one (RFC 9728 §3.3).
    #[tokio::test]
    async fn discover_refuses_metadata_for_another_resource() {
        let server = wiremock::MockServer::start().await;
        let base = server.uri();
        mock_metadata(
            &server,
            serde_json::json!({
                "resource": "https://api.other.example/mcp",
                "authorization_servers": [base],
            }),
            endpoints(&base),
        )
        .await;
        let err = discover(&format!("{base}/mcp"), None, "http://127.0.0.1:1/cb", true)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("resource"), "{err}");
    }

    /// RFC 8414 §3.3: the metadata's issuer must be the authorization server
    /// it was fetched for.
    #[tokio::test]
    async fn discover_refuses_an_issuer_other_than_the_authorization_server() {
        let server = wiremock::MockServer::start().await;
        let base = server.uri();
        let mut asm = endpoints(&base);
        asm["issuer"] = serde_json::json!("https://auth.other.example");
        mock_metadata(
            &server,
            serde_json::json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base] }),
            asm,
        )
        .await;
        let err = discover(&format!("{base}/mcp"), None, "http://127.0.0.1:1/cb", true)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("issuer"), "{err}");

        // Missing altogether is refused too.
        let server = wiremock::MockServer::start().await;
        let base = server.uri();
        let mut asm = endpoints(&base);
        asm.as_object_mut().unwrap().remove("issuer");
        mock_metadata(
            &server,
            serde_json::json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base] }),
            asm,
        )
        .await;
        assert!(
            discover(&format!("{base}/mcp"), None, "http://127.0.0.1:1/cb", true)
                .await
                .is_err()
        );
    }

    /// Plain http is allowed only to a loopback server the user added: a
    /// plugin's server, or metadata naming a remote http endpoint, is refused
    /// before any request goes out.
    #[tokio::test]
    async fn discover_requires_https_outside_a_user_added_loopback_server() {
        let server = wiremock::MockServer::start().await;
        let base = server.uri();
        mock_metadata(
            &server,
            serde_json::json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base] }),
            endpoints(&base),
        )
        .await;
        let err = discover(&format!("{base}/mcp"), None, "http://127.0.0.1:1/cb", false)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("https"), "{err}");
        assert!(server.received_requests().await.unwrap().is_empty());

        let server = wiremock::MockServer::start().await;
        let base = server.uri();
        mock_metadata(
            &server,
            serde_json::json!({
                "resource": format!("{base}/mcp"),
                "authorization_servers": ["http://auth.example"],
            }),
            endpoints(&base),
        )
        .await;
        let err = discover(&format!("{base}/mcp"), None, "http://127.0.0.1:1/cb", true)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("https"), "{err}");

        let server = wiremock::MockServer::start().await;
        let base = server.uri();
        let mut asm = endpoints(&base);
        asm["token_endpoint"] = serde_json::json!("http://tokens.example/token");
        mock_metadata(
            &server,
            serde_json::json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base] }),
            asm,
        )
        .await;
        assert!(
            discover(&format!("{base}/mcp"), None, "http://127.0.0.1:1/cb", true)
                .await
                .is_err()
        );
    }

    /// Discovery follows no redirect: each URL it fetches was checked, and a
    /// redirect could send it anywhere.
    #[tokio::test]
    async fn discover_follows_no_redirect() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, ResponseTemplate};
        let server = wiremock::MockServer::start().await;
        let base = server.uri();
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-protected-resource/mcp"))
            .respond_with(
                ResponseTemplate::new(302)
                    .insert_header("Location", format!("{base}/moved").as_str()),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/moved"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "resource": format!("{base}/mcp"),
                "authorization_servers": [base],
            })))
            .expect(0)
            .mount(&server)
            .await;
        mock_metadata(
            &server,
            serde_json::json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base] }),
            endpoints(&base),
        )
        .await;
        assert!(
            discover(&format!("{base}/mcp"), None, "http://127.0.0.1:1/cb", true)
                .await
                .is_err()
        );
    }
}
