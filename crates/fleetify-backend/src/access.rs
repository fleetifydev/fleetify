//! Who the embedded backend answers.
//!
//! The backend listens on `127.0.0.1:<port>` for the app alone: its window,
//! the shell and the agents' helper processes. [`guard`] is the router's
//! outermost layer (`http::app`), so its checks hold for every path: the
//! API, `/healthz`, the UI files and the 404s. [`decide`] has the rules:
//!
//! - A request has to be addressed to the backend's own host,
//!   `127.0.0.1:<port>` or `localhost:<port>`.
//! - A request that carries an `Origin` header has to come from one of the
//!   app's own origins ([`app_origins`]), in every build and mode: a web page
//!   in a browser can't call the backend, sockets included. Scripts send no
//!   `Origin`. The internal routes are exempt: their handlers check the
//!   internal secret, and an agent CLI's HTTP client may send an `Origin`.
//! - An API request also needs this run's [`ApiToken`]. The shell makes it
//!   at startup, passes it to [`crate::serve`] and gives it to the renderer
//!   over IPC (`backend_api_token`). It travels in the `X-Fleetify-Token`
//!   header. A WebSocket upgrade or the status stream, whose URLs the
//!   renderer can't give a header, may carry it in the `api_token` query
//!   parameter instead.
//!
//! Anything else gets a plain-text 403. Each refusal is logged on the
//! `fleetify.access` target with its path cut short, at most 20 lines a
//! minute (`crate::log_budget`).

use std::borrow::Cow;
use std::fmt;
use std::fmt::Write as _;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use rand::RngCore;

use crate::log_budget::{monotonic_ms, LogBudget};

/// The request header that carries the per-run token.
pub const API_TOKEN_HEADER: &str = "x-fleetify-token";
/// The query parameter that carries it on URLs that can't set a header
/// (WebSocket and EventSource).
pub const API_TOKEN_QUERY: &str = "api_token";

/// The system browser's redirect at the end of an MCP server's OAuth flow.
/// It can't carry the token; the flow's `state` guards it.
const MCP_AUTH_CALLBACK_PATH: &str = "/api/mcp/auth/callback";
/// The status stream (an `EventSource`).
const STATUS_STREAM_PATH: &str = "/events/status";

/// This run's API token. Its `Debug` never shows the value.
#[derive(Clone)]
pub struct ApiToken(Arc<str>);

impl ApiToken {
    /// 32 random bytes, as 64 lowercase hex characters.
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut bytes);
        let mut hex = String::with_capacity(64);
        for b in bytes {
            let _ = write!(hex, "{b:02x}");
        }
        Self(Arc::from(hex))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `candidate` is this token, compared in constant time.
    pub fn matches(&self, candidate: &str) -> bool {
        constant_time_eq(self.0.as_bytes(), candidate.as_bytes())
    }
}

impl fmt::Debug for ApiToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiToken(..)")
    }
}

/// What [`guard`] checks requests against.
#[derive(Clone)]
pub struct AccessPolicy {
    /// The port the backend bound.
    pub port: u16,
    /// The app's own origins, lowercase ([`app_origins`]): a request whose
    /// `Origin` header is another one is refused.
    pub origins: Arc<[String]>,
    /// This run's token.
    pub token: ApiToken,
    /// Whether API requests need the token; see [`token_required`].
    pub token_required: bool,
    /// The budget for the refusals' log lines, which every clone [`guard`]
    /// gets shares.
    pub(crate) refusal_log: Arc<LogBudget>,
}

/// Whether API requests need the token: always in a release build
/// (`release`), and in a debug build unless it runs with `FLEETIFY_NOAUTH=1`
/// (`no_auth`). `force` (`FLEETIFY_REQUIRE_API_TOKEN=1`, which only a debug
/// build reads) asks for it even then.
pub fn token_required(release: bool, no_auth: bool, force: bool) -> bool {
    release || !no_auth || force
}

/// The origins the app's own UI sends requests from: the backend's
/// (`http://127.0.0.1:<port>` and `http://localhost:<port>`, the addresses
/// [`host_allowed`] answers), and `extra`, the origins the shell loads the
/// UI from besides the backend: in a debug build, the dev server's. Each is
/// lowercased, without a trailing `/`. Tauri's own origins
/// (`tauri://localhost`, `http(s)://tauri.localhost`) aren't among them: no
/// window loads the app from them. The main window goes from its startup
/// page, which calls nothing, to the backend's or the dev server's origin.
pub fn app_origins(port: u16, extra: &[String]) -> Arc<[String]> {
    let own = [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ];
    let extra = extra
        .iter()
        .map(|origin| canonical_origin(origin.trim().trim_end_matches('/')))
        .filter(|origin| !origin.is_empty());
    own.into_iter().chain(extra).collect()
}

