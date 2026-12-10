use super::*;
use crate::models::session::Session;
use crate::services::cli_sessions::{ExternalState, ExternalWhere, LiveSession};
use serde_json::json;
use std::sync::atomic::AtomicUsize;

const CONV: &str = "aaaaaaaa-1111-4111-8111-111111111111";
const OTHER: &str = "bbbbbbbb-2222-4222-8222-222222222222";
const SYSTEM: &str = "system";

fn t0() -> DateTime<Utc> {
    "2026-11-27T10:00:00Z".parse().expect("a timestamp")
}

/// What the System account's listing says is open.
fn listed(sessions: Vec<LiveSession>) -> Vec<AccountListing> {
    vec![AccountListing {
        account_id: Some(SYSTEM.to_string()),
        sessions: Ok(sessions),
    }]
}

/// A conversation that waits at its prompt in a terminal, with the
/// transcript the adapter found for it. No row is made without one.
fn in_a_terminal(conversation: &str) -> LiveSession {
    LiveSession {
        tool: "claude-code",
        upstream_id: conversation.to_string(),
        cwd: "/home/u/project".to_string(),
        where_: ExternalWhere::Terminal,
        state: ExternalState::Idle,
        pid: Some(4242),
        short_id: None,
        name: None,
        account_id: Some(SYSTEM.to_string()),
        transcript: Some(
            format!("/home/u/.claude/projects/-home-u-project/{conversation}.jsonl").into(),
        ),
        known_kind: true,
        surfaceable: true,
    }
}

struct Fixture {
    pool: SqlitePool,
    sm: SessionManager,
    cfg: AppConfig,
    health: ListingHealth,
    failures: reconcile::Failures,
    import_failures: importer::Failures,
}

impl Fixture {
    async fn new() -> Self {
        Self {
            pool: crate::db::init_pool("sqlite::memory:")
                .await
                .expect("open in-memory db"),
            sm: SessionManager::for_tests(),
            cfg: AppConfig::load(None).expect("the built-in config"),
            health: ListingHealth::default(),
            failures: reconcile::Failures::default(),
            import_failures: importer::Failures::default(),
        }
    }

    /// The surfaced row of `conversation`, open in a terminal as an
    /// earlier tick left it.
    async fn open_row(&self, id: &str, conversation: &str) {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,origin,\
                 claude_session_id,account_id,external_where,external_state,external_pid,\
                 external_seen_at) \
                 VALUES (?,?,'claude-code','claude-code','2026-11-27T09:00:00Z','cli',\
                 ?,'system','terminal','idle',4242,'2026-11-27T09:59:55+00:00')",
        )
        .bind(id)
        .bind(id)
        .bind(conversation)
        .execute(&self.pool)
        .await
        .expect("insert session row");
    }

    async fn row(&self, id: &str) -> Session {
        sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .expect("the row exists")
    }

    /// One pass of the listing loop at `now`, with `listings` as what
    /// the adapters would answer. Returns whether they were asked.
    async fn tick(&self, now: DateTime<Utc>, listings: Vec<AccountListing>) -> bool {
        let asked = AtomicBool::new(false);
        let was_asked = &asked;
        let list = move || async move {
            was_asked.store(true, Ordering::SeqCst);
            listings
        };
        listing_tick(
            &self.pool,
            &self.sm,
            &self.cfg,
            &self.health,
            &self.failures,
            now,
            list,
        )
        .await;
        asked.load(Ordering::SeqCst)
    }
}

#[tokio::test]
async fn flag_defaults_on_and_round_trips() {
    let fx = Fixture::new().await;
    assert!(enabled(&fx.pool).await);

    set_enabled(&fx.pool, false).await.unwrap();
    assert!(!enabled(&fx.pool).await);

    set_enabled(&fx.pool, true).await.unwrap();
    assert!(enabled(&fx.pool).await);

    let stored: Vec<(String, String)> = sqlx::query_as("SELECT key, value FROM app_flags")
        .fetch_all(&fx.pool)
        .await
        .unwrap();
    assert_eq!(stored, vec![(FLAG_KEY.to_string(), "1".to_string())]);
}

