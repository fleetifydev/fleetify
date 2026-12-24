//! GitHub link manager.
//!
//! Per-Fleetify-user OAuth fallback for PR creation when the `gh` CLI
//! isn't on the machine. Keychain entries are scoped to the current
//! Fleetify user (service `"Fleetify-GitHub"`, account = `sub` from the
//! OIDC userinfo); the token NEVER crosses IPC to the renderer. REST
//! calls use the link's access_token directly from this module.
//!
//! Surface (5 IPC commands + 2 events):
//!   - `github:getLink`           → `{ ok, link, error? }` (every `link`
//!     sent over IPC goes through `public_link`: no tokens)
//!   - `github:beginOAuth`        → `{ ok, link? , code? , error? }`
//!   - `github:refreshLink`       → `{ ok, link? , code? , error? }`
//!   - `github:disconnect`        → `{ ok }`
//!   - `github:openInstallation`  → `{ ok }`
//!   - events: `github-link-changed { link }`,
//!     `github-link-browser-fallback { url }`
//!
//! The flow: ping `/api/integrations/github/
//! link/{begin,poll,refresh}` on the Fleetify cloud, supersede earlier
//! beginOAuth attempts via an AbortHandle, copy-URL fallback if the
//! browser can't launch, and stable per-device id at
//! `<app_data>/device-id`.

use std::collections::HashMap;
use std::error::Error as _;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::auth;
use crate::events::EventSink;

const KEYCHAIN_SVC: &str = "Fleetify-GitHub";

fn api_base() -> String {
    auth::issuer()
}

// ── Per-attempt supersede (one in-flight beginOAuth per Fleetify user) ─
struct Attempt {
    aborted: std::sync::atomic::AtomicBool,
    bell: Notify,
}
impl Attempt {
    fn new() -> Self {
        Self {
            aborted: std::sync::atomic::AtomicBool::new(false),
            bell: Notify::new(),
        }
    }
    fn abort(&self) {
        self.aborted
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.bell.notify_waiters();
    }
    fn is_aborted(&self) -> bool {
        self.aborted.load(std::sync::atomic::Ordering::SeqCst)
    }
}

static INFLIGHT: OnceLock<Mutex<HashMap<String, std::sync::Arc<Attempt>>>> = OnceLock::new();
fn inflight() -> &'static Mutex<HashMap<String, std::sync::Arc<Attempt>>> {
    INFLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
}

// ── Keychain helpers (Fleetify-GitHub / <user_sub>) ──────────────
fn entry(user_id: &str) -> keyring::Entry {
    keyring::Entry::new(KEYCHAIN_SVC, user_id).expect("keychain entry for Fleetify-GitHub")
}

pub async fn get_link() -> Option<Value> {
    let uid = auth::get_user_id().await?;
    let raw = entry(&uid).get_password().ok()?;
    serde_json::from_str::<Value>(&raw).ok()
}

/// Push the linked GitHub `access_token` into the embedded backend (in-process,
/// never to the renderer) so its clone service can authenticate PRIVATE
/// github.com clones. Call at startup and after any link change (oauth /
/// refresh / disconnect). Clears the token when no link is present.
///
/// The backend's GitHub MCP provider gets both tokens, the link's and the
/// `gh` CLI's, and sends whichever sign-in the user chose.
pub async fn push_clone_token() {
    use fleetify_backend::services::mcp::github;
    // A sign-out or a new user while this reads the tokens leaves them
    // unpublished: the push started for the previous identity.
    let generation = github::generation();
    // Prefer the Fleetify OAuth link's token; fall back to the `gh` CLI's token
    // (`gh auth token`) when the user authed via gh instead of the OAuth link —
    // that's how `list_repos` already resolves repos (gh-first).
    let link = get_link().await.and_then(|l| {
        l.get("access_token")
            .and_then(|v| v.as_str())
            .map(String::from)
    });
    let cli = crate::git::gh_auth_token().await;
    if github::set_tokens_if(generation, link.clone(), cli.clone()) {
        fleetify_backend::services::clone::set_github_token(link.or(cli));
    }
}

/// How the backend's GitHub MCP provider reads the tokens again: after
/// GitHub refused the link's token (`rotate`), renew it first.
pub fn register_mcp_renewer(events: Arc<dyn EventSink>) {
    fleetify_backend::services::mcp::github::set_renewer(std::sync::Arc::new(move |rotate| {
        let events = events.clone();
        Box::pin(async move {
            if rotate && get_link().await.is_some() {
                let _ = refresh_link(&*events).await;
            }
            push_clone_token().await;
        })
    }));
}