/// `origin` lowercased and without its scheme's default port, as a browser
/// serializes the `Origin` it sends (`http://localhost:80` is sent as
/// `http://localhost`).
fn canonical_origin(origin: &str) -> String {
    let origin = origin.to_ascii_lowercase();
    for (scheme, port) in [("http://", ":80"), ("https://", ":443")] {
        if origin.starts_with(scheme) {
            if let Some(bare) = origin.strip_suffix(port) {
                return bare.to_string();
            }
        }
    }
    origin
}

/// What [`decide`] needs to know about a request.
pub struct RequestFacts<'a> {
    pub method: &'a Method,
    /// The URI's path, without the query.
    pub path: &'a str,
    /// The `Host` header, or the URI's authority when there is none.
    pub host: Option<&'a str>,
    /// The `X-Fleetify-Token` header.
    pub header_token: Option<&'a str>,
    /// The `api_token` query parameter, percent-decoded.
    pub query_token: Option<&'a str>,
    /// Whether the request asks to upgrade to a WebSocket.
    pub websocket_upgrade: bool,
    /// The `Origin` header, when the request has one. A request with two,
    /// or with one that isn't text, has `Some("")`, which no origin matches.
    pub origin: Option<&'a str>,
}

/// What [`decide`] answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Refused, with the reason the log line gives: `"host"`, `"origin"` or
    /// `"token"`.
    Forbidden(&'static str),
}

/// Whether the backend answers a request. The rules, in order:
///
/// 1. A request addressed to another host is refused (`"host"`).
/// 2. A request with an `Origin` header that isn't one of the app's own
///    ([`AccessPolicy::origins`]) is refused (`"origin"`), whether or not
///    the token is required, except under `/api/internal/`. Those handlers
///    check the internal secret, a custom header (`X-Fleet-Internal`, or a
///    Bearer token for the permission server) that a page can't send
///    cross-origin without a CORS preflight, which the backend never grants.
///    An agent CLI's HTTP client may send an `Origin` of its own.
/// 3. Without the token requirement, everything else is allowed.
/// 4. These need no token:
///    - `GET`/`HEAD /healthz`;
///    - `GET`/`HEAD` of any path outside `/api/`, `/ws/` and `/events/` (the
///      UI);
///    - any method under `/api/internal/` (the handlers check the internal
///      secret);
///    - `GET /api/mcp/auth/callback`;
///    - `POST /api/csp-report` ([`crate::ui::CSP_REPORT_PATH`]): the browser
///      sends CSP violation reports itself, without the token.
/// 5. The token in the header is allowed.
/// 6. The token in the query is allowed on a WebSocket upgrade under `/ws/`
///    and on `GET /events/status`.
/// 7. Everything else is refused (`"token"`).
///
/// Every token comparison goes through [`ApiToken::matches`].
pub fn decide(facts: &RequestFacts<'_>, policy: &AccessPolicy) -> Verdict {
    if !host_allowed(facts.host, policy.port) {
        return Verdict::Forbidden("host");
    }
    if !is_internal(facts.path)
        && facts
            .origin
            .is_some_and(|origin| !origin_allowed(origin, &policy.origins))
    {
        return Verdict::Forbidden("origin");
    }
    if !policy.token_required || needs_no_token(facts) {
        return Verdict::Allow;
    }
    if facts
        .header_token
        .is_some_and(|token| policy.token.matches(token))
    {
        return Verdict::Allow;
    }
    if query_token_counts(facts)
        && facts
            .query_token
            .is_some_and(|token| policy.token.matches(token))
    {
        return Verdict::Allow;
    }
    Verdict::Forbidden("token")
}

/// Rule 2 of [`decide`]: whether `origin` is one of the app's own, in any
/// letter case.
fn origin_allowed(origin: &str, origins: &[String]) -> bool {
    origins.iter().any(|own| own.eq_ignore_ascii_case(origin))
}

/// The internal routes, whose handlers check the internal secret: rules 2
/// and 4 of [`decide`].
fn is_internal(path: &str) -> bool {
    path.starts_with("/api/internal/")
}

/// Rule 4 of [`decide`].
fn needs_no_token(facts: &RequestFacts<'_>) -> bool {
    let (method, path) = (facts.method, facts.path);
    let read = *method == Method::GET || *method == Method::HEAD;
    let api = ["/api/", "/ws/", "/events/"]
        .iter()
        .any(|prefix| path.starts_with(prefix));
    (read && (path == crate::HEALTH_PATH || !api))
        || is_internal(path)
        || (*method == Method::GET && path == MCP_AUTH_CALLBACK_PATH)
        || (*method == Method::POST && path == crate::ui::CSP_REPORT_PATH)
}

/// Rule 6 of [`decide`]: where the query token counts.
fn query_token_counts(facts: &RequestFacts<'_>) -> bool {
    *facts.method == Method::GET
        && ((facts.websocket_upgrade && facts.path.starts_with("/ws/"))
            || facts.path == STATUS_STREAM_PATH)
}

