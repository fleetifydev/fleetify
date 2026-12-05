use std::collections::{BTreeMap, BTreeSet, HashMap};

use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::http::{header, Request};
use axum::routing::post;
use axum::Router;
use tower::ServiceExt;

use super::*;
use crate::test_support::LogCapture;

/// The default PostHog origin: PostHog Cloud's EU region.
const EU: &str = "https://eu.i.posthog.com";

/// A policy as directive → sources. A directive named twice fails.
fn directives(policy: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut map = BTreeMap::new();
    for directive in policy.split(';').map(str::trim).filter(|d| !d.is_empty()) {
        let mut words = directive.split_whitespace();
        let name = words.next().unwrap_or_default().to_string();
        let sources = words.map(str::to_string).collect::<BTreeSet<_>>();
        assert!(
            map.insert(name.clone(), sources).is_none(),
            "{name} is named twice: {policy}"
        );
    }
    map
}

fn table(rows: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
    rows.iter()
        .map(|(name, sources)| {
            let sources = sources.iter().map(|s| s.to_string()).collect();
            (name.to_string(), sources)
        })
        .collect()
}

#[test]
fn the_policy_has_exactly_the_directives_the_app_needs() {
    let policy = content_security_policy(8765, EU);
    let want = table(&[
        ("default-src", &["'self'"]),
        ("script-src", &["'self'", "'wasm-unsafe-eval'"]),
        ("style-src", &["'self'", "'unsafe-inline'"]),
        ("img-src", &["'self'", "data:", "https:"]),
        ("font-src", &["'self'", "data:"]),
        (
            "connect-src",
            &[
                "'self'",
                "ipc:",
                "http://ipc.localhost",
                "ws://127.0.0.1:8765",
                "https://eu.i.posthog.com",
            ],
        ),
        ("media-src", &["'self'", "https:"]),
        (
            "frame-src",
            &[
                "http://localhost:*",
                "http://127.0.0.1:*",
                "https://localhost:*",
                "https://127.0.0.1:*",
            ],
        ),
        ("worker-src", &["'none'"]),
        ("object-src", &["'none'"]),
        ("base-uri", &["'none'"]),
        ("form-action", &["'none'"]),
        ("frame-ancestors", &["'none'"]),
        ("report-uri", &["/api/csp-report"]),
    ]);
    assert_eq!(directives(&policy), want, "{policy}");
}

#[test]
fn the_policy_allows_neither_eval_nor_inline_scripts() {
    let policy = directives(&content_security_policy(8765, EU));
    // A whole source token: 'wasm-unsafe-eval' (shiki's WASM) only lets
    // the page compile WebAssembly, and it is required.
    for (name, sources) in &policy {
        assert!(
            !sources.contains("'unsafe-eval'"),
            "{name} allows 'unsafe-eval'"
        );
    }
    let script = policy.get("script-src").expect("a script-src");
    assert!(!script.contains("'unsafe-inline'"), "{script:?}");
    let connect = policy.get("connect-src").expect("a connect-src");
    assert!(connect.contains("ws://127.0.0.1:8765"), "{connect:?}");
    assert!(connect.contains(EU), "{connect:?}");
}

#[test]
fn the_sockets_follow_the_bound_port_and_analytics_its_origin() {
    let policy = directives(&content_security_policy(8899, "https://x.example:8443"));
    let connect = policy.get("connect-src").expect("a connect-src");
    assert!(connect.contains("ws://127.0.0.1:8899"), "{connect:?}");
    assert!(!connect.contains("ws://127.0.0.1:8765"), "{connect:?}");
    assert!(connect.contains("https://x.example:8443"), "{connect:?}");
    assert!(!connect.contains(EU), "{connect:?}");
}

#[test]
fn the_posthog_origin_is_scheme_host_and_port_or_else_the_default() {
    assert_eq!(posthog_origin(None), EU);
    assert_eq!(posthog_origin(Some("https://eu.i.posthog.com/")), EU);
    assert_eq!(
        posthog_origin(Some("https://x.example:8443/p")),
        "https://x.example:8443"
    );
    assert_eq!(posthog_origin(Some("not a url")), EU);
    // Unset at build time looks the same as empty to Vite.
    assert_eq!(posthog_origin(Some("")), EU);
    // A scheme posthog-js can't send to.
    assert_eq!(posthog_origin(Some("ftp://x.example/")), EU);
    // The default port is left out, as a browser's origin leaves it.
    assert_eq!(
        posthog_origin(Some("https://x.example:443/batch?k=v")),
        "https://x.example"
    );
}