/// A new install (no session, nothing stored for the switch) has the
/// switch off and the question standing, so nothing from the terminals is
/// listed before the user answers. The answer ends the question, and it
/// isn't asked again at the next start.
#[tokio::test]
async fn a_new_install_is_asked_before_anything_is_listed() {
    let fx = Fixture::new().await;

    assert!(ask_on_new_install(&fx.pool, &Seed::default()).await);
    assert!(asking(&fx.pool).await.unwrap());
    assert!(!read_enabled(&fx.pool).await.unwrap());
    assert!(!fx.tick(t0(), listed(Vec::new())).await);

    set_enabled(&fx.pool, true).await.unwrap();
    assert!(!asking(&fx.pool).await.unwrap());
    assert!(fx.tick(t0(), listed(Vec::new())).await);

    assert!(ask_on_new_install(&fx.pool, &Seed::default()).await);
    assert!(!asking(&fx.pool).await.unwrap());
}

/// An install that has sessions is no new one: its switch stays as it was,
/// on, and nobody is asked.
#[tokio::test]
async fn an_install_with_sessions_keeps_its_switch_and_is_not_asked() {
    let fx = Fixture::new().await;
    fx.open_row("row", CONV).await;

    assert!(ask_on_new_install(&fx.pool, &Seed::default()).await);
    assert!(!asking(&fx.pool).await.unwrap());
    assert!(read_enabled(&fx.pool).await.unwrap());
}

/// While a new install can't be marked for the question, the switch reads
/// as on (nothing is stored), so the listing loop lists nothing at all. The
/// mark is tried again before each pass, and once it is stored the question
/// stands and the switch is off until the user answers.
#[tokio::test]
async fn a_new_install_that_cannot_be_marked_lists_nothing_until_it_is() {
    let fx = Fixture::new().await;
    sqlx::query(
        "CREATE TRIGGER no_flags BEFORE INSERT ON app_flags \
         BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
    )
    .execute(&fx.pool)
    .await
    .unwrap();

    let seed = Seed::default();
    assert!(!ask_on_new_install(&fx.pool, &seed).await);
    assert!(!seed.done());
    assert!(read_enabled(&fx.pool).await.unwrap());
    assert!(!may_list(&fx.pool, &seed).await);

    sqlx::query("DROP TRIGGER no_flags")
        .execute(&fx.pool)
        .await
        .unwrap();
    assert!(may_list(&fx.pool, &seed).await);
    assert!(seed.done());
    assert!(asking(&fx.pool).await.unwrap());
    assert!(!fx.tick(t0(), listed(Vec::new())).await);
}

/// A new install whose mark failed is still one when a session was made
/// before the mark could be stored: the user is asked all the same, and
/// nothing from the terminals is listed first.
#[tokio::test]
async fn a_new_install_stays_one_when_a_session_comes_before_its_mark() {
    let fx = Fixture::new().await;
    sqlx::query(
        "CREATE TRIGGER no_flags BEFORE INSERT ON app_flags \
         BEGIN SELECT RAISE(ABORT, 'the database is locked'); END",
    )
    .execute(&fx.pool)
    .await
    .unwrap();
    let seed = Seed::default();
    assert!(!may_list(&fx.pool, &seed).await);

    fx.open_row("row", CONV).await;
    sqlx::query("DROP TRIGGER no_flags")
        .execute(&fx.pool)
        .await
        .unwrap();

    assert!(may_list(&fx.pool, &seed).await);
    assert!(asking(&fx.pool).await.unwrap());
    assert!(!read_enabled(&fx.pool).await.unwrap());
}

/// An answer that a build knowing no mark stored ends the question too.
#[tokio::test]
async fn an_answer_stored_beside_the_mark_ends_the_question() {
    let fx = Fixture::new().await;
    assert!(ask_on_new_install(&fx.pool, &Seed::default()).await);
    assert!(asking(&fx.pool).await.unwrap());

    sqlx::query("UPDATE app_flags SET value = '1' WHERE key = ?")
        .bind(FLAG_KEY)
        .execute(&fx.pool)
        .await
        .unwrap();

    assert!(!asking(&fx.pool).await.unwrap());
    assert!(read_enabled(&fx.pool).await.unwrap());
}