async fn write_link(payload: &Value) -> anyhow::Result<()> {
    let uid = auth::get_user_id()
        .await
        .ok_or_else(|| anyhow::anyhow!("no fleetify user id"))?;
    let s = serde_json::to_string(payload)?;
    entry(&uid)
        .set_password(&s)
        .map_err(|e| anyhow::anyhow!("keychain: {e}"))
}

async fn delete_link() {
    if let Some(uid) = auth::get_user_id().await {
        let _ = entry(&uid).delete_credential();
    }
}

// ── Device id (stable per machine) ────────────────────────────────
static DEVICE_ID: OnceLock<String> = OnceLock::new();
fn random_hex16() -> String {
    use rand::Rng;
    let mut buf = [0u8; 16];
    rand::rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect::<String>()
}
fn get_device_id(dir: &Path) -> String {
    if let Some(s) = DEVICE_ID.get() {
        return s.clone();
    }
    let _ = std::fs::create_dir_all(dir);
    let file = dir.join("device-id");
    let id = std::fs::read_to_string(&file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let id = random_hex16();
            let _ = std::fs::write(&file, &id);
            id
        });
    let _ = DEVICE_ID.set(id.clone());
    id
}

/// The link as the renderer may see it: the keychain record without its
/// access and refresh tokens. REST calls happen in this module, so nothing
/// on the other side of IPC needs them, and none of it should hold them.
pub fn public_link(link: &Value) -> Value {
    let mut link = link.clone();
    if let Some(fields) = link.as_object_mut() {
        fields.remove("access_token");
        fields.remove("refresh_token");
    }
    link
}

// ── Broadcast ─────────────────────────────────────────────────────
fn broadcast_link_changed(events: &dyn EventSink, link: Option<&Value>) {
    events.emit(
        "github-link-changed",
        json!({ "link": link.map(public_link) }),
    );
}
fn broadcast_browser_fallback(events: &dyn EventSink, url: &str) {
    events.emit("github-link-browser-fallback", json!({ "url": url }));
}

fn fail(code: &str, error: &str) -> Value {
    json!({ "ok": false, "code": code, "error": error })
}

// Log target used by every span in this module. Filter the live log
// stream with `RUST_LOG=github-link=debug` (or `=trace` for poll
// iteration noise) to scope output to the OAuth bridge only.
const LOG_TARGET: &str = "github-link";

