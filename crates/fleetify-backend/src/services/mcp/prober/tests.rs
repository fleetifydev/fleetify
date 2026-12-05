use super::*;

#[tokio::test]
async fn probe_missing_command_returns_failed() {
    let r = probe("badname", &json!({ "type": "stdio" })).await;
    assert_eq!(r.status, McpStatus::Failed);
    assert_eq!(r.tool_count, 0);
    assert!(r.error.unwrap().contains("missing `command`"));
}

#[tokio::test]
async fn probe_unknown_kind_reports_failed() {
    let r = probe("weird", &json!({ "type": "smtp" })).await;
    assert_eq!(r.status, McpStatus::Failed);
    assert!(r.error.unwrap().contains("unknown MCP type"));
}

// --- probe_stdio against a shell script standing in for the server ---

/// A stdio server config that runs `script` with `sh`.
#[cfg(unix)]
fn sh_server(script: &str) -> Value {
    json!({ "type": "stdio", "command": "sh", "args": ["-c", script] })
}

/// Answers `initialize` and `tools/list` with one tool, `t`.
#[cfg(unix)]
const ANSWER: &str = r#"read line; echo '{"jsonrpc":"2.0","id":1,"result":{}}'; read line; read line; echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"t"}]}}'"#;

/// Regression: nothing read the server's stderr, so one that printed
/// more than a pipe holds before it answered (a package manager's
/// install progress) blocked on the write and the probe reported
/// "initialize timed out" for a healthy server.
#[cfg(unix)]
#[tokio::test]
async fn stdio_probe_reads_a_server_that_floods_stderr_first() {
    let script = format!("head -c 300000 /dev/zero | tr '\\0' x >&2; {ANSWER}");
    let r = probe("chatty", &sh_server(&script)).await;
    assert_eq!(r.status, McpStatus::Connected, "{:?}", r.error);
    assert_eq!(r.tool_count, 1);
    assert!(r.error.is_none());
}

/// Regression: a server that died took its error text with it; the
/// probe said only that stdout closed.
#[cfg(unix)]
#[tokio::test]
async fn stdio_probe_reports_what_a_dying_server_printed() {
    let r = probe(
        "broken",
        &sh_server("echo 'ModuleNotFoundError: No module named mcp' >&2; exit 1"),
    )
    .await;
    assert_eq!(r.status, McpStatus::Failed);
    let err = r.error.unwrap();
    assert!(err.contains("ModuleNotFoundError"), "{err}");
}

#[tokio::test]
async fn stderr_tail_keeps_only_the_end() {
    let mut printed = vec![b'x'; 3 * STDERR_TAIL_BYTES];
    printed.extend_from_slice(b"the last line");
    let mut tail = Vec::new();
    read_stderr_tail(&mut printed.as_slice(), &mut tail).await;
    assert_eq!(tail.len(), STDERR_TAIL_BYTES);
    assert!(tail.ends_with(b"the last line"));
}

#[test]
fn stderr_tail_is_added_only_when_the_server_printed_something() {
    assert_eq!(
        with_stderr_tail("initialize timed out".into(), b"  pulling image\n"),
        "initialize timed out\nstderr: pulling image"
    );
    assert_eq!(
        with_stderr_tail("initialize timed out".into(), b" \n"),
        "initialize timed out"
    );
}

