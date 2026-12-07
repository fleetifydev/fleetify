//! Built-in connector providers: services reached through their vendors'
//! official MCP servers with one sign-in through Fleetify's own OAuth client
//! for that vendor (Google: Gmail, Calendar, Drive; Asana; Slack).
//!
//! None of these vendors offers dynamic client registration, so each uses a
//! client Fleetify registered. The sign-in:
//! 1. [`start`] builds the vendor's authorize URL with PKCE. `state` is
//!    `<backend port>.<nonce>`, and the redirect is the dashboard's
//!    `/oauth/<provider>/callback` (the one URL the client is registered
//!    with), which sends the browser on to this backend's
//!    `/api/mcp/auth/callback`.
//! 2. [`callback`] exchanges the code. A confidential client
//!    ([`Exchange::Cloud`]) goes through `fleetify.dev/api/integrations/
//!    <provider>/token` with the user's Fleetify bearer: the cloud adds the
//!    client secret, calls the vendor and stores nothing. A public PKCE client
//!    ([`Exchange::Device`]) exchanges with the vendor directly.
//! 3. The tokens are kept here, in the MCP secrets file under `@<provider>`,
//!    a name no server can have, and refreshed the same way they were got.
//!
//! A server uses a provider's sign-in when its registry entry says
//! `auth: {provider}` (a marketplace plugin's, such as Gmail's). Its Connect
//! ([`start_for`]) asks for its own service's scopes only; the provider keeps
//! one sign-in, whose list of connected services grows with each Connect.
//! Such entries always go through the MCP gateway, which adds the token only
//! for a connected service's own host ([`token_for`]).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use super::auth::{random_b64, s256_challenge};
use super::github;
use super::secrets::{self, McpSecret};
use super::{registry, status};
use crate::services::{cloud_auth, internal_auth};

/// How long a started sign-in waits for the vendor to come back.
const STATE_TTL: Duration = Duration::from_secs(600);
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// How a provider's code (and refresh token) is exchanged.
pub enum Exchange {
    /// Through fleetify.dev, which holds the client secret.
    Cloud,
    /// With the vendor directly: a public PKCE client, no secret.
    Device { token_url: &'static str },
}

/// One service a provider's sign-in can connect: the vendor's MCP server
/// for it, known by its host.
pub struct ServiceDef {
    /// The id kept in the sign-in's list of connected services.
    pub id: &'static str,
    /// The vendor's MCP endpoint for the service.
    pub url: &'static str,
    /// The scopes its server needs, as sent (full form).
    pub scopes: &'static [&'static str],
}