// ── beginOAuth ───────────────────────────────────────────────────
/// Links the user's GitHub account through the browser. `data_dir` is the app's
/// data folder, which keeps this install's device id for the link.
pub async fn begin_oauth(events: &dyn EventSink, data_dir: &Path, mode: &str) -> Value {
    let poll_interval = Duration::from_millis(2000);
    let max_duration = Duration::from_secs(5 * 60);

    let issuer = api_base();
    tracing::info!(target: LOG_TARGET, %issuer, %mode, "begin_oauth: entry");

    let Some(uid) = auth::get_user_id().await else {
        tracing::warn!(target: LOG_TARGET, "begin_oauth: NO_USER (auth::get_user_id() = None)");
        return fail("NO_USER", "Fleetify sign-in required.");
    };
    tracing::debug!(target: LOG_TARGET, uid = %uid, "begin_oauth: resolved Fleetify user id");

    // 1. /begin
    let bearer = match auth::get_access_token(false).await {
        Some(v) => v.get("token").and_then(|t| t.as_str()).map(String::from),
        None => None,
    };
    let Some(bearer) = bearer else {
        tracing::warn!(target: LOG_TARGET, "begin_oauth: NO_TOKEN (auth::get_access_token() returned no usable token)");
        return fail("NO_TOKEN", "No Fleetify access token.");
    };
    // bearer length is safe to log — token itself never is.
    tracing::debug!(target: LOG_TARGET, bearer_len = bearer.len(), "begin_oauth: bearer acquired");

    let device_id = get_device_id(data_dir);
    let begin_url = format!("{}/api/integrations/github/link/begin", issuer);
    tracing::info!(
        target: LOG_TARGET,
        url = %begin_url,
        device_id = %device_id,
        "begin_oauth: POST /begin"
    );

    let begin: Value = match fleetify_core::tls::http_client()
        .post(&begin_url)
        .bearer_auth(&bearer)
        .json(&json!({ "device_id": device_id, "mode": mode }))
        .send()
        .await
    {
        Ok(r) => {
            let status = r.status();
            // Capture body as text first so we can log it on failure
            // regardless of whether it was actually JSON. Many gateways
            // return HTML or plain text on 502/504 and the prior code
            // would silently coerce that to `{}` and surface the
            // generic "Begin failed." message with no clue why.
            let body_text = r.text().await.unwrap_or_default();
            let body: Value = serde_json::from_str(&body_text).unwrap_or_else(|_| json!({}));
            if !status.is_success() {
                let code = body
                    .get("code")
                    .and_then(|v| v.as_str())
                    .unwrap_or("BEGIN_FAILED")
                    .to_string();
                let msg = body
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Begin failed.")
                    .to_string();
                // Truncate large HTML error pages so the log line stays
                // grep-able. Full body is still in the renderer's
                // network panel if the user wants the rest.
                let body_preview: String = body_text.chars().take(512).collect();
                tracing::warn!(
                    target: LOG_TARGET,
                    status = status.as_u16(),
                    code = %code,
                    message = %msg,
                    body_preview = %body_preview,
                    "begin_oauth: /begin returned non-2xx"
                );
                return fail(&code, &msg);
            }
            tracing::info!(
                target: LOG_TARGET,
                status = status.as_u16(),
                "begin_oauth: /begin returned 2xx"
            );
            body
        }
        Err(e) => {
            // Source chain teases out the underlying transport error
            // (DNS failure, connection refused, TLS handshake, etc.) —
            // reqwest's top-level Display often just says "error sending
            // request" without the actual cause.
            let source = e.source().map(|s| s.to_string()).unwrap_or_default();
            tracing::error!(
                target: LOG_TARGET,
                url = %begin_url,
                error = %e,
                source = %source,
                "begin_oauth: /begin transport error"
            );
            return fail("BEGIN_FAILED", &e.to_string());
        }
    };

    // Instant relink: the server already had a durable link for this
    // Fleetify user and short-circuited — apply it and skip the browser
    // + poll entirely (no "Waiting", no extra tab). Only the `connect`
    // mode short-circuits; `install` always returns an authorize_url.
    if begin.get("status").and_then(|v| v.as_str()) == Some("linked") {
        if let Some(payload) = begin.get("payload") {
            let mut link = payload.clone();
            link["connected_at"] = Value::String(chrono::Utc::now().to_rfc3339());
            if let Err(e) = write_link(&link).await {
                tracing::error!(target: LOG_TARGET, error = %e, "begin_oauth: KEYCHAIN write failed (instant relink)");
                return fail("KEYCHAIN", &e.to_string());
            }
            broadcast_link_changed(events, Some(&link));
            tracing::info!(
                target: LOG_TARGET,
                "begin_oauth: instant relink (status=linked) — skipped browser"
            );
            return json!({ "ok": true, "link": public_link(&link) });
        }
    }

    let authorize_url = begin
        .get("authorize_url")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let state = begin
        .get("state")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if authorize_url.is_empty() || state.is_empty() {
        tracing::warn!(
            target: LOG_TARGET,
            authorize_url_present = !authorize_url.is_empty(),
            state_present = !state.is_empty(),
            body_keys = ?begin.as_object().map(|o| o.keys().collect::<Vec<_>>()),
            "begin_oauth: BAD_BEGIN (server returned 2xx but missing authorize_url/state)"
        );
        return fail("BAD_BEGIN", "Server didn't return authorize_url/state.");
    }
    tracing::info!(
        target: LOG_TARGET,
        state_len = state.len(),
        "begin_oauth: authorize_url + state received, opening browser"
    );

    // 2. Open browser (clipboard fallback). We surface the URL via a
    //    broadcast event so the dialog can show a copy-link toast.
    let open_ok = browser_opened(&authorize_url);
    if !open_ok {
        tracing::warn!(target: LOG_TARGET, "begin_oauth: browser launch failed, falling back to clipboard");
        let clip_ok = arboard::Clipboard::new()
            .and_then(|mut c| c.set_text(authorize_url.clone()))
            .is_ok();
        if !clip_ok {
            tracing::error!(target: LOG_TARGET, "begin_oauth: clipboard fallback also failed");
            return fail(
                "BROWSER_OPEN_FAILED",
                "Couldn't launch a browser and couldn't copy the URL either.",
            );
        }
        broadcast_browser_fallback(events, &authorize_url);
    } else {
        tracing::debug!(target: LOG_TARGET, "begin_oauth: browser launched");
    }

    // 3. Poll loop with per-attempt supersede.
    let attempt = std::sync::Arc::new(Attempt::new());
    {
        let mut map = inflight().lock().unwrap();
        if let Some(prior) = map.insert(uid.clone(), attempt.clone()) {
            tracing::info!(target: LOG_TARGET, "begin_oauth: superseding earlier in-flight attempt for this user");
            prior.abort();
        }
    }

    let started = Instant::now();
    let poll_timeout = Duration::from_secs(10);
    let client = fleetify_core::tls::http_client_builder()
        .timeout(poll_timeout)
        .build()
        .unwrap_or_else(|_| fleetify_core::tls::http_client());
    let poll_url_template = format!("{}/api/integrations/github/link/poll", issuer);
    tracing::info!(
        target: LOG_TARGET,
        poll_url = %poll_url_template,
        max_duration_s = max_duration.as_secs(),
        "begin_oauth: entering poll loop"
    );

    let mut poll_n: u32 = 0;
    let result = loop {
        if attempt.is_aborted() {
            tracing::info!(target: LOG_TARGET, polls = poll_n, "begin_oauth: aborted by supersede or caller");
            break fail("ABORTED", "Connect was cancelled.");
        }
        if started.elapsed() >= max_duration {
            tracing::warn!(target: LOG_TARGET, polls = poll_n, "begin_oauth: TIMEOUT (5min cap exceeded)");
            break fail("TIMEOUT", "Authorization timed out. Try again.");
        }

        // Sleep that wakes early on abort.
        tokio::select! {
            _ = tokio::time::sleep(poll_interval) => {}
            _ = attempt.bell.notified() => {
                tracing::info!(target: LOG_TARGET, polls = poll_n, "begin_oauth: aborted mid-sleep");
                break fail("ABORTED", "Connect was cancelled.");
            }
        }

        poll_n += 1;

        // Fresh bearer in case the access token rolled mid-flow.
        let fresh = auth::get_access_token(false)
            .await
            .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from));
        let Some(fresh) = fresh else {
            tracing::debug!(target: LOG_TARGET, poll = poll_n, "begin_oauth: poll skipped — no fresh bearer this tick");
            continue;
        };

        let r = client
            .get(format!(
                "{}?state={}",
                poll_url_template,
                urlencoding_minimal(&state),
            ))
            .bearer_auth(&fresh)
            .send()
            .await;
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!(target: LOG_TARGET, poll = poll_n, error = %e, "begin_oauth: poll transport error (will retry)");
                continue;
            }
        };
        let status = r.status().as_u16();
        tracing::trace!(target: LOG_TARGET, poll = poll_n, status, "begin_oauth: poll response");
        if status == 202 {
            continue;
        }
        if status == 410 {
            tracing::warn!(target: LOG_TARGET, poll = poll_n, "begin_oauth: poll returned 410 EXPIRED");
            break fail("EXPIRED", "Link request expired.");
        }
        if status == 403 {
            tracing::warn!(target: LOG_TARGET, poll = poll_n, "begin_oauth: poll returned 403 FORBIDDEN (state/user mismatch)");
            break fail("FORBIDDEN", "State/user mismatch.");
        }
        if !(200..=299).contains(&status) {
            tracing::debug!(target: LOG_TARGET, poll = poll_n, status, "begin_oauth: poll non-2xx, retrying");
            continue;
        }
        let body: Value = r.json().await.unwrap_or_else(|_| json!({}));
        let status_field = body.get("status").and_then(|v| v.as_str()).unwrap_or("");
        match status_field {
            "pending" => continue,
            "expired" => {
                tracing::warn!(target: LOG_TARGET, poll = poll_n, "begin_oauth: body.status == expired");
                break fail("EXPIRED", "Link request expired.");
            }
            "complete" => {
                let payload = match body.get("payload") {
                    Some(p) => p.clone(),
                    None => {
                        tracing::debug!(target: LOG_TARGET, poll = poll_n, "begin_oauth: complete without payload, retrying");
                        continue;
                    }
                };
                let mut link = payload;
                link["connected_at"] = Value::String(chrono::Utc::now().to_rfc3339());
                if let Err(e) = write_link(&link).await {
                    tracing::error!(target: LOG_TARGET, error = %e, "begin_oauth: KEYCHAIN write failed");
                    break fail("KEYCHAIN", &e.to_string());
                }
                broadcast_link_changed(events, Some(&link));
                tracing::info!(
                    target: LOG_TARGET,
                    polls = poll_n,
                    elapsed_s = started.elapsed().as_secs(),
                    "begin_oauth: completed successfully"
                );
                break json!({ "ok": true, "link": public_link(&link) });
            }
            other => {
                tracing::debug!(target: LOG_TARGET, poll = poll_n, status = %other, "begin_oauth: unknown body.status, retrying");
                continue;
            }
        }
    };

    // Clear the map entry only if it still points at *this* attempt.
    {
        let mut map = inflight().lock().unwrap();
        if let Some(cur) = map.get(&uid) {
            if std::sync::Arc::ptr_eq(cur, &attempt) {
                map.remove(&uid);
            }
        }
    }
    result
}

