//! Settings → Account → Devices: this install reporting itself to the
//! account (`PUT /api/devices/current`), and the REST calls behind the
//! Devices card. The shell makes them because it holds the tokens; none
//! crosses IPC.
//!
//! The report runs whether or not dashboard sync is on: it is how the
//! owner sees this install among their sign-ins and can sign it out from
//! elsewhere. It sends the install's random device id, OS, app version and
//! the SHA-256 of its refresh token (the value the server already stores
//! for it, not the token), never the hostname.

use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::shell::auth;

const LOG_TARGET: &str = "fleetify.account";

/// How often a running app reports itself, besides at start, after a
/// sign-in and after each token refresh.
const REPORT_INTERVAL: Duration = Duration::from_secs(15 * 60);

fn api_base() -> String {
    auth::issuer()
}

/// The OS as the cloud tags it, the same tags dashboard sync uses.
fn platform_tag() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

/// SHA-256 of the token, base64url without padding: how the auth server
/// stores refresh tokens, so it can tell which one this install holds.
fn token_hash(token: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes()))
}

async fn bearer() -> Option<String> {
    auth::get_access_token(false)
        .await
        .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from))
}

fn http() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| {
        fleetify_core::tls::http_client_builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| fleetify_core::tls::http_client())
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReportOutcome {
    Ok,
    /// The owner signed this install out from another device.
    SignedOut,
    /// Not reported (offline, server error, no sign-in): changes nothing.
    Failed,
}

/// Report this install. `fresh_sign_in` only right after an interactive
/// sign-in: the cloud then restarts the install's sign-in time and may
/// mail the owner about a new device.
pub async fn report(fresh_sign_in: bool) -> ReportOutcome {
    if auth::is_no_auth() {
        return ReportOutcome::Ok;
    }
    let (Some(bearer), Some(refresh)) = (bearer().await, auth::current_refresh_token()) else {
        return ReportOutcome::Failed;
    };
    let device = fleetify_backend::services::telemetry::get_or_create();
    let body = json!({
        "deviceId": device.device_id,
        "platform": platform_tag(),
        "appVersion": env!("CARGO_PKG_VERSION"),
        "refreshTokenHash": token_hash(&refresh),
        "freshSignIn": fresh_sign_in,
    });
    let res = http()
        .put(format!("{}/api/devices/current", api_base()))
        .bearer_auth(&bearer)
        .json(&body)
        .send()
        .await;
    match res {
        Ok(r) if r.status().is_success() => ReportOutcome::Ok,
        Ok(r) if r.status() == reqwest::StatusCode::UNAUTHORIZED => {
            let signed_out = r
                .json::<Value>()
                .await
                .ok()
                .and_then(|b| {
                    b.get("error")
                        .and_then(|e| e.as_str())
                        .map(|e| e == "signed_out")
                })
                .unwrap_or(false);
            if signed_out {
                ReportOutcome::SignedOut
            } else {
                ReportOutcome::Failed
            }
        }
        Ok(r) => {
            tracing::debug!(target: LOG_TARGET, status = r.status().as_u16(), "device report not accepted");
            ReportOutcome::Failed
        }
        Err(e) => {
            tracing::debug!(target: LOG_TARGET, error = %e, "device report not sent");
            ReportOutcome::Failed
        }
    }
}

/// Report in the background; a `SignedOut` answer takes the app to its
/// sign-in screen when the cloud also refuses a refresh. A failed report
/// changes nothing.
pub fn spawn_report(fresh_sign_in: bool) {
    tauri::async_runtime::spawn(async move {
        if report(fresh_sign_in).await == ReportOutcome::SignedOut {
            auth::handle_remote_sign_out().await;
        }
    });
}

/// The cloud closed the telemetry socket with 4401: the owner signed this
/// install out elsewhere. Report first, with the bearer the app still
/// holds: the cloud answers `signed_out` and deletes the refresh token this
/// install reports holding, so the refresh that follows fails and the app
/// goes to its sign-in screen. Refreshing first could quietly succeed on a
/// token the sign-out missed.
pub async fn on_remote_sign_out() {
    let _ = report(false).await;
    auth::handle_remote_sign_out().await;
}

/// Long-running: report at start, then every 15 minutes. Spawned at
/// startup unless sign-in is off (no-auth).
pub async fn run_report_loop() {
    loop {
        if report(false).await == ReportOutcome::SignedOut {
            auth::handle_remote_sign_out().await;
        }
        tokio::time::sleep(REPORT_INTERVAL).await;
    }
}

// ── The Devices card's calls ──────────────────────────────────────

async fn call(method: reqwest::Method, path: &str, body: Option<Value>) -> Value {
    let Some(bearer) = bearer().await else {
        return json!({ "ok": false, "error": "not_signed_in" });
    };
    let mut req = http()
        .request(method, format!("{}/api{path}", api_base()))
        .bearer_auth(&bearer);
    if let Some(body) = body {
        req = req.json(&body);
    }
    match req.send().await {
        Ok(r) if r.status().is_success() => {
            let data = r.json::<Value>().await.unwrap_or(Value::Null);
            json!({ "ok": true, "data": data })
        }
        Ok(r) => json!({ "ok": false, "error": format!("http_{}", r.status().as_u16()) }),
        Err(_) => json!({ "ok": false, "error": "network" }),
    }
}

/// Everything signed in to the account, with this install's device id so
/// the card can mark "This device".
pub async fn list() -> Value {
    let mut out = call(reqwest::Method::GET, "/devices", None).await;
    if out.get("ok").and_then(Value::as_bool) == Some(true) {
        out["currentDeviceId"] =
            json!(fleetify_backend::services::telemetry::get_or_create().device_id);
    }
    out
}

pub async fn rename(id: &str, name: &str) -> Value {
    call(
        reqwest::Method::PATCH,
        &format!("/devices/{id}"),
        Some(json!({ "name": name })),
    )
    .await
}

pub async fn hide(id: &str) -> Value {
    call(reqwest::Method::DELETE, &format!("/devices/{id}"), None).await
}

pub async fn sign_out_device(id: &str) -> Value {
    call(
        reqwest::Method::POST,
        &format!("/devices/{id}/sign-out"),
        None,
    )
    .await
}

pub async fn sign_out_browser(id: &str) -> Value {
    call(
        reqwest::Method::POST,
        &format!("/devices/sessions/{id}/sign-out"),
        None,
    )
    .await
}

/// Sign out everywhere, this install included: on success the app signs
/// itself out too.
pub async fn sign_out_all() -> Value {
    let out = call(reqwest::Method::POST, "/devices/sign-out-all", None).await;
    if out.get("ok").and_then(Value::as_bool) == Some(true) {
        auth::sign_out().await;
    }
    out
}
