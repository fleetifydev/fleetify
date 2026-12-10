use super::*;

/// The first turn of a Staff Agent spawn the user finishes in the folder
/// picker is the staff agent's: its result reaches the staff chat, and
/// it is clamped again when admitted. "Create anyway" and the user's own
/// spawns are the user's.
#[test]
fn a_picker_spawn_kicks_off_as_the_staff_agents() {
    use crate::services::dispatch_exec::Requester;
    assert_eq!(
        spawn_kick(Some("staff-1"), false),
        (Some("staff-1"), Requester::Agent)
    );
    assert_eq!(spawn_kick(Some("staff-1"), true), (None, Requester::User));
    assert_eq!(spawn_kick(None, false), (None, Requester::User));
}
use crate::test_support::{app_state, me, ME};

/// Regression: deleting a session that has a transcript must actually
/// delete it. `messages` / `cost_events` / `session_activity` /
/// `session_memory` all reference `sessions(id)` WITHOUT cascade and the
/// pool enforces foreign keys, so the old bare `DELETE FROM sessions`
/// failed with a constraint error for any session that ever ran a turn.
/// The renderer swallowed that 500, hid the row behind its in-memory
/// tombstone, and the "deleted" session came back on the next launch.
#[tokio::test]
async fn hard_delete_removes_session_and_all_child_rows() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let sid = "del-fk-01";
    sqlx::query(
        "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,use_worktree,\
              permission_mode,session_mode,pinned,order_idx,created_at,budget_used) \
             VALUES (?,?,?,'','claude-code','claude-code','stopped',0,'default','new',0,0,\
                     '2026-01-01T00:00:00Z',0.0)",
    )
    .bind(sid)
    .bind("Doomed")
    .bind("/tmp/doomed")
    .execute(&pool)
    .await
    .unwrap();
    // One row in EVERY table that references sessions(id) — each alone was
    // enough to block the old single-statement delete.
    sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
             VALUES ('m1',?,'user','hi',0.0,'2026-01-01T00:00:01Z')",
    )
    .bind(sid)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO cost_events (id,session_id,model,cost_usd,timestamp) \
             VALUES ('c1',?,'claude-opus-5',0.01,'2026-01-01T00:00:02Z')",
    )
    .bind(sid)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO session_activity (id,session_id,kind,summary,ts) \
             VALUES ('a1',?,'status','running','2026-01-01T00:00:03Z')",
    )
    .bind(sid)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO session_memory (id,session_id,title,content,created_at) \
             VALUES ('sm1',?,'note','remember','2026-01-01T00:00:04Z')",
    )
    .bind(sid)
    .execute(&pool)
    .await
    .unwrap();

    hard_delete_session(&pool, sid)
        .await
        .expect("delete must succeed even though the session has children");

    for (table, col) in [
        ("sessions", "id"),
        ("messages", "session_id"),
        ("cost_events", "session_id"),
        ("session_activity", "session_id"),
        ("session_memory", "session_id"),
    ] {
        let (n,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM {table} WHERE {col} = ?"
        )))
        .bind(sid)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(n, 0, "{table} still holds rows for the deleted session");
    }
}

/// Deleting a row the poller surfaced must leave it behind as a
/// dismissal. With the row gone, the next tick would surface the
/// conversation again for as long as its CLI stays open.
#[tokio::test]
async fn deleting_a_surfaced_row_dismisses_it() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    for (id, origin) in [
        ("terminal", Some("cli")),
        ("background", Some("claude-bg")),
        ("plain", None),
    ] {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,origin) \
                 VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z',?)",
        )
        .bind(id)
        .bind(id)
        .bind(origin)
        .execute(&pool)
        .await
        .unwrap();
        let s = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();

        remove_session_row(&pool, &s).await.unwrap();
    }

    let left: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT id, archived_at, archived_by FROM sessions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let ids: Vec<&str> = left.iter().map(|(id, ..)| id.as_str()).collect();
    assert_eq!(ids, vec!["background", "terminal"]);
    for (id, archived_at, archived_by) in &left {
        assert!(archived_at.is_some(), "{id} is archived");
        assert_eq!(archived_by.as_deref(), Some("user"), "{id} is a dismissal");
    }
}

