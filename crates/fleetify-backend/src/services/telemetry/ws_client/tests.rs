use super::*;
use crate::services::telemetry::cloud_gate::test_support::GateGuard;
use crate::services::telemetry::set_cloud_enabled;
use crate::test_support::LogCapture;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn a_connection_silent_for_three_ping_rounds_is_dead() {
    let ping = Duration::from_secs(30);
    // A heartbeat ack every minute keeps it alive even without pongs.
    assert!(!connection_is_silent(Duration::from_secs(61), ping));
    assert!(!connection_is_silent(Duration::from_secs(94), ping));
    assert!(connection_is_silent(Duration::from_secs(96), ping));
}

#[tokio::test]
async fn ws_loop_stays_idle_while_the_gate_is_closed() {
    let _g = outbox::tests::TEST_LOCK.lock().await;
    let _gate = GateGuard::new();
    set_cloud_enabled(false).await;

    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let source: BearerSource = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { None })
    });

    let run = tokio::time::timeout(Duration::from_millis(300), run_ws_client_loop(source)).await;
    assert!(
        run.is_err(),
        "the loop never returns; the timeout must fire"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "no bearer may be fetched while cloud sync is off"
    );
}

#[tokio::test]
async fn ws_loop_wakes_up_when_the_gate_opens() {
    let _g = outbox::tests::TEST_LOCK.lock().await;
    let _gate = GateGuard::new();
    set_cloud_enabled(false).await;

    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    // Not signed in: the loop then pauses for BACKOFF_MAX_S, so it asks once.
    let source: BearerSource = Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { None })
    });
    let task = tokio::spawn(run_ws_client_loop(source));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    set_cloud_enabled(true).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while calls.load(Ordering::SeqCst) == 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    task.abort();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "opening the gate must wake the idle loop"
    );
}

#[test]
fn event_frames_send_only_the_cloud_view() {
    // A row an older build queued: it still has the summary and the full path.
    let frame = event_frame(
        "evt-1",
        &json!({
            "kind": "activity",
            "local_session_id": "s1",
            "activity_kind": "command",
            "activity_summary": "export TOKEN=x",
            "project_path": "/home/u/work/fleetify",
        }),
    )
    .unwrap();
    let v: Value = serde_json::from_str(&frame).unwrap();
    assert_eq!(v["v"], WIRE_VERSION);
    assert_eq!(v["type"], "event");
    assert_eq!(v["id"], "evt-1");
    assert_eq!(v["payload"]["activity_kind"], "command");
    assert!(
        v["payload"].get("activity_summary").is_none(),
        "summary on the wire: {frame}"
    );
    assert_eq!(v["payload"]["project_path"], "fleetify");
}

#[test]
fn ws_url_translates_http_to_ws_and_https_to_wss() {
    assert_eq!(
        ws_url_for("https://fleetify.dev"),
        "wss://fleetify.dev/api/realtime/connect"
    );
    assert_eq!(
        ws_url_for("http://localhost:3001"),
        "ws://localhost:3001/api/realtime/connect"
    );
    // Trailing slash + no scheme = ws://.
    assert_eq!(
        ws_url_for("127.0.0.1:3001/"),
        "ws://127.0.0.1:3001/api/realtime/connect"
    );
}

const BEARER: &str = "bearer-0123456789-SECRET-abcdef";
const TICKET: &str = "tkt_0123456789-SECRET-ticket-wxyz";

#[tokio::test]
async fn the_ticket_response_is_logged_as_its_status_and_a_redacted_preview() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/realtime/ticket"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "session=cookie-SECRET")
                .set_body_json(json!({ "ticket": TICKET, "note": "body-SECRET" })),
        )
        .mount(&server)
        .await;

    let logs = LogCapture::start();
    let ticket = fetch_ticket_at(
        &format!("{}/api/realtime/ticket", server.uri()),
        BEARER,
        "device-1",
    )
    .await
    .unwrap();
    let text = logs.text();

    assert_eq!(ticket, TICKET);
    assert!(text.contains("status=200"), "{text}");
    assert!(text.contains(&redact_token(TICKET)), "{text}");
    assert!(
        !text.contains("SECRET"),
        "a secret or the body was logged: {text}"
    );
}

