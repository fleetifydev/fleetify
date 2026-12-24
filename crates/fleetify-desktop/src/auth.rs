//! OAuth2 Authorization-Code + PKCE(S256) against the Fleetify IdP. Refresh token
//! lives in the OS keychain (service "Fleetify"); access tokens are cached
//! in-process. Dev/prod URL gating mirrors `app.isPackaged` via the build
//! profile (release ⇒ prod pinned; debug ⇒ env-overridable).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use rand::Rng;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::events::EventSink;

const CLIENT_ID: &str = "fleetify-desktop";
const DEFAULT_SCOPES: &str = "openid profile email offline_access";
const KEYCHAIN_SVC: &str = "Fleetify";
const KEYCHAIN_KEY: &str = "refresh_token";
const TOKEN_LEEWAY_S: i64 = 60;

fn is_prod() -> bool {
    !cfg!(debug_assertions)
}
fn env_or(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

/// `FLEETIFY_NOAUTH=1` swaps every IPC-exposed auth call for a stub
/// "John Doe" identity. Read once at process start.
///
/// Release builds IGNORE the env var unconditionally — same `cfg!(debug_assertions)`
/// gate `is_prod()` uses to pin prod URLs. A user running the shipped
/// installer cannot set `FLEETIFY_NOAUTH=1` to bypass auth.
pub fn is_no_auth() -> bool {
    static FLAG: OnceLock<bool> = OnceLock::new();
    *FLAG.get_or_init(|| {
        if !cfg!(debug_assertions) {
            return false;
        }
        std::env::var("FLEETIFY_NOAUTH").as_deref() == Ok("1")
    })
}

const NOAUTH_SUB: &str = "noauth-john-doe";

fn noauth_user_value() -> serde_json::Value {
    serde_json::json!({
        "sub": NOAUTH_SUB,
        "name": "John Doe",
        "email": "john.doe@fleetify.local",
    })
}

fn noauth_tokens() -> Tokens {
    Tokens {
        access_token: "noauth".into(),
        refresh_token: "noauth".into(),
        id_token: None,
        expires_at: i64::MAX,
        scope: DEFAULT_SCOPES.into(),
    }
}
/// Identity-provider origin; production in release builds. Shared with the
/// embedded backend's token validation via `fleetify_core::endpoints`.
pub fn issuer() -> String {
    fleetify_core::endpoints::issuer_origin()
}
pub fn auth_base() -> String {
    format!("{}/api/auth", issuer())
}
fn dashboard_url() -> String {
    if is_prod() {
        "https://app.fleetify.dev".into()
    } else {
        env_or("FLEETIFY_DASHBOARD_URL", "http://localhost:5174")
    }
}
/// RFC 8707 resource indicator: the audience the embedded backend expects
/// (`fleetify_core::endpoints`); production in release builds.
fn resource() -> String {
    fleetify_core::endpoints::api_resource()
}

#[derive(Clone, Serialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    pub id_token: Option<String>,
    pub expires_at: i64,
    pub scope: String,
}

#[derive(Debug)]
pub struct AuthError {
    pub message: String,
    pub kind: String,
    /// The OAuth `error` code the token endpoint answered with, when it
    /// sent one (`invalid_grant`, `invalid_client`, …).
    pub oauth_error: Option<String>,
}
impl AuthError {
    fn new(m: impl Into<String>, k: impl Into<String>) -> Self {
        Self {
            message: m.into(),
            kind: k.into(),
            oauth_error: None,
        }
    }

    /// The sign-in server refused the refresh token itself (`invalid_grant`:
    /// revoked, expired, deleted). Other rejections, such as a client
    /// misconfiguration (`invalid_client`), say nothing about this sign-in
    /// and must not end it.
    fn is_refused_grant(&self) -> bool {
        self.oauth_error.as_deref() == Some("invalid_grant")
    }

