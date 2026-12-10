use super::*;

async fn pool() -> SqlitePool {
    crate::db::init_pool("sqlite::memory:")
        .await
        .expect("open in-memory db")
}

/// A row with only the NOT NULL columns of `sessions` that have no default.
async fn insert_session(pool: &SqlitePool, id: &str, origin: Option<&str>) {
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,created_at,origin) \
             VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z',?)",
    )
    .bind(id)
    .bind(id)
    .bind(origin)
    .execute(pool)
    .await
    .expect("insert session row");
}

async fn insert_message(
    pool: &SqlitePool,
    id: &str,
    session_id: &str,
    upstream_uuid: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,timestamp,upstream_uuid) \
             VALUES (?,?,'user','[]','2026-01-01T00:00:00Z',?)",
    )
    .bind(id)
    .bind(session_id)
    .bind(upstream_uuid)
    .execute(pool)
    .await
    .map(|_| ())
}

#[tokio::test]
async fn terminal_linked_rule_matches_sql_and_rust() {
    let pool = pool().await;
    insert_session(&pool, "a", Some("cli")).await;
    insert_session(&pool, "b", Some("claude-bg")).await;
    insert_session(&pool, "c", None).await;
    insert_session(&pool, "d", None).await;
    sqlx::query("UPDATE sessions SET external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'c'")
        .execute(&pool)
        .await
        .expect("mark c as seen open elsewhere");

    let ids: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM sessions WHERE {TERMINAL_LINKED_SQL} ORDER BY id"
    )))
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(ids, vec!["a", "b", "c"]);
    // The other way round, a row of Fleetify's own with a NULL origin
    // included.
    let ids: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM sessions WHERE {NOT_TERMINAL_LINKED_SQL} ORDER BY id"
    )))
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(ids, vec!["d"]);

    let rows = sqlx::query_as::<_, Session>("SELECT * FROM sessions ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    let linked: Vec<bool> = rows.iter().map(is_terminal_linked).collect();
    assert_eq!(linked, vec![true, true, true, false]);
}

#[tokio::test]
async fn only_a_surfaced_row_nobody_sent_to_is_unadopted() {
    let pool = pool().await;
    insert_session(&pool, "a", Some("cli")).await;
    insert_session(&pool, "b", Some("claude-bg")).await;
    insert_session(&pool, "c", Some("cli")).await;
    insert_session(&pool, "d", None).await;
    insert_session(&pool, "e", None).await;
    for set in [
        "adopted_at = '2026-11-27T00:00:00Z' WHERE id = 'c'",
        // One of Fleetify's own that was open in a terminal.
        "external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'e'",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE sessions SET {set}")))
            .execute(&pool)
            .await
            .expect("update row");
    }

    let rows = sqlx::query_as::<_, Session>("SELECT * FROM sessions ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    let unadopted: Vec<bool> = rows.iter().map(is_unadopted).collect();
    assert_eq!(unadopted, vec![true, true, false, false, false]);

    // The same rule in SQL, as a filter and as a value. It is never
    // NULL, also not for a row whose origin is.
    let ids: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM sessions WHERE {UNADOPTED_SQL} ORDER BY id"
    )))
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(ids, vec!["a", "b"]);
    let values: Vec<Option<i64>> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT {UNADOPTED_SQL} FROM sessions ORDER BY id"
    )))
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(values, [1, 1, 0, 0, 0].map(Some));
}

#[tokio::test]
async fn untouched_rule_excludes_adopted_viewed_and_pinned_rows() {
    let pool = pool().await;
    for id in ["a", "b", "c", "d"] {
        insert_session(&pool, id, Some("cli")).await;
    }
    for set in [
        "adopted_at = '2026-11-27T00:00:00Z' WHERE id = 'b'",
        "viewed_at = '2026-11-27T00:00:00Z' WHERE id = 'c'",
        "pinned = 1 WHERE id = 'd'",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE sessions SET {set}")))
            .execute(&pool)
            .await
            .expect("touch row");
    }

    let ids: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM sessions WHERE {UNTOUCHED_SQL} ORDER BY id"
    )))
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(ids, vec!["a"]);
}