impl ServiceDef {
    /// Whether `url` is this service's server (the same host).
    fn serves(&self, url: &str) -> bool {
        match (host_of(url), host_of(self.url)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }
}

fn host_of(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if u.scheme() != "https" {
        return None;
    }
    u.host_str().map(str::to_ascii_lowercase)
}

pub struct ProviderDef {
    pub id: &'static str,
    client_id: &'static str,
    authorize_url: &'static str,
    redirect_uri: &'static str,
    exchange: Exchange,
    pub services: &'static [ServiceDef],
    /// Extra authorize-URL parameters (Google's offline access, …).
    extra_authorize: &'static [(&'static str, &'static str)],
    /// Whether the authorize URL carries a `scope` parameter at all (Asana
    /// rejects one).
    send_scope: bool,
    /// The hosts its token may be sent to.
    host_ok: fn(&str) -> bool,
    /// Where to revoke a grant without the client secret, if anywhere.
    revoke_url: Option<&'static str>,
}

static GOOGLE: ProviderDef = ProviderDef {
    id: "google",
    client_id: "1015959782969-gvrnqcof5i17qjvm2779fg2c6jqaqoa1.apps.googleusercontent.com",
    authorize_url: "https://accounts.google.com/o/oauth2/v2/auth",
    redirect_uri: "https://app.fleetify.dev/oauth/google/callback",
    exchange: Exchange::Cloud,
    services: &[
        ServiceDef {
            id: "gmail",
            url: "https://gmailmcp.googleapis.com/mcp/v1",
            scopes: &[
                google_scope::GMAIL_READONLY,
                google_scope::GMAIL_COMPOSE,
                google_scope::GMAIL_MODIFY,
            ],
        },
        ServiceDef {
            id: "calendar",
            url: "https://calendarmcp.googleapis.com/mcp/v1",
            scopes: &[
                google_scope::CALENDAR_LIST_READONLY,
                google_scope::CALENDAR_FREEBUSY,
                google_scope::CALENDAR_EVENTS_READONLY,
                google_scope::CALENDAR_EVENTS,
            ],
        },
        ServiceDef {
            id: "drive",
            url: "https://drivemcp.googleapis.com/mcp/v1",
            scopes: &[google_scope::DRIVE_READONLY, google_scope::DRIVE_FILE],
        },
    ],
    extra_authorize: &[
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("include_granted_scopes", "true"),
    ],
    send_scope: true,
    host_ok: |host| host.ends_with(".googleapis.com"),
    revoke_url: Some("https://oauth2.googleapis.com/revoke"),
};

/// Google's scopes, in the full form Google expects.
mod google_scope {
    pub const GMAIL_READONLY: &str = "https://www.googleapis.com/auth/gmail.readonly";
    pub const GMAIL_COMPOSE: &str = "https://www.googleapis.com/auth/gmail.compose";
    pub const GMAIL_MODIFY: &str = "https://www.googleapis.com/auth/gmail.modify";
    pub const CALENDAR_LIST_READONLY: &str =
        "https://www.googleapis.com/auth/calendar.calendarlist.readonly";
    pub const CALENDAR_FREEBUSY: &str = "https://www.googleapis.com/auth/calendar.events.freebusy";
    pub const CALENDAR_EVENTS_READONLY: &str =
        "https://www.googleapis.com/auth/calendar.events.readonly";
    pub const CALENDAR_EVENTS: &str = "https://www.googleapis.com/auth/calendar.events";
    pub const DRIVE_READONLY: &str = "https://www.googleapis.com/auth/drive.readonly";
    pub const DRIVE_FILE: &str = "https://www.googleapis.com/auth/drive.file";
}

static ASANA: ProviderDef = ProviderDef {
    id: "asana",
    client_id: "1221203006107938",
    authorize_url: "https://app.asana.com/-/oauth_authorize",
    redirect_uri: "https://app.fleetify.dev/oauth/asana/callback",
    exchange: Exchange::Cloud,
    services: &[ServiceDef {
        id: "asana",
        url: "https://mcp.asana.com/v2/mcp",
        // Asana's MCP apps take no scopes: access follows the user's own.
        scopes: &[],
    }],
    extra_authorize: &[],
    send_scope: false,
    host_ok: |host| host == "mcp.asana.com",
    // Asana's revocation needs the client secret.
    revoke_url: None,
};

static SLACK: ProviderDef = ProviderDef {
    id: "slack",
    client_id: "11356321174596.12809031392259",
    authorize_url: "https://slack.com/oauth/v2_user/authorize",
    redirect_uri: "https://app.fleetify.dev/oauth/slack/callback",
    // A PKCE app: Slack treats it as a public client.
    exchange: Exchange::Device {
        token_url: "https://slack.com/api/oauth.v2.user.access",
    },
    services: &[ServiceDef {
        id: "slack",
        url: "https://mcp.slack.com/mcp",
        // The user scopes the Fleetify Slack app is configured with (a
        // subset of what Slack's MCP server advertises).
        scopes: &[
            "search:read.public",
            "search:read.private",
            "search:read.mpim",
            "search:read.im",
            "search:read.files",
            "search:read.users",
            "chat:write",
            "channels:history",
            "groups:history",
            "mpim:history",
            "im:history",
            "channels:read",
            "groups:read",
            "im:read",
            "mpim:read",
            "channels:write",
            "groups:write",
            "im:write",
            "mpim:write",
            "files:read",
            "files:write",
            "reactions:read",
            "reactions:write",
            "emoji:read",
            "canvases:read",
            "canvases:write",
            "lists:read",
            "lists:write",
            "users:read",
            "users:read.email",
        ],
    }],
    extra_authorize: &[],
    send_scope: true,
    host_ok: |host| host == "mcp.slack.com",
    revoke_url: None,
};

/// Every built-in provider.
pub fn all() -> [&'static ProviderDef; 3] {
    [&GOOGLE, &ASANA, &SLACK]
}

/// The provider called `id`.
pub fn get(id: &str) -> Option<&'static ProviderDef> {
    all().into_iter().find(|p| p.id == id)
}

impl ProviderDef {
    fn secret_name(&self) -> String {
        format!("@{}", self.id)
    }