    /// The request failed without the server judging the sign-in: no
    /// network, a timeout, the server down or rate limiting. The stored
    /// sign-in may be perfectly good, so it must survive this.
    fn is_transient(&self) -> bool {
        self.kind == TRANSIENT
    }
}

/// [`AuthError::kind`] of a failure that says nothing about the sign-in.
const TRANSIENT: &str = "network";

fn transport_error(e: reqwest::Error) -> AuthError {
    AuthError::new(e.to_string(), TRANSIENT)
}

/// The kind of failure an HTTP status means: the server down (5xx), rate
/// limiting (429) or a request timeout (408) are transient; any other
/// error status is the server rejecting the request.
fn status_kind(status: u16) -> &'static str {
    if status >= 500 || status == 429 || status == 408 {
        TRANSIENT
    } else {
        "auth"
    }
}

/// One HTTP client for the auth server, with timeouts: without them a
/// captive portal or a black-holed network left sign-in calls (and the
/// backend start that waits on one) hanging until the OS gave up.
fn http() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        fleetify_core::tls::http_client_builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| fleetify_core::tls::http_client())
    })
}

/// The refresh token to keep after a token response: the server may leave
/// it out when it doesn't rotate refresh tokens, and the old one is still
/// the one that works.
fn refresh_token_to_keep(issued: &str, previous: &str) -> String {
    if issued.is_empty() {
        previous.to_string()
    } else {
        issued.to_string()
    }
}
impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for AuthError {}

fn cached() -> &'static Mutex<Option<Tokens>> {
    static C: OnceLock<Mutex<Option<Tokens>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}
fn cached_uid() -> &'static Mutex<Option<String>> {
    static C: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}
fn refresh_lock() -> &'static tokio::sync::Mutex<()> {
    static L: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}
/// What sign-in needs from the app around it, besides a place for its
/// `fleet:auth-event` events.
pub trait AuthHost: EventSink {
    /// The app's light colour as hex digits without the `#`, for the pages
    /// sign-in opens in the browser to draw theirs in it. `None` when the app
    /// has none.
    fn tint(&self) -> Option<String>;