#[test]
fn poll_interval_respects_default_and_floor() {
    assert_eq!(poll_interval_ms(None), 5000);
    assert_eq!(poll_interval_ms(Some("1000")), 2000);
    assert_eq!(poll_interval_ms(Some("7000")), 7000);
    assert_eq!(poll_interval_ms(Some("x")), 5000);
}

#[tokio::test]
async fn disabled_switch_closes_open_rows() {
    let fx = Fixture::new().await;
    fx.open_row("row", CONV).await;
    set_enabled(&fx.pool, false).await.unwrap();

    // The session is still open in its terminal. With the switch off
    // nobody asks, and the row closes all the same.
    let asked = fx.tick(t0(), listed(vec![in_a_terminal(CONV)])).await;

    assert!(!asked, "nothing is listed while the switch is off");
    let row = fx.row("row").await;
    assert_eq!(row.external_where, None);
    assert_eq!(row.external_state, None);
    assert_eq!(row.external_pid, None);
    assert_eq!(row.external_closed_at, Some(t0().to_rfc3339()));
    assert_eq!(row.archived_at, None, "the row stays");
}

#[tokio::test]
async fn an_enabled_tick_brings_the_rows_in_line_with_the_listing() {
    let fx = Fixture::new().await;
    fx.open_row("gone", OTHER).await;
    // A row is made for a session whose transcript says that someone
    // runs it in a terminal, so this one has a transcript on disk.
    let dir = tempfile::tempdir().expect("a temp dir");
    let transcript = dir.path().join(format!("{CONV}.jsonl"));
    let prompt = serde_json::json!({
        "type": "user", "uuid": "u1", "entrypoint": "cli",
        "message": {"content": "Fix the login page"},
    });
    std::fs::write(&transcript, format!("{prompt}\n")).expect("write the transcript");
    let session = LiveSession {
        transcript: Some(transcript),
        ..in_a_terminal(CONV)
    };

    let asked = fx.tick(t0(), listed(vec![session])).await;

    assert!(asked);
    let surfaced: Session = sqlx::query_as("SELECT * FROM sessions WHERE claude_session_id = ?")
        .bind(CONV)
        .fetch_one(&fx.pool)
        .await
        .expect("the listed session has a row");
    assert_eq!(surfaced.origin.as_deref(), Some("cli"));
    assert_eq!(surfaced.external_where.as_deref(), Some("terminal"));
    assert_eq!(surfaced.external_seen_at, Some(t0().to_rfc3339()));
    let gone = fx.row("gone").await;
    assert_eq!(gone.external_where, None);
    assert_eq!(gone.external_closed_at, Some(t0().to_rfc3339()));
}

#[tokio::test]
async fn turning_the_switch_back_on_reopens_what_is_still_open() {
    let fx = Fixture::new().await;
    fx.open_row("row", CONV).await;
    set_enabled(&fx.pool, false).await.unwrap();
    fx.tick(t0(), listed(vec![in_a_terminal(CONV)])).await;

    set_enabled(&fx.pool, true).await.unwrap();
    let later = t0() + chrono::Duration::seconds(5);
    let asked = fx.tick(later, listed(vec![in_a_terminal(CONV)])).await;

    assert!(asked);
    let row = fx.row("row").await;
    assert_eq!(row.external_where.as_deref(), Some("terminal"));
    assert_eq!(row.external_closed_at, None);
    assert_eq!(row.external_seen_at, Some(later.to_rfc3339()));
}