/// R21: a surfaced row nobody sent to from Fleetify was never Fleetify's
/// to run or to report. Removing it stops nothing and reports nothing.
#[tokio::test]
async fn removing_a_surfaced_row_nobody_adopted_stops_nothing() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let sm = SessionManager::for_tests();
    let mut status_events = sm.subscribe_status();
    for (id, origin) in [("terminal", "cli"), ("background", "claude-bg")] {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,status,created_at,origin) \
                 VALUES (?,?,'claude-code','claude-code','idle','2026-01-01T00:00:00Z',?)",
        )
        .bind(id)
        .bind(id)
        .bind(origin)
        .execute(&pool)
        .await
        .unwrap();

        let reported =
            stop_before_removal(&sm, &*crate::test_support::session_rt().await, &pool, id)
                .await
                .unwrap();

        assert!(!reported, "{id}: its end is not reported");
        let (status,): (String,) = sqlx::query_as("SELECT status FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(status, "idle", "{id}: not stopped");
    }
    // `stop_session` sends the status event and the `status_change`
    // telemetry together. No event: it never ran.
    assert!(matches!(
        status_events.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
}

/// A row of Fleetify's own that is open in a terminal right now is
/// dismissed too: deleted, it would be surfaced again within one tick.
/// Once its session has closed, a delete is a delete.
#[tokio::test]
async fn deleting_a_row_that_is_open_elsewhere_dismisses_it() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    for (id, external) in [
        (
            "open",
            "external_where = 'terminal', external_state = 'idle', \
                 external_seen_at = '2026-11-27T10:00:00+00:00'",
        ),
        (
            "closed",
            "external_seen_at = '2026-11-27T10:00:00+00:00', \
                 external_closed_at = '2026-11-27T10:00:05+00:00'",
        ),
    ] {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at) \
                 VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z')",
        )
        .bind(id)
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE sessions SET {external} WHERE id = ?"
        )))
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
        let s = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();

        remove_session_row(&pool, &s).await.unwrap();
    }

    let left: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT id, archived_at, archived_by FROM sessions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(left.len(), 1, "only the open row is left: {left:?}");
    let (id, archived_at, archived_by) = &left[0];
    assert_eq!(id, "open");
    assert!(archived_at.is_some());
    assert_eq!(archived_by.as_deref(), Some("user"));
}

/// A repo at `<tmp>/proj` with one commit and a linked worktree for the
/// session `id`, as `use_worktree` sessions get, and that session's row,
/// with `set` applied as `UPDATE sessions SET <set>` when not empty.
async fn session_in_worktree(
    pool: &sqlx::SqlitePool,
    tmp: &std::path::Path,
    id: &str,
    set: &str,
) -> (Session, std::path::PathBuf) {
    let repo = tmp.join("proj");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str], cwd: &std::path::Path| {
        let out = fleetify_core::process::command("git")
            .args(["-c", "user.name=T", "-c", "user.email=t@x"])
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "-b", "main"], &repo);
    git(&["commit", "-q", "--allow-empty", "-m", "init"], &repo);
    let wt = repo.join(".fleetify-worktrees").join(id);
    git(
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            &format!("fleet/{id}"),
            &wt.to_string_lossy(),
        ],
        &repo,
    );
    sqlx::query(
            "INSERT INTO sessions (id,title,project_path,worktree_path,worktree_branch,tool,command,created_at) \
             VALUES (?,?,?,?,?,'claude-code','claude-code','2026-01-01T00:00:00Z')",
        )
        .bind(id)
        .bind(id)
        .bind(repo.to_string_lossy().into_owned())
        .bind(wt.to_string_lossy().into_owned())
        .bind(format!("fleet/{id}"))
        .execute(pool)
        .await
        .unwrap();
    if !set.is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE sessions SET {set} WHERE id = ?"
        )))
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    }
    let s = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    (s, wt)
}