    /// Whoever is signed in changed without the app asking for it: let the
    /// backend go of the previous user's keys and tokens, as the app does
    /// after a sign-out of its own.
    fn identity_changed(&self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

fn host() -> &'static OnceLock<Arc<dyn AuthHost>> {
    static H: OnceLock<Arc<dyn AuthHost>> = OnceLock::new();
    &H
}
/// Connects sign-in to the app. The first call counts; until then its events
/// go nowhere.
pub fn set_host(h: Arc<dyn AuthHost>) {
    let _ = host().set(h);
}
fn emit_event(payload: serde_json::Value) {
    if let Some(h) = host().get() {
        h.emit("fleet:auth-event", payload);
    }
}
fn tint() -> Option<String> {
    host().get().and_then(|h| h.tint())
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
fn b64url(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}
fn new_pkce() -> (String, String) {
    let mut v = [0u8; 32];
    rand::rng().fill_bytes(&mut v);
    let verifier = b64url(&v);
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    (verifier, challenge)
}

fn keyring_entry() -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(KEYCHAIN_SVC, KEYCHAIN_KEY)
}
fn keyring_get() -> Option<String> {
    keyring_entry().ok().and_then(|e| e.get_password().ok())
}
fn keyring_set(v: &str) -> keyring::Result<()> {
    keyring_entry()?.set_password(v)
}

/// Auth event for a refresh token that could not be saved; the renderer
/// shows a warning banner on it.
fn keychain_failure_event() -> serde_json::Value {
    serde_json::json!({"kind": "keychain-unavailable"})
}

/// Saves the refresh token so the next launch starts signed in. When the
/// keychain refuses it (Linux without an unlocked Secret Service, a
/// dismissed unlock prompt), sign-in still succeeds for this session (the
/// access token is cached in-process), but the next launch would silently
/// start signed out: log it and tell the renderer.
fn save_refresh_token(token: &str) {
    if let Err(e) = keyring_set(token) {
        tracing::warn!(error = %e, "could not save the refresh token to the system keychain");
        emit_event(keychain_failure_event());
    }
}
fn keyring_del() {
    if let Ok(e) = keyring_entry() {
        let _ = e.delete_credential();
    }
}

async fn decode_token_response(r: reqwest::Response) -> Result<Tokens, AuthError> {
    let status = r.status();
    if !status.is_success() {
        let body = r.text().await.unwrap_or_default();
        if let Ok(j) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(err) = j.get("error").and_then(|v| v.as_str()) {
                let d = j
                    .get("error_description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("(no description)");
                // A JSON error body from a server that is down or rate
                // limiting (5xx, 429, 408) is still transient: only a
                // rejection of the request itself (invalid_grant, …) may end
                // the saved sign-in.
                let mut e = AuthError::new(format!("{err}: {d}"), status_kind(status.as_u16()));
                e.oauth_error = Some(err.to_string());
                return Err(e);
            }
        }
        return Err(AuthError::new(
            format!("Token endpoint returned {}", status.as_u16()),
            status_kind(status.as_u16()),
        ));
    }
    let j: serde_json::Value = r.json().await.map_err(transport_error)?;
    Ok(Tokens {
        access_token: j
            .get("access_token")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        refresh_token: j
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        id_token: j.get("id_token").and_then(|v| v.as_str()).map(String::from),
        expires_at: now() + j.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(3600),
        scope: j
            .get("scope")
            .and_then(|v| v.as_str())
            .unwrap_or(DEFAULT_SCOPES)
            .to_string(),
    })
}

struct Cb {
    redirect_uri: String,
    state: String,
    rx: std::sync::mpsc::Receiver<Result<String, AuthError>>,
}

fn redirect(u: &url::Url) -> tiny_http::Response<std::io::Empty> {
    tiny_http::Response::empty(302).with_header(
        tiny_http::Header::from_bytes(&b"Location"[..], u.as_str().as_bytes()).unwrap(),
    )
}

/// How long sign-in waits for the browser to come back to the loopback.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);

/// What the sign-in loopback makes of one request.
#[derive(Debug, PartialEq)]
enum Callback {
    /// Not the callback path: answered 404.
    NotFound,
    /// The callback path without this sign-in's `state`, or with neither a
    /// code nor an error: not this sign-in's answer, so it ends nothing.
    Ignored,
    /// The identity provider's `error` for this sign-in.
    Denied(String),
    /// The authorization code for this sign-in.
    Code(String),
}

/// Reads one loopback request, `raw` being its request target
/// (`/callback?code=…&state=…`), against this sign-in's `state`. Only a
/// request that carries that state can end the sign-in; anything else on the
/// port (a stray tab, another program) is answered and ignored.
fn classify_callback(raw: &str, state: &str) -> Callback {
    let Ok(parsed) = url::Url::parse(&format!("http://127.0.0.1{raw}")) else {
        return Callback::NotFound;
    };
    if parsed.path() != "/callback" {
        return Callback::NotFound;
    }
    let q: std::collections::HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    if q.get("state").map(String::as_str) != Some(state) {
        return Callback::Ignored;
    }
    if let Some(e) = q.get("error") {
        return Callback::Denied(e.clone());
    }
    match q.get("code") {
        Some(code) if !code.is_empty() => Callback::Code(code.clone()),
        _ => Callback::Ignored,
    }
}

/// RFC 8252 loopback: bind 127.0.0.1:0, serve one `/callback`, redirect the
/// browser to the dashboard success/error page, hand the code back.
fn capture_code() -> Result<Cb, AuthError> {
    listen_for_code(SIGN_IN_TIMEOUT)
}

/// [`capture_code`], listening for at most `timeout`. The listener ends on
/// this sign-in's callback ([`classify_callback`]) or at the deadline, and
/// drops its sender either way.
fn listen_for_code(timeout: Duration) -> Result<Cb, AuthError> {
    let server = tiny_http::Server::http("127.0.0.1:0")
        .map_err(|e| AuthError::new(e.to_string(), "loopback"))?;
    let port = server
        .server_addr()
        .to_ip()
        .ok_or_else(|| AuthError::new("loopback has no ip", "loopback"))?
        .port();
    let mut st = [0u8; 16];
    rand::rng().fill_bytes(&mut st);
    let state = b64url(&st);
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let (tx, rx) = std::sync::mpsc::channel();
    let state_c = state.clone();
    let dash = dashboard_url();
    // The app's light colour, so the success and error pages draw theirs in it.
    let tint = tint();
    let deadline = std::time::Instant::now() + timeout;

    std::thread::spawn(move || loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let req = match server.recv_timeout(left) {
            Ok(Some(r)) => r,
            // The deadline, or the listener failed.
            Ok(None) | Err(_) => break,
        };
        let mut page =
            url::Url::parse(&dash).unwrap_or_else(|_| url::Url::parse("http://localhost").unwrap());
        match classify_callback(req.url(), &state_c) {
            Callback::NotFound => {
                let _ = req.respond(tiny_http::Response::empty(404));
            }
            Callback::Ignored => {
                page.set_path("/oauth/error");
                page.query_pairs_mut()
                    .append_pair("error", "invalid_callback");
                if let Some(t) = &tint {
                    page.query_pairs_mut().append_pair("tint", t);
                }
                let _ = req.respond(redirect(&page));
            }
            Callback::Denied(e) => {
                page.set_path("/oauth/error");
                page.query_pairs_mut().append_pair("error", &e);
                if let Some(t) = &tint {
                    page.query_pairs_mut().append_pair("tint", t);
                }
                let _ = req.respond(redirect(&page));
                let _ = tx.send(Err(AuthError::new(
                    format!("Authorize failed: {e}"),
                    "auth",
                )));
                break;
            }
            Callback::Code(code) => {
                page.set_path("/oauth/success");
                if let Some(t) = &tint {
                    page.query_pairs_mut().append_pair("tint", t);
                }
                let _ = req.respond(redirect(&page));
                let _ = tx.send(Ok(code));
                break;
            }
        }
    });

