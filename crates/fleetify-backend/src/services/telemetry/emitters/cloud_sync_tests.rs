use super::*;
use crate::services::telemetry::cloud_gate::test_support::GateGuard;
use crate::services::telemetry::set_cloud_enabled;

/// An event enqueued while the WS loop isn't waiting (it is busy
/// sending) still wakes the loop's next wait.
#[tokio::test]
async fn an_event_enqueued_while_the_loop_is_busy_is_not_missed() {
    let _g = outbox::tests::TEST_LOCK.lock().await;
    let _gate = GateGuard::new();
    outbox::tests::ensure_inited().await;
    set_cloud_enabled(true).await;
    emit_status_change("notify-test", "idle", Utc::now())
        .await
        .unwrap();
    let woke = tokio::time::timeout(
        std::time::Duration::from_millis(200),
        event_available().notified(),
    )
    .await;
    assert!(woke.is_ok(), "the pulse was lost before anyone waited");
}

async fn pending_for(session_id: &str) -> Vec<Value> {
    outbox::peek_pending(1_000)
        .await
        .unwrap()
        .into_iter()
        .map(|(_, p)| p)
        .filter(|p| p["local_session_id"] == session_id)
        .collect()
}

#[test]
fn cloud_view_drops_activity_summary_and_keeps_only_the_project_folder() {
    let activity = json!({
        "kind": "activity",
        "activity_kind": "bash",
        "activity_summary": "export TOKEN=x",
    });
    let v = cloud_view(&activity);
    assert!(v.get("activity_summary").is_none(), "summary sent: {v}");
    assert_eq!(v["activity_kind"], "bash");
    assert_eq!(v["kind"], "activity");

    let folder = |path: Value| cloud_view(&json!({ "project_path": path }))["project_path"].clone();
    assert_eq!(folder(json!("/home/u/work/fleetify")), json!("fleetify"));
    assert_eq!(folder(json!("/home/u/work/fleetify/")), json!("fleetify"));
    assert_eq!(folder(json!("C:\\Users\\u\\proj")), json!("proj"));
    assert_eq!(folder(json!("")), Value::Null);
    assert_eq!(folder(Value::Null), Value::Null);

    // The home folder itself goes out as `~`: its name is usually the
    // OS user name, and the Fleet hub's own session runs there.
    let label = |path: Value| {
        cloud_view_for_home(&json!({ "project_path": path }), Path::new("/home/u"))["project_path"]
            .clone()
    };
    assert_eq!(label(json!("/home/u")), json!("~"));
    assert_eq!(label(json!("/home/u/")), json!("~"));
    // Folders under home keep their names, even one named like the user.
    assert_eq!(label(json!("/home/u/work/fleetify")), json!("fleetify"));
    assert_eq!(label(json!("/home/u/u")), json!("u"));
    // Only the home folder itself: not a sibling that starts the same.
    assert_eq!(label(json!("/home/user")), json!("user"));
    assert_eq!(label(json!("")), Value::Null);
    // Case and separator style count on Linux. Windows ignores both;
    // macOS (APFS, HFS+) ignores case but keeps `\` as a character.
    let exact = PathRules::Exact;
    let mac = PathRules::IgnoreCase;
    let win = PathRules::Windows;
    assert!(!is_home_folder("/home/U", Path::new("/home/u"), exact));
    assert!(is_home_folder("/Users/U", Path::new("/Users/u"), mac));
    assert!(!is_home_folder("/Users/u/x", Path::new("/Users/u\\x"), mac));
    assert!(is_home_folder(
        "C:\\Users\\U\\",
        Path::new("c:\\users\\u"),
        win
    ));
    assert!(is_home_folder("C:/Users/U", Path::new("C:\\Users\\U"), win));
    assert!(!is_home_folder(
        "C:\\Users\\U\\proj",
        Path::new("C:\\Users\\U"),
        win
    ));
    assert!(!is_home_folder("", Path::new(""), exact));
    // `cloud_view` compares against the real home folder.
    let home = fleetify_core::user_home();
    assert_eq!(folder(json!(home.to_string_lossy())), json!("~"));

    let start = json!({
        "kind": "session_start",
        "local_session_id": "s1",
        "tool": "claude-code",
        "model": "claude-sonnet-4-6",
        "status": "running",
        "session_title": "Fix the flaky build",
        "project_path": "/home/u/work/fleetify",
        "occurred_at": "2026-11-17T10:00:00+00:00",
    });
    let v = cloud_view(&start);
    for key in [
        "kind",
        "local_session_id",
        "tool",
        "model",
        "status",
        "session_title",
        "occurred_at",
    ] {
        assert_eq!(v[key], start[key], "{key} changed");
    }
    assert_eq!(
        v.as_object().unwrap().len(),
        start.as_object().unwrap().len(),
        "keys added or lost: {v}"
    );
}

