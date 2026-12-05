//! The release UI: the built renderer files the shell embeds in the binary,
//! served by the backend on its own origin under a Content-Security-Policy
//! it computes itself.
//!
//! The shell hands [`crate::serve`] a [`UiAssets`] (`ServeOptions::ui`)
//! that answers exactly the embedded files (`shell::ui_files`). `http::app`
//! makes it the router's fallback:
//!
//! - `GET` or `HEAD` of `/` is index.html, and of any other embedded file's
//!   path that file. Anything else is an empty 404: no index.html in place
//!   of a missing file, under `/api/` or anywhere else. Other methods get
//!   405.
//! - Every answer carries the policy ([`content_security_policy`]),
//!   `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer`.
//!   The hashed files under `/assets/` may be cached for a year; everything
//!   else, index.html first, is revalidated.
//!
//! Browsers send what the policy blocks to [`CSP_REPORT_PATH`], which needs
//! no API token (`access::decide`), and each report becomes one warning on
//! the `fleetify.csp` target, at most 20 a minute (`crate::log_budget`).
//!
//! Tauri's own policy (`app.security.csp`) is off: it applies only to the
//! `tauri://` protocol, which the app doesn't load, and it would rewrite
//! index.html with per-request nonces and hashes the page doesn't need, as
//! it has no inline scripts.

use std::sync::Arc;

use axum::body::Bytes;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::log_budget::{monotonic_ms, LogBudget};
use crate::services::telemetry::posthog::DEFAULT_HOST;

/// One embedded UI file.
pub struct UiAsset {
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

/// The shell's lookup of an embedded file by request path.
type Lookup = dyn Fn(&str) -> Option<UiAsset> + Send + Sync;

/// The embedded UI files, behind the shell's lookup.
#[derive(Clone)]
pub struct UiAssets(Arc<Lookup>);

impl UiAssets {
    /// `get` answers a request path (see [`UiAssets::get`]).
    pub fn new(get: impl Fn(&str) -> Option<UiAsset> + Send + Sync + 'static) -> Self {
        Self(Arc::new(get))
    }