    /// The service whose server is at `url`.
    fn service_at(&self, url: &str) -> Option<&'static ServiceDef> {
        self.services.iter().find(|s| s.serves(url))
    }
}

/// The provider the server `cfg` signs in through (`auth: {provider}`),
/// when this build knows it.
pub fn of(cfg: &Value) -> Option<&'static ProviderDef> {
    cfg.pointer("/auth/provider")
        .and_then(Value::as_str)
        .and_then(get)
}

/// The server `cfg`'s provider and the service its URL is.
fn service_of(cfg: &Value) -> Option<(&'static ProviderDef, &'static ServiceDef)> {
    let provider = of(cfg)?;
    let url = cfg.get("url").and_then(Value::as_str)?;
    Some((provider, provider.service_at(url)?))
}

/// The ids of the services `provider`'s sign-in is connected for.
fn connected_services(provider: &ProviderDef) -> Vec<String> {
    secrets::get(&provider.secret_name())
        .and_then(|s| s.extra.get("services").cloned())
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// Whether the server `cfg` has its provider's sign-in for its service.
pub fn is_connected(cfg: &Value) -> bool {
    service_of(cfg).is_some_and(|(p, s)| connected_services(p).iter().any(|id| id == s.id))
}

/// Whether the server `cfg` signs in through a built-in provider this build
/// knows: one of these, or GitHub (the app's own GitHub sign-in).
pub fn knows(cfg: &Value) -> bool {
    of(cfg).is_some() || github::names(cfg)
}

/// Whether the server `cfg` is a built-in provider's own: a remote server
/// whose URL is a service the provider connects (an entry edited to stdio
/// or another endpoint, which keeps a stale `auth`, isn't).
pub fn is_provider_server(cfg: &Value) -> bool {
    let remote = matches!(
        cfg.get("type").and_then(Value::as_str),
        Some("http" | "sse" | "ws" | "streamable_http")
    );
    remote
        && (service_of(cfg).is_some()
            || (github::names(cfg)
                && cfg
                    .get("url")
                    .and_then(Value::as_str)
                    .is_some_and(github::serves)))
}

/// Whether the server `cfg` has a token from its built-in provider.
pub fn server_connected(cfg: &Value) -> bool {
    if github::names(cfg) {
        github::is_connected(cfg)
    } else {
        is_connected(cfg)
    }
}

/// The server `cfg`'s token from its built-in provider, renewed first when
/// it is about to expire.
pub async fn server_token(cfg: &Value) -> Option<String> {
    let url = cfg.get("url").and_then(Value::as_str)?;
    if github::names(cfg) {
        return github::token_for(url);
    }
    let def = of(cfg)?;
    ensure_fresh(def).await;
    token_for(def, url)
}

/// Renew the server `cfg`'s token after the server refused it. Whether there
/// is one to try again.
pub async fn renew_for(cfg: &Value) -> bool {
    if github::names(cfg) {
        // Only the OAuth link's token can be renewed; the CLI's is re-read.
        github::renew(github::method().as_deref() == Some("oauth")).await;
        return github::is_connected(cfg);
    }
    match of(cfg) {
        Some(def) => is_connected(cfg) && refresh(def).await.is_ok(),
        None => false,
    }
}

struct Pending {
    provider: &'static ProviderDef,
    verifier: String,
    service: &'static ServiceDef,
    started: Instant,
}

/// Started sign-ins, by their full `state`.
fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    static P: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Every change to a provider's stored sign-in (a Connect's tokens, a
/// refresh's, a service dropped, the sign-in revoked) runs under this lock,
/// so none works from a read another has made stale: two Connects don't
/// drop each other's service, and a Connect finishing during a revoke isn't
/// deleted with it.
fn update_lock() -> &'static tokio::sync::Mutex<()> {
    static L: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// One refresh at a time per process: requests that find a token expiring
/// together wait for the first one's refresh instead of each making their
/// own.
fn refresh_lock() -> &'static tokio::sync::Mutex<()> {
    static L: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Begin the sign-in of the server `cfg` (`auth: {provider}`), asking for
/// its own service's scopes: the URL to open in the browser.
pub fn start_for(cfg: &Value) -> Result<String> {
    let provider = of(cfg).ok_or_else(|| {
        anyhow!("this server's sign-in goes through a provider Fleetify doesn't know")
    })?;
    let (_, service) = service_of(cfg).ok_or_else(|| {
        anyhow!(
            "Fleetify can't connect this server through {}: its address isn't one of the services it knows",
            provider.id
        )
    })?;
    start(provider, service)
}

fn start(provider: &'static ProviderDef, service: &'static ServiceDef) -> Result<String> {
    let port = url::Url::parse(&internal_auth::backend_url())
        .ok()
        .and_then(|u| u.port_or_known_default())
        .ok_or_else(|| anyhow!("the backend's own address has no port"))?;
    let verifier = random_b64(48);
    let state = format!("{port}.{}", random_b64(24));
    let scope = service.scopes.join(" ");
    let challenge = s256_challenge(&verifier);
    let mut params: Vec<(&str, &str)> = vec![
        ("client_id", provider.client_id),
        ("redirect_uri", provider.redirect_uri),
        ("response_type", "code"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", &state),
    ];
    if provider.send_scope {
        params.push(("scope", &scope));
    }
    params.extend_from_slice(provider.extra_authorize);
    let url = url::Url::parse_with_params(provider.authorize_url, &params)?;
    let mut map = pending().lock().unwrap_or_else(|p| p.into_inner());
    map.retain(|_, p| p.started.elapsed() < STATE_TTL);
    map.insert(
        state,
        Pending {
            provider,
            verifier,
            service,
            started: Instant::now(),
        },
    );
    Ok(url.into())
}

/// Forget a started sign-in the vendor came back from without a code (the
/// user cancelled). Whether `state` was one.
pub fn forget(state: &str) -> bool {
    pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(state)
        .is_some()
}

/// Finish a sign-in: `None` when `state` isn't one this backend started
/// (the regular MCP OAuth callback handles it then), else the provider and
/// the id of the service now connected, or why it failed.
pub async fn callback(code: &str, state: &str) -> Option<(&'static str, Result<&'static str>)> {
    let p = pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(state)?;
    let id = p.provider.id;
    Some((id, finish(code, p).await))
}

async fn finish(code: &str, p: Pending) -> Result<&'static str> {
    if p.started.elapsed() > STATE_TTL {
        bail!("The sign-in took too long. Choose Connect again.");
    }
    let tokens = exchange(
        p.provider,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", &p.verifier),
            ("redirect_uri", p.provider.redirect_uri),
        ],
    )
    .await?;
    let _guard = update_lock().lock().await;
    store(p.provider, &tokens, Some(p.service), None)?;
    // A server deleted while the browser was open leaves its service
    // unused: it goes again, as at the deletion.
    release_unused_locked().await;
    reprobe(p.provider);
    Ok(p.service.id)
}