#[cfg(unix)]
#[test]
fn a_symlinked_home_folder_is_sent_as_tilde() {
    // HOME may be a symlink while project paths are stored canonical
    // (`validate_project_path`), so the canonical home counts too.
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real-home");
    std::fs::create_dir(&real).unwrap();
    let link = dir.path().join("home-link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let stored = fleetify_core::canonicalize_or_keep(&real);

    let view = cloud_view_for_home(&json!({ "project_path": stored.to_string_lossy() }), &link);
    assert_eq!(view["project_path"], json!("~"));
    // A folder under the real home keeps its name.
    let under = stored.join("work");
    let view = cloud_view_for_home(&json!({ "project_path": under.to_string_lossy() }), &link);
    assert_eq!(view["project_path"], json!("work"));
}

#[test]
fn a_session_named_after_the_home_folder_is_sent_as_tilde() {
    // The composer names an untitled session after its folder, so a
    // session in the home folder would carry the OS user name.
    let home = Path::new("/home/u");
    let view = |path: &str, title: &str| {
        cloud_view_for_home(
            &json!({ "project_path": path, "session_title": title }),
            home,
        )
    };
    let at_home = view("/home/u", "u");
    assert_eq!(at_home["project_path"], json!("~"));
    assert_eq!(at_home["session_title"], json!("~"));
    // Other titles of a home session are kept.
    assert_eq!(
        view("/home/u", "Staff Agent")["session_title"],
        json!("Staff Agent")
    );
    assert_eq!(
        view("/home/u", "u notes")["session_title"],
        json!("u notes")
    );
    // A folder named like the user, but not home, keeps both.
    let elsewhere = view("/home/u/u", "u");
    assert_eq!(elsewhere["project_path"], json!("u"));
    assert_eq!(elsewhere["session_title"], json!("u"));
    // No title, no project: nothing is added.
    let bare = cloud_view_for_home(&json!({ "project_path": "/home/u" }), home);
    assert!(bare.get("session_title").is_none());
}

#[tokio::test]
async fn enqueue_skips_the_cloud_outbox_while_the_gate_is_closed() {
    let _g = outbox::tests::TEST_LOCK.lock().await;
    outbox::tests::ensure_inited().await;
    let _gate = GateGuard::new();

    set_cloud_enabled(false).await;
    let before = outbox::count().await.unwrap();
    emit_status_change("s-gate-closed", "running", Utc::now())
        .await
        .unwrap();
    assert_eq!(
        outbox::count().await.unwrap(),
        before,
        "a closed gate must not queue cloud events"
    );

    set_cloud_enabled(true).await;
    emit_status_change("s-gate-open", "running", Utc::now())
        .await
        .unwrap();
    // Count this test's row rather than the whole table: other modules'
    // tests may emit while the gate is open here.
    assert_eq!(
        pending_for("s-gate-open").await.len(),
        1,
        "an open gate queues the event once"
    );
    assert!(outbox::count().await.unwrap() > before);
}

#[tokio::test]
async fn cloud_outbox_rows_never_contain_activity_summaries() {
    let _g = outbox::tests::TEST_LOCK.lock().await;
    outbox::tests::ensure_inited().await;
    let _gate = GateGuard::new();

    set_cloud_enabled(true).await;
    emit_activity("s-summary", "command", Some("rm -rf secret"), Utc::now())
        .await
        .unwrap();

    let rows = pending_for("s-summary").await;
    assert_eq!(rows.len(), 1, "the activity event was queued");
    assert_eq!(rows[0]["activity_kind"], "command");
    assert!(
        rows[0].get("activity_summary").is_none(),
        "summary queued for the cloud: {}",
        rows[0]
    );
}