// ── cancelOAuth ──────────────────────────────────────────────────
// Best-effort abort of the in-flight `begin_oauth` for the current
// Fleetify user. The in-progress poll loop wakes via `Attempt::abort`
// → it breaks out with `fail("ABORTED", ...)` on its next tick, the
// awaiting renderer promise settles, and the Connect buttons re-enable.
//
// Idempotent: if no attempt is in flight (user already finished, browser
// fallback timed out, second click), this is a no-op and still returns
// ok. The renderer should always be safe to call this on cleanup paths
// without checking whether an OAuth is actually running.
pub async fn cancel_oauth() -> Value {
    let Some(uid) = auth::get_user_id().await else {
        // No signed-in user → no attempt could exist; treat as cancelled.
        tracing::debug!(target: LOG_TARGET, "cancel_oauth: no user, no-op");
        return json!({ "ok": true });
    };
    let attempt = {
        let map = inflight().lock().unwrap();
        map.get(&uid).cloned()
    };
    match attempt {
        Some(a) => {
            a.abort();
            tracing::info!(target: LOG_TARGET, "cancel_oauth: aborted in-flight attempt");
        }
        None => {
            tracing::debug!(target: LOG_TARGET, "cancel_oauth: no in-flight attempt for user");
        }
    }
    json!({ "ok": true })
}