    /// The file a request path names: `/` means index.html. `None` when the
    /// path is not an embedded file.
    pub fn get(&self, request_path: &str) -> Option<UiAsset> {
        (self.0)(request_path)
    }
}

/// Where browsers send CSP violation reports (the policy's `report-uri`).
pub const CSP_REPORT_PATH: &str = "/api/csp-report";

/// The largest report body accepted; a larger one gets 413.
pub(crate) const CSP_REPORT_MAX_BYTES: usize = 16 * 1024;

/// How long the hashed files under `/assets/` may be cached: a year, and
/// they never change under their name.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
/// Everything else, index.html first, is revalidated.
const NO_CACHE: &str = "no-cache";

/// The origin product analytics sends to, for the policy's `connect-src`:
/// `scheme://host[:port]` of `raw`, the PostHog host the renderer was built
/// with. A missing, empty or unusable value (not an http or https URL) is
/// [`DEFAULT_HOST`], as it is for the renderer (`ui/src/lib/posthog.ts`).
pub fn posthog_origin(raw: Option<&str>) -> String {
    raw.and_then(|raw| url::Url::parse(raw).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_else(|| DEFAULT_HOST.to_string())
}

/// The Content-Security-Policy the UI files are served with, for the
/// backend bound to `port` and analytics sent to `posthog_origin`.
pub fn content_security_policy(port: u16, posthog_origin: &str) -> String {
    [
        "default-src 'self'".to_string(),
        // 'wasm-unsafe-eval': shiki compiles its Oniguruma WebAssembly. It
        // allows WebAssembly only, not eval.
        "script-src 'self' 'wasm-unsafe-eval'".to_string(),
        // 'unsafe-inline': React's style attributes, and the <style>
        // elements xterm and KaTeX add.
        "style-src 'self' 'unsafe-inline'".to_string(),
        "img-src 'self' data: https:".to_string(),
        "font-src 'self' data:".to_string(),
        // ipc: and http://ipc.localhost: Tauri's IPC. One blocked IPC fetch
        // moves the page to postMessage for the rest of its life. The
        // sockets go to the backend's own port.
        format!(
            "connect-src 'self' ipc: http://ipc.localhost ws://127.0.0.1:{port} {posthog_origin}"
        ),
        "media-src 'self' https:".to_string(),
        // The Preview pane frames local dev servers.
        "frame-src http://localhost:* http://127.0.0.1:* https://localhost:* https://127.0.0.1:*"
            .to_string(),
        "worker-src 'none'".to_string(),
        "object-src 'none'".to_string(),
        "base-uri 'none'".to_string(),
        "form-action 'none'".to_string(),
        "frame-ancestors 'none'".to_string(),
        format!("report-uri {CSP_REPORT_PATH}"),
    ]
    .join("; ")
}

/// The router's fallback when it serves the UI: the files, and the policy
/// header they go out with.
#[derive(Clone)]
pub(crate) struct UiFiles {
    assets: UiAssets,
    csp: HeaderValue,
}

impl UiFiles {
    /// The files in `assets`, under the policy for `port`, the port the
    /// backend bound.
    pub(crate) fn new(assets: UiAssets, port: u16) -> Self {
        // Read when the backend is compiled, because Vite bakes the same
        // variable into the renderer when it builds it: the release workflow
        // must set both builds' VITE_POSTHOG_HOST from the same repository
        // variable, or analytics is sent to an origin the policy blocks.
        let posthog = posthog_origin(option_env!("VITE_POSTHOG_HOST"));
        let csp = content_security_policy(port, &posthog);
        Self {
            assets,
            // A port and an ASCII origin (`Url::origin`) in a fixed string.
            csp: HeaderValue::try_from(csp).expect("the policy is a valid header value"),
        }
    }

    /// The answer to `method` on `path`, the request's path.
    pub(crate) fn respond(&self, method: &Method, path: &str) -> Response {
        let mut response = if method != Method::GET && method != Method::HEAD {
            (
                StatusCode::METHOD_NOT_ALLOWED,
                [(header::ALLOW, HeaderValue::from_static("GET, HEAD"))],
            )
                .into_response()
        } else {
            match self.assets.get(path) {
                Some(asset) => {
                    let content_type = HeaderValue::try_from(asset.mime_type)
                        .unwrap_or(HeaderValue::from_static("application/octet-stream"));
                    let cache = if path.starts_with("/assets/") {
                        IMMUTABLE
                    } else {
                        NO_CACHE
                    };
                    (
                        [
                            (header::CONTENT_TYPE, content_type),
                            (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
                        ],
                        asset.bytes,
                    )
                        .into_response()
                }
                // Empty: no index.html in place of a missing file.
                None => StatusCode::NOT_FOUND.into_response(),
            }
        };
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_SECURITY_POLICY, self.csp.clone());
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
        headers
            .entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static(NO_CACHE));
        response
    }
}

/// `POST` [`CSP_REPORT_PATH`]: a browser's report of something the policy
/// blocked. It is logged by [`log_violation`] within `log`, the route's
/// budget, and answered 204 whatever the body holds; the route refuses a
/// body over [`CSP_REPORT_MAX_BYTES`] with 413 before this runs.
pub(crate) async fn csp_report(log: Arc<LogBudget>, body: Bytes) -> StatusCode {
    log_violation(&log, monotonic_ms(), &body);
    StatusCode::NO_CONTENT
}

/// A report's log line, within `budget` at `now_ms` ([`LogBudget`]): the
/// directive and what was blocked ([`violation`]). Once the budget's window
/// ends, one line says how many reports it held back.
fn log_violation(budget: &LogBudget, now_ms: u64, body: &[u8]) {
    let admission = budget.admit(now_ms);
    if admission.suppressed > 0 {
        tracing::warn!(
            target: "fleetify.csp",
            "{} more content security policy violations suppressed",
            admission.suppressed
        );
    }
    if admission.log {
        let (directive, blocked) = violation(body);
        tracing::warn!(
            target: "fleetify.csp",
            directive = directive.as_str(),
            blocked = blocked.as_str(),
            "content security policy violation"
        );
    }
}

/// The directive a report (`{"csp-report": {…}}`, what `report-uri` sends)
/// says was violated, and what was blocked, reduced by [`blocked_source`].
/// What the body doesn't say is `"unknown"`.
fn violation(body: &[u8]) -> (String, String) {
    let report: Option<serde_json::Value> = serde_json::from_slice(body).ok();
    let report = report.as_ref().and_then(|report| report.get("csp-report"));
    let field = |name: &str| report.and_then(|report| report.get(name)?.as_str());
    let directive = field("effective-directive")
        .or_else(|| field("violated-directive"))
        .and_then(directive_name)
        .unwrap_or("unknown");
    let blocked = field("blocked-uri").map_or_else(|| "unknown".to_string(), blocked_source);
    (directive.to_string(), blocked)
}

/// A directive's name, the first word of `raw`, when it looks like one:
/// lowercase letters and dashes.
fn directive_name(raw: &str) -> Option<&str> {
    let name = raw.split_whitespace().next()?;
    let looks_like_one =
        name.len() <= 40 && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    looks_like_one.then_some(name)
}

/// The longest host a logged `blocked-uri` keeps: a DNS name's limit.
const MAX_BLOCKED_HOST_BYTES: usize = 253;
/// The longest scheme or keyword a logged `blocked-uri` keeps.
const MAX_BLOCKED_WORD_BYTES: usize = 40;

/// A report's `blocked-uri` without its path or query: `scheme://host[:port]`
/// for a URL, the scheme alone for one without a host (`data`, `blob`), and
/// a keyword (`inline`, `eval`, …) as it is. A host over
/// [`MAX_BLOCKED_HOST_BYTES`], a scheme or keyword over
/// [`MAX_BLOCKED_WORD_BYTES`] and anything else is `"unknown"`.
fn blocked_source(raw: &str) -> String {
    if let Ok(url) = url::Url::parse(raw) {
        if url.scheme().len() > MAX_BLOCKED_WORD_BYTES {
            return "unknown".to_string();
        }
        return match url.host_str().filter(|host| !host.is_empty()) {
            Some(host) if host.len() > MAX_BLOCKED_HOST_BYTES => "unknown".to_string(),
            Some(host) => match url.port() {
                Some(port) => format!("{}://{host}:{port}", url.scheme()),
                None => format!("{}://{host}", url.scheme()),
            },
            None => url.scheme().to_string(),
        };
    }
    let keyword = !raw.is_empty()
        && raw.len() <= MAX_BLOCKED_WORD_BYTES
        && raw.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    if keyword {
        raw.to_string()
    } else {
        "unknown".to_string()
    }
}

#[cfg(test)]
mod tests;
