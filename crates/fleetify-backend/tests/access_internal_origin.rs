//! The internal routes over the real `serve()` stack take a request from any
//! `Origin`: their handlers check the internal secret, and an agent CLI's
//! HTTP client may send an `Origin` of its own. Every other API route still
//! refuses a foreign one.
//!
//! One server in this binary: `serve()` puts its internal secret in the
//! process environment, so a second server in the same binary would race it.

mod common;

use common::TestServer;

const FOREIGN: &str = "https://evil.example";

#[tokio::test]
async fn an_internal_route_takes_a_foreign_origin_with_the_secret_and_an_api_route_doesnt() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("FLEET_DB_URL", "sqlite::memory:");
    std::env::set_var("FLEETIFY_HOME", home.path());
    std::env::set_var("FLEETIFY_CLAUDE_BG_AUTODETECT", "0");
    std::env::remove_var("FLEETIFY_NOAUTH");
    let server = TestServer::start().await;
    let secret = std::env::var("FLEETIFY_INTERNAL_SECRET").expect("serve() sets the secret");
    // An action name the browser doesn't know: the handler answers it
    // without starting a browser.
    let action = serde_json::json!({ "name": "no-such-action", "args": {} });
    let internal = |secret: &str| {
        server
            .client_without_token()
            .post(server.url("/api/internal/browser/action"))
            .header("Origin", FOREIGN)
            .header("x-fleet-internal", secret)
            .json(&action)
            .send()
    };

    let accepted = internal(&secret).await.unwrap();
    assert_eq!(accepted.status(), 200);
    let body: serde_json::Value = accepted.json().await.unwrap();
    assert_eq!(body["ok"], false);
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|e| e.contains("unknown action")),
        "{body}"
    );

    // The secret still guards it: the handler's own 403, not the guard's
    // plain-text one.
    let wrong = internal("not-the-secret").await.unwrap();
    assert_eq!(wrong.status(), 403);
    assert_ne!(wrong.text().await.unwrap(), "forbidden");

    // The same Origin on an API route is refused, token and all.
    let api = server
        .client()
        .get(server.url("/api/groups"))
        .header("Origin", FOREIGN)
        .send()
        .await
        .unwrap();
    assert_eq!(api.status(), 403);
    assert_eq!(api.text().await.unwrap(), "forbidden");
}