/// Exchange a grant (`grant` is its form fields) for tokens, the way
/// `provider` does it. The answer is the vendor's token response.
async fn exchange(provider: &ProviderDef, grant: &[(&str, &str)]) -> Result<Value> {
    let answer = match provider.exchange {
        Exchange::Cloud => cloud_call(provider, grant).await?,
        Exchange::Device { token_url } => device_call(provider, token_url, grant).await?,
    };
    if answer.get("access_token").and_then(Value::as_str).is_none() {
        bail!("the sign-in's answer had no token");
    }
    Ok(answer)
}

/// Through fleetify.dev as the signed-in user: `/api/integrations/<id>/
/// token` for a code, `/refresh` for a refresh token.
async fn cloud_call(provider: &ProviderDef, grant: &[(&str, &str)]) -> Result<Value> {
    let bearer = cloud_auth::bearer().await.ok_or_else(|| {
        anyhow!("Sign in to Fleetify first: this connection goes through your Fleetify account.")
    })?;
    let field = |k: &str| grant.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
    let (path, body) = match field("grant_type") {
        Some("refresh_token") => (
            "refresh",
            json!({ "refresh_token": field("refresh_token").unwrap_or("") }),
        ),
        _ => (
            "token",
            json!({
                "code": field("code").unwrap_or(""),
                "code_verifier": field("code_verifier").unwrap_or(""),
                "redirect_uri": field("redirect_uri").unwrap_or(""),
            }),
        ),
    };
    let url = format!(
        "{}/api/integrations/{}/{path}",
        fleetify_core::endpoints::issuer_origin().trim_end_matches('/'),
        provider.id
    );
    let resp = fleetify_core::tls::http_client()
        .post(url)
        .bearer_auth(bearer)
        .json(&body)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| anyhow!("couldn't reach Fleetify: {}", e.without_url()))?;
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        let code = answer
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("FAILED");
        bail!("The sign-in wasn't accepted ({code}). Choose Connect again.");
    }
    Ok(answer)
}