#[tokio::test]
async fn roster_leaves_out_rows_open_elsewhere_and_surfaced_rows_nobody_sent_to() {
    let pool = pool().await;
    // In: one of Fleetify's own, one of its own that was open in a
    // terminal and is closed again, and a surfaced row the user sent to.
    insert_session(&pool, "in-own", None).await;
    insert_session(&pool, "in-own-closed", None).await;
    insert_session(&pool, "in-adopted", Some("cli")).await;
    // Out: whatever is open elsewhere now, and a surfaced row nobody
    // sent to, of either origin.
    insert_session(&pool, "out-own-open", None).await;
    insert_session(&pool, "out-adopted-open", Some("cli")).await;
    insert_session(&pool, "out-cli", Some("cli")).await;
    insert_session(&pool, "out-bg", Some("claude-bg")).await;
    for set in [
        "adopted_at = '2026-11-27T00:00:00Z' WHERE id IN ('in-adopted', 'out-adopted-open')",
        "external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'in-own-closed'",
        "external_where = 'terminal' WHERE id = 'out-own-open'",
        "external_where = 'background' WHERE id = 'out-adopted-open'",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE sessions SET {set}")))
            .execute(&pool)
            .await
            .expect("update row");
    }

    let ids: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM sessions WHERE {ROSTER_ELIGIBLE_SQL} ORDER BY id"
    )))
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(ids, vec!["in-adopted", "in-own", "in-own-closed"]);
}

/// R45: opening a session makes a git repo of a folder that is none,
/// for a folder the user picked in Fleetify. The folder of a
/// terminal-linked row is told apart by this.
#[tokio::test]
async fn the_folder_of_a_terminal_linked_row_is_told_apart() {
    let pool = pool().await;
    for (id, origin, folder) in [
        ("surfaced", Some("cli"), "/home/u/notes"),
        ("background", Some("claude-bg"), "/home/u/bg/"),
        ("seen-open", None, "/home/u/seen"),
        ("archived", Some("cli"), "/home/u/archived"),
        ("own", None, "/home/u/own"),
        // Fleet's own row has no folder. Linked or not, that is not
        // "every folder".
        ("no-folder", Some("cli"), ""),
    ] {
        insert_session(&pool, id, origin).await;
        sqlx::query("UPDATE sessions SET project_path = ? WHERE id = ?")
            .bind(folder)
            .bind(id)
            .execute(&pool)
            .await
            .expect("set the folder");
    }
    for set in [
        "external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'seen-open'",
        "archived_at = '2026-11-28T00:00:00Z', archived_by = 'auto' WHERE id = 'archived'",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE sessions SET {set}")))
            .execute(&pool)
            .await
            .expect("update row");
    }

    for (folder, linked) in [
        ("/home/u/notes", true),
        // However either side spells the end of the path.
        ("/home/u/notes/", true),
        ("/home/u/bg", true),
        ("/home/u/seen", true),
        ("/home/u/archived", true),
        // A folder only Fleetify's own sessions use, and one no row has.
        ("/home/u/own", false),
        ("/home/u/elsewhere", false),
        // Not a folder inside one, nor the one it is in.
        ("/home/u/notes/drafts", false),
        ("/home/u", false),
        ("", false),
    ] {
        assert_eq!(
            linked_folder_in(&pool, folder).await.expect("ask the rows"),
            linked,
            "{folder:?}"
        );
    }
}

