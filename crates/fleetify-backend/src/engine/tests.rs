use super::*;
use crate::db::init_pool;

#[test]
fn an_auth_url_from_a_provider_cli_that_isnt_a_web_link_is_not_opened() {
    // The renderer then shows the link to click. Refused before anything
    // is launched: no browser starts here.
    for url in [
        "javascript:alert(1)",
        "file:///C:/Windows/System32/calc.exe",
        "https://x%22&calc.exe&%22y.com/",
    ] {
        assert!(!open_auth_url("gemini", url), "{url:?}");
    }
}

async fn fresh_pool() -> sqlx::SqlitePool {
    init_pool("sqlite::memory:").await.expect("init_pool")
}

/// The sign-in copy happens only in a container Fleetify provisions.
/// An attached container or a compose service gets none, so the opt-in
/// must not count there: it would skip the pre-flight's refusal for a
/// copy that never happened.
#[tokio::test]
async fn only_a_provisioned_container_counts_the_sign_in_copy() {
    let pool = fresh_pool().await;
    insert_minimal_session(&pool, "s1", "t").await;
    for (mode, source, counts) in [
        ("docker-run", "image", true),
        ("docker-run", "dockerfile", true),
        ("docker-run", "compose", false),
        ("docker-attach", "image", false),
        ("host", "image", false),
    ] {
        sqlx::query(
            "UPDATE sessions SET exec_mode = ?, container_source = ?, \
                 container_mount_credentials = 1 WHERE id = 's1'",
        )
        .bind(mode)
        .bind(source)
        .execute(&pool)
        .await
        .unwrap();
        let s: Session = sqlx::query_as("SELECT * FROM sessions WHERE id = 's1'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(mounts_credentials(&s), counts, "{mode} / {source}");
    }
}

async fn insert_minimal_session(pool: &sqlx::SqlitePool, id: &str, title: &str) {
    sqlx::query(
        "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,\
              use_worktree,permission_mode,session_mode,pinned,order_idx,budget_used,created_at) \
             VALUES (?,?,?,'','claude-code','','idle',1,'default','new',0,0,0.0,?)",
    )
    .bind(id)
    .bind(title)
    .bind(format!("/tmp/{id}"))
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn persist_dispatch_result_writes_a_system_message_on_staff() {
    let pool = fresh_pool().await;
    insert_minimal_session(&pool, "staff-1", "Staff Agent").await;
    persist_dispatch_result(
        &pool,
        "staff-1",
        "target-2",
        Some("Target Agent"),
        "do the thing",
        true,
        "summary preview",
    )
    .await;
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT role, content FROM messages WHERE session_id = 'staff-1'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "system");
    let blocks: Value = serde_json::from_str(&rows[0].1).unwrap();
    let block = &blocks[0];
    assert_eq!(block["type"], "dispatch_result");
    assert_eq!(block["agent_id"], "target-2");
    assert_eq!(block["agent_name"], "Target Agent");
    assert_eq!(block["task"], "do the thing");
    assert_eq!(block["success"], true);
    assert_eq!(block["summary"], "summary preview");
}

/// The task `for_card` that `staff-1` dispatched to `target`, held there
/// by message `task-msg`.
fn task<'a>(target: &'a Session, for_card: &'a str) -> DispatchedTask<'a> {
    DispatchedTask {
        caller_sid: "staff-1",
        target,
        task_for_card: for_card,
        task_message_id: "task-msg",
        requester: crate::services::dispatch_exec::Requester::User,
    }
}

/// An agent's dispatch is clamped again after its wait for a slot: a
/// target raised meanwhile gets no turn, and the caller is told why. One
/// the user sent isn't clamped.
#[tokio::test]
async fn an_agent_dispatch_is_clamped_again_after_the_wait() {
    use crate::services::dispatch_exec::Requester;
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    let rt = crate::test_support::session_rt().await;
    insert_minimal_session(&pool, "staff-1", "Staff Agent").await;
    insert_minimal_session(&pool, "worker", "Worker").await;
    sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES ('task-msg','worker','user',?,0.0,'2026-11-27T11:00:00+00:00')",
    )
    .bind(json!([{"type":"text","text":"ship it"}]).to_string())
    .execute(&pool)
    .await
    .unwrap();
    // Admitted before the wait as it was then: asking, like the caller.
    let before = session(&pool, "worker").await;
    // Meanwhile the user raises the target to bypass.
    sqlx::query("UPDATE sessions SET permission_mode = 'bypassPermissions' WHERE id = 'worker'")
        .execute(&pool)
        .await
        .unwrap();
    let nothing_open = || {
        vec![cli_sessions::AccountListing {
            account_id: Some("system".to_string()),
            sessions: Ok(Vec::new()),
        }]
    };

    let by_agent = DispatchedTask {
        requester: Requester::Agent,
        ..task(&before, "ship it")
    };
    let refused = admit_after_the_wait(&pool, &sm, &rt, by_agent, async { nothing_open() }).await;
    assert!(refused.is_none(), "the raised target got a turn");
    let outcome = crate::services::dispatch_exec::read_dispatch_outcome(&pool, "staff-1", "worker")
        .await
        .expect("a result on the caller's transcript");
    assert!(!outcome.success);
    assert!(
        outcome.summary.contains("permission clamp"),
        "{}",
        outcome.summary
    );
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT id FROM messages WHERE session_id = 'worker'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(stored.is_empty(), "the task left the target: {stored:?}");

    let by_user = task(&before, "ship it");
    let admitted = admit_after_the_wait(&pool, &sm, &rt, by_user, async { nothing_open() }).await;
    assert!(admitted.is_some(), "the user's dispatch is not clamped");
}