/// With the vendor directly, as a public PKCE client.
async fn device_call(
    provider: &ProviderDef,
    token_url: &str,
    grant: &[(&str, &str)],
) -> Result<Value> {
    // Built in a block: the serializer isn't `Send`, so it can't live across
    // the await below.
    let body = {
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        form.append_pair("client_id", provider.client_id);
        for (k, v) in grant {
            form.append_pair(k, v);
        }
        form.finish()
    };
    let resp = fleetify_core::tls::http_client()
        .post(token_url)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(body)
        .timeout(HTTP_TIMEOUT)
        .send()
        .await
        .map_err(|e| anyhow!("couldn't reach the sign-in server: {}", e.without_url()))?;
    let status = resp.status();
    let answer: Value = resp.json().await.unwrap_or_else(|_| json!({}));
    // Slack answers 200 with `ok: false` on an error.
    let refused = !status.is_success() || answer.get("ok").and_then(Value::as_bool) == Some(false);
    if refused {
        let why = answer
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("refused");
        bail!("The sign-in wasn't accepted ({why}). Choose Connect again.");
    }
    Ok(answer)
}

/// Keep a token response, adding `added` to the connected services. A
/// provider keeps one sign-in, so one account: a Connect's grant replaces
/// the stored one, and only the services its granted scopes cover stay
/// connected. Within one account the grant covers the earlier ones too
/// (Google's `include_granted_scopes`); a Connect with another account
/// covers only its own service, so the others drop out and show Connect
/// again instead of getting that account's token. A response without a
/// refresh token keeps `keep_refresh`; one without `expires_in` never
/// expires (no refresh).
fn store(
    provider: &ProviderDef,
    tokens: &Value,
    added: Option<&ServiceDef>,
    keep_refresh: Option<String>,
) -> Result<()> {
    let name = provider.secret_name();
    let access = tokens
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("no access token"))?;
    let expires_at = tokens
        .get("expires_in")
        .and_then(Value::as_i64)
        .map(|s| now() + s);
    let refresh = tokens
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(keep_refresh);
    let mut extra: HashMap<String, Value> = HashMap::new();
    if let Some(scope) = tokens.get("scope") {
        extra.insert("scope".into(), scope.clone());
    }
    let mut services = connected_services(provider);
    if let Some(s) = added {
        if !services.iter().any(|id| id == s.id) {
            services.push(s.id.to_string());
        }
        match tokens.get("scope").and_then(Value::as_str) {
            Some(granted) => {
                let granted: Vec<&str> = granted.split([' ', ',']).collect();
                // The service just connected stays even if the user left
                // some of its scopes unticked; the others need theirs all.
                services.retain(|id| {
                    id == s.id
                        || provider
                            .services
                            .iter()
                            .find(|d| d.id == id.as_str())
                            .is_some_and(|d| d.scopes.iter().all(|sc| granted.contains(sc)))
                });
            }
            // No scopes to compare (Asana's grants carry none): only the
            // service this grant was for is known to be covered.
            None => services.retain(|id| id == s.id),
        }
    }
    extra.insert("services".into(), json!(services));
    secrets::set(
        &name,
        &McpSecret {
            access_token: Some(access.to_string()),
            refresh_token: refresh,
            expires_at,
            binding: None,
            extra,
        },
    )
    .map_err(|e| anyhow!("couldn't keep the sign-in: {e}"))
}

/// Check again every server that signs in through `provider`: its sign-in
/// just changed.
fn reprobe(provider: &ProviderDef) {
    for (name, cfg) in registry::list_all() {
        if of(&cfg).is_some_and(|p| p.id == provider.id) {
            status::forget(&name);
            tokio::spawn(async move {
                status::probe_and_cache(&name).await;
            });
        }
    }
}

/// Refresh `provider`'s token when it is within a minute of expiring.
/// Best-effort: a failure is logged, and the request then meets the
/// vendor's 401.
pub async fn ensure_fresh(provider: &ProviderDef) {
    let name = provider.secret_name();
    let near = |s: &McpSecret| s.expires_at.is_some_and(|e| e - now() < 60);
    if !secrets::get(&name).is_some_and(|s| near(&s)) {
        return;
    }
    let _guard = refresh_lock().lock().await;
    // Another request may have refreshed it while this one waited.
    if !secrets::get(&name).is_some_and(|s| near(&s)) {
        return;
    }
    if let Err(e) = refresh_now(provider).await {
        tracing::warn!(target: "mcp_providers", provider = provider.id, error = %e, "token refresh failed");
    }
}