fn git_available() -> bool {
    fleetify_core::process::command("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// A clean worktree Fleetify made for the session goes with it.
#[tokio::test]
async fn deleting_a_session_removes_its_clean_worktree() {
    if !git_available() {
        return;
    }
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let (s, wt) = session_in_worktree(&pool, tmp.path(), "wt-clean", "").await;

    tear_down_workspace(&s).await;

    assert!(!wt.exists(), "the clean worktree is still there");
}

/// A worktree that still holds uncommitted work is kept: the stash the
/// sidebar makes first empties it, so work left there means the stash
/// wasn't made, and removing the worktree would lose it.
#[tokio::test]
async fn deleting_a_session_keeps_a_worktree_with_uncommitted_work() {
    if !git_available() {
        return;
    }
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let (s, wt) = session_in_worktree(&pool, tmp.path(), "wt-dirty", "").await;
    std::fs::write(wt.join("half-done.rs"), "fn main() {}\n").unwrap();

    tear_down_workspace(&s).await;

    assert!(wt.join("half-done.rs").is_file(), "the work was removed");
}

/// A session that was ever open in a terminal keeps its worktree: a
/// terminal may be at work in it, and Fleetify changes nothing in such
/// a folder on its own.
#[tokio::test]
async fn deleting_a_terminal_linked_session_keeps_its_worktree() {
    if !git_available() {
        return;
    }
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    for (id, set) in [
        ("wt-seen", "external_seen_at = '2026-11-27T10:00:00Z'"),
        ("wt-cli", "origin = 'cli'"),
    ] {
        let (s, wt) = session_in_worktree(&pool, tmp.path(), id, set).await;

        tear_down_workspace(&s).await;

        assert!(wt.is_dir(), "{id}: the worktree was removed");
    }
}

/// A row that mirrors a transcript and holds something in every table
/// that hangs off `sessions`: a message the mirror imported, one
/// Fleetify wrote, a cost, an activity and a memory. `set` is applied
/// as `UPDATE sessions SET <set>`.
async fn row_with_children(pool: &sqlx::SqlitePool, id: &str, set: &str) -> Session {
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,created_at,transcript_path,\
             transcript_offset,transcript_leaf) \
             VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z',\
                     '/home/u/.claude/projects/-home-u-p/conv.jsonl',120,'a1')",
    )
    .bind(id)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET {set} WHERE id = ?"
    )))
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    for sql in [
        "INSERT INTO messages (id,session_id,role,content,timestamp,upstream_uuid) \
             VALUES (?1 || '-m1',?1,'user','hi','2026-01-01T00:00:01Z','u1')",
        "INSERT INTO messages (id,session_id,role,content,timestamp) \
             VALUES (?1 || '-m2',?1,'user','from Fleetify','2026-01-01T00:00:02Z')",
        "INSERT INTO cost_events (id,session_id,model,cost_usd,timestamp) \
             VALUES (?1 || '-c1',?1,'claude-opus-5',0.01,'2026-01-01T00:00:03Z')",
        "INSERT INTO session_activity (id,session_id,kind,summary,ts) \
             VALUES (?1 || '-a1',?1,'status','running','2026-01-01T00:00:04Z')",
        "INSERT INTO session_memory (id,session_id,title,content,created_at) \
             VALUES (?1 || '-s1',?1,'note','remember','2026-01-01T00:00:05Z')",
    ] {
        sqlx::query(sql).bind(id).execute(pool).await.unwrap();
    }
    sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// How many rows of each table that hangs off `sessions` belong to `id`.
async fn children(pool: &sqlx::SqlitePool, id: &str) -> Vec<(&'static str, i64)> {
    let mut counts = Vec::new();
    for table in [
        "messages",
        "cost_events",
        "session_activity",
        "session_memory",
    ] {
        let (n,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM {table} WHERE session_id = ?"
        )))
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
        counts.push((table, n));
    }
    counts
}

/// R53: Delete keeps a dismissed row only as the tombstone that stops
/// the poller from surfacing its conversation again. What the row held
/// goes, as for a row deleted for real: every message, mirrored or not,
/// and every row that hangs off it. Its cursor goes too, so a row that
/// comes back reads its transcript from the start.
#[tokio::test]
async fn deleting_a_dismissed_row_takes_what_it_held() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    for (id, set) in [
        (
            "surfaced",
            "origin = 'cli', adopted_at = '2026-01-01T00:00:00Z'",
        ),
        (
            "open",
            "external_where = 'terminal', external_state = 'idle', \
                 external_seen_at = '2026-11-27T10:00:00+00:00'",
        ),
    ] {
        let s = row_with_children(&pool, id, set).await;

        remove_session_row(&pool, &s).await.unwrap();

        let left = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .expect("the row stays");
        assert!(left.archived_at.is_some(), "{id} is archived");
        assert_eq!(left.archived_by.as_deref(), Some("user"), "{id}");
        assert_eq!(
            (left.transcript_offset, left.transcript_leaf),
            (None, None),
            "{id}: no cursor"
        );
        assert_eq!(left.transcript_path, s.transcript_path, "{id}");
        for (table, n) in children(&pool, id).await {
            assert_eq!(n, 0, "{id}: {table}");
        }
    }
}