/// Refresh the GitHub access_token using the link's refresh_token.
pub async fn refresh_link(events: &dyn EventSink) -> Value {
    let Some(current) = get_link().await else {
        return fail("NOT_LINKED", "No GitHub link to refresh.");
    };
    let bearer = auth::get_access_token(false)
        .await
        .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from));
    let Some(bearer) = bearer else {
        return fail("NO_TOKEN", "No Fleetify access token.");
    };
    let rt = current
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let r = fleetify_core::tls::http_client()
        .post(format!(
            "{}/api/integrations/github/link/refresh",
            api_base()
        ))
        .bearer_auth(&bearer)
        .json(&json!({ "refresh_token": rt }))
        .send()
        .await;
    let r = match r {
        Ok(r) => r,
        Err(e) => return fail("REFRESH_FAILED", &e.to_string()),
    };
    let status = r.status();
    let body: Value = r.json().await.unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        let code = body
            .get("code")
            .and_then(|v| v.as_str())
            .unwrap_or("REFRESH_FAILED")
            .to_string();
        let msg = body
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Refresh failed.")
            .to_string();
        return fail(&code, &msg);
    }
    let now_s = chrono::Utc::now().timestamp();
    let access_token = body
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let new_refresh = body
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(String::from)
        .unwrap_or_else(|| rt.clone());
    let expires_in = body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(28_800);
    let new_access_expires = chrono::DateTime::<chrono::Utc>::from_timestamp(now_s + expires_in, 0)
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default();
    let new_refresh_expires = body
        .get("refresh_token_expires_in")
        .and_then(|v| v.as_i64())
        .and_then(|s| chrono::DateTime::<chrono::Utc>::from_timestamp(now_s + s, 0))
        .map(|dt| dt.to_rfc3339())
        .or_else(|| {
            current
                .get("refresh_expires_at")
                .and_then(|v| v.as_str())
                .map(String::from)
        });

    let mut updated = current.clone();
    updated["access_token"] = Value::String(access_token);
    updated["refresh_token"] = Value::String(new_refresh);
    updated["access_expires_at"] = Value::String(new_access_expires);
    if let Some(s) = new_refresh_expires {
        updated["refresh_expires_at"] = Value::String(s);
    }
    if let Err(e) = write_link(&updated).await {
        return fail("KEYCHAIN", &e.to_string());
    }
    broadcast_link_changed(events, Some(&updated));
    json!({ "ok": true, "link": public_link(&updated) })
}

pub async fn disconnect(events: &dyn EventSink) {
    if let Some(uid) = auth::get_user_id().await {
        if let Some(prior) = inflight().lock().unwrap().get(&uid).cloned() {
            prior.abort();
        }
    }
    delete_link().await;
    broadcast_link_changed(events, None);
}

pub async fn open_installation() -> Value {
    let url = match get_link().await {
        Some(l) => l
            .get("installation_id")
            .and_then(|v| {
                v.as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| v.as_str().map(String::from))
            })
            .map(|id| format!("https://github.com/settings/installations/{id}"))
            .unwrap_or_else(|| "https://github.com/settings/installations".to_string()),
        None => "https://github.com/settings/installations".to_string(),
    };
    match fleetify_backend::open_external::open_url(&url) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

/// Opens GitHub's authorize page in the browser. False when that failed,
/// or the URL the cloud sent is not a web link `open_external` accepts:
/// begin_oauth then copies it to the clipboard and shows it instead.
fn browser_opened(authorize_url: &str) -> bool {
    fleetify_backend::open_external::open_url(authorize_url).is_ok()
}