#[test]
fn a_blocked_url_is_reduced_to_its_origin_and_a_keyword_kept() {
    assert_eq!(
        blocked_source("https://evil.example/x.js?token=abc"),
        "https://evil.example"
    );
    assert_eq!(
        blocked_source("http://127.0.0.1:5173/src/main.tsx"),
        "http://127.0.0.1:5173"
    );
    assert_eq!(
        blocked_source("wss://evil.example:9000/socket"),
        "wss://evil.example:9000"
    );
    for keyword in ["inline", "eval", "data", "blob", "wasm-eval"] {
        assert_eq!(blocked_source(keyword), keyword);
    }
    // A URL without a host is its scheme.
    assert_eq!(blocked_source("data:image/png;base64,AAAA"), "data");
    assert_eq!(blocked_source("blob:http://127.0.0.1:8765/1234"), "blob");
    // Anything else says nothing.
    assert_eq!(blocked_source(""), "unknown");
    assert_eq!(blocked_source("not a url, nor a keyword"), "unknown");
}

#[test]
fn a_blocked_host_over_253_bytes_or_a_long_scheme_is_unknown() {
    // Four 61-byte labels with their dots, then `example`; the first
    // label grows to make the host 253 and 254 bytes long.
    let labels = format!("{}example", format!("{}.", "a".repeat(60)).repeat(4));
    let (at_limit, over) = (format!("ab{labels}"), format!("abc{labels}"));
    assert_eq!((at_limit.len(), over.len()), (253, 254));

    assert_eq!(
        blocked_source(&format!("https://{at_limit}/x.js")),
        format!("https://{at_limit}")
    );
    assert_eq!(blocked_source(&format!("https://{over}/x.js")), "unknown");
    assert_eq!(blocked_source(&format!("https://{over}:9000/")), "unknown");
    // A host the URL parser doesn't check, of a scheme it doesn't know.
    let opaque = "a".repeat(300);
    assert_eq!(blocked_source(&format!("custom://{opaque}/")), "unknown");
    // A scheme without a host is kept only as short as a keyword.
    assert_eq!(
        blocked_source(&format!("{}:x", "a".repeat(40))),
        "a".repeat(40)
    );
    assert_eq!(blocked_source(&format!("{}:x", "a".repeat(41))), "unknown");
    assert_eq!(
        blocked_source(&format!("{}://h.example/", "a".repeat(41))),
        "unknown"
    );
}

#[test]
fn a_report_names_its_directive_and_what_was_blocked() {
    let report = br#"{"csp-report":{
            "document-uri":"http://127.0.0.1:8765/",
            "effective-directive":"script-src-elem",
            "violated-directive":"script-src 'self' 'wasm-unsafe-eval'",
            "blocked-uri":"https://evil.example/x.js?token=abc"}}"#;
    assert_eq!(
        violation(report),
        ("script-src-elem".into(), "https://evil.example".into())
    );
    // Without effective-directive: the name violated-directive starts with.
    let report = br#"{"csp-report":{
            "violated-directive":"style-src 'self' 'unsafe-inline'",
            "blocked-uri":"inline"}}"#;
    assert_eq!(violation(report), ("style-src".into(), "inline".into()));
    // Whatever else a body holds.
    for body in [&b""[..], b"not json", b"[]", b"{}", br#"{"csp-report":7}"#] {
        assert_eq!(
            violation(body),
            ("unknown".into(), "unknown".into()),
            "{}",
            String::from_utf8_lossy(body)
        );
    }
    // A directive name is lowercase letters and dashes.
    let report = br#"{"csp-report":{"effective-directive":"X\nforged line","blocked-uri":"eval"}}"#;
    assert_eq!(violation(report), ("unknown".into(), "eval".into()));
}

/// The report route as `http::app` mounts it, with a budget of its own.
fn report_route() -> Router {
    let log = Arc::new(LogBudget::default());
    Router::new().route(
        CSP_REPORT_PATH,
        post(move |body: Bytes| csp_report(Arc::clone(&log), body))
            .layer(DefaultBodyLimit::max(CSP_REPORT_MAX_BYTES)),
    )
}

fn report(body: impl Into<Body>) -> Request<Body> {
    Request::post(CSP_REPORT_PATH)
        .header(header::CONTENT_TYPE, "application/csp-report")
        .body(body.into())
        .unwrap()
}