/// Regression: a probe that was dropped before the server answered (its
/// request went away) left the server running.
#[cfg(unix)]
#[tokio::test]
async fn a_dropped_stdio_probe_stops_its_server() {
    let alive = |pid: &str| {
        fleetify_core::process::command("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("pid");
    // Never answers. `exec` keeps the pid the probe started.
    let mut config = sh_server("echo $$ > \"$PIDFILE\"; exec sleep 30");
    config["env"] = json!({ "PIDFILE": pidfile.to_string_lossy() });
    let probing = tokio::spawn(async move { probe("silent", &config).await });

    let mut pid = String::new();
    for _ in 0..200 {
        pid = std::fs::read_to_string(&pidfile).unwrap_or_default();
        if pid.ends_with('\n') {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let pid = pid.trim().to_string();
    assert!(!pid.is_empty(), "the server never started");
    assert!(alive(&pid));

    probing.abort();
    let _ = probing.await;
    for _ in 0..100 {
        if !alive(&pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = fleetify_core::process::command("kill").arg(&pid).status();
    panic!("the server outlived its probe");
}

// --- classify_http unit tests ---

#[test]
fn classify_http_401_is_auth_needed() {
    let (st, hint) = classify_http(
        401,
        Some("Bearer resource_metadata=\"https://srv/.well-known/oauth-protected-resource\""),
    );
    assert_eq!(st, McpStatus::AuthNeeded);
    assert!(hint.unwrap().contains("oauth-protected-resource"));
}

#[test]
fn classify_http_403_is_auth_needed() {
    let (st, _) = classify_http(403, None);
    assert_eq!(st, McpStatus::AuthNeeded);
}

#[test]
fn classify_http_500_is_failed() {
    let (st, _) = classify_http(500, None);
    assert_eq!(st, McpStatus::Failed);
}

// --- probe_http wiremock integration tests ---

#[tokio::test]
async fn probe_http_connected_lists_tools() {
    use wiremock::matchers::{body_partial_json, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({"method":"initialize"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2024-11-05","capabilities":{}}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({"method":"tools/list"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"foo","description":"d"}]}
        })))
        .mount(&server)
        .await;
    let r = probe("remote", &json!({ "type":"http", "url": server.uri() })).await;
    assert_eq!(r.status, McpStatus::Connected);
    assert_eq!(r.tool_count, 1);
    assert_eq!(r.tools[0].name, "foo");
}

/// Regression: the session id from `initialize` was never sent back, so a
/// server that issues one rejected `tools/list`, and the catch-all made
/// that a green "connected, 0 tools" with no error.
#[tokio::test]
async fn probe_http_echoes_the_session_id_and_reports_a_failed_tools_list() {
    use wiremock::matchers::{body_partial_json, header, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({"method":"initialize"})))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Mcp-Session-Id", "sess-42")
                .set_body_json(json!({"jsonrpc":"2.0","id":1,"result":{}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({"method":"tools/list"})))
        .and(header("mcp-session-id", "sess-42"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"foo"}]}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            json!({"method":"notifications/initialized"}),
        ))
        .and(header("mcp-session-id", "sess-42"))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let r = probe("remote", &json!({ "type":"http", "url": server.uri() })).await;
    assert_eq!(r.status, McpStatus::Connected, "{:?}", r.error);
    assert_eq!(r.tool_count, 1);

    // Without a session id match, the failed list is reported.
    let other = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({"method":"initialize"})))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"jsonrpc":"2.0","id":1,"result":{}})),
        )
        .mount(&other)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&other)
        .await;
    let r = probe("remote", &json!({ "type":"http", "url": other.uri() })).await;
    assert_eq!(r.status, McpStatus::Connected);
    assert!(
        r.error.as_deref().is_some_and(|e| e.contains("400")),
        "{:?}",
        r.error
    );
}

#[tokio::test]
async fn probe_http_401_is_auth_needed() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).insert_header(
            "WWW-Authenticate",
            "Bearer resource_metadata=\"https://x/.well-known/oauth-protected-resource\"",
        ))
        .mount(&server)
        .await;
    let r = probe("remote", &json!({ "type":"http", "url": server.uri() })).await;
    assert_eq!(r.status, McpStatus::AuthNeeded);
    assert!(r.auth_hint.unwrap().contains("oauth-protected-resource"));
}

#[tokio::test]
async fn probe_http_500_is_failed() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let r = probe("remote", &json!({ "type":"http", "url": server.uri() })).await;
    assert_eq!(r.status, McpStatus::Failed);
}

#[tokio::test]
async fn probe_http_403_without_challenge_has_no_hint() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let r = probe("remote", &json!({ "type":"http", "url": server.uri() })).await;
    assert_eq!(r.status, McpStatus::AuthNeeded);
    assert!(r.auth_hint.is_none());
}

#[test]
fn parse_jsonrpc_body_reads_sse_data_frame() {
    let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{}}\n\n";
    let v = parse_jsonrpc_body(body).unwrap();
    assert_eq!(v["id"], 7);
}

#[tokio::test]
async fn probe_http_invalid_config_header_is_failed() {
    let r = probe(
        "remote",
        &json!({
            "type": "http",
            "url": "http://127.0.0.1:1/mcp",
            "headers": { "X-Bad": "bad\nvalue" }
        }),
    )
    .await;
    assert_eq!(r.status, McpStatus::Failed);
    assert!(r.error.unwrap().contains("header"));
}
