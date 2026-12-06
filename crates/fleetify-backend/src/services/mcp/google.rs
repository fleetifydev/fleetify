//! Google connectors: Gmail, Google Calendar and Google Drive through
//! Google's official MCP servers, with one Google sign-in.
//!
//! Google offers no dynamic client registration, so the sign-in uses
//! Fleetify's own Web OAuth client (project `fleetify-connectors`). Its
//! secret stays on fleetify.dev:
//! 1. [`start`] builds Google's authorize URL with PKCE. `state` is
//!    `<backend port>.<nonce>`, and the redirect is the dashboard's
//!    `/oauth/google/callback`, which sends the browser on to this backend's
//!    `/api/mcp/auth/callback`.
//! 2. [`callback`] posts the code and verifier to
//!    `fleetify.dev/api/integrations/google/token` with the user's Fleetify
//!    bearer. The cloud adds the secret, calls Google and stores nothing.
//! 3. The tokens are kept here, in the MCP secrets file under
//!    [`SECRET_NAME`], a name no server can have. [`refresh`] renews them
//!    the same way.
//!
//! Each chosen service becomes a registry entry (`google_gmail`, …) with
//! `auth: {provider: "google"}`. Such entries always go through the MCP
//! gateway, which adds the token only for `https://*.googleapis.com`
//! ([`token_for`]).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use super::auth::{random_b64, s256_challenge};
use super::secrets::{self, McpSecret};
use super::{registry, status};
use crate::services::{cloud_auth, internal_auth};

/// The `auth.provider` value of a Google entry.
pub const PROVIDER: &str = "google";
/// Where the Google tokens are kept in the MCP secrets file. Server names
/// are `[A-Za-z0-9_-]`, so no server can take it.
pub const SECRET_NAME: &str = "@google";

const CLIENT_ID: &str = "1015959782969-gvrnqcof5i17qjvm2779fg2c6jqaqoa1.apps.googleusercontent.com";
const REDIRECT_URI: &str = "https://app.fleetify.dev/oauth/google/callback";
const AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const SCOPE_PREFIX: &str = "https://www.googleapis.com/auth/";
/// How long a started sign-in waits for Google to come back.
const STATE_TTL: Duration = Duration::from_secs(600);
const CLOUD_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoogleService {
    Gmail,
    Calendar,
    Drive,
}

impl GoogleService {
    pub const ALL: [GoogleService; 3] = [Self::Gmail, Self::Calendar, Self::Drive];

    /// The id the API and the UI use.
    pub fn id(self) -> &'static str {
        match self {
            Self::Gmail => "gmail",
            Self::Calendar => "calendar",
            Self::Drive => "drive",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.id() == id)
    }

    /// The registry entry's name. Underscores keep it apart from any
    /// marketplace plugin's server, whose names allow only `[a-z0-9-]`.
    pub fn server_name(self) -> &'static str {
        match self {
            Self::Gmail => "google_gmail",
            Self::Calendar => "google_calendar",
            Self::Drive => "google_drive",
        }
    }

    /// Google's MCP endpoint for the service.
    pub fn url(self) -> &'static str {
        match self {
            Self::Gmail => "https://gmailmcp.googleapis.com/mcp/v1",
            Self::Calendar => "https://calendarmcp.googleapis.com/mcp/v1",
            Self::Drive => "https://drivemcp.googleapis.com/mcp/v1",
        }
    }

    /// The scopes Google's server for the service needs (without the
    /// `https://www.googleapis.com/auth/` prefix).
    fn scopes(self) -> &'static [&'static str] {
        match self {
            Self::Gmail => &["gmail.readonly", "gmail.compose", "gmail.modify"],
            Self::Calendar => &[
                "calendar.calendarlist.readonly",
                "calendar.events.freebusy",
                "calendar.events.readonly",
                "calendar.events",
            ],
            Self::Drive => &["drive.readonly", "drive.file"],
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Gmail => "Gmail, through your Google connection",
            Self::Calendar => "Google Calendar, through your Google connection",
            Self::Drive => "Google Drive, through your Google connection",
        }
    }
}

struct Pending {
    verifier: String,
    services: Vec<GoogleService>,
    started: Instant,
}