/// R54: a row whose session is open in a terminal right now is
/// dismissed, not deleted, and the session goes on where it runs: in the
/// row's worktree, with whatever it hasn't committed. Delete leaves that
/// worktree alone. Once the session has closed, the row is deleted, and
/// its worktree still stays: a terminal-linked row's folder is never
/// Fleetify's to remove, and this one holds an uncommitted edit.
#[tokio::test]
async fn deleting_a_row_open_in_a_terminal_leaves_its_worktree_alone() {
    let st = app_state().await;
    let dir = tempfile::tempdir().expect("a temp dir");
    // No repo is where the project folder would be, so a worktree is
    // taken away as a plain folder.
    let project = dir.path().join("gone");
    for (id, open) in [("open", true), ("closed", false)] {
        let worktree = dir.path().join(id);
        std::fs::create_dir(&worktree).expect("the worktree");
        std::fs::write(worktree.join("edit.rs"), "half done").expect("an edit in it");
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,project_path,\
                 worktree_path,use_worktree,external_seen_at,external_where) \
                 VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z',?,?,1,\
                         '2026-11-27T10:00:00+00:00',?)",
        )
        .bind(id)
        .bind(id)
        .bind(project.to_str().expect("a UTF-8 path"))
        .bind(worktree.to_str().expect("a UTF-8 path"))
        .bind(open.then_some("terminal"))
        .execute(&st.auth.pool)
        .await
        .unwrap();

        let Json(answer) = delete_session(State(st.clone()), me(), Path(id.to_string()))
            .await
            .expect("the row is removed");

        assert_eq!(answer["ok"], true, "{id}");
    }

    assert!(
        dir.path().join("open").join("edit.rs").is_file(),
        "the terminal's worktree stays as it was"
    );
    assert!(
        dir.path().join("closed").join("edit.rs").is_file(),
        "a closed terminal row's worktree stays too"
    );
    let left: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT id, archived_by FROM sessions")
            .fetch_all(&st.auth.pool)
            .await
            .unwrap();
    assert_eq!(left, [("open".to_string(), Some("user".to_string()))]);
}

/// A transcript a terminal's `claude` wrote: one exchange, two entries.
fn exchange() -> String {
    let prompt = json!({
        "type": "user", "uuid": "u1", "parentUuid": null, "isSidechain": false,
        "timestamp": "2026-11-27T09:59:00.000Z",
        "message": {"role": "user", "content": "Fix the login page"},
    });
    let reply = json!({
        "type": "assistant", "uuid": "a1", "parentUuid": "u1", "isSidechain": false,
        "timestamp": "2026-11-27T09:59:30.000Z",
        "message": {
            "role": "assistant", "model": "claude-test-1",
            "content": [{"type": "text", "text": "Done."}],
        },
    });
    format!("{prompt}\n{reply}\n")
}

/// R53: the import tick lists the rows it mirrors, then reads them one
/// by one. A row the user deletes in between is reached as Delete left
/// it: archived, emptied and without a cursor. The tick must neither
/// read the whole transcript into it again nor give it a cursor back.
#[tokio::test]
async fn a_row_deleted_after_the_import_tick_listed_it_stays_empty() {
    use crate::services::cli_sessions::importer;
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let sm = SessionManager::for_tests();
    let dir = tempfile::tempdir().expect("a temp dir");
    let transcript = dir.path().join("conv.jsonl");
    std::fs::write(&transcript, exchange()).expect("write the transcript");
    // A row surfaced from a terminal that is still open, mirrored so far.
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,created_at,origin,claude_session_id,\
             external_where,external_seen_at,transcript_path) \
             VALUES ('surfaced','surfaced','claude-code','claude-code','2026-11-27T09:00:00Z',\
                     'cli','conv','terminal','2026-11-27T10:00:00+00:00',?)",
    )
    .bind(transcript.to_str().expect("a UTF-8 path"))
    .execute(&pool)
    .await
    .unwrap();
    let mirrored = importer::import_listed(&pool, &sm, "surfaced").await;
    assert_eq!(mirrored.expect("the first import"), 2);

    empty_and_dismiss(&pool, "surfaced")
        .await
        .expect("the user's Delete");
    let imported = importer::import_listed(&pool, &sm, "surfaced")
        .await
        .expect("the tick reaches the row");

    assert_eq!(imported, 0);
    for (table, n) in children(&pool, "surfaced").await {
        assert_eq!(n, 0, "{table}");
    }
    let left = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = 'surfaced'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((left.transcript_offset, left.transcript_leaf), (None, None));
    assert_eq!(left.archived_by.as_deref(), Some("user"));
}