    Ok(Cb {
        redirect_uri,
        state,
        rx,
    })
}

/// The identity provider's authorize page that sign-in opens in the
/// browser: `base` is [`auth_base`], with the PKCE `challenge`, the loopback
/// `redirect_uri` and `state` from [`capture_code`], and the API `resource`.
fn authorize_url(
    base: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
    resource: &str,
) -> Result<url::Url, AuthError> {
    let mut u = url::Url::parse(&format!("{base}/oauth2/authorize"))
        .map_err(|e| AuthError::new(e.to_string(), "auth"))?;
    u.query_pairs_mut()
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", DEFAULT_SCOPES)
        .append_pair("state", state)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("resource", resource);
    Ok(u)
}

pub async fn sign_in() -> Result<Tokens, AuthError> {
    if is_no_auth() {
        return Ok(noauth_tokens());
    }
    let (verifier, challenge) = new_pkce();
    let cb = capture_code()?;

    let mut u = authorize_url(
        &auth_base(),
        &cb.redirect_uri,
        &cb.state,
        &challenge,
        &resource(),
    )?;
    // The app's light colour, for the sign-in pages to draw theirs in it.
    // Not part of the OAuth request: authorization servers ignore parameters
    // they don't know (RFC 6749 §3.1).
    if let Some(t) = tint() {
        u.query_pairs_mut().append_pair("tint", &t);
    }
    fleetify_backend::open_external::open_url(u.as_str())
        .map_err(|e| AuthError::new(format!("browser-failed: {e}"), "browser"))?;

    let rx = cb.rx;
    let joined = tokio::task::spawn_blocking(move || rx.recv_timeout(SIGN_IN_TIMEOUT))
        .await
        .map_err(|e| AuthError::new(e.to_string(), "auth"))?;
    let code = joined.map_err(|_| AuthError::new("Sign-in timed out.", "auth"))??;

    let res = resource();
    let r = http()
        .post(format!("{}/oauth2/token", auth_base()))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", cb.redirect_uri.as_str()),
            ("client_id", CLIENT_ID),
            ("resource", res.as_str()),
        ])
        .send()
        .await
        .map_err(transport_error)?;
    let tokens = decode_token_response(r).await?;
    *cached().lock().unwrap() = Some(tokens.clone());
    // A new sign-in may be another account: drop the previous user's id.
    *cached_uid().lock().unwrap() = None;
    if !tokens.refresh_token.is_empty() {
        save_refresh_token(&tokens.refresh_token);
    }
    // Tell the account about this install (Settings → Devices), as a new
    // sign-in. Never holds the sign-in up.
    crate::account_devices::spawn_report(true);
    Ok(tokens)
}