/// Started sign-ins, by their full `state`.
fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    static P: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One refresh at a time: requests that find the token expiring together
/// wait for the first one's refresh instead of each making their own.
fn refresh_lock() -> &'static tokio::sync::Mutex<()> {
    static L: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Begin the Google sign-in for `services`: the URL to open in the browser.
pub fn start(services: &[GoogleService]) -> Result<String> {
    if services.is_empty() {
        bail!("Pick at least one Google service to connect.");
    }
    let port = url::Url::parse(&internal_auth::backend_url())
        .ok()
        .and_then(|u| u.port_or_known_default())
        .ok_or_else(|| anyhow!("the backend's own address has no port"))?;
    let verifier = random_b64(48);
    let state = format!("{port}.{}", random_b64(24));
    let mut scopes: Vec<String> = Vec::new();
    for s in services {
        for scope in s.scopes() {
            let full = format!("{SCOPE_PREFIX}{scope}");
            if !scopes.contains(&full) {
                scopes.push(full);
            }
        }
    }
    let url = url::Url::parse_with_params(
        AUTHORIZE_URL,
        &[
            ("client_id", CLIENT_ID),
            ("redirect_uri", REDIRECT_URI),
            ("response_type", "code"),
            ("scope", &scopes.join(" ")),
            ("access_type", "offline"),
            ("prompt", "consent"),
            ("include_granted_scopes", "true"),
            ("code_challenge", &s256_challenge(&verifier)),
            ("code_challenge_method", "S256"),
            ("state", &state),
        ],
    )?;
    let mut map = pending().lock().unwrap_or_else(|p| p.into_inner());
    map.retain(|_, p| p.started.elapsed() < STATE_TTL);
    map.insert(
        state,
        Pending {
            verifier,
            services: services.to_vec(),
            started: Instant::now(),
        },
    );
    Ok(url.into())
}

/// Forget a started sign-in Google came back from without a code (the
/// user cancelled). Whether `state` was one.
pub fn forget(state: &str) -> bool {
    pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(state)
        .is_some()
}

/// Finish a sign-in: `None` when `state` isn't a Google sign-in this
/// backend started (the regular MCP OAuth callback handles it then), else
/// the ids of the services now connected, or why it failed.
pub async fn callback(code: &str, state: &str) -> Option<Result<Vec<String>>> {
    let p = pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(state)?;
    Some(finish(code, p).await)
}

async fn finish(code: &str, p: Pending) -> Result<Vec<String>> {
    if p.started.elapsed() > STATE_TTL {
        bail!("The Google sign-in took too long. Start it again from Settings → Integrations.");
    }
    let tokens = cloud_call(
        "token",
        json!({
            "code": code,
            "code_verifier": p.verifier,
            "redirect_uri": REDIRECT_URI,
        }),
    )
    .await?;
    store(&tokens, Some(&p.services), None)?;
    apply_registry(&p.services);
    Ok(p.services.iter().map(|s| s.id().to_string()).collect())
}

/// One call to fleetify.dev's Google endpoint `path`, as the signed-in
/// user. Its answer is Google's token response.
async fn cloud_call(path: &str, body: Value) -> Result<Value> {
    let bearer = cloud_auth::bearer().await.ok_or_else(|| {
        anyhow!(
            "Sign in to Fleetify first: the Google connection goes through your Fleetify account."
        )
    })?;
    let url = format!(
        "{}/api/integrations/google/{path}",
        fleetify_core::endpoints::issuer_origin().trim_end_matches('/')
    );
    let resp = fleetify_core::tls::http_client()
        .post(url)
        .bearer_auth(bearer)
        .json(&body)
        .timeout(CLOUD_TIMEOUT)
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
        bail!("Google didn't accept the sign-in ({code}). Connect Google again from Settings → Integrations.");
    }
    if answer.get("access_token").and_then(Value::as_str).is_none() {
        bail!("Fleetify's answer had no Google token");
    }
    Ok(answer)
}