/// Archive is a dismissal too, and keeps everything: only Delete
/// empties a row.
#[tokio::test]
async fn archiving_a_surfaced_row_keeps_what_it_holds() {
    let st = app_state().await;
    let s = row_with_children(&st.auth.pool, "surfaced", "origin = 'cli'").await;

    let Json(answer) = archive_session(State(st.clone()), me(), Path(s.id.clone()))
        .await
        .expect("the row is archived");

    assert_eq!(answer["ok"], true);
    let left = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&s.id)
        .fetch_one(&st.auth.pool)
        .await
        .unwrap();
    assert_eq!(left.archived_by.as_deref(), Some("user"));
    assert_eq!(
        (left.transcript_offset, left.transcript_leaf),
        (Some(120), Some("a1".to_string()))
    );
    assert_eq!(
        children(&st.auth.pool, &s.id).await,
        [
            ("messages", 2),
            ("cost_events", 1),
            ("session_activity", 1),
            ("session_memory", 1)
        ]
    );
}

/// Reset gives up the CLI conversation a session is on, so that its next
/// turn starts a new one. A terminal-linked row has to stay on its
/// conversation, so for it a reset is only the way out of a stuck status.
#[tokio::test]
async fn resetting_a_linked_row_keeps_its_cli_conversation() {
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    for (id, origin, seen_at, kept) in [
        ("terminal", Some("cli"), None, Some("conv")),
        ("background", Some("claude-bg"), None, Some("conv")),
        (
            "seen",
            None,
            Some("2026-11-27T10:00:00+00:00"),
            Some("conv"),
        ),
        ("plain", None, None, None),
    ] {
        sqlx::query(
            "INSERT INTO sessions \
                 (id,title,tool,command,status,created_at,origin,claude_session_id,\
                  external_seen_at) \
                 VALUES (?,?,'claude-code','claude-code','error','2026-01-01T00:00:00Z',?,\
                         'conv',?)",
        )
        .bind(id)
        .bind(id)
        .bind(origin)
        .bind(seen_at)
        .execute(&pool)
        .await
        .unwrap();

        let returned = reset_row(&pool, id).await.unwrap();

        assert_eq!(returned.as_deref(), kept, "{id}: what the caller is told");
        let (status, upstream): (String, Option<String>) =
            sqlx::query_as("SELECT status, claude_session_id FROM sessions WHERE id = ?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "idle", "{id}");
        assert_eq!(upstream.as_deref(), kept, "{id}: what the row holds");
    }
}

/// A row of Fleetify's own on conversation `conv-1`, with one message.
/// `set` is applied as `UPDATE sessions SET <set>`.
async fn row_on_a_conversation(pool: &sqlx::SqlitePool, id: &str, set: &str) {
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,created_at,claude_session_id) \
             VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z','conv-1')",
    )
    .bind(id)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,timestamp) \
             VALUES (?1 || '-m1',?1,'user','hi','2026-01-01T00:00:01Z')",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    if !set.is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE sessions SET {set} WHERE id = ?"
        )))
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    }
}