async fn refresh_if_needed(force: bool) -> Result<Tokens, AuthError> {
    if is_no_auth() {
        return Ok(noauth_tokens());
    }
    if !force {
        if let Some(t) = cached().lock().unwrap().clone() {
            if now() + TOKEN_LEEWAY_S < t.expires_at {
                return Ok(t);
            }
        }
    }
    let _g = refresh_lock().lock().await;
    if !force {
        if let Some(t) = cached().lock().unwrap().clone() {
            if now() + TOKEN_LEEWAY_S < t.expires_at {
                return Ok(t);
            }
        }
    }
    let refresh_token = cached()
        .lock()
        .unwrap()
        .as_ref()
        .map(|t| t.refresh_token.clone())
        .or_else(keyring_get)
        .ok_or_else(|| AuthError::new("No refresh token — call signIn() first.", "auth"))?;

    let res = resource();
    let r = http()
        .post(format!("{}/oauth2/token", auth_base()))
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.as_str()),
            ("client_id", CLIENT_ID),
            ("resource", res.as_str()),
        ])
        .send()
        .await
        .map_err(transport_error)?;
    let mut tokens = decode_token_response(r).await?;
    tokens.refresh_token = refresh_token_to_keep(&tokens.refresh_token, &refresh_token);
    *cached().lock().unwrap() = Some(tokens.clone());
    save_refresh_token(&tokens.refresh_token);
    emit_event(serde_json::json!({"kind":"refreshed","expiresAt":tokens.expires_at}));
    // The refresh token rotated: tell the account which one this install
    // holds now, so a remote sign-out deletes the right one.
    crate::account_devices::spawn_report(false);
    Ok(tokens)
}

/// The refresh token of the sign-in held in memory, after a sign-in or a
/// refresh. None before the first one this run, or when signed out.
pub fn cached_refresh_token() -> Option<String> {
    cached()
        .lock()
        .unwrap()
        .as_ref()
        .map(|t| t.refresh_token.clone())
        .filter(|t| !t.is_empty())
}

/// The access token held in memory if it hasn't expired, without refreshing
/// it: for a request that must go out with the credentials the app had
/// before anything rotated them.
pub fn held_access_token() -> Option<String> {
    cached()
        .lock()
        .unwrap()
        .as_ref()
        .filter(|t| now() < t.expires_at && !t.access_token.is_empty())
        .map(|t| t.access_token.clone())
}

/// Why there is no access token.
#[derive(Debug, PartialEq, Eq)]
pub enum NoBearer {
    /// Nobody is signed in on this install.
    SignedOut,
    /// The sign-in server refused the refresh token (`invalid_grant`).
    Refused,
    /// The sign-in server couldn't be reached, or rejected the call for a
    /// reason that isn't this sign-in; the saved sign-in stands.
    Unreachable,
}