/// Keep Google's token response. `services` replaces the connected
/// services; `None` keeps the stored list. A response without a refresh
/// token keeps `keep_refresh`.
fn store(
    tokens: &Value,
    services: Option<&[GoogleService]>,
    keep_refresh: Option<String>,
) -> Result<()> {
    let access = tokens
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("no access token"))?;
    let expires_in = tokens
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(3600);
    let refresh = tokens
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(keep_refresh);
    let mut extra: HashMap<String, Value> = HashMap::new();
    if let Some(scope) = tokens.get("scope") {
        extra.insert("scope".into(), scope.clone());
    }
    let services = match services {
        Some(list) => json!(list.iter().map(|s| s.id()).collect::<Vec<_>>()),
        None => secrets::get(SECRET_NAME)
            .and_then(|s| s.extra.get("services").cloned())
            .unwrap_or_else(|| json!([])),
    };
    extra.insert("services".into(), services);
    secrets::set(
        SECRET_NAME,
        &McpSecret {
            access_token: Some(access.to_string()),
            refresh_token: refresh,
            expires_at: Some(now() + expires_in),
            binding: None,
            extra,
        },
    )
    .map_err(|e| anyhow!("couldn't keep the Google sign-in: {e}"))
}

/// Make the registry hold exactly the chosen services' entries.
fn apply_registry(chosen: &[GoogleService]) {
    for s in GoogleService::ALL {
        let name = s.server_name();
        let exists = registry::get(name).is_some();
        let result = if chosen.contains(&s) {
            let cfg = json!({
                "type": "http",
                "url": s.url(),
                "auth": { "provider": PROVIDER },
                "description": s.description(),
            });
            if exists {
                registry::update(name, cfg)
            } else {
                registry::add(name, cfg)
            }
        } else if exists {
            registry::remove(name)
        } else {
            Ok(())
        };
        if let Err(e) = result {
            tracing::warn!(target: "mcp_google", server = name, error = %e, "couldn't update the registry entry");
        }
        status::forget(name);
    }
    for s in chosen {
        let name = s.server_name();
        tokio::spawn(async move {
            status::probe_and_cache(name).await;
        });
    }
}

/// Refresh the token when it is within a minute of expiring. Best-effort:
/// a failure is logged, and the request then meets Google's 401.
pub async fn ensure_fresh() {
    let near = |s: &McpSecret| s.expires_at.is_some_and(|e| e - now() < 60);
    if !secrets::get(SECRET_NAME).is_some_and(|s| near(&s)) {
        return;
    }
    let _guard = refresh_lock().lock().await;
    // Another request may have refreshed it while this one waited.
    if !secrets::get(SECRET_NAME).is_some_and(|s| near(&s)) {
        return;
    }
    if let Err(e) = refresh_now().await {
        tracing::warn!(target: "mcp_google", error = %e, "Google token refresh failed");
    }
}

/// Refresh the token now (Google refused the current one).
pub async fn refresh() -> Result<()> {
    let _guard = refresh_lock().lock().await;
    refresh_now().await
}

async fn refresh_now() -> Result<()> {
    let secret = secrets::get(SECRET_NAME).ok_or_else(|| anyhow!("Google isn't connected"))?;
    let refresh_token = secret
        .refresh_token
        .ok_or_else(|| anyhow!("no refresh token: connect Google again"))?;
    let tokens = cloud_call("refresh", json!({ "refresh_token": refresh_token })).await?;
    store(&tokens, None, Some(refresh_token))
}

/// The access token for a request to `url`: only `https` hosts under
/// `googleapis.com` get it.
pub fn token_for(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if u.scheme() != "https" || !u.host_str()?.ends_with(".googleapis.com") {
        return None;
    }
    secrets::get(SECRET_NAME)?.access_token
}

/// `{connected, services}` for the Integrations card.
pub fn status() -> Value {
    match secrets::get(SECRET_NAME) {
        Some(s) => json!({
            "connected": true,
            "services": s.extra.get("services").cloned().unwrap_or_else(|| json!([])),
        }),
        None => json!({ "connected": false, "services": [] }),
    }
}

/// Disconnect Google: revoke the grant at Google (best-effort), then forget
/// the tokens and remove the services' entries whatever Google said.
pub async fn disconnect() {
    if let Some(s) = secrets::get(SECRET_NAME) {
        if let Some(token) = s.refresh_token.or(s.access_token) {
            let body = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("token", &token)
                .finish();
            let revoked = fleetify_core::tls::http_client()
                .post(REVOKE_URL)
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .body(body)
                .timeout(CLOUD_TIMEOUT)
                .send()
                .await;
            if let Err(e) = revoked {
                tracing::warn!(target: "mcp_google", error = %e.without_url(), "couldn't revoke the Google grant");
            }
        }
    }
    secrets::delete(SECRET_NAME);
    apply_registry(&[]);
}