/// What `id` holds: its upstream id and how many messages.
async fn conversation_and_messages(pool: &sqlx::SqlitePool, id: &str) -> (Option<String>, i64) {
    let upstream = sqlx::query_scalar("SELECT claude_session_id FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    let messages = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE session_id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    (upstream, messages)
}

/// Clear empties a session and takes it off its CLI conversation. A
/// terminal-linked row mirrors that conversation and refuses, with the
/// words a move to another provider gets.
#[tokio::test]
async fn clear_empties_a_session_of_fleetifys_own_and_refuses_a_linked_one() {
    let st = app_state().await;
    row_on_a_conversation(&st.auth.pool, "plain", "").await;
    row_on_a_conversation(&st.auth.pool, "linked", "origin = 'cli'").await;

    let Json(cleared) = clear_messages(State(st.clone()), me(), Path("plain".to_string()))
        .await
        .expect("the session is cleared");
    let refused = clear_messages(State(st.clone()), me(), Path("linked".to_string())).await;

    assert_eq!(cleared, json!({"ok": true}));
    assert_eq!(
        conversation_and_messages(&st.auth.pool, "plain").await,
        (None, 0)
    );
    let Err(ApiError::Conflict(answer)) = refused else {
        panic!("a linked row is cleared: {refused:?}");
    };
    assert_eq!(
        answer,
        json!({
            "error": "linked_to_cli",
            "message": "This session mirrors a CLI conversation. Start a new session instead.",
        })
    );
    assert_eq!(
        conversation_and_messages(&st.auth.pool, "linked").await,
        (Some("conv-1".to_string()), 1)
    );
}

/// I-9: Clear reads the row, then clears it. When the poller links the
/// row in between, because the user opened its conversation in a
/// terminal, the row keeps its conversation and its messages: the clear
/// checks the row as it is when it writes.
#[tokio::test]
async fn clear_leaves_a_row_alone_that_became_terminal_linked_after_it_was_read() {
    let st = app_state().await;
    row_on_a_conversation(&st.auth.pool, "row", "").await;
    // What Clear reads first: a row of Fleetify's own.
    let read = owned(&st, "row", ME).await.unwrap();
    assert!(!cli_sessions::is_terminal_linked(&read));
    // The poller finds the conversation open in a terminal.
    sqlx::query(
        "UPDATE sessions SET external_seen_at = '2026-11-27T10:00:00+00:00', \
             external_where = 'terminal' WHERE id = 'row'",
    )
    .execute(&st.auth.pool)
    .await
    .unwrap();

    let cleared = clear_unlinked(&st.auth.pool, "row").await.unwrap();

    assert_eq!(cleared, Cleared::Linked);
    assert_eq!(
        conversation_and_messages(&st.auth.pool, "row").await,
        (Some("conv-1".to_string()), 1)
    );
}

/// Dm6: a row that is deleted between Clear's read of it and the clear
/// is gone, not linked: the answer is a 404, not the linked row's 409.
#[tokio::test]
async fn clear_tells_a_row_deleted_after_it_was_read_from_a_linked_one() {
    let st = app_state().await;
    row_on_a_conversation(&st.auth.pool, "row", "").await;
    owned(&st, "row", ME).await.unwrap();
    for sql in [
        "DELETE FROM messages WHERE session_id = 'row'",
        "DELETE FROM sessions WHERE id = 'row'",
    ] {
        sqlx::query(sql).execute(&st.auth.pool).await.unwrap();
    }

    let cleared = clear_unlinked(&st.auth.pool, "row").await.unwrap();

    assert_eq!(cleared, Cleared::Gone);
}

/// The session's diff card runs git in the session's folder: none of the
/// commands that folder's git config names runs.
#[tokio::test]
async fn the_diff_card_runs_no_command_the_folders_git_config_names() {
    let tmp = tempfile::tempdir().unwrap();
    let trap = fleetify_core::git::trap::TrapRepo::create(tmp.path());
    let r = git_working_diff(trap.repo.to_str().unwrap()).await;
    assert!(r.is_repo);
    assert_eq!(r.file_count, 4);
    assert!(r.diff.contains("+two"), "{}", r.diff);
    trap.assert_untouched("the diff card");
}

#[tokio::test]
async fn working_diff_reports_changes_and_flags_non_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let run = |args: &[&str]| {
        fleetify_core::process::command("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "t@t.t"]);
    run(&["config", "user.name", "t"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-qm", "init"]);
    std::fs::write(repo.join("a.txt"), "two\n").unwrap();

    let r = git_working_diff(repo.to_str().unwrap()).await;
    assert!(r.is_repo);
    assert_eq!(r.file_count, 1);
    assert!(r.diff.contains("a.txt"));

    // Empty cwd → not a usable repo (deterministic; avoids depending on
    // whether the OS temp dir happens to sit inside a git work tree).
    let nr = git_working_diff("").await;
    assert!(!nr.is_repo);
    assert_eq!(nr.file_count, 0);
}

#[test]
fn claude_memory_files_collect_and_omit_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = tmp.path().join("proj");
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(proj.join("CLAUDE.md"), "# project rules").unwrap();
    std::fs::write(home.join(".claude").join("CLAUDE.md"), "# global rules").unwrap();

    let files = collect_claude_memory_files(proj.to_str().unwrap(), home.to_str().unwrap());
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["scope"], "project");
    assert!(files[0]["content"]
        .as_str()
        .unwrap()
        .contains("project rules"));
    assert_eq!(files[1]["scope"], "user");

    // Missing project CLAUDE.md → omitted (only the user file remains).
    let empty = tmp.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let only_user = collect_claude_memory_files(empty.to_str().unwrap(), home.to_str().unwrap());
    assert_eq!(only_user.len(), 1);
    assert_eq!(only_user[0]["scope"], "user");
}

#[test]
fn rest_repos_to_gh_shape_maps_fields_and_keeps_org_repos() {
    // Raw `gh api /user/repos` payload: a personal repo and an ORG repo.
    // The org repo must survive (the reason we moved off `gh repo list`),
    // REST field names must map to the renderer's `GhRepo` shape, and the
    // result must be newest-first.
    let raw: Vec<Value> = serde_json::from_str(
            r#"[
                {"full_name":"me/personal","description":null,"html_url":"https://github.com/me/personal","ssh_url":"git@github.com:me/personal.git","private":false,"updated_at":"2024-01-01T00:00:00Z"},
                {"full_name":"acme/widget","description":"org repo","html_url":"https://github.com/acme/widget","ssh_url":"git@github.com:acme/widget.git","private":true,"updated_at":"2026-01-01T00:00:00Z"}
            ]"#,
        )
        .unwrap();
    let out = rest_repos_to_gh_shape(&raw);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0]["nameWithOwner"], "acme/widget"); // newest first
    assert_eq!(out[0]["isPrivate"], true);
    assert_eq!(out[0]["url"], "https://github.com/acme/widget");
    assert_eq!(out[0]["sshUrl"], "git@github.com:acme/widget.git");
    assert_eq!(out[1]["nameWithOwner"], "me/personal");
    assert_eq!(out[1]["description"], Value::Null);
}