/// Refresh `provider`'s token now (the vendor refused the current one).
pub async fn refresh(provider: &ProviderDef) -> Result<()> {
    let _guard = refresh_lock().lock().await;
    refresh_now(provider).await
}

async fn refresh_now(provider: &ProviderDef) -> Result<()> {
    let secret = secrets::get(&provider.secret_name())
        .ok_or_else(|| anyhow!("{} isn't connected", provider.id))?;
    let refresh_token = secret
        .refresh_token
        .ok_or_else(|| anyhow!("no refresh token: connect again"))?;
    let tokens = exchange(
        provider,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh_token),
        ],
    )
    .await?;
    let _guard = update_lock().lock().await;
    // Disconnected while the refresh was out: keep it that way.
    if secrets::get(&provider.secret_name()).is_none() {
        bail!("{} was disconnected", provider.id);
    }
    store(provider, &tokens, None, Some(refresh_token))
}

/// `provider`'s access token for a request to `url`: only a connected
/// service's own `https` host gets it.
pub fn token_for(provider: &ProviderDef, url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if u.scheme() != "https" || !(provider.host_ok)(u.host_str()?) {
        return None;
    }
    let service = provider.service_at(url)?;
    if !connected_services(provider)
        .iter()
        .any(|id| id == service.id)
    {
        return None;
    }
    secrets::get(&provider.secret_name())?.access_token
}

/// Disconnect the server `cfg`'s service: it no longer gets its provider's
/// token. The provider's sign-in goes once none of its services is left.
pub async fn disconnect_for(cfg: &Value) {
    let Some((provider, service)) = service_of(cfg) else {
        return;
    };
    let _guard = update_lock().lock().await;
    let mut services = connected_services(provider);
    services.retain(|id| id != service.id);
    keep_only(provider, services).await;
}

/// Forget the services no server uses any more (their plugin was
/// uninstalled or their server deleted), and a provider's sign-in once none
/// of its services is left.
pub async fn release_unused() {
    let _guard = update_lock().lock().await;
    release_unused_locked().await;
}

/// [`release_unused`], with [`update_lock`] held.
async fn release_unused_locked() {
    let entries = registry::list_all();
    for provider in all() {
        if secrets::get(&provider.secret_name()).is_none() {
            continue;
        }
        let current = connected_services(provider);
        let used: Vec<String> = current
            .iter()
            .filter(|id| {
                entries.values().any(|cfg| {
                    service_of(cfg).is_some_and(|(p, s)| p.id == provider.id && s.id == id.as_str())
                })
            })
            .cloned()
            .collect();
        if used.is_empty() || used.len() != current.len() {
            keep_only(provider, used).await;
        }
    }
}

/// Make `provider`'s sign-in cover exactly `services`; with none left,
/// revoke and forget it.
async fn keep_only(provider: &'static ProviderDef, services: Vec<String>) {
    let name = provider.secret_name();
    let Some(mut secret) = secrets::get(&name) else {
        return;
    };
    if services.is_empty() {
        disconnect(provider).await;
    } else {
        secret.extra.insert("services".into(), json!(services));
        if let Err(e) = secrets::set(&name, &secret) {
            tracing::warn!(target: "mcp_providers", provider = provider.id, error = %e, "couldn't update the connected services");
        }
    }
    reprobe(provider);
}

/// Disconnect `provider`: revoke the grant at the vendor where that needs
/// no secret (best-effort), then forget the tokens whatever the vendor
/// said.
async fn disconnect(provider: &ProviderDef) {
    let name = provider.secret_name();
    if let (Some(s), Some(revoke_url)) = (secrets::get(&name), provider.revoke_url) {
        if let Some(token) = s.refresh_token.or(s.access_token) {
            let body = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("token", &token)
                .finish();
            let revoked = fleetify_core::tls::http_client()
                .post(revoke_url)
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .body(body)
                .timeout(HTTP_TIMEOUT)
                .send()
                .await;
            if let Err(e) = revoked {
                tracing::warn!(target: "mcp_providers", provider = provider.id, error = %e.without_url(), "couldn't revoke the grant");
            }
        }
    }
    secrets::delete(&name);
}