/// Whether `host`, a request's `Host` (or its URI authority), is the
/// backend's own address: `127.0.0.1:<port>` or `localhost:<port>`, in any
/// letter case. Another port, no port, another name or no host is refused.
pub fn host_allowed(host: Option<&str>, port: u16) -> bool {
    host.is_some_and(|host| {
        ["127.0.0.1", "localhost"]
            .iter()
            .any(|name| host.eq_ignore_ascii_case(&format!("{name}:{port}")))
    })
}

/// Constant-time byte-slice equality. Tiny implementation — fine for short
/// secrets like the API token and the internal secret, 64 hex characters
/// each.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// The router's outermost layer: what [`decide`] refuses gets a plain-text
/// 403, and the rest goes on to the router.
pub async fn guard(State(policy): State<AccessPolicy>, req: Request, next: Next) -> Response {
    let verdict = {
        let query_token = single_query_param(req.uri().query(), API_TOKEN_QUERY);
        let facts = RequestFacts {
            method: req.method(),
            path: req.uri().path(),
            host: request_host(&req),
            header_token: single_header(req.headers(), API_TOKEN_HEADER),
            query_token: query_token.as_deref(),
            websocket_upgrade: is_websocket_upgrade(req.headers()),
            origin: origin_header(req.headers()),
        };
        decide(&facts, &policy)
    };
    match verdict {
        Verdict::Allow => next.run(req).await,
        Verdict::Forbidden(reason) => refuse(reason, &req, &policy.refusal_log),
    }
}

/// The host a request is addressed to: its `Host` header, or the URI's
/// authority when it has no `Host` header. A request with two `Host`
/// headers has none.
fn request_host(req: &Request) -> Option<&str> {
    let mut hosts = req.headers().get_all(header::HOST).iter();
    match (hosts.next(), hosts.next()) {
        (Some(host), None) => host.to_str().ok(),
        (None, _) => req.uri().authority().map(|authority| authority.as_str()),
        (Some(_), Some(_)) => None,
    }
}

/// The value of a header the request has exactly once; twice counts as
/// none.
fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().ok(),
        _ => None,
    }
}

/// The `Origin` header ([`RequestFacts::origin`]): `None` without one, its
/// value with one, and `Some("")` with two or with one that isn't text.
fn origin_header(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::ORIGIN).iter();
    match (values.next(), values.next()) {
        (None, _) => None,
        (Some(value), None) => Some(value.to_str().unwrap_or("")),
        (Some(_), Some(_)) => Some(""),
    }
}

/// The percent-decoded value of a query parameter the request has exactly
/// once; twice counts as none.
fn single_query_param<'a>(query: Option<&'a str>, name: &str) -> Option<Cow<'a, str>> {
    let mut values = url::form_urlencoded::parse(query?.as_bytes())
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value);
    match (values.next(), values.next()) {
        (Some(value), None) => Some(value),
        _ => None,
    }
}

/// Whether a request asks to upgrade to a WebSocket: `Upgrade: websocket`,
/// with `upgrade` among its `Connection` options, in any letter case.
fn is_websocket_upgrade(headers: &HeaderMap) -> bool {
    let upgrade = headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("websocket"));
    let connection = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|option| option.trim().eq_ignore_ascii_case("upgrade"));
    upgrade && connection
}

/// The 403, logged by [`log_refusal`].
fn refuse(reason: &'static str, req: &Request, log: &LogBudget) -> Response {
    log_refusal(log, monotonic_ms(), reason, req.method(), req.uri().path());
    (StatusCode::FORBIDDEN, "forbidden").into_response()
}

/// A refusal's log line, within `budget` at `now_ms` ([`LogBudget`]). It has
/// the path without its query string, which can carry a token, cut to
/// [`LOGGED_PATH_MAX_BYTES`], and the path's full length in `path_len`.
/// Once the budget's window ends, one line says how many refusals it held
/// back.
fn log_refusal(budget: &LogBudget, now_ms: u64, reason: &'static str, method: &Method, path: &str) {
    let admission = budget.admit(now_ms);
    if admission.suppressed > 0 {
        tracing::warn!(
            target: "fleetify.access",
            "{} more refusals suppressed",
            admission.suppressed
        );
    }
    if admission.log {
        tracing::warn!(
            target: "fleetify.access",
            reason,
            method = %method,
            path = cut_at_char_boundary(path, LOGGED_PATH_MAX_BYTES),
            path_len = path.len(),
            "request refused"
        );
    }
}

/// How much of a refused request's path its log line keeps, in bytes.
const LOGGED_PATH_MAX_BYTES: usize = 200;

/// `text` cut to at most `max` bytes, at a char boundary.
fn cut_at_char_boundary(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests;
