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
            ResponseTemplate::new(302).insert_header("Location", format!("{base}/moved").as_str()),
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