/// R55: the rows Fleetify runs a turn on are noted before the listing
/// starts. `claude agents` may catch the CLI of a turn that ends while
/// it runs, after which the turn's row is idle. Taken for a terminal
/// session, that CLI would tie Fleetify's own row to a terminal for
/// good. A pass started after the turn marks the row open.
#[tokio::test]
async fn a_turn_that_ends_while_the_listing_runs_leaves_its_row_unlinked() {
    let fx = Fixture::new().await;
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,status,created_at,claude_session_id,\
             account_id) \
             VALUES ('mine','mine','claude-code','claude-code','running',\
                     '2026-11-27T09:00:00Z',?,'system')",
    )
    .bind(CONV)
    .execute(&fx.pool)
    .await
    .unwrap();
    let pool = &fx.pool;
    let list = || async move {
        // The turn ends while the listing runs.
        sqlx::query("UPDATE sessions SET status = 'idle' WHERE id = 'mine'")
            .execute(pool)
            .await
            .unwrap();
        listed(vec![in_a_terminal(CONV)])
    };

    listing_tick(
        &fx.pool,
        &fx.sm,
        &fx.cfg,
        &fx.health,
        &fx.failures,
        t0(),
        list,
    )
    .await;

    let row = fx.row("mine").await;
    assert_eq!(row.external_seen_at, None);
    assert_eq!(row.external_where, None);
    assert_eq!(row.status, "idle");

    let later = t0() + chrono::Duration::seconds(5);
    fx.tick(later, listed(vec![in_a_terminal(CONV)])).await;
    let row = fx.row("mine").await;
    assert_eq!(row.external_where.as_deref(), Some("terminal"));
    assert_eq!(row.external_seen_at, Some(later.to_rfc3339()));
}

/// One account's listing that failed, and why.
fn failed(account: &str, why: &str) -> AccountListing {
    AccountListing {
        account_id: Some(account.to_string()),
        sessions: Err(why.to_string()),
    }
}

/// One account's listing that found nothing open.
fn nothing_open(account: &str) -> AccountListing {
    AccountListing {
        account_id: Some(account.to_string()),
        sessions: Ok(Vec::new()),
    }
}

/// The lines the listing loop logged about whether listings fail, each
/// with its level.
fn health_lines(logs: &crate::test_support::LogCapture) -> Vec<String> {
    logs.text()
        .lines()
        .filter(|line| line.contains("Claude Code's sessions under"))
        .map(str::to_string)
        .collect()
}

/// L-4: a listing that fails says so at the default log level, and
/// why: on its account's first failure, and again each time it goes
/// from working to failing. When it works again, that is said too. The
/// passes in between add nothing above debug, and each account has its
/// own story. The account is named by its kind, never by its id.
#[tokio::test]
async fn a_failing_listing_is_said_when_it_starts_to_fail_and_when_it_works_again() {
    let logs = crate::test_support::LogCapture::start();
    let fx = Fixture::new().await;
    let not_started = "`claude agents --json` could not be started: no such file";
    let too_long = "`claude agents --json` took longer than 8 s";
    let managed = "acc-0123";
    let passes = [
        // The System login fails from the first pass on.
        vec![failed(SYSTEM, not_started), nothing_open(managed)],
        vec![failed(SYSTEM, not_started), nothing_open(managed)],
        // It works again, and an account added in Fleetify starts to
        // fail.
        vec![nothing_open(SYSTEM), failed(managed, too_long)],
        vec![nothing_open(SYSTEM), failed(managed, too_long)],
        // The System login fails again.
        vec![failed(SYSTEM, not_started), failed(managed, too_long)],
    ];

    for (n, listings) in passes.into_iter().enumerate() {
        let at = t0() + chrono::Duration::seconds(5 * n as i64);
        assert!(fx.tick(at, listings).await, "pass {n}");
    }

    let lines = health_lines(&logs);
    assert_eq!(lines.len(), 4, "{lines:#?}");
    let said = |line: &str, level: &str, words: &[&str]| {
        line.contains(level) && words.iter().all(|word| line.contains(word))
    };
    assert!(
        said(&lines[0], "WARN", &["the System account", not_started]),
        "{lines:#?}"
    );
    assert!(
        said(&lines[1], "INFO", &["the System account", "listed again"]),
        "{lines:#?}"
    );
    assert!(
        said(
            &lines[2],
            "WARN",
            &["an account added in Fleetify", too_long]
        ),
        "{lines:#?}"
    );
    assert!(
        said(&lines[3], "WARN", &["the System account", not_started]),
        "{lines:#?}"
    );
    assert!(
        lines.iter().all(|line| !line.contains(managed)),
        "an account is never named by its id"
    );
}