/// An access token, refreshing it when needed, or whatever its age with
/// `force`; or why there is none. Unlike [`get_access_token`], a refused
/// refresh and an unreachable server are told apart: only the first means the
/// sign-in is over.
pub async fn access_token_or_reason(force: bool) -> Result<String, NoBearer> {
    if !is_no_auth() && cached().lock().unwrap().is_none() && keyring_get().is_none() {
        return Err(NoBearer::SignedOut);
    }
    match refresh_if_needed(force).await {
        Ok(t) => Ok(t.access_token),
        Err(e) if e.is_refused_grant() => Err(NoBearer::Refused),
        // Unreachable, or rejected for a reason that isn't this sign-in
        // (a client or server misconfiguration): the sign-in stands.
        Err(_) => Err(NoBearer::Unreachable),
    }
}

/// After a sign-out the app didn't start from Settings: let the backend go
/// of the user's provider keys, router keys and clone token, as the
/// sign-out command does.
async fn forget_identity() {
    if let Some(h) = host().get() {
        h.identity_changed().await;
    }
}

/// Sign out, and clear what the backend holds for the user. For sign-outs
/// that don't go through the `auth_sign_out` command.
pub async fn sign_out_and_forget() {
    sign_out().await;
    forget_identity().await;
}

/// The cloud says the owner signed this install out from another device
/// (Settings → Devices). Try a refresh: when the cloud refuses it, do what
/// a failed refresh at start does, which takes the app to its sign-in
/// screen. When the refresh works the flag was stale and nothing changes;
/// when the network is down the saved sign-in is kept.
pub async fn handle_remote_sign_out() {
    if is_no_auth() {
        return;
    }
    match refresh_if_needed(true).await {
        Ok(_) => {
            tracing::info!("auth: a remote sign-out was reported, but the refresh still works");
        }
        Err(e) if !e.is_refused_grant() => {
            tracing::warn!(error = %e, "auth: remote sign-out reported, but the refresh wasn't refused; keeping the sign-in");
        }
        Err(_) => {
            keyring_del();
            *cached().lock().unwrap() = None;
            *cached_uid().lock().unwrap() = None;
            forget_identity().await;
            emit_event(serde_json::json!({"kind":"signed-out","reason":"remote"}));
        }
    }
}

/// `sub` from the cached/fetched OIDC userinfo. Cached after first
/// success in `cached_uid()`; cleared on sign_out. It is the GitHub-link
/// keychain key.
pub async fn get_user_id() -> Option<String> {
    if is_no_auth() {
        return Some(NOAUTH_SUB.to_string());
    }
    if let Some(u) = cached_uid().lock().unwrap().clone() {
        return Some(u);
    }
    let u = userinfo().await.ok()?;
    let sub = u.get("sub")?.as_str()?.to_string();
    *cached_uid().lock().unwrap() = Some(sub.clone());
    Some(sub)
}

pub async fn userinfo() -> Result<serde_json::Value, AuthError> {
    if is_no_auth() {
        return Ok(noauth_user_value());
    }
    let t = refresh_if_needed(false).await?;
    let r = http()
        .get(format!("{}/oauth2/userinfo", auth_base()))
        .bearer_auth(&t.access_token)
        .send()
        .await
        .map_err(transport_error)?;
    if !r.status().is_success() {
        return Err(AuthError::new(
            format!("userinfo failed: {}", r.status().as_u16()),
            status_kind(r.status().as_u16()),
        ));
    }
    r.json().await.map_err(transport_error)
}