#[tokio::test]
async fn a_refused_ticket_request_logs_and_reports_only_its_status() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;
    // A server that echoes the request back in its error.
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({ "error": format!("bad token {BEARER}") })),
        )
        .mount(&server)
        .await;

    let logs = LogCapture::start();
    let err = fetch_ticket_at(&server.uri(), BEARER, "device-1")
        .await
        .unwrap_err()
        .to_string();
    let text = logs.text();

    // The loop logs this error as is.
    assert!(err.contains("401"), "{err}");
    assert!(!err.contains("SECRET"), "{err}");
    assert!(text.contains("status=401"), "{text}");
    assert!(!text.contains("SECRET"), "{text}");
}

#[tokio::test]
async fn an_unreadable_ticket_response_never_shows_its_body() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    for body in [
        format!("ticket={TICKET}"),             // not JSON
        json!({ "token": TICKET }).to_string(), // no `ticket` field
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_string(body.clone()))
            .mount(&server)
            .await;

        let logs = LogCapture::start();
        let err = fetch_ticket_at(&server.uri(), BEARER, "device-1")
            .await
            .unwrap_err()
            .to_string();
        let text = logs.text();
        assert!(!err.contains("SECRET"), "{body}: {err}");
        assert!(!text.contains("SECRET"), "{body}: {text}");
    }
}

#[test]
fn frames_are_logged_by_type_id_and_kind_only() {
    let event = event_frame(
        "evt-1",
        &json!({
            "kind": "session_start",
            "session_title": "title-SECRET",
            "project_path": "/home/u/folder-SECRET",
        }),
    )
    .unwrap();
    let line = frame_log(&event);
    assert!(line.contains("type=event"), "{line}");
    assert!(line.contains("id=evt-1"), "{line}");
    assert!(line.contains("kind=session_start"), "{line}");
    assert!(!line.contains("SECRET"), "{line}");

    let ack = frame_log(r#"{"v":1,"type":"ack","id":"evt-1"}"#);
    assert!(
        ack.contains("type=ack") && ack.contains("id=evt-1"),
        "{ack}"
    );

    let raw = frame_log("not json SECRET");
    assert!(!raw.contains("SECRET"), "{raw}");
    assert!(raw.contains("15 bytes"), "{raw}");
}

async fn outbox_with(id: &str) {
    outbox::tests::ensure_inited().await;
    outbox::reset().await.unwrap();
    outbox::enqueue(id, &json!({ "kind": "cost", "id": "s1" }))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_duplicate_nack_removes_the_event_the_server_already_has() {
    let _g = outbox::tests::TEST_LOCK.lock().await;
    outbox_with("evt-dup").await;

    handle_inbound(r#"{"v":1,"type":"nack","id":"evt-dup","payload":{"reason":"duplicate"}}"#)
        .await;

    assert_eq!(
        outbox::count().await.unwrap(),
        0,
        "the server already has this event; keeping it re-sends it on every flush"
    );
}

#[tokio::test]
async fn a_validation_nack_drops_an_event_the_server_will_never_accept() {
    let _g = outbox::tests::TEST_LOCK.lock().await;
    outbox_with("evt-bad").await;

    handle_inbound(
        r#"{"v":1,"type":"nack","id":"evt-bad","payload":{"reason":"validation","detail":"x"}}"#,
    )
    .await;

    assert_eq!(outbox::count().await.unwrap(), 0);
}

#[tokio::test]
async fn other_nacks_keep_the_event_for_a_later_retry() {
    let _g = outbox::tests::TEST_LOCK.lock().await;
    outbox_with("evt-keep").await;

    handle_inbound(r#"{"v":1,"type":"nack","id":"evt-keep","payload":{"reason":"revoked"}}"#).await;
    handle_inbound(r#"{"v":1,"type":"nack","id":"evt-keep"}"#).await;

    assert_eq!(outbox::count().await.unwrap(), 1);
    assert_eq!(outbox::bump_attempt("evt-keep").await.unwrap(), 3);
}

#[test]
fn urlencoding_handles_uuid_shaped_tickets() {
    let s = urlencoding_minimal("a1b2c3-d4e5-f6/yo?");
    assert!(!s.contains('/'));
    assert!(!s.contains('?'));
    // Letters/digits/hyphens stay verbatim.
    assert!(s.starts_with("a1b2c3-d4e5-f6"));
}