/// L-3: when the accounts Fleetify keeps can't be read, the round has a
/// listing for them that is unknown. That is said like a listing that
/// starts to fail, with why, and so is the moment they can be read
/// again: then that listing is gone, and each account has its own.
#[tokio::test]
async fn accounts_that_cannot_be_read_are_said_when_they_cannot_and_when_they_can_again() {
    let logs = crate::test_support::LogCapture::start();
    let fx = Fixture::new().await;
    let why = "could not read the Claude accounts added in Fleetify: database is locked";
    let unread = || AccountListing {
        account_id: None,
        sessions: Err(why.to_string()),
    };
    let passes = [
        vec![nothing_open(SYSTEM), unread()],
        vec![nothing_open(SYSTEM), unread()],
        vec![nothing_open(SYSTEM), nothing_open("acc-0123")],
        vec![nothing_open(SYSTEM), nothing_open("acc-0123")],
        vec![nothing_open(SYSTEM), unread()],
    ];

    for (n, listings) in passes.into_iter().enumerate() {
        let at = t0() + chrono::Duration::seconds(5 * n as i64);
        assert!(fx.tick(at, listings).await, "pass {n}");
    }

    let lines: Vec<String> = logs
        .text()
        .lines()
        .filter(|line| line.contains("the Claude accounts"))
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 3, "{lines:#?}");
    assert!(
        lines[0].contains("WARN") && lines[0].contains(why),
        "{lines:#?}"
    );
    assert!(
        lines[1].contains("INFO") && lines[1].contains("can be read again"),
        "{lines:#?}"
    );
    assert!(
        lines[2].contains("WARN") && lines[2].contains(why),
        "{lines:#?}"
    );
}

/// A message of `session`: a prompt Fleetify stored itself when it has
/// no `upstream` uuid, an entry the mirror imported when it has one.
async fn prompt(pool: &SqlitePool, id: &str, session: &str, upstream: Option<&str>) {
    sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,timestamp,upstream_uuid) \
             VALUES (?,?,'user','[]','2026-11-20T09:00:00Z',?)",
    )
    .bind(id)
    .bind(session)
    .bind(upstream)
    .execute(pool)
    .await
    .expect("insert message");
}

/// The hard off (`FLEETIFY_CLAUDE_BG_AUTODETECT=0`) starts no loop. The
/// rows an earlier run left behind are still put right, once: a row
/// that was open when the app last stopped would otherwise stay "open"
/// for good, with nothing left to close it, and Fleet leaves such a row
/// out of its roster.
#[tokio::test]
async fn the_hard_off_still_closes_and_adopts_what_an_earlier_run_left() {
    let fx = Fixture::new().await;
    // Open in a terminal when the app last stopped.
    fx.open_row("left-open", CONV).await;
    // A background row of an earlier version that the user chatted
    // with, and one nobody touched. Both closed days ago.
    fx.open_row("sent-to", OTHER).await;
    fx.open_row("untouched", "cccccccc-3333-4333-8333-333333333333")
        .await;
    for id in ["sent-to", "untouched"] {
        sqlx::query(
            "UPDATE sessions SET origin = 'claude-bg', external_where = NULL, \
                 external_state = NULL, external_pid = NULL, \
                 external_closed_at = '2026-11-20T10:00:00+00:00' WHERE id = ?",
        )
        .bind(id)
        .execute(&fx.pool)
        .await
        .unwrap();
    }
    prompt(&fx.pool, "p1", "sent-to", None).await;
    prompt(&fx.pool, "p2", "untouched", Some("u1")).await;
    // Whatever the switch in Settings says: the hard off is above it.
    assert!(enabled(&fx.pool).await);

    tidy_up_once(&fx.pool, t0()).await;

    let left_open = fx.row("left-open").await;
    assert_eq!(left_open.external_where, None);
    assert_eq!(left_open.external_state, None);
    assert_eq!(left_open.external_pid, None);
    assert_eq!(left_open.external_closed_at, Some(t0().to_rfc3339()));
    assert_eq!(left_open.archived_at, None, "it closed only now");
    // Adopted first, so the 24 h rule doesn't take it for a row the
    // user never touched.
    let sent_to = fx.row("sent-to").await;
    assert_eq!(sent_to.adopted_at.as_deref(), Some("2026-11-27T09:00:00Z"));
    assert_eq!(sent_to.archived_at, None);
    let untouched = fx.row("untouched").await;
    assert_eq!(untouched.adopted_at, None);
    assert_eq!(untouched.archived_by.as_deref(), Some("auto"));

    // Once is enough: a second run finds nothing to do.
    let before = serde_json::to_value(fx.row("left-open").await).unwrap();
    tidy_up_once(&fx.pool, t0() + chrono::Duration::seconds(5)).await;
    assert_eq!(
        serde_json::to_value(fx.row("left-open").await).unwrap(),
        before
    );
}