/// R56: the lock is about the folder, however the shell and the CLI
/// spell it. A linked row keeps the folder exactly as the CLI reported
/// it, and the shell asks with the folder the renderer has. Separators
/// may differ, and so may case on Windows and macOS, whose file systems
/// ignore it. On Linux, case makes another folder.
#[tokio::test]
async fn two_spellings_of_a_linked_folder_are_one_folder() {
    let pool = pool().await;
    let case_blind = cfg!(any(windows, target_os = "macos"));
    for (id, folder) in [
        ("forward", "C:/work/app"),
        ("back", r"D:\work\site\"),
        ("cased", "/home/u/Notes"),
    ] {
        insert_session(&pool, id, Some("cli")).await;
        row(&pool, id, &format!("project_path = '{folder}'")).await;
    }

    for (asked, linked) in [
        (r"C:\work\app", true),
        (r"C:\work\app\", true),
        ("C:/work/app/", true),
        (r"c:\work\app", case_blind),
        ("D:/work/site", true),
        (r"d:\work\site", case_blind),
        ("/home/u/Notes/", true),
        ("/home/u/notes", case_blind),
        ("C:/work/app2", false),
    ] {
        assert_eq!(
            linked_folder_in(&pool, asked).await.expect("ask the rows"),
            linked,
            "{asked:?}"
        );
    }
}

/// A folder reached through a link is the folder it leads to: what the
/// CLI reports is where it runs, and the renderer may hold the link.
#[cfg(unix)]
#[tokio::test]
async fn a_linked_folder_reached_through_a_link_is_one_folder() {
    let pool = pool().await;
    let dir = tempfile::tempdir().expect("a temp dir");
    let real = dir.path().join("real");
    std::fs::create_dir(&real).expect("the folder");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("a link to it");
    let (real, link) = (
        real.to_str().expect("a UTF-8 path"),
        link.to_str().expect("a UTF-8 path"),
    );

    for (stored, asked) in [(real, link), (link, real)] {
        sqlx::query("DELETE FROM sessions")
            .execute(&pool)
            .await
            .expect("start over");
        insert_session(&pool, "surfaced", Some("cli")).await;
        sqlx::query("UPDATE sessions SET project_path = ? WHERE id = 'surfaced'")
            .bind(stored)
            .execute(&pool)
            .await
            .expect("set the folder");

        assert!(
            linked_folder_in(&pool, asked).await.expect("ask the rows"),
            "stored as {stored:?}, asked as {asked:?}"
        );
    }
}

#[tokio::test]
async fn upstream_uuid_is_unique_per_session_only() {
    let pool = pool().await;
    insert_session(&pool, "s1", None).await;
    insert_session(&pool, "s2", None).await;

    insert_message(&pool, "m1", "s1", Some("u1"))
        .await
        .expect("first u1 in s1");
    match insert_message(&pool, "m2", "s1", Some("u1")).await {
        Err(sqlx::Error::Database(db)) => assert!(db.is_unique_violation(), "{db}"),
        other => panic!("second u1 in s1 must hit the unique index, got {other:?}"),
    }

    insert_message(&pool, "m3", "s2", Some("u1"))
        .await
        .expect("the same upstream_uuid in another session");
    insert_message(&pool, "m4", "s1", None)
        .await
        .expect("first NULL upstream_uuid in s1");
    insert_message(&pool, "m5", "s1", None)
        .await
        .expect("second NULL upstream_uuid in s1");
}

/// The row `id`, after `set` is applied to it.
async fn row(pool: &SqlitePool, id: &str, set: &str) -> Session {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET {set} WHERE id = ?"
    )))
    .bind(id)
    .execute(pool)
    .await
    .expect("update row");
    sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("the row exists")
}