#[test]
fn rest_repos_to_gh_shape_dedupes_and_skips_nameless() {
    let raw: Vec<Value> = serde_json::from_str(
            r#"[
                {"full_name":"o/dup","html_url":"u","ssh_url":"s","private":false,"updated_at":"2025-01-01T00:00:00Z"},
                {"full_name":"o/dup","html_url":"u","ssh_url":"s","private":false,"updated_at":"2025-01-01T00:00:00Z"},
                {"html_url":"x","ssh_url":"y","private":false,"updated_at":"2025-01-01T00:00:00Z"}
            ]"#,
        )
        .unwrap();
    let out = rest_repos_to_gh_shape(&raw);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0]["nameWithOwner"], "o/dup");
}

/// Session rules materialize a fenced block into the session's working-dir
/// `CLAUDE.md` (in-place project path here) and strip cleanly when cleared.
#[tokio::test]
async fn session_rules_materialize_and_strip_in_project_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let id = "rules-rt-01";
    sqlx::query(
        "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,use_worktree,\
              permission_mode,session_mode,pinned,order_idx,created_at,budget_used) \
             VALUES (?,?,?,'','claude-code','claude-code','idle',0,'default','new',0,0,\
                     '2026-01-01T00:00:00Z',0.0)",
    )
    .bind(id)
    .bind("Rules RT")
    .bind(proj.to_string_lossy().as_ref())
    .execute(&pool)
    .await
    .unwrap();
    let s = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();

    apply_session_rules(&s, "Always run tests before commit.");
    let claude = proj.join("CLAUDE.md");
    let txt = std::fs::read_to_string(&claude).unwrap();
    assert!(txt.contains("Always run tests before commit."));
    assert!(txt.contains("fleetify:rule:session-rules-rt-01 START"));

    apply_session_rules(&s, "");
    let txt2 = std::fs::read_to_string(&claude).unwrap_or_default();
    assert!(!txt2.contains("Always run tests before commit."));
    assert!(!txt2.contains("fleetify:rule"));
}