/// The two steps are apart: one that goes wrong is logged, and the
/// other still runs.
#[tokio::test]
async fn a_backfill_that_fails_at_the_hard_off_keeps_no_row_open() {
    let fx = Fixture::new().await;
    fx.open_row("left-open", CONV).await;
    // The backfill reads the messages, and can't.
    sqlx::query("ALTER TABLE messages RENAME TO messages_away")
        .execute(&fx.pool)
        .await
        .unwrap();
    assert!(reconcile::backfill_adopted(&fx.pool).await.is_err());

    tidy_up_once(&fx.pool, t0()).await;

    assert_eq!(fx.row("left-open").await.external_where, None);
}

/// A switch that can't be read is unknown, like a listing that failed:
/// the pass neither lists nor closes anything.
#[tokio::test]
async fn a_switch_that_cannot_be_read_changes_nothing() {
    let fx = Fixture::new().await;
    fx.open_row("row", CONV).await;
    let before = serde_json::to_value(fx.row("row").await).unwrap();
    sqlx::query("ALTER TABLE app_flags RENAME TO app_flags_away")
        .execute(&fx.pool)
        .await
        .unwrap();

    // Nothing is open any more, which would close the row.
    let asked = fx.tick(t0(), listed(Vec::new())).await;

    assert!(!asked);
    assert_eq!(serde_json::to_value(fx.row("row").await).unwrap(), before);
    assert_eq!(
        import_pass(&fx.pool, &fx.sm, &fx.import_failures, t0()).await,
        0
    );
    assert!(enabled(&fx.pool).await, "on until the user turns it off");

    // The same pass once the switch can be read again.
    sqlx::query("ALTER TABLE app_flags_away RENAME TO app_flags")
        .execute(&fx.pool)
        .await
        .unwrap();
    assert!(fx.tick(t0(), listed(Vec::new())).await);
    assert_eq!(fx.row("row").await.external_where, None);
}