/// Parse `gh api user/repos …` output (a raw GitHub REST repo array) into
/// the renderer's `GhRepo` shape: map each element via `map_gh_repo`, dedupe
/// by `nameWithOwner`, and sort newest-first. Returns an empty array on any
/// parse failure. Mirrors `oauth_list_repos`'s map/dedupe/sort so both
/// resolution paths hand the renderer an identical shape.
fn parse_gh_api_repos(stdout: &str) -> Value {
    let raw: Vec<Value> = serde_json::from_str(stdout).unwrap_or_default();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut repos: Vec<Value> = Vec::new();
    for r in &raw {
        let mapped = map_gh_repo(r);
        let key = mapped
            .get("nameWithOwner")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !key.is_empty() && seen.insert(key) {
            repos.push(mapped);
        }
    }
    repos.sort_by(|a, b| {
        let av = a.get("updatedAt").and_then(|x| x.as_str()).unwrap_or("");
        let bv = b.get("updatedAt").and_then(|x| x.as_str()).unwrap_or("");
        bv.cmp(av)
    });
    Value::Array(repos)
}

/// Map a GitHub `/repositories` element to the renderer's `GhRepo` shape.
fn map_gh_repo(r: &Value) -> Value {
    json!({
        "nameWithOwner": r.get("full_name").and_then(|v| v.as_str()).unwrap_or(""),
        "description":   r.get("description").cloned().unwrap_or(Value::Null),
        "url":           r.get("html_url").and_then(|v| v.as_str()).unwrap_or(""),
        "sshUrl":        r.get("ssh_url").and_then(|v| v.as_str()).unwrap_or(""),
        "isPrivate":     r.get("private").and_then(|v| v.as_bool()).unwrap_or(false),
        "updatedAt":     r.get("updated_at").and_then(|v| v.as_str()).unwrap_or(""),
    })
}

/// Installation ids the link can list repos for: every entry in
/// `installations[]`, falling back to the legacy single `installation_id`.
fn link_installation_ids(link: &Value) -> Vec<String> {
    let to_id = |v: &Value| -> Option<String> {
        v.as_i64()
            .map(|n| n.to_string())
            .or_else(|| v.as_str().map(String::from))
            .filter(|s| !s.is_empty() && s != "0")
    };
    let mut ids: Vec<String> = link
        .get("installations")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|i| i.get("installation_id").and_then(to_id))
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        if let Some(single) = link.get("installation_id").and_then(to_id) {
            ids.push(single);
        }
    }
    ids
}

/// List repos across ALL of the link's installations (personal account +
/// every org), mapped to the renderer's `GhRepo` shape, deduped by
/// nameWithOwner and sorted newest-first. Refreshes the token once on a
/// 401 from any installation.
async fn oauth_list_repos(events: &dyn EventSink) -> Value {
    // Freshen the installation list first. When the user authorizes the
    // Fleetify GitHub App on an organization separately (each org is its own
    // GitHub App installation), that org's repos only become listable once
    // the install shows up in the link's `installations[]`. Syncing here means
    // a newly-authorized org appears without the user having to reopen
    // Settings → Integrations. Best-effort: on any failure (no Fleetify
    // sign-in, transport, non-2xx) `list_installations` leaves the cached link
    // untouched and we fall through to whatever installations it already
    // carries.
    let _ = list_installations(events).await;

    let Some(link) = get_link().await else {
        return json!({ "ok": false, "code": "NOT_CONNECTED" });
    };
    let mut token = link
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let inst_ids = link_installation_ids(&link);
    if token.is_empty() || inst_ids.is_empty() {
        return json!({ "ok": false, "code": "NOT_CONNECTED" });
    }

    async fn fetch(token: &str, inst: &str) -> Result<reqwest::Response, reqwest::Error> {
        fleetify_core::tls::http_client()
            .get(format!(
                "https://api.github.com/user/installations/{inst}/repositories?per_page=100"
            ))
            .bearer_auth(token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header("User-Agent", "Fleetify")
            .send()
            .await
    }

    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut repos: Vec<Value> = Vec::new();
    let mut refreshed = false;

    for inst in &inst_ids {
        // Up to two attempts: original token, then one refresh-and-retry
        // if GitHub 401s mid-session (token rolled). A non-2xx or
        // transport error on a single installation is skipped, not fatal —
        // the other installations still contribute their repos.
        for attempt in 0..2u8 {
            let resp = match fetch(&token, inst).await {
                Ok(r) => r,
                Err(e) => {
                    tracing::debug!(target: LOG_TARGET, inst = %inst, error = %e, "oauth_list_repos: transport error, skipping installation");
                    break;
                }
            };
            if resp.status().as_u16() == 401 && !refreshed && attempt == 0 {
                let r = refresh_link(events).await;
                if r.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                    token = get_link()
                        .await
                        .and_then(|l| {
                            l.get("access_token")
                                .and_then(|v| v.as_str())
                                .map(String::from)
                        })
                        .unwrap_or_default();
                    refreshed = true;
                    continue; // retry this installation with the fresh token
                }
                return json!({ "ok": false, "code": "NOT_CONNECTED" });
            }
            if !resp.status().is_success() {
                tracing::debug!(target: LOG_TARGET, inst = %inst, status = resp.status().as_u16(), "oauth_list_repos: non-2xx, skipping installation");
                break;
            }
            let body: Value = resp.json().await.unwrap_or_else(|_| json!({}));
            if let Some(arr) = body.get("repositories").and_then(|v| v.as_array()) {
                for r in arr {
                    let mapped = map_gh_repo(r);
                    let key = mapped
                        .get("nameWithOwner")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if !key.is_empty() && seen.insert(key) {
                        repos.push(mapped);
                    }
                }
            }
            break; // installation done
        }
    }

    repos.sort_by(|a, b| {
        let av = a.get("updatedAt").and_then(|x| x.as_str()).unwrap_or("");
        let bv = b.get("updatedAt").and_then(|x| x.as_str()).unwrap_or("");
        bv.cmp(av)
    });
    json!({ "ok": true, "source": "oauth", "repos": Value::Array(repos) })
}