#[tokio::test]
async fn a_report_is_logged_with_the_directive_and_origin_and_answered_204() {
    let logs = LogCapture::start();
    let body = r#"{"csp-report":{"document-uri":"http://127.0.0.1:8765/","effective-directive":"connect-src","blocked-uri":"https://evil.example/collect?token=SECRET"}}"#;
    let resp = report_route().oneshot(report(body)).await.unwrap();
    let text = logs.text();

    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert!(text.contains("WARN fleetify.csp:"), "{text}");
    assert!(text.contains(r#"directive="connect-src""#), "{text}");
    assert!(text.contains(r#"blocked="https://evil.example""#), "{text}");
    assert!(!text.contains("SECRET"), "the query was logged: {text}");
    assert!(!text.contains("/collect"), "the path was logged: {text}");
}

#[tokio::test]
async fn a_report_body_over_16_kib_gets_413() {
    // The report at the limit is logged. Without a subscriber of its
    // own, this thread could register the log line's callsite as never
    // enabled while the test above runs on another thread, and that
    // test would see no line.
    let _logs = LogCapture::start();
    let at_limit = report_route()
        .oneshot(report(vec![b' '; CSP_REPORT_MAX_BYTES]))
        .await
        .unwrap();
    assert_eq!(at_limit.status(), StatusCode::NO_CONTENT);
    let over = report_route()
        .oneshot(report(vec![b' '; CSP_REPORT_MAX_BYTES + 1]))
        .await
        .unwrap();
    assert_eq!(over.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

/// A start time far enough from 0 that the first report opens a window.
const T0: u64 = 10 * LogBudget::WINDOW_MS;

#[test]
fn reports_past_20_a_minute_are_held_back_and_counted_after_the_window() {
    let logs = LogCapture::start();
    let budget = LogBudget::default();
    let body = br#"{"csp-report":{"effective-directive":"img-src","blocked-uri":"https://x.example/a.png"}}"#;

    for _ in 0..20 {
        log_violation(&budget, T0, body);
    }
    log_violation(&budget, T0 + LogBudget::WINDOW_MS - 1, body);
    let text = logs.text();
    let lines = |text: &str| text.matches("policy violation directive=").count();
    assert_eq!(lines(&text), 20, "{text}");
    assert!(!text.contains("suppressed"), "{text}");

    log_violation(&budget, T0 + LogBudget::WINDOW_MS, body);
    let text = logs.text();
    let summary = text.find("1 more content security policy violations suppressed");
    let next = text.rfind(r#"directive="img-src""#);
    assert!(
        summary.is_some_and(|summary| next.is_some_and(|next| summary < next)),
        "no summary line before the next window's first report: {text}"
    );
    assert_eq!(lines(&text), 21, "{text}");
}

/// UI files keyed by request path.
fn ui(files: &[(&'static str, &'static str, &'static str)]) -> UiFiles {
    let files: HashMap<_, _> = files
        .iter()
        .map(|(path, body, mime)| (*path, (*body, *mime)))
        .collect();
    let assets = UiAssets::new(move |path| {
        files.get(path).map(|(body, mime)| UiAsset {
            bytes: body.as_bytes().to_vec(),
            mime_type: mime.to_string(),
        })
    });
    UiFiles::new(assets, 8765)
}

fn header_of(resp: &Response, name: header::HeaderName) -> &str {
    resp.headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
}

/// The three headers every UI response carries: the policy for the
/// bound port (8765 here), and two more.
fn assert_security_headers(resp: &Response) {
    let csp = header_of(resp, header::CONTENT_SECURITY_POLICY);
    assert!(csp.contains("default-src 'self'"), "{csp:?}");
    assert_eq!(
        csp,
        content_security_policy(8765, &posthog_origin(option_env!("VITE_POSTHOG_HOST")))
    );
    assert_eq!(header_of(resp, header::X_CONTENT_TYPE_OPTIONS), "nosniff");
    assert_eq!(header_of(resp, header::REFERRER_POLICY), "no-referrer");
}

#[test]
fn the_index_and_root_files_are_revalidated_and_assets_cached_for_a_year() {
    let ui = ui(&[
        ("/", "<!doctype html>", "text/html"),
        ("/favicon.svg", "<svg/>", "image/svg+xml"),
        ("/assets/app-1a2b.js", "export {}", "text/javascript"),
    ]);
    for (path, cache, mime) in [
        ("/", "no-cache", "text/html"),
        ("/favicon.svg", "no-cache", "image/svg+xml"),
        (
            "/assets/app-1a2b.js",
            "public, max-age=31536000, immutable",
            "text/javascript",
        ),
    ] {
        let resp = ui.respond(&Method::GET, path);
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        assert_eq!(header_of(&resp, header::CACHE_CONTROL), cache, "{path}");
        assert_eq!(header_of(&resp, header::CONTENT_TYPE), mime, "{path}");
        assert_security_headers(&resp);
    }
}

#[test]
fn a_missing_file_is_an_empty_404_and_another_method_a_405() {
    let ui = ui(&[("/", "<!doctype html>", "text/html")]);
    let missing = ui.respond(&Method::GET, "/assets/missing.js");
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert!(missing.headers().get(header::CONTENT_TYPE).is_none());
    assert_eq!(header_of(&missing, header::CACHE_CONTROL), "no-cache");
    assert_security_headers(&missing);

    for method in [Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS] {
        let refused = ui.respond(&method, "/");
        assert_eq!(refused.status(), StatusCode::METHOD_NOT_ALLOWED, "{method}");
        assert_eq!(header_of(&refused, header::ALLOW), "GET, HEAD", "{method}");
        assert_security_headers(&refused);
    }
}