/// `id`'s status and upstream id.
async fn status_and_upstream(pool: &SqlitePool, id: &str) -> (String, Option<String>) {
    sqlx::query_as("SELECT status, claude_session_id FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("the row exists")
}

/// One row of each kind, each on the conversation `conv`: `surfaced`
/// (the poller made it), `seen` (one of Fleetify's own that was open in a
/// terminal once) and `plain`.
async fn one_row_of_each_kind(pool: &SqlitePool) -> [Session; 3] {
    insert_session(pool, "surfaced", Some("cli")).await;
    insert_session(pool, "seen", None).await;
    insert_session(pool, "plain", None).await;
    [
        row(pool, "surfaced", "claude_session_id = 'conv'").await,
        row(
            pool,
            "seen",
            "claude_session_id = 'conv', external_seen_at = '2026-11-27T00:00:00Z'",
        )
        .await,
        row(pool, "plain", "claude_session_id = 'conv'").await,
    ]
}

#[tokio::test]
async fn linked_rows_refuse_provider_switch_and_keep_their_id() {
    let pool = pool().await;
    let [surfaced, seen, plain] = one_row_of_each_kind(&pool).await;

    for linked in [&surfaced, &seen] {
        let id = &linked.id;
        // Another provider, with or without an upstream id next to it.
        for upstream in [None, Some(None), Some(Some("conv")), Some(Some("other"))] {
            assert_eq!(
                linked_row_patch(linked, Some("codex-cli"), upstream, None, None),
                LinkedPatch::Refuse,
                "{id}: to codex-cli with upstream {upstream:?}"
            );
        }
        // The row's own provider, or none: only the id is in question.
        for tool in [None, Some("claude-code")] {
            for upstream in [Some(None), Some(Some("other"))] {
                assert_eq!(
                    linked_row_patch(linked, tool, upstream, None, None),
                    LinkedPatch::IgnoreUpstream,
                    "{id}: tool {tool:?} with upstream {upstream:?}"
                );
            }
            for upstream in [None, Some(Some("conv"))] {
                assert_eq!(
                    linked_row_patch(linked, tool, upstream, None, None),
                    LinkedPatch::Allow,
                    "{id}: tool {tool:?} with upstream {upstream:?}"
                );
            }
        }
    }

    for tool in [None, Some("claude-code"), Some("codex-cli")] {
        for upstream in [None, Some(None), Some(Some("conv")), Some(Some("other"))] {
            assert_eq!(
                linked_row_patch(&plain, tool, upstream, None, None),
                LinkedPatch::Allow,
                "plain: tool {tool:?} with upstream {upstream:?}"
            );
        }
    }
}

/// R34: Claude Code keeps a conversation under the folder and the account
/// it was started in. A linked row that moved to another of either
/// could not find its conversation again.
#[tokio::test]
async fn linked_rows_refuse_a_move_to_another_folder_or_account() {
    let pool = pool().await;
    one_row_of_each_kind(&pool).await;
    let at = "project_path = '/work/app', account_id = 'system'";
    let surfaced = row(&pool, "surfaced", at).await;
    let seen = row(&pool, "seen", at).await;
    let plain = row(&pool, "plain", at).await;

    for linked in [&surfaced, &seen] {
        let id = &linked.id;
        let patch = |folder, account| linked_row_patch(linked, None, None, folder, account);
        assert_eq!(
            patch(Some("/work/other"), None),
            LinkedPatch::Refuse,
            "{id}: to another folder"
        );
        assert_eq!(
            patch(None, Some("work")),
            LinkedPatch::Refuse,
            "{id}: to another account"
        );
        assert_eq!(
            patch(Some("/work/other"), Some("work")),
            LinkedPatch::Refuse,
            "{id}: to another folder and account"
        );
        // The values it has, patched again, move nothing.
        for (case, folder, account) in [
            ("its folder", Some("/work/app"), None),
            ("its account", None, Some("system")),
            ("both", Some("/work/app"), Some("system")),
        ] {
            assert_eq!(patch(folder, account), LinkedPatch::Allow, "{id}: {case}");
        }
        // A move is refused as a whole, whatever else the patch holds.
        assert_eq!(
            linked_row_patch(
                linked,
                Some("claude-code"),
                Some(Some("other")),
                Some("/work/other"),
                Some("system"),
            ),
            LinkedPatch::Refuse,
            "{id}: to another folder, with another upstream id"
        );
        // Where it stays, only the id is in question, as before.
        assert_eq!(
            linked_row_patch(
                linked,
                None,
                Some(Some("other")),
                Some("/work/app"),
                Some("system"),
            ),
            LinkedPatch::IgnoreUpstream,
            "{id}: in place, with another upstream id"
        );
    }

    // A row without an account follows the user's main account. Pinning
    // it to one, System too, is a move.
    let follows = row(&pool, "surfaced", "account_id = NULL").await;
    assert_eq!(
        linked_row_patch(&follows, None, None, None, Some("system")),
        LinkedPatch::Refuse
    );

    for folder in [None, Some("/work/app"), Some("/work/other")] {
        for (n, account) in [None, Some("system"), Some("work")].into_iter().enumerate() {
            assert_eq!(
                linked_row_patch(&plain, None, None, folder, account),
                LinkedPatch::Allow,
                "plain: folder {folder:?}, account case {n}"
            );
        }
    }
}

#[test]
fn auto_compaction_skips_linked_rows() {
    assert!(should_auto_compact(Some(0.95), true, false, false));
    assert!(!should_auto_compact(Some(0.95), true, false, true));
    assert!(!should_auto_compact(Some(0.50), true, false, false));
    // What kept it from firing before still does.
    assert!(!should_auto_compact(Some(0.95), false, false, false));
    assert!(!should_auto_compact(Some(0.95), true, true, false));
    assert!(!should_auto_compact(None, true, false, false));
    // It fires from the threshold on, as the fill is measured (an `f32`).
    let at = |fill: f32| should_auto_compact(Some(f64::from(fill)), true, false, false);
    assert!(at(AUTO_COMPACT_THRESHOLD));
    assert!(!at(AUTO_COMPACT_THRESHOLD - 0.01));
}

#[tokio::test]
async fn manual_compaction_is_refused_on_linked_rows_only() {
    let pool = pool().await;
    let [surfaced, seen, plain] = one_row_of_each_kind(&pool).await;

    for linked in [&surfaced, &seen] {
        assert_eq!(
            compaction_refusal(linked),
            Some("Claude Code compacts this session itself."),
            "{}",
            linked.id
        );
    }
    assert_eq!(compaction_refusal(&plain), None);
}

/// R32: the id a turn reports never re-points a terminal-linked row.
#[tokio::test]
async fn a_turns_upstream_id_never_repoints_a_linked_row() {
    let logs = crate::test_support::LogCapture::start();
    let pool = pool().await;
    one_row_of_each_kind(&pool).await;
    // A linked row that has no id yet: its first turn gives it one.
    insert_session(&pool, "new", Some("cli")).await;

    for id in ["surfaced", "seen", "plain", "new"] {
        store_turn_upstream(&pool, id, "other")
            .await
            .expect("the statement runs");
    }

    for (id, holds) in [
        ("surfaced", "conv"),
        ("seen", "conv"),
        ("plain", "other"),
        ("new", "other"),
    ] {
        let (_, upstream) = status_and_upstream(&pool, id).await;
        assert_eq!(upstream.as_deref(), Some(holds), "{id}");
    }

    // Once it has one, that is the one it keeps.
    store_turn_upstream(&pool, "new", "another")
        .await
        .expect("the statement runs");
    let (_, upstream) = status_and_upstream(&pool, "new").await;
    assert_eq!(upstream.as_deref(), Some("other"));

    // Each id that was not stored is in the log, and no other.
    let logged = logs.text();
    let not_stored: Vec<&str> = logged
        .lines()
        .filter(|line| line.contains("the id its turn reported is not stored"))
        .collect();
    assert_eq!(not_stored.len(), 3, "{logged}");
    for (line, session, reported) in [
        (not_stored[0], "surfaced", "other"),
        (not_stored[1], "seen", "other"),
        (not_stored[2], "new", "another"),
    ] {
        assert!(line.contains("DEBUG"), "{line}");
        assert!(line.contains(&format!("session={session}")), "{line}");
        assert!(line.contains(&format!("reported={reported}")), "{line}");
    }
}

#[tokio::test]
async fn startup_error_reset_keeps_linked_ids() {
    let pool = pool().await;
    one_row_of_each_kind(&pool).await;
    sqlx::query("UPDATE sessions SET status = 'error'")
        .execute(&pool)
        .await
        .expect("every row ended in an error");
    // A row that is fine is none of the reset's business.
    insert_session(&pool, "fine", None).await;
    row(
        &pool,
        "fine",
        "claude_session_id = 'conv', status = 'stopped'",
    )
    .await;

    crate::reset_errored_sessions(&pool)
        .await
        .expect("the reset runs");

    let idle = |upstream: Option<&str>| ("idle".to_string(), upstream.map(String::from));
    assert_eq!(
        status_and_upstream(&pool, "surfaced").await,
        idle(Some("conv"))
    );
    assert_eq!(status_and_upstream(&pool, "seen").await, idle(Some("conv")));
    assert_eq!(status_and_upstream(&pool, "plain").await, idle(None));
    assert_eq!(
        status_and_upstream(&pool, "fine").await,
        ("stopped".to_string(), Some("conv".to_string()))
    );
}

#[test]
fn external_enums_use_the_stored_strings() {
    assert_eq!(ExternalWhere::Terminal.as_str(), "terminal");
    assert_eq!(ExternalWhere::Background.as_str(), "background");
    assert_eq!(ExternalState::Working.as_str(), "working");
    assert_eq!(ExternalState::Idle.as_str(), "idle");
    assert_eq!(ExternalState::NeedsYou.as_str(), "needs_you");
}