#[tokio::test]
async fn transcripts_are_mirrored_only_while_the_switch_is_on() {
    let fx = Fixture::new().await;
    fx.open_row("row", CONV).await;
    let dir = tempfile::tempdir().expect("a temp dir");
    let transcript = dir.path().join(format!("{CONV}.jsonl"));
    let prompt = json!({
        "type": "user", "uuid": "u0", "parentUuid": null, "isSidechain": false,
        "timestamp": "2026-11-27T09:59:00.000Z",
        "message": {"role": "user", "content": "Fix the login page"},
    });
    let reply = json!({
        "type": "assistant", "uuid": "u1", "parentUuid": "u0", "isSidechain": false,
        "timestamp": "2026-11-27T09:59:30.000Z",
        "message": {
            "role": "assistant", "model": "claude-test-1",
            "content": [{"type": "text", "text": "Done."}],
        },
    });
    std::fs::write(&transcript, format!("{prompt}\n{reply}\n")).expect("write the transcript");
    sqlx::query("UPDATE sessions SET transcript_path = ? WHERE id = 'row'")
        .bind(transcript.to_str().expect("a UTF-8 path"))
        .execute(&fx.pool)
        .await
        .unwrap();
    let mirrored = || async {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM messages WHERE session_id = 'row'")
            .fetch_one(&fx.pool)
            .await
            .unwrap()
    };

    set_enabled(&fx.pool, false).await.unwrap();
    assert_eq!(
        import_pass(&fx.pool, &fx.sm, &fx.import_failures, t0()).await,
        0
    );
    assert_eq!(mirrored().await, 0);

    set_enabled(&fx.pool, true).await.unwrap();
    assert_eq!(
        import_pass(&fx.pool, &fx.sm, &fx.import_failures, t0()).await,
        2
    );
    assert_eq!(mirrored().await, 2);
}
/// The loop never has two passes running. After a slow pass the one that
/// is overdue runs, and then the loop is back on its schedule: it doesn't
/// make up for every start it missed.
#[tokio::test(start_paused = true)]
async fn a_slow_pass_holds_the_next_one_back() {
    let begin = tokio::time::Instant::now();
    let starts = std::sync::Mutex::new(Vec::new());
    let running = AtomicBool::new(false);
    let passes = every("test", Duration::from_secs(5), || async {
        assert!(!running.swap(true, Ordering::SeqCst), "two passes at once");
        let nth = {
            let mut starts = starts.lock().unwrap();
            starts.push(begin.elapsed().as_secs());
            starts.len()
        };
        // The second pass takes longer than two periods: it runs from
        // 5 s to 17 s, over the starts at 10 s and 15 s.
        let takes = if nth == 2 { 12 } else { 1 };
        tokio::time::sleep(Duration::from_secs(takes)).await;
        running.store(false, Ordering::SeqCst);
    });

    let stopped = tokio::time::timeout(Duration::from_secs(27), passes).await;

    assert!(stopped.is_err(), "the loop never ends by itself");
    assert_eq!(*starts.lock().unwrap(), [0, 5, 17, 20, 25]);
}

/// A pass that panics is that pass's loss. The loop is still there on
/// the next tick, and on the one after.
#[tokio::test(start_paused = true)]
async fn a_pass_that_panics_does_not_stop_the_loop() {
    let begin = tokio::time::Instant::now();
    let starts = std::sync::Mutex::new(Vec::new());
    let passes = every("test", Duration::from_secs(5), || async {
        let nth = {
            let mut starts = starts.lock().unwrap();
            starts.push(begin.elapsed().as_secs());
            starts.len()
        };
        if nth == 1 {
            panic!("the first pass goes wrong");
        }
    });

    let stopped = tokio::time::timeout(Duration::from_secs(12), passes).await;

    assert!(stopped.is_err(), "the loop never ends by itself");
    assert_eq!(*starts.lock().unwrap(), [0, 5, 10]);
}

/// The backfill is a step of the listing loop. When it goes wrong, by a
/// panic or by an error, the pass of that tick runs all the same, and
/// the backfill is tried again before the next pass. Once it has
/// succeeded it is not run again.
#[tokio::test(start_paused = true)]
async fn a_backfill_that_goes_wrong_is_tried_again_and_holds_no_pass_back() {
    let begin = tokio::time::Instant::now();
    let backfills = AtomicUsize::new(0);
    let passes = std::sync::Mutex::new(Vec::new());
    let listing = listing_loop(
        Duration::from_secs(5),
        || async {
            match backfills.fetch_add(1, Ordering::SeqCst) {
                0 => panic!("the backfill goes wrong"),
                1 => Err(anyhow::anyhow!("the database is busy")),
                _ => Ok(2),
            }
        },
        || async {
            passes.lock().unwrap().push(begin.elapsed().as_secs());
        },
    );

    let stopped = tokio::time::timeout(Duration::from_secs(22), listing).await;

    assert!(stopped.is_err(), "the loop never ends by itself");
    assert_eq!(*passes.lock().unwrap(), [0, 5, 10, 15, 20]);
    assert_eq!(backfills.load(Ordering::SeqCst), 3, "at 0 s, 5 s and 10 s");
}
