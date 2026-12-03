//! Integration coverage for the Fleet orchestration-bridge routes over the
//! real `serve()` stack with `FLEETIFY_NOAUTH` (so `AuthUser` resolves to the
//! stub user). Exercises the deterministic, no-Haiku paths:
//!   - `POST /api/fleet/delegate` with no Staff Agent session → 400.
//!   - `GET  /api/fleet/delegate/{unknown}` → 404.
//!
//! The `/api/fleet/plan` happy path is intentionally NOT exercised here: it
//! calls the Haiku planner (`claude --print`), which would be a real, paid,
//! non-deterministic LLM call on a dev machine that has the CLI installed. The
//! planner's own degradation + parsing is unit-tested in `services::auto_planner`.

mod common;

use std::net::SocketAddr;

use fleetify_backend::access::ApiToken;
use fleetify_backend::ServeOptions;

fn enable_noauth() {
    std::env::set_var("FLEETIFY_NOAUTH", "1");
    std::env::set_var("FLEETIFY_ISSUER", "http://127.0.0.1:1");
    std::env::set_var("FLEETIFY_AUDIENCE", "http://127.0.0.1:8765");
    std::env::set_var("FLEET_DB_URL", "sqlite::memory:");
    common::pin_fleetify_home();
    // The terminal sessions poller stays off: it would surface the Claude
    // Code sessions open on the machine the test runs on.
    std::env::set_var("FLEETIFY_CLAUDE_BG_AUTODETECT", "0");
}

#[tokio::test]
async fn delegate_without_staff_session_is_400() {
    enable_noauth();
    let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let handle = fleetify_backend::serve(addr, ServeOptions::api_only(ApiToken::generate()))
        .await
        .expect("serve");
    let base = format!("http://{}", handle.local_addr());

    let resp = fleetify_core::tls::http_client()
        .post(format!("{base}/api/fleet/delegate"))
        .json(&serde_json::json!({ "dispatches": [{ "target_id": "x", "task": "do y" }] }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        reqwest::StatusCode::BAD_REQUEST,
        "no Staff Agent session → 400; body = {}",
        resp.text().await.unwrap_or_default()
    );
}

#[tokio::test]
async fn delegate_empty_dispatches_is_400() {
    enable_noauth();
    let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let handle = fleetify_backend::serve(addr, ServeOptions::api_only(ApiToken::generate()))
        .await
        .expect("serve");
    let base = format!("http://{}", handle.local_addr());

    let resp = fleetify_core::tls::http_client()
        .post(format!("{base}/api/fleet/delegate"))
        .json(&serde_json::json!({ "dispatches": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn delegate_status_unknown_batch_is_404() {
    enable_noauth();
    let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let handle = fleetify_backend::serve(addr, ServeOptions::api_only(ApiToken::generate()))
        .await
        .expect("serve");
    let base = format!("http://{}", handle.local_addr());

    let resp = fleetify_core::tls::http_client()
        .get(format!("{base}/api/fleet/delegate/does-not-exist"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::NOT_FOUND);
}

/// Post to `path` and return the JSON body.
async fn post_json(base: &str, path: &str, body: serde_json::Value) -> serde_json::Value {
    let resp = fleetify_core::tls::http_client()
        .post(format!("{base}{path}"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success(), "{path}: {}", resp.status());
    resp.json().await.unwrap()
}

/// The batch's dispatches once every one has finished.
async fn finished_batch(base: &str, batch_id: &str) -> Vec<serde_json::Value> {
    for _ in 0..100 {
        let batch: serde_json::Value = fleetify_core::tls::http_client()
            .get(format!("{base}/api/fleet/delegate/{batch_id}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if batch["done"] == true {
            return batch["dispatches"].as_array().unwrap().clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the batch never finished");
}

/// The planner's plan is built from titles and folders agents chose. Fired
/// without the user approving it (the hub's auto mode), the batch is the
/// staff agent's and clamped against it; the user's "Dispatch all" click is
/// the approval, and isn't.
#[tokio::test]
async fn an_unapproved_batch_is_clamped_and_an_approved_one_is_not() {
    enable_noauth();
    let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let handle = fleetify_backend::serve(addr, ServeOptions::api_only(ApiToken::generate()))
        .await
        .expect("serve");
    let base = format!("http://{}", handle.local_addr());
    let tmp = std::env::temp_dir().to_string_lossy().to_string();

    post_json(
        &base,
        "/api/sessions",
        serde_json::json!({
            "title": "Staff Agent", "project_path": "", "tool": "claude-code",
            "permission_mode": "default"
        }),
    )
    .await;
    // A target that runs tools without asking, on a tool nothing can run:
    // a dispatch that got through would fail before any process started.
    let target = post_json(
        &base,
        "/api/sessions",
        serde_json::json!({
            "title": "Worker", "project_path": tmp, "tool": "no-such-tool",
            "permission_mode": "bypassPermissions", "use_worktree": false
        }),
    )
    .await;
    let dispatches = serde_json::json!([{ "target_id": target["id"], "task": "ship it" }]);

    let auto = post_json(
        &base,
        "/api/fleet/delegate",
        serde_json::json!({ "dispatches": dispatches }),
    )
    .await;
    let done = finished_batch(&base, auto["batch_id"].as_str().unwrap()).await;
    assert_eq!(done[0]["status"], "failed", "{done:?}");
    assert!(
        done[0]["error"]
            .as_str()
            .unwrap()
            .contains("permission clamp"),
        "{done:?}"
    );

    let approved = post_json(
        &base,
        "/api/fleet/delegate",
        serde_json::json!({ "dispatches": dispatches, "approved": true }),
    )
    .await;
    let done = finished_batch(&base, approved["batch_id"].as_str().unwrap()).await;
    let said = format!("{} {}", done[0]["error"], done[0]["summary"]);
    assert!(!said.contains("permission clamp"), "{done:?}");

    handle.shutdown();
}