/// Pull the authoritative installation list from the Fleetify cloud
/// (`/link/installations?sync=1`), update the cached keychain link's
/// `installations` so `getLink` agrees, and return them. Best-effort:
/// on any failure (no sign-in, transport, non-2xx) returns whatever the
/// keychain link already carries.
pub async fn list_installations(events: &dyn EventSink) -> Value {
    let cached: Vec<Value> = get_link()
        .await
        .and_then(|l| l.get("installations").and_then(|v| v.as_array().cloned()))
        .unwrap_or_default();

    let bearer = auth::get_access_token(false)
        .await
        .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from));
    let Some(bearer) = bearer else {
        return json!({ "ok": true, "installations": Value::Array(cached) });
    };

    let url = format!(
        "{}/api/integrations/github/link/installations?sync=1",
        api_base()
    );
    let fresh = match fleetify_core::tls::http_client()
        .get(&url)
        .bearer_auth(&bearer)
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r
            .json::<Value>()
            .await
            .ok()
            .and_then(|b| b.get("installations").and_then(|v| v.as_array().cloned())),
        Ok(r) => {
            tracing::debug!(target: LOG_TARGET, status = r.status().as_u16(), "list_installations: non-2xx, using cached");
            None
        }
        Err(e) => {
            tracing::debug!(target: LOG_TARGET, error = %e, "list_installations: transport error, using cached");
            None
        }
    };
    let Some(fresh) = fresh else {
        return json!({ "ok": true, "installations": Value::Array(cached) });
    };

    // Keep the keychain link's installations in sync so getLink agrees,
    // and broadcast so any open tile re-renders.
    if let Some(mut link) = get_link().await {
        link["installations"] = Value::Array(fresh.clone());
        if write_link(&link).await.is_ok() {
            broadcast_link_changed(events, Some(&link));
        }
    }
    json!({ "ok": true, "installations": Value::Array(fresh) })
}

/// Resolve the user's repo list. gh-first (the `gh` binary also picks up
/// the OAuth token via `GH_TOKEN`), OAuth REST fallback when gh is absent
/// or unauthed, else `NOT_CONNECTED`.
pub async fn list_repos(events: &dyn EventSink) -> Value {
    let has_gh = crate::git::resolve_gh().is_some();
    let has_oauth = get_link().await.is_some();

    if has_gh {
        let (rc, out, _err) = crate::git::gh_repo_list().await;
        if rc == 0 {
            return json!({ "ok": true, "source": "gh", "repos": parse_gh_api_repos(&out) });
        }
        if has_oauth {
            return oauth_list_repos(events).await;
        }
        return json!({ "ok": false, "code": "NOT_CONNECTED" });
    }

    if has_oauth {
        return oauth_list_repos(events).await;
    }
    json!({ "ok": false, "code": "NOT_CONNECTED" })
}