pub async fn sign_out() {
    if is_no_auth() {
        // Stay signed in as John Doe; frontend logout handler short-circuits
        // on state.noAuth so the UI never reacts to this call.
        return;
    }
    let rt = cached()
        .lock()
        .unwrap()
        .as_ref()
        .map(|t| t.refresh_token.clone())
        .or_else(keyring_get);
    if let Some(rt) = rt {
        let _ = http()
            .post(format!("{}/oauth2/revoke", auth_base()))
            .form(&[
                ("token", rt.as_str()),
                ("token_type_hint", "refresh_token"),
                ("client_id", CLIENT_ID),
            ])
            .send()
            .await;
    }
    keyring_del();
    *cached().lock().unwrap() = None;
    *cached_uid().lock().unwrap() = None;
    emit_event(serde_json::json!({"kind":"signed-out","reason":"user"}));
}

/// The sign-in state the window asks for (`state`), and whether finding it
/// signed the user out (`signed_out`): the sign-in server refused the saved
/// sign-in, so it was deleted.
pub struct StateCheck {
    pub state: serde_json::Value,
    pub signed_out: bool,
}

pub async fn get_state() -> StateCheck {
    let keep = |state| StateCheck {
        state,
        signed_out: false,
    };
    if is_no_auth() {
        return keep(serde_json::json!({
            "signedIn": true,
            "user": noauth_user_value(),
            "noAuth": true,
        }));
    }
    let has_cached = cached().lock().unwrap().is_some();
    if has_cached {
        if let Ok(u) = userinfo().await {
            return keep(serde_json::json!({"signedIn": true, "user": u}));
        }
        *cached().lock().unwrap() = None;
    }
    if keyring_get().is_none() {
        return keep(serde_json::json!({"signedIn": false}));
    }
    let user = match refresh_if_needed(false).await {
        Ok(_) => userinfo().await,
        Err(e) => Err(e),
    };
    match user {
        Ok(u) => keep(serde_json::json!({"signedIn": true, "user": u})),
        // Offline, or the sign-in server is down: the saved sign-in is not
        // in question. Deleting it here signed the user out of every launch
        // that happened without a network.
        Err(e) if e.is_transient() => {
            tracing::warn!(
                error = %e,
                "auth: the sign-in server is unreachable; keeping the saved sign-in"
            );
            keep(serde_json::json!({"signedIn": false, "transient": true}))
        }
        Err(_) => {
            keyring_del();
            *cached().lock().unwrap() = None;
            *cached_uid().lock().unwrap() = None;
            emit_event(serde_json::json!({"kind":"signed-out","reason":"refresh-failed"}));
            StateCheck {
                state: serde_json::json!({"signedIn": false}),
                signed_out: true,
            }
        }
    }
}