/// What the guard says of a target that is open elsewhere, or that it
/// couldn't check.
fn refusal(open: Option<bool>, where_: Option<&str>) -> guard::ExternalInfo {
    guard::ExternalInfo {
        open,
        where_: where_.map(str::to_string),
        state: where_.map(|_| "working".to_string()),
        release: "none".to_string(),
        can_copy: false,
    }
}

/// The next frame the runtime publishes to `sub`, as a window gets it but
/// without its position; `None` when none comes within 300 ms.
async fn next_published(sub: &mut fleetify_session_runtime::Subscription) -> Option<Value> {
    loop {
        match tokio::time::timeout(std::time::Duration::from_millis(300), sub.next()).await {
            Ok(Some(fleetify_session_runtime::SubEvent::Frame(mut frame))) => {
                if let Some(map) = frame.as_object_mut() {
                    map.remove("seq");
                }
                return Some(frame);
            }
            Ok(Some(_)) => continue,
            _ => return None,
        }
    }
}

#[tokio::test]
async fn a_refused_dispatch_is_reported_to_its_caller_and_leaves_nothing_on_its_target() {
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    insert_minimal_session(&pool, "staff-1", "Staff Agent").await;
    insert_minimal_session(&pool, "target-2", "Fix login").await;
    let target = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = 'target-2'")
        .fetch_one(&pool)
        .await
        .unwrap();
    // The same task ran on the target once before. This time its
    // message is stored, as every dispatch path does before the run.
    for (id, timestamp) in [
        ("earlier", "2026-11-27T10:00:00+00:00"),
        ("task-msg", "2026-11-27T11:00:00+00:00"),
    ] {
        sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
                 VALUES (?,'target-2','user',?,0.0,?)",
        )
        .bind(id)
        .bind(json!([{"type":"text","text":"do the thing"}]).to_string())
        .bind(timestamp)
        .execute(&pool)
        .await
        .unwrap();
    }
    sm.set_dispatch_chain("target-2", vec!["staff-1".to_string()]);
    let rt = crate::test_support::session_rt().await;
    let mut live = rt.subscribe("staff-1", None).await;
    let mut target_live = rt.subscribe("target-2", None).await;
    let mut statuses = sm.subscribe_status();

    report_dispatch_refused(
        &pool,
        &sm,
        &rt,
        task(&target, "do the thing"),
        &refusal(Some(true), Some("terminal")),
    )
    .await;

    // What the dispatch tool and the batches read the outcome from.
    let outcome =
        crate::services::dispatch_exec::read_dispatch_outcome(&pool, "staff-1", "target-2")
            .await
            .expect("a result on the caller's transcript");
    assert!(!outcome.success);
    assert_eq!(outcome.summary, "Fix login is open in a terminal");
    // What resolves the caller's pending card.
    assert_eq!(
        next_published(&mut live).await.expect("the live result"),
        json!({
            "type": "dispatch_result",
            "session_id": "staff-1",
            "target_id": "target-2",
            "target_name": "Fix login",
            "task": "do the thing",
            "success": false,
            "summary": "Fix login is open in a terminal",
            "project_path": "/tmp/target-2",
        })
    );
    // The target got no turn, and nothing of this dispatch stays on it:
    // the task's message is gone, and only that one.
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM messages WHERE session_id = 'target-2' ORDER BY timestamp",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(stored, ["earlier"]);
    // Whoever has the target's chat open saw the task arrive and waits
    // for its reply: they are told it failed, which ends the wait.
    assert_eq!(
        next_published(&mut target_live)
            .await
            .expect("the target's viewers are told"),
        json!({
            "type": "error",
            "session_id": "target-2",
            "error": "Fix login is open in a terminal",
        })
    );
    // Its status is untouched, and no ancestry is left for its next run.
    assert!(matches!(
        statuses.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert!(sm.get_dispatch_chain("target-2").is_empty());
}

/// R40: the caller is told what is true of the target. A session in
/// the background is not "open in a terminal", and one that could not
/// be checked is not known to be open at all.
#[tokio::test]
async fn a_refused_dispatch_says_who_holds_the_target_or_that_it_could_not_be_checked() {
    for (info, reason) in [
        (
            refusal(Some(true), Some("terminal")),
            "Fix login is open in a terminal",
        ),
        (
            refusal(Some(true), Some("background")),
            "Fix login is running in the background",
        ),
        (
            refusal(None, None),
            "Couldn't check whether Fix login is open in a terminal",
        ),
        (
            refusal(None, Some("background")),
            "Couldn't check whether Fix login is open in a terminal",
        ),
    ] {
        let pool = fresh_pool().await;
        let sm = crate::session_manager::SessionManager::for_tests();
        insert_minimal_session(&pool, "staff-1", "Staff Agent").await;
        insert_minimal_session(&pool, "target-2", "Fix login").await;
        let target = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = 'target-2'")
            .fetch_one(&pool)
            .await
            .unwrap();
        let rt = crate::test_support::session_rt().await;
        let mut live = rt.subscribe("staff-1", None).await;
        let mut target_live = rt.subscribe("target-2", None).await;

        report_dispatch_refused(&pool, &sm, &rt, task(&target, "do the thing"), &info).await;

        let outcome =
            crate::services::dispatch_exec::read_dispatch_outcome(&pool, "staff-1", "target-2")
                .await
                .expect("a result on the caller's transcript");
        assert!(!outcome.success, "{reason}");
        assert_eq!(outcome.summary, reason);
        assert_eq!(
            next_published(&mut live).await.expect("the live result")["summary"],
            reason
        );
        assert_eq!(
            next_published(&mut target_live)
                .await
                .expect("the target's viewers are told")["error"],
            reason
        );
    }
}

/// A row the poller surfaced from a terminal, as `sessions` holds it:
/// `adopted` says the user has sent to it from Fleetify.
///
/// It names no upstream conversation, which a surfaced row always
/// does. That keeps these tests off the CLI: with an id, the guard
/// would ask Claude Code what is open before a turn. Whether the row
/// was brought into Fleetify doesn't depend on the id.
async fn insert_surfaced_session(pool: &sqlx::SqlitePool, id: &str, title: &str, adopted: bool) {
    insert_minimal_session(pool, id, title).await;
    sqlx::query(
        "UPDATE sessions SET origin = 'cli', use_worktree = 0, adopted_at = ? WHERE id = ?",
    )
    .bind(adopted.then_some("2026-11-27T09:00:00+00:00"))
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

async fn session(pool: &sqlx::SqlitePool, id: &str) -> Session {
    sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// R44: a session that was only surfaced from a terminal is not
/// Fleet's to use. Fleet is not told about it, and a dispatch that
/// names it all the same (by an id from an earlier turn, an @mention,
/// the dispatch tool) gets no turn: the conversation is the user's
/// until they send to it themselves.
#[tokio::test]
async fn a_dispatch_to_a_surfaced_session_nobody_sent_to_gets_no_turn() {
    const REASON: &str = "Say hi isn't part of Fleetify yet. Open it and send a message first.";
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    insert_minimal_session(&pool, "staff-1", "Staff Agent").await;
    insert_surfaced_session(&pool, "target-2", "Say hi", false).await;
    let target = session(&pool, "target-2").await;
    // The task's message is stored, as every dispatch path does before
    // the run.
    sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES ('task-msg','target-2','user',?,0.0,'2026-11-27T11:00:00+00:00')",
    )
    .bind(json!([{"type":"text","text":"reply PONG"}]).to_string())
    .execute(&pool)
    .await
    .unwrap();
    sm.set_dispatch_chain("target-2", vec!["staff-1".to_string()]);
    let rt = crate::test_support::session_rt().await;
    let mut live = rt.subscribe("staff-1", None).await;
    let mut target_live = rt.subscribe("target-2", None).await;
    let mut statuses = sm.subscribe_status();

    let admitted = admit_dispatch(&pool, &sm, &rt, task(&target, "reply PONG")).await;

    assert!(!admitted, "the dispatch got a turn");
    // The row is as it was: a dispatch is not the user sending to it.
    assert_eq!(session(&pool, "target-2").await.adopted_at, None);
    // The caller is told, the way it is told of any run that failed.
    let outcome =
        crate::services::dispatch_exec::read_dispatch_outcome(&pool, "staff-1", "target-2")
            .await
            .expect("a result on the caller's transcript");
    assert!(!outcome.success);
    assert_eq!(outcome.summary, REASON);
    assert_eq!(
        next_published(&mut live).await.expect("the live result"),
        json!({
            "type": "dispatch_result",
            "session_id": "staff-1",
            "target_id": "target-2",
            "target_name": "Say hi",
            "task": "reply PONG",
            "success": false,
            "summary": REASON,
            "project_path": "/tmp/target-2",
        })
    );
    // Nothing of the dispatch stays on the target.
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT id FROM messages WHERE session_id = 'target-2'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(stored.is_empty(), "{stored:?}");
    assert_eq!(
        next_published(&mut target_live)
            .await
            .expect("the target's viewers are told"),
        json!({"type": "error", "session_id": "target-2", "error": REASON})
    );
    assert!(matches!(
        statuses.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    assert!(sm.get_dispatch_chain("target-2").is_empty());
}

/// Once the user has sent to a surfaced session, it is part of
/// Fleetify like any other, and so is every session Fleetify made.
#[tokio::test]
async fn a_dispatch_to_a_session_that_is_part_of_fleetify_is_admitted() {
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    insert_minimal_session(&pool, "staff-1", "Staff Agent").await;
    insert_surfaced_session(&pool, "adopted", "Say hi", true).await;
    insert_minimal_session(&pool, "native", "Fix login").await;

    for id in ["adopted", "native"] {
        let target = session(&pool, id).await;
        let rt = crate::test_support::session_rt().await;
        let mut live = rt.subscribe("staff-1", None).await;

        let admitted = admit_dispatch(&pool, &sm, &rt, task(&target, "reply PONG")).await;

        assert!(admitted, "{id}");
        assert!(
            next_published(&mut live).await.is_none(),
            "{id}: nothing is reported"
        );
    }
}

/// The guard's answer to a dispatch ([`admit_dispatch`]) is from before
/// its wait for a slot, which takes minutes while other agents hold
/// every one. Once the run has its slot it is asked about again, on the
/// row as it is then ([`admit_after_the_wait`]). A target whose
/// conversation the user opened in a terminal meanwhile gets no turn:
/// the caller is told, as of any refusal, and the task leaves the
/// target. One that is still closed goes on, with the row as read after
/// the wait.
#[tokio::test]
async fn a_dispatch_is_asked_about_again_after_its_wait_for_a_slot() {
    let _log = crate::test_support::LogCapture::start();
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    insert_minimal_session(&pool, "staff-1", "Staff Agent").await;
    for id in ["opened", "closed"] {
        insert_minimal_session(&pool, id, "Fix login").await;
        sqlx::query("UPDATE sessions SET claude_session_id = 'conv-1' WHERE id = ?")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }
    // The task's message on the target that gets opened, as every
    // dispatch path stores it before the run.
    sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES ('task-msg','opened','user',?,0.0,'2026-11-27T11:00:00+00:00')",
    )
    .bind(json!([{"type":"text","text":"reply PONG"}]).to_string())
    .execute(&pool)
    .await
    .unwrap();
    // Both were admitted before the wait, as they were then.
    let opened = session(&pool, "opened").await;
    let closed = session(&pool, "closed").await;
    // Meanwhile the poller finds the one open in a terminal, and the
    // other is renamed.
    link_to_a_terminal(&pool, "opened").await;
    sqlx::query("UPDATE sessions SET title = 'Fix the login page' WHERE id = 'closed'")
        .execute(&pool)
        .await
        .unwrap();
    let nothing_open = vec![cli_sessions::AccountListing {
        account_id: Some("system".to_string()),
        sessions: Ok(Vec::new()),
    }];

    let refused = admit_after_the_wait(
        &pool,
        &sm,
        &*crate::test_support::session_rt().await,
        task(&opened, "reply PONG"),
        async { its_conversation_open_in_a_terminal() },
    )
    .await;
    let admitted = admit_after_the_wait(
        &pool,
        &sm,
        &*crate::test_support::session_rt().await,
        task(&closed, "reply PONG"),
        async { nothing_open },
    )
    .await;

    assert!(
        refused.is_none(),
        "the dispatch got a turn in an open conversation"
    );
    let outcome = crate::services::dispatch_exec::read_dispatch_outcome(&pool, "staff-1", "opened")
        .await
        .expect("a result on the caller's transcript");
    assert!(!outcome.success);
    assert_eq!(outcome.summary, "Fix login is open in a terminal");
    let stored: Vec<String> =
        sqlx::query_scalar("SELECT id FROM messages WHERE session_id = 'opened'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(
        stored.is_empty(),
        "the task stayed on the target: {stored:?}"
    );

    let admitted = admitted.expect("the closed target gets its turn");
    assert_eq!(admitted.title, "Fix the login page");
    assert!(
        crate::services::dispatch_exec::read_dispatch_outcome(&pool, "staff-1", "closed")
            .await
            .is_none(),
        "a run that goes on has no result yet"
    );
}

/// The prompt the renderer's Enhance sends: the marker, then the draft.
fn enhance_prompt(draft: &str) -> String {
    format!("[fleet:enhance-prompt]\n{draft}")
}

/// The hidden markers come off a message, and a message carrying one is
/// not stored.
#[test]
fn the_hidden_markers_come_off_a_message() {
    let (text, stored) = unwrap_hidden_markers(AUTO_INTRO.to_string());
    assert_eq!(text, "Quickly identify this project.");
    assert!(!stored);

    let (text, stored) = unwrap_hidden_markers("[fleet:resume]\nhello".to_string());
    assert_eq!(text, "hello");
    assert!(!stored);

    let (text, stored) = unwrap_hidden_markers("hello".to_string());
    assert_eq!(text, "hello");
    assert!(stored);
}

/// The prompt the renderer's auto-intro sends.
const AUTO_INTRO: &str = "[fleet:auto-intro]\nQuickly identify this project.";

/// What the renderer sends for a `/compact` the user typed.
const COMPACT: &str = "[fleet:compaction]/compact";

/// Two terminal-linked rows, as `sessions` holds them:
///
/// - `surfaced`, surfaced from a terminal and never sent to, whose
///   transcript holds a prompt and a reply the mirror hasn't imported
///   yet, which a turn would bring in first;
/// - `seen`, a session of Fleetify's own that was once open in a
///   terminal, and was seen there last.
///
/// The transcript lives as long as the folder this returns.
async fn terminal_linked_rows(pool: &sqlx::SqlitePool) -> (tempfile::TempDir, Session, Session) {
    insert_surfaced_session(pool, "surfaced", "Say hi", false).await;
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("conversation.jsonl");
    let lines = [
        json!({"type": "user", "uuid": "u0", "parentUuid": null, "isSidechain": false,
                   "timestamp": "2026-11-27T10:00:00.000Z",
                   "message": {"role": "user", "content": "hi from the terminal"}}),
        json!({"type": "assistant", "uuid": "u1", "parentUuid": "u0", "isSidechain": false,
                   "timestamp": "2026-11-27T10:00:05.000Z",
                   "message": {"role": "assistant", "model": "claude-test-1",
                               "content": [{"type": "text", "text": "hello"}]}}),
    ];
    std::fs::write(&transcript, lines.map(|line| format!("{line}\n")).concat()).unwrap();
    sqlx::query("UPDATE sessions SET transcript_path = ? WHERE id = 'surfaced'")
        .bind(transcript.to_str().unwrap())
        .execute(pool)
        .await
        .unwrap();
    insert_minimal_session(pool, "seen", "Fix login").await;
    sqlx::query(
        "UPDATE sessions SET external_seen_at = '2026-11-27T09:00:00+00:00', \
             external_where = 'terminal', external_state = 'idle' WHERE id = 'seen'",
    )
    .execute(pool)
    .await
    .unwrap();
    (
        dir,
        session(pool, "surfaced").await,
        session(pool, "seen").await,
    )
}

/// Whether anything of a send that got no turn stayed: the surfaced row
/// adopted, a message stored, a session start reported.
async fn assert_nothing_of_the_send_stayed(
    pool: &sqlx::SqlitePool,
    sm: &crate::session_manager::SessionManager,
) {
    assert_eq!(
        session(pool, "surfaced").await.adopted_at,
        None,
        "the row was adopted"
    );
    let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(stored, 0, "messages were stored");
    assert_eq!(sm.reported_session_starts(), Vec::<Value>::new());
}

/// R52: Enhance's rewrite and the auto-intro are prompts of Fleetify's
/// own. On a terminal-linked row they would run in the user's own CLI
/// conversation, and show there in the terminal from then on. Neither
/// gets a turn there. Enhance is told why; nobody waits for the
/// auto-intro. Neither counts as the user's send either: the row isn't
/// adopted, nothing of its transcript is imported, and nothing is
/// reported.
#[tokio::test]
async fn enhance_and_the_auto_intro_get_no_turn_on_a_terminal_linked_row() {
    let _log = crate::test_support::LogCapture::start();
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    let (_transcript, surfaced, seen) = terminal_linked_rows(&pool).await;

    let enhance = admit_send(&pool, &sm, &surfaced, &enhance_prompt("fix the test")).await;
    let intro = admit_send(&pool, &sm, &surfaced, AUTO_INTRO).await;
    let enhance_seen = admit_send(&pool, &sm, &seen, &enhance_prompt("fix the test")).await;

    // The refusal of a send, which ends the composer's wait for the
    // rewrite at once, with words the composer shows as they are. Where
    // the session is open isn't asked: what it carries of that is what
    // the row last showed.
    let refusal = |id: &str, where_: Option<&str>, state: Option<&str>| {
        Admission::Refused(json!({
            "type": "external_open",
            "session_id": id,
            "open": null,
            "where": where_,
            "state": state,
            "release": "none",
            "can_copy": false,
            "reason": "Enhance isn't available for a session from a terminal.",
        }))
    };
    assert_eq!(enhance, refusal("surfaced", None, None));
    assert_eq!(
        enhance_seen,
        refusal("seen", Some("terminal"), Some("idle"))
    );
    assert_eq!(intro, Admission::Dropped);
    assert_nothing_of_the_send_stayed(&pool, &sm).await;
}

/// R66: Fleetify doesn't compact a terminal-linked row: Claude Code
/// compacts the conversation itself. A `/compact` the user asks for
/// there gets no turn, and is refused before the guard, as Enhance is:
/// it doesn't count as the user's send. The row isn't adopted, which
/// would put it in Fleet's roster and report it from then on; nothing
/// of its transcript is imported, and nothing is reported, no session
/// start and no status change. The composer gets the failed compaction
/// it ends its wait on, with the reason.
#[tokio::test]
async fn a_compaction_the_user_asks_for_gets_no_turn_on_a_terminal_linked_row() {
    let _log = crate::test_support::LogCapture::start();
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    let (_transcript, surfaced, seen) = terminal_linked_rows(&pool).await;
    let mut statuses = sm.subscribe_status();

    let compact = admit_send(&pool, &sm, &surfaced, COMPACT).await;
    let compact_seen = admit_send(&pool, &sm, &seen, COMPACT).await;

    let refusal = |id: &str| {
        Admission::Refused(json!({
            "type": "compaction_done",
            "session_id": id,
            "provider": "claude-code",
            "pre_chars": null,
            "post_chars": null,
            "pre_message_count": null,
            "compact_at": null,
            "model": null,
            "trigger": "manual",
            "summary": null,
            "summary_message_id": null,
            "error": "Claude Code compacts this session itself.",
        }))
    };
    assert_eq!(compact, refusal("surfaced"));
    assert_eq!(compact_seen, refusal("seen"));
    assert_nothing_of_the_send_stayed(&pool, &sm).await;
    assert!(matches!(
        statuses.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

/// A prompt whose turn stopped at a sign-in card is sent again once the
/// sign-in is done, behind `RESUME_MARKER`. It is still the prompt it
/// was: an auto-intro, a `/compact` or Enhance sent again to a
/// terminal-linked row gets no turn there either, and nothing of it
/// stays, as when it was first sent.
#[tokio::test]
async fn a_hidden_prompt_sent_again_after_a_sign_in_gets_no_turn_on_a_terminal_linked_row() {
    let _log = crate::test_support::LogCapture::start();
    let home = tempfile::tempdir().unwrap();
    let _home = crate::test_support::PinnedHome::new(home.path());
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    let (_transcript, surfaced, seen) = terminal_linked_rows(&pool).await;
    let again = |prompt: &str| format!("{RESUME_MARKER}\n{prompt}");

    for row in [&surfaced, &seen] {
        let intro = admit_send(&pool, &sm, row, &again(AUTO_INTRO)).await;
        let compact = admit_send(&pool, &sm, row, &again(COMPACT)).await;
        let enhance = admit_send(&pool, &sm, row, &again(&enhance_prompt("fix the test"))).await;

        assert_eq!(intro, Admission::Dropped, "{}", row.id);
        assert!(
            matches!(&compact, Admission::Refused(event)
                    if event["error"] == cli_sessions::COMPACTION_REFUSAL),
            "{}: {compact:?}",
            row.id
        );
        assert!(
            matches!(&enhance, Admission::Refused(event)
                    if event["reason"] == cli_sessions::ENHANCE_REFUSAL),
            "{}: {enhance:?}",
            row.id
        );
    }
    assert_nothing_of_the_send_stayed(&pool, &sm).await;
}

/// Anywhere else Enhance, the auto-intro and a `/compact` run like any
/// send.
#[tokio::test]
async fn enhance_the_auto_intro_and_a_compaction_get_their_turn_on_a_session_only_fleetify_has() {
    let _log = crate::test_support::LogCapture::start();
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    insert_minimal_session(&pool, "native", "Fix login").await;
    let native = session(&pool, "native").await;

    for text in [enhance_prompt("fix the test").as_str(), AUTO_INTRO, COMPACT] {
        assert_eq!(
            admit_send(&pool, &sm, &native, text).await,
            Admission::Turn,
            "{text}"
        );
    }
}

/// A row of Fleetify's own on conversation `conv-1` whose model's
/// context is full, with a conversation long enough to compact: the
/// auto-compaction gate compacts it before its next turn. Returns its
/// messages' ids, oldest first.
async fn full_row(pool: &sqlx::SqlitePool, id: &str) -> Vec<String> {
    insert_minimal_session(pool, id, "Fix login").await;
    sqlx::query(
        "UPDATE sessions SET claude_session_id = 'conv-1', \
             model_name = 'claude-sonnet-4-6' WHERE id = ?",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    // 950k of the model's 1M tokens.
    sqlx::query(
        "INSERT INTO cost_events (id,session_id,model,input_tokens,timestamp) \
             VALUES (?,?,'claude-sonnet-4-6',950000,'2026-11-27T10:00:00+00:00')",
    )
    .bind(format!("{id}-cost"))
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    let mut ids = Vec::new();
    for n in 0..crate::services::compactor::MIN_MESSAGE_COUNT {
        let message = format!("{id}-m{n}");
        let role = if n % 2 == 0 { "user" } else { "assistant" };
        let text = format!("message {n} of the conversation, ").repeat(30);
        sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
                 VALUES (?,?,?,?,0.0,?)",
        )
        .bind(&message)
        .bind(id)
        .bind(role)
        .bind(json!([{"type": "text", "text": text}]).to_string())
        .bind(format!("2026-11-27T09:00:{n:02}+00:00"))
        .execute(pool)
        .await
        .unwrap();
        ids.push(message);
    }
    ids
}

/// What is open once the compaction of `full_row`'s row is over: its
/// conversation, in the terminal that opened it.
fn its_conversation_open_in_a_terminal() -> Vec<cli_sessions::AccountListing> {
    vec![cli_sessions::AccountListing {
        account_id: Some("system".to_string()),
        sessions: Ok(vec![cli_sessions::LiveSession {
            tool: "claude-code",
            upstream_id: "conv-1".to_string(),
            cwd: "/tmp/full".to_string(),
            where_: cli_sessions::ExternalWhere::Terminal,
            state: cli_sessions::ExternalState::Idle,
            pid: Some(4242),
            short_id: None,
            name: None,
            account_id: Some("system".to_string()),
            transcript: None,
            known_kind: true,
            surfaceable: true,
        }]),
    }]
}

/// The poller's mark on row `id`: it found the row's conversation open
/// in a terminal.
async fn link_to_a_terminal(pool: &sqlx::SqlitePool, id: &str) {
    sqlx::query(
        "UPDATE sessions SET external_seen_at = '2026-11-27T10:00:00+00:00', \
             external_where = 'terminal', external_state = 'idle' WHERE id = ?",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

/// I-A, on every platform: once the auto-compaction gate ran a
/// compaction, whatever came of it, the send is asked about again, on
/// the row as it is then. Here the compaction stands in for one whose
/// write the compactor refused: the poller links the row while it runs,
/// and nothing else changes. The send gets no turn.
#[tokio::test]
async fn a_send_is_asked_about_again_after_its_compaction_whatever_came_of_it() {
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    let messages = full_row(&pool, "full").await;
    let mut sent_to = session(&pool, "full").await;
    let db = &pool;
    let compact = move |copy: Session| async move { link_to_a_terminal(db, &copy.id).await };

    let admission = compact_if_full(&pool, &sm, &mut sent_to, compact, async {
        its_conversation_open_in_a_terminal()
    })
    .await;

    assert_eq!(
        admission,
        Admission::Refused(json!({
            "type": "external_open",
            "session_id": "full",
            "open": true,
            "where": "terminal",
            "state": "idle",
            "release": if cfg!(unix) { "auto" } else { "guided" },
            "can_copy": true,
        }))
    );
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM messages WHERE session_id = 'full' ORDER BY timestamp, rowid",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(stored, messages);
}

/// N-1: a compaction that succeeds takes the row off its conversation
/// and leaves a reseed for its next turn ([`reseed_after_compaction`]),
/// which starts a conversation of its own. The recheck after it doesn't
/// read a row made to resume one as continuing the newest conversation
/// in its folder: another session open there is no reason to refuse it.
/// The compaction here writes to the row what the compactor writes on
/// success.
#[tokio::test]
async fn a_resume_row_gets_its_turn_after_its_compaction_whatever_is_open_in_its_folder() {
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    full_row(&pool, "full").await;
    sqlx::query("UPDATE sessions SET session_mode = 'resume' WHERE id = 'full'")
        .execute(&pool)
        .await
        .unwrap();
    let mut sent_to = session(&pool, "full").await;
    let db = &pool;
    let compact = move |copy: Session| async move {
        sqlx::query(
            "UPDATE sessions SET compact_summary = 'What was done.', \
                 compact_at = '2026-11-27T10:00:00+00:00', claude_session_id = NULL, \
                 compact_reseed_pending = 1 WHERE id = ?",
        )
        .bind(&copy.id)
        .execute(db)
        .await
        .unwrap();
    };
    // Another conversation is open in a terminal, in the row's folder.
    let listings = vec![cli_sessions::AccountListing {
        account_id: Some("system".to_string()),
        sessions: Ok(vec![cli_sessions::LiveSession {
            upstream_id: "another-conversation".to_string(),
            state: cli_sessions::ExternalState::Working,
            ..its_conversation_open_in_a_terminal()[0]
                .sessions
                .clone()
                .unwrap()[0]
                .clone()
        }]),
    }];

    let admission = compact_if_full(&pool, &sm, &mut sent_to, compact, async { listings }).await;

    assert_eq!(admission, Admission::Turn);
    assert!(sent_to.compact_reseed_pending, "the turn is the reseed");
    assert_eq!(sent_to.claude_session_id, None);
}

/// The dispatch `staff-1` makes of the task `reply PONG` to `target`,
/// held there by message `task-msg`, on the model the target names.
fn dispatch_to(target: Session) -> DispatchRun {
    DispatchRun {
        caller_sid: "staff-1".to_string(),
        target,
        task: "reply PONG".to_string(),
        task_for_card: "reply PONG".to_string(),
        task_message_id: "task-msg".to_string(),
        requester: crate::services::dispatch_exec::Requester::User,
        routing: crate::services::routing::persist::RoutingResolution {
            agent: crate::services::routing::traits::AgentKind::Claude,
            model: String::new(),
            decision_id: None,
            freshly_routed: false,
            base_url_override: None,
            extra_headers: http::HeaderMap::new(),
            tool_override: None,
        },
    }
}

/// N1m1: a dispatch that can't start a turn on a row whose compaction
/// waits to reseed it leaves the row as it was, and the next turn carries
/// the summary. Here one target's folder is one Fleetify can't run in
/// (`ssh://`, which the bridge refuses before anything is spawned), and
/// the other is set to Auto, which a dispatch has no bridge for.
#[tokio::test]
async fn a_dispatch_that_cannot_start_a_turn_leaves_the_reseed_waiting() {
    let pool = fresh_pool().await;
    let sm: &'static crate::session_manager::SessionManager =
        Box::leak(Box::new(crate::session_manager::SessionManager::for_tests()));
    insert_minimal_session(&pool, "staff-1", "Staff Agent").await;
    for (id, tool, folder) in [
        ("remote", "claude-code", "ssh://host/work"),
        ("auto", "auto", "/tmp/auto"),
    ] {
        insert_minimal_session(&pool, id, "Fix login").await;
        sqlx::query(
            "UPDATE sessions SET tool = ?, project_path = ?, session_mode = 'resume', \
                 claude_session_id = NULL, compact_summary = 'What was done.', \
                 compact_reseed_pending = 1 WHERE id = ?",
        )
        .bind(tool)
        .bind(folder)
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();

        run_dispatched_task(
            pool.clone(),
            sm,
            crate::test_support::session_rt().await,
            dispatch_to(session(&pool, id).await),
        )
        .await;

        let outcome = crate::services::dispatch_exec::read_dispatch_outcome(&pool, "staff-1", id)
            .await
            .expect("a result on the caller's transcript");
        assert!(!outcome.success, "{id}: the dispatch ran");
        let after = session(&pool, id).await;
        assert!(after.compact_reseed_pending, "{id}: the reseed was taken");
        assert_eq!(after.claude_session_id, None, "{id}");
    }
}

/// Both senders build the Codex bridge from the row in one place
/// ([`codex_bridge_for`]), so a dispatched turn runs in the session's
/// sandbox override as a live turn does: the permission clamp ranks a
/// Codex target by that override.
#[tokio::test]
async fn the_codex_bridge_of_a_row_runs_in_its_sandbox_override() {
    let pool = fresh_pool().await;
    insert_minimal_session(&pool, "cx", "Codex").await;
    sqlx::query(
        "UPDATE sessions SET tool = 'codex-cli', permission_mode = 'never', \
             sandbox = 'read-only', effort = 'high' WHERE id = 'cx'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let b = codex_bridge_for(&session(&pool, "cx").await, "/tmp/cx".to_string(), false);
    assert_eq!(b.sandbox.as_deref(), Some("read-only"));
    assert_eq!(b.permission_mode, "never");
    assert_eq!(b.effort, "high");
    assert_eq!(b.project_path, "/tmp/cx");
}

/// N1m2: both senders build the Claude bridge from the row in one place
/// ([`claude_bridge_for`]). A row whose reseed waits, and that has no
/// id, runs a conversation of its own: no `--resume` and no
/// `--continue`, also when it was made to resume one. That is what the
/// guard cleared it as, without asking what is open in its folder. A
/// row that stored an id since resumes that id, and one with no reseed
/// waiting continues the newest conversation in its folder: the guard
/// judges both the same way.
#[tokio::test]
async fn the_bridge_of_a_row_whose_reseed_waits_starts_a_new_conversation() {
    let pool = fresh_pool().await;
    insert_minimal_session(&pool, "compacted", "Fix login").await;
    let argv = |row: Session| claude_bridge_for(&row, "/tmp/compacted".to_string());
    let set = |assignment: &'static str| {
        let pool = &pool;
        async move {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE sessions SET {assignment} WHERE id = 'compacted'"
            )))
            .execute(pool)
            .await
            .unwrap();
        }
    };
    let continues = |c: &[String]| c.iter().any(|a| a == "--resume" || a == "--continue");

    set("session_mode = 'resume', claude_session_id = NULL, compact_reseed_pending = 1").await;
    let reseeded = argv(session(&pool, "compacted").await).build_command(None);
    assert!(!continues(&reseeded), "{reseeded:?}");

    set("claude_session_id = 'conv-2'").await;
    let resumed = argv(session(&pool, "compacted").await).build_command(None);
    assert!(
        resumed.windows(2).any(|w| w == ["--resume", "conv-2"]),
        "{resumed:?}"
    );

    set("claude_session_id = NULL, compact_reseed_pending = 0").await;
    let continued = argv(session(&pool, "compacted").await).build_command(None);
    assert!(continued.iter().any(|a| a == "--continue"), "{continued:?}");
}

/// The turn after a compaction, from the composer or a dispatch alike,
/// starts a conversation of its own, also on a row made to resume one,
/// with the summary in front of what it sends. Building the text
/// consumes nothing; `consume_reseed` does, once. A row with no reseed
/// waiting runs its own mode and sends its text as it is.
#[tokio::test]
async fn the_turn_after_a_compaction_starts_a_new_conversation_with_the_summary() {
    let pool = fresh_pool().await;
    insert_minimal_session(&pool, "compacted", "Fix login").await;
    sqlx::query(
        "UPDATE sessions SET session_mode = 'resume', compact_summary = 'What was done.', \
             compact_reseed_pending = 1 WHERE id = 'compacted'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let compacted = session(&pool, "compacted").await;

    let sent = reseed_after_compaction(&compacted, "go on".to_string());

    assert!(sent.contains("What was done."), "{sent}");
    assert!(sent.ends_with("go on"), "{sent}");
    assert_eq!(turn_mode(&compacted), "new");
    assert!(
        session(&pool, "compacted").await.compact_reseed_pending,
        "consumed before the turn started"
    );
    consume_reseed(&pool, &compacted).await;
    let after = session(&pool, "compacted").await;
    assert!(!after.compact_reseed_pending);
    assert_eq!(
        reseed_after_compaction(&after, "and then".to_string()),
        "and then"
    );
    assert_eq!(turn_mode(&after), "resume");
}

/// I-A: the guard's answer before a turn ([`admit_send`]) comes before
/// the auto-compaction gate, and a compaction is a model call of up to
/// two minutes. The user can open the conversation in a terminal
/// meanwhile, and the poller then links the row: the compactor leaves
/// such a row as it is, on its conversation. The send is asked about
/// again after the compaction and gets no turn, which would make a
/// second writer of the conversation. Nothing of it is stored, and the
/// composer takes it back. Against a stand-in summarizer on PATH.
#[cfg(unix)]
#[expect(
    clippy::await_holding_lock,
    reason = "the locks keep PATH and the breaker to this test while the summarizer runs"
)]
#[tokio::test]
async fn a_send_whose_conversation_a_terminal_opened_during_its_compaction_gets_no_turn() {
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _breaker = crate::services::haiku_breaker::TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    crate::services::haiku_breaker::record_haiku_success();
    let pool = fresh_pool().await;
    let sm = crate::session_manager::SessionManager::for_tests();
    let messages = full_row(&pool, "full").await;
    let mut sent_to = session(&pool, "full").await;
    let delta = json!({
        "type": "stream_event",
        "event": {
            "type": "content_block_delta",
            "delta": {"type": "text_delta", "text": "What was done."},
        },
    });
    let summarizer = crate::test_support::StandInClaude::new(&format!("{delta}\n"));
    let path = summarizer.on_path();
    let db = &pool;
    let compact = move |copy: Session| async move {
        let _ = crate::services::compactor::compact_session(db, &copy.id).await;
    };

    let gate = compact_if_full(&pool, &sm, &mut sent_to, compact, async {
        its_conversation_open_in_a_terminal()
    });
    let terminal = async {
        // While the summary is written, the poller finds the
        // conversation open in a terminal.
        summarizer.pid().await;
        link_to_a_terminal(&pool, "full").await;
        summarizer.release();
    };
    let (admission, ()) = tokio::join!(gate, terminal);
    drop(path);

    assert_eq!(
        admission,
        Admission::Refused(json!({
            "type": "external_open",
            "session_id": "full",
            "open": true,
            "where": "terminal",
            "state": "idle",
            "release": "auto",
            "can_copy": true,
        }))
    );
    let after = session(&pool, "full").await;
    assert_eq!(after.claude_session_id.as_deref(), Some("conv-1"));
    assert!(!after.compact_reseed_pending, "a reseed waits");
    assert_eq!(after.compact_summary, None);
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM messages WHERE session_id = 'full' ORDER BY timestamp, rowid",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(stored, messages);
    assert_eq!(sm.reported_session_starts(), Vec::<Value>::new());
}

/// I-6: when the upstream id a turn reported can't be stored, the row
/// keeps the one it had, and its next turn resumes that conversation.
/// That is said at warn, with the session it happened to, and the error
/// as a field of its own (Dm7).
#[tokio::test]
async fn an_upstream_id_that_cannot_be_stored_is_logged_with_its_session() {
    let log = crate::test_support::LogCapture::start();
    let pool = fresh_pool().await;
    insert_minimal_session(&pool, "turn-1", "Fix login").await;
    pool.close().await;

    store_reported_upstream(&pool, "turn-1", "conv-2").await;

    let text = log.text();
    let line = text
        .lines()
        .find(|line| line.contains("could not store the upstream id"))
        .expect("the failure is logged");
    assert!(line.contains(" WARN "), "the failure is logged below warn");
    assert!(line.contains("session=turn-1"), "the line names no session");
    assert!(line.contains(" error="), "the error is no field: {line}");
}

#[test]
fn cloud_base_url_defaults_to_ollama_com() {
    // With no override in env/config, the helper returns the documented host.
    assert_eq!(
        super::ollama_cloud_base_url_from_cfg(),
        "https://ollama.com"
    );
}