// Tiny percent-encoder for the poll state param and the GitHub REST query
// values (github_pr). Keeps encodeURIComponent's safe set (A–Z, a–z, 0–9,
// `-._~`). Avoids pulling the full `urlencoding` crate.
pub(crate) fn urlencoding_minimal(s: &str) -> String {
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

#[cfg(test)]
mod tests {
    #[test]
    fn the_link_sent_to_the_renderer_carries_no_tokens() {
        let link = serde_json::json!({
            "access_token": "gho_x", "refresh_token": "ghr_y",
            "github_login": "octocat", "installation_id": 7
        });
        assert_eq!(
            super::public_link(&link),
            serde_json::json!({"github_login": "octocat", "installation_id": 7})
        );
    }

    use super::*;

    #[test]
    fn an_authorize_url_that_cant_be_opened_takes_the_clipboard_fallback() {
        // Refused before anything is launched: no browser starts here.
        for url in ["javascript:alert(1)", "https://x%22&calc.exe&%22y.com/", ""] {
            assert!(!browser_opened(url), "{url:?}");
        }
    }

    #[test]
    fn urlencoding_matches_js_encodeuricomponent() {
        assert_eq!(urlencoding_minimal("abc-_.~"), "abc-_.~");
        assert_eq!(urlencoding_minimal(" "), "%20");
        assert_eq!(urlencoding_minimal("/?&="), "%2F%3F%26%3D");
        // Lowercase letters preserved as-is — no double-encode.
        assert_eq!(urlencoding_minimal("foo"), "foo");
    }

    #[test]
    fn random_hex16_is_32_hex_chars() {
        let id = random_hex16();
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn parse_gh_api_repos_maps_rest_fields_and_keeps_org_repos() {
        // Raw GitHub REST `/user/repos` payload: one personal repo and one
        // ORG-owned repo. The org repo must survive the mapping — that's the
        // whole point of moving off `gh repo list` (which dropped org repos).
        // REST field names (`full_name`/`html_url`/`ssh_url`/`private`/
        // `updated_at`) must map to the renderer's `GhRepo` shape.
        let raw = r#"[
            {"full_name":"dorukozgen/personal","description":null,"html_url":"https://github.com/dorukozgen/personal","ssh_url":"git@github.com:dorukozgen/personal.git","private":false,"updated_at":"2024-01-01T00:00:00Z"},
            {"full_name":"fleetifydev/app","description":"org repo","html_url":"https://github.com/fleetifydev/app","ssh_url":"git@github.com:fleetifydev/app.git","private":true,"updated_at":"2026-01-01T00:00:00Z"}
        ]"#;
        let out = parse_gh_api_repos(raw);
        let arr = out.as_array().expect("array");
        assert_eq!(arr.len(), 2);
        // newest-first: the org repo (2026) sorts ahead of personal (2024).
        assert_eq!(arr[0]["nameWithOwner"], "fleetifydev/app");
        assert_eq!(arr[0]["isPrivate"], true);
        assert_eq!(arr[0]["url"], "https://github.com/fleetifydev/app");
        assert_eq!(arr[0]["sshUrl"], "git@github.com:fleetifydev/app.git");
        assert_eq!(arr[0]["description"], "org repo");
        assert_eq!(arr[1]["nameWithOwner"], "dorukozgen/personal");
        assert_eq!(arr[1]["description"], Value::Null);
    }

    #[test]
    fn parse_gh_api_repos_dedupes_by_name_with_owner() {
        // A repo reachable via two affiliations (owner + org_member) appears
        // once in the REST array per affiliation; dedupe keeps one row.
        let raw = r#"[
            {"full_name":"o/dup","html_url":"u","ssh_url":"s","private":false,"updated_at":"2025-01-01T00:00:00Z"},
            {"full_name":"o/dup","html_url":"u","ssh_url":"s","private":false,"updated_at":"2025-01-01T00:00:00Z"}
        ]"#;
        assert_eq!(parse_gh_api_repos(raw).as_array().unwrap().len(), 1);
    }

    #[test]
    fn parse_gh_api_repos_tolerates_garbage() {
        assert_eq!(parse_gh_api_repos("not json").as_array().unwrap().len(), 0);
    }

    #[test]
    fn link_installation_ids_lists_every_installation() {
        // The OAuth path enumerates one installation per authorized account —
        // personal + every org. All must be listed so each org's repos get
        // fetched; the legacy single `installation_id` is NOT appended when
        // `installations[]` is present.
        let link = json!({
            "installation_id": 111,
            "installations": [
                {"installation_id": 222, "account_login": "dorukozgen"},
                {"installation_id": 333, "account_login": "fleetifydev"}
            ]
        });
        assert_eq!(
            link_installation_ids(&link),
            vec!["222".to_string(), "333".to_string()]
        );
    }

    #[test]
    fn link_installation_ids_falls_back_to_legacy_single() {
        let link = json!({ "installation_id": 444 });
        assert_eq!(link_installation_ids(&link), vec!["444".to_string()]);
        // `0` means "installed nowhere" → no installations to list.
        assert!(link_installation_ids(&json!({ "installation_id": 0 })).is_empty());
    }
}