/// `{ token, expiresAt }` | null — matches `window.fleetify.getAccessToken`.
pub async fn get_access_token(force: bool) -> Option<serde_json::Value> {
    if is_no_auth() {
        return Some(serde_json::json!({"token": "noauth", "expiresAt": i64::MAX}));
    }
    // `refresh_if_needed` returns the cached token while it is fresh, and
    // refreshes it once it has expired: handing out the cached one as is
    // gave Rust-side callers an expired bearer.
    match refresh_if_needed(force).await {
        Ok(t) => Some(serde_json::json!({"token": t.access_token, "expiresAt": t.expires_at})),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_page_is_a_link_the_opener_accepts() {
        // Sign-in opens the authorize page through open_external, which
        // refuses anything but a clean web link: it must not refuse this one.
        let (_verifier, challenge) = new_pkce();
        for (base, resource) in [
            ("https://fleetify.dev/api/auth", "https://fleetify.dev/api"),
            ("http://localhost:3001/api/auth", "http://127.0.0.1:8765"),
        ] {
            let url = authorize_url(
                base,
                "http://127.0.0.1:53682/callback",
                "c3RhdGUtd2l0aC1zb21lLWJ5dGVz",
                &challenge,
                resource,
            )
            .unwrap();
            let opened = fleetify_backend::open_external::validate_external_url(url.as_str())
                .unwrap_or_else(|e| panic!("{url}: {e}"));
            assert_eq!(opened.as_str(), url.as_str());
            assert!(opened
                .as_str()
                .starts_with(&format!("{base}/oauth2/authorize?")));
        }
    }

    /// Tokens the shell requests must pass the embedded backend's checks:
    /// the backend expects `iss` = the shell's auth base and `aud` = the
    /// `resource` the shell names. Both read the same environment here.
    #[test]
    fn shell_requests_tokens_the_embedded_backend_accepts() {
        let backend = fleetify_backend::auth::AuthConfig::from_env();
        assert_eq!(auth_base(), backend.auth_base);
        assert_eq!(resource(), backend.expected_audience);
    }

    #[test]
    fn only_a_server_rejection_counts_against_the_sign_in() {
        for transient in [500, 502, 503, 504, 429, 408] {
            assert_eq!(status_kind(transient), TRANSIENT, "{transient}");
        }
        for rejected in [400, 401, 403] {
            assert_eq!(status_kind(rejected), "auth", "{rejected}");
        }
        assert!(AuthError::new("x", TRANSIENT).is_transient());
        assert!(!AuthError::new("invalid_grant: expired", "auth").is_transient());
    }

    #[test]
    fn the_loopback_answers_only_the_callback_for_this_sign_in() {
        let state = "c3RhdGUtd2l0aC1zb21lLWJ5dGVz";
        assert_eq!(
            classify_callback(&format!("/callback?code=abc&state={state}"), state),
            Callback::Code("abc".into())
        );
        assert_eq!(
            classify_callback(
                &format!("/callback?error=access_denied&state={state}"),
                state
            ),
            Callback::Denied("access_denied".into())
        );
        // Another path: a 404, and the loopback keeps listening.
        assert_eq!(classify_callback("/favicon.ico", state), Callback::NotFound);
        // A callback without this sign-in's state, error or not, is not
        // this sign-in's answer: it must not end it.
        for stray in [
            "/callback?code=abc&state=wrong".to_string(),
            "/callback?code=abc".to_string(),
            "/callback?error=access_denied".to_string(),
            "/callback?error=access_denied&state=wrong".to_string(),
            format!("/callback?state={state}"),
            format!("/callback?code=&state={state}"),
        ] {
            assert_eq!(
                classify_callback(&stray, state),
                Callback::Ignored,
                "{stray}"
            );
        }
    }

    #[test]
    fn a_stray_request_doesnt_end_the_sign_in_and_the_loopback_stops_at_its_deadline() {
        use std::io::{Read, Write};
        let get = |port: u16, path: &str| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(
                s,
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut answer = String::new();
            let _ = s.read_to_string(&mut answer);
            answer
        };

        let cb = listen_for_code(Duration::from_secs(30)).unwrap();
        let port: u16 = cb
            .redirect_uri
            .trim_start_matches("http://127.0.0.1:")
            .trim_end_matches("/callback")
            .parse()
            .unwrap();
        get(port, "/callback?code=stray&state=wrong");
        get(port, "/callback?error=access_denied");
        assert!(
            cb.rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "a stray request ended the sign-in"
        );
        get(port, &format!("/callback?code=real&state={}", cb.state));
        let code = cb.rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(code, "real");

        // Nobody answers this one: its thread gives up at the deadline and
        // drops the sender, so the receiver sees it disconnected.
        let idle = listen_for_code(Duration::from_millis(300)).unwrap();
        assert!(matches!(
            idle.rx.recv_timeout(Duration::from_secs(5)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn a_token_response_without_a_refresh_token_keeps_the_old_one() {
        assert_eq!(refresh_token_to_keep("", "old"), "old");
        assert_eq!(refresh_token_to_keep("new", "old"), "new");
    }

    /// The renderer raises its keychain warning banner on exactly this
    /// payload (`ui/src/lib/auth-events.ts`).
    #[test]
    fn keychain_failure_event_is_the_payload_the_renderer_handles() {
        assert_eq!(
            keychain_failure_event(),
            serde_json::json!({"kind": "keychain-unavailable"})
        );
    }
}
