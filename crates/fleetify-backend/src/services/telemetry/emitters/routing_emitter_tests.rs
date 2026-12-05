use super::*;
use crate::services::telemetry::cloud_gate::test_support::GateGuard;
use crate::services::telemetry::set_cloud_enabled;
use chrono::TimeZone;

fn ts() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 5, 22, 12, 0, 0).unwrap()
}

// These tests share the process-wide POOL OnceLock and the cloud-sync
// gate with the outbox and gate tests, so they take the same lock
// (`outbox::tests::TEST_LOCK`): a `reset()` or a gate flip in one test
// must not race another's assertions.
use super::outbox::tests::TEST_LOCK;

async fn ensure_outbox_inited() {
    let dir = tempfile::tempdir().unwrap();
    let _ = outbox::init_at(dir.path().join("ob.sqlite")).await;
    let _ = outbox::reset().await;
    // POOL holds the sqlite file open; leak `dir` so its Drop doesn't
    // try to delete the file mid-test.
    std::mem::forget(dir);
}

#[test]
fn payload_routing_decision_shape_matches_schema() {
    let cands = vec![(AgentKind::Claude, "claude-haiku-4-5".to_string())];
    let flow = TaskFlow::Chat {
        session_id: "s1".into(),
    };
    let p = payload_for_routing_decision(
        "d-1",
        &flow,
        Some("s1"),
        "builtin",
        AgentKind::Claude,
        "claude-sonnet-4-6",
        "test rationale",
        42,
        false,
        None,
        &cands,
        ts(),
    );
    assert_eq!(p["kind"], "routing_decision");
    assert_eq!(p["decision_id"], "d-1");
    assert_eq!(p["task_flow"], "chat");
    assert_eq!(p["task_ref"], "s1");
    assert_eq!(p["router_source"], "builtin");
    assert_eq!(p["agent"], "claude-code");
    assert_eq!(p["model"], "claude-sonnet-4-6");
    assert_eq!(p["rationale"], "test rationale");
    assert_eq!(p["latency_ms"], 42);
    assert_eq!(p["fallback_used"], false);
    assert!(p["primary_router_if_fallback"].is_null());
    assert_eq!(p["candidates"][0]["agent"], "claude-code");
    assert_eq!(p["candidates"][0]["model"], "claude-haiku-4-5");
}

#[test]
fn payload_routing_decision_truncates_rationale() {
    let long = "x".repeat(RATIONALE_MAX + 50);
    let flow = TaskFlow::Dispatch {
        task_id: "t1".into(),
    };
    let p = payload_for_routing_decision(
        "d-2",
        &flow,
        Some("t1"),
        "notdiamond",
        AgentKind::OpenAI,
        "gpt-4o",
        &long,
        10,
        true,
        Some("builtin"),
        &[],
        ts(),
    );
    assert_eq!(p["task_flow"], "dispatch");
    assert_eq!(p["fallback_used"], true);
    assert_eq!(p["primary_router_if_fallback"], "builtin");
    assert_eq!(
        p["rationale"].as_str().unwrap().chars().count(),
        RATIONALE_MAX
    );
}

#[test]
fn payload_routing_failure_shape_matches_schema() {
    let p = payload_for_routing_failure(
        "notdiamond",
        RoutingFailureKind::Timeout,
        Some("builtin"),
        false,
        2000,
        "deadline elapsed",
        ts(),
    );
    assert_eq!(p["kind"], "routing_failure");
    assert_eq!(p["router_id"], "notdiamond");
    assert_eq!(p["failure_kind"], "timeout");
    assert_eq!(p["fell_back_to"], "builtin");
    assert_eq!(p["user_visible"], false);
    assert_eq!(p["latency_ms"], 2000);
    assert_eq!(p["error_message"], "deadline elapsed");
}

#[test]
fn payload_router_health_change_shape_matches_schema() {
    let p = payload_for_router_health_change(
        "notdiamond",
        HealthState::Healthy,
        HealthState::Degraded,
        ts(),
    );
    assert_eq!(p["kind"], "router_health_change");
    assert_eq!(p["router_id"], "notdiamond");
    assert_eq!(p["from"], "healthy");
    assert_eq!(p["to"], "degraded");
}

#[tokio::test]
async fn routing_decision_does_not_panic_and_returns_ok() {
    let _g = TEST_LOCK.lock().await;
    ensure_outbox_inited().await;
    let cands = vec![(AgentKind::Claude, "claude-haiku-4-5".to_string())];
    let flow = TaskFlow::Chat {
        session_id: "s1".into(),
    };
    let r = emit_routing_decision(
        "d-1",
        &flow,
        Some("s1"),
        "builtin",
        AgentKind::Claude,
        "claude-sonnet-4-6",
        "test rationale",
        42,
        false,
        None,
        &cands,
        ts(),
    )
    .await;
    assert!(r.is_ok(), "emit_routing_decision failed: {r:?}");
}

#[tokio::test]
async fn routing_failure_does_not_panic() {
    let _g = TEST_LOCK.lock().await;
    ensure_outbox_inited().await;
    let r = emit_routing_failure(
        "notdiamond",
        RoutingFailureKind::Timeout,
        Some("builtin"),
        false,
        2000,
        "deadline elapsed",
        ts(),
    )
    .await;
    assert!(r.is_ok(), "emit_routing_failure failed: {r:?}");
}

#[tokio::test]
async fn cost_with_decision_id_does_not_panic() {
    let _g = TEST_LOCK.lock().await;
    ensure_outbox_inited().await;
    // Open the cloud gate so the event still reaches the outbox write.
    let _gate = GateGuard::new();
    set_cloud_enabled(true).await;
    let r = emit_cost(
        "s1",
        "claude-sonnet-4-6",
        100,
        200,
        0,
        0,
        0.001234,
        ts(),
        Some("d-1"),
    )
    .await;
    assert!(r.is_ok(), "emit_cost(Some) failed: {r:?}");
}

#[tokio::test]
async fn cost_without_decision_id_does_not_panic() {
    let _g = TEST_LOCK.lock().await;
    ensure_outbox_inited().await;
    // Open the cloud gate so the event still reaches the outbox write.
    let _gate = GateGuard::new();
    set_cloud_enabled(true).await;
    let r = emit_cost(
        "s1",
        "claude-sonnet-4-6",
        100,
        200,
        0,
        0,
        0.001234,
        ts(),
        None,
    )
    .await;
    assert!(r.is_ok(), "emit_cost(None) failed: {r:?}");
}
