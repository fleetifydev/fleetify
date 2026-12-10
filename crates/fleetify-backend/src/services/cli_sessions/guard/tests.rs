use super::*;
use crate::services::cli_sessions::{spawned, ExternalState};
use crate::test_support::PinnedHome;
use std::path::{Path, PathBuf};

/// The conversation the rows of these tests continue.
const UPSTREAM: &str = "0b9d6a1e-3c57-4f08-9a2e-6d1c4b7f8e90";

/// What a terminal's `release` is on this platform.
const TERMINAL_RELEASE: &str = if cfg!(unix) { "auto" } else { "guided" };

async fn pool() -> SqlitePool {
    crate::db::init_pool("sqlite::memory:")
        .await
        .expect("open in-memory db")
}

/// A Claude Code row of Fleetify's own that continues [`UPSTREAM`], with
/// `set` applied as `UPDATE sessions SET <set>`. An empty `set` leaves
/// it as it is.
async fn row(pool: &SqlitePool, id: &str, set: &str) -> Session {
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,created_at,claude_session_id) \
             VALUES (?,?,'claude-code','claude-code','2026-11-27T08:00:00Z',?)",
    )
    .bind(id)
    .bind(id)
    .bind(UPSTREAM)
    .execute(pool)
    .await
    .expect("insert session row");
    if !set.is_empty() {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE sessions SET {set} WHERE id = ?"
        )))
        .bind(id)
        .execute(pool)
        .await
        .expect("update session row");
    }
    reload(pool, id).await
}

async fn reload(pool: &SqlitePool, id: &str) -> Session {
    sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("the row exists")
}

/// A live entry for conversation `upstream`, under the System account.
fn live(upstream: &str, where_: ExternalWhere, state: ExternalState) -> LiveSession {
    live_in("/work/app", upstream, where_, state)
}

/// [`live`], started in folder `cwd`.
fn live_in(cwd: &str, upstream: &str, where_: ExternalWhere, state: ExternalState) -> LiveSession {
    LiveSession {
        tool: "claude-code",
        upstream_id: upstream.to_string(),
        cwd: cwd.to_string(),
        where_,
        state,
        pid: None,
        short_id: None,
        name: None,
        account_id: Some("system".to_string()),
        transcript: None,
        known_kind: true,
        surfaceable: true,
    }
}

/// One account's listing: `None` is a listing that failed.
fn listing(account: &str, sessions: Option<Vec<LiveSession>>) -> AccountListing {
    AccountListing {
        account_id: Some(account.to_string()),
        sessions: sessions.ok_or_else(|| "the listing failed".to_string()),
    }
}

/// The refusal of a row whose state could not be checked, with the
/// `where` and `state` the row has stored.
fn unknown(where_: Option<&str>, state: Option<&str>) -> GuardOutcome {
    GuardOutcome::Refuse(ExternalInfo {
        open: None,
        where_: where_.map(String::from),
        state: state.map(String::from),
        release: "none".to_string(),
        can_copy: false,
    })
}

/// The refusal of a row whose session is listed as open.
fn open(where_: &str, state: &str, release: &str) -> GuardOutcome {
    GuardOutcome::Refuse(ExternalInfo {
        open: Some(true),
        where_: Some(where_.to_string()),
        state: Some(state.to_string()),
        release: release.to_string(),
        can_copy: true,
    })
}

#[tokio::test]
async fn clear_for_other_tools_and_rows_without_upstream() {
    let pool = pool().await;
    // Both are tied to a terminal, and the conversation is listed: the
    // strongest case for a refusal there is.
    let codex = row(&pool, "codex", "tool = 'codex-cli', origin = 'cli'").await;
    let no_upstream = row(&pool, "new", "claude_session_id = NULL, origin = 'cli'").await;
    let listed = [live(UPSTREAM, ExternalWhere::Terminal, ExternalState::Idle)];

    for s in [&codex, &no_upstream] {
        assert_eq!(decide(s, Some(&listed)), GuardOutcome::Clear, "{}", s.id);
        assert_eq!(decide(s, None), GuardOutcome::Clear, "{}", s.id);
    }
}

#[tokio::test]
async fn refuses_when_listed_open_in_a_terminal() {
    let pool = pool().await;
    let s = row(&pool, "mine", "").await;
    let listed = [
        live("another", ExternalWhere::Background, ExternalState::Working),
        live(UPSTREAM, ExternalWhere::Terminal, ExternalState::Idle),
    ];

    assert_eq!(
        decide(&s, Some(&listed)),
        GuardOutcome::Refuse(ExternalInfo {
            open: Some(true),
            where_: Some("terminal".to_string()),
            state: Some("idle".to_string()),
            release: TERMINAL_RELEASE.to_string(),
            can_copy: true,
        })
    );
}

#[tokio::test]
async fn refuses_when_listed_in_the_background() {
    let pool = pool().await;
    let s = row(&pool, "mine", "").await;
    let listed = [live(
        UPSTREAM,
        ExternalWhere::Background,
        ExternalState::NeedsYou,
    )];

    assert_eq!(
        decide(&s, Some(&listed)),
        open("background", "needs_you", "auto")
    );
}

#[tokio::test]
async fn clear_when_listing_succeeds_without_it() {
    let pool = pool().await;
    let plain = row(&pool, "plain", "").await;
    // The poller last saw this one open. The fresh listing knows better.
    let was_open = row(
        &pool,
        "was-open",
        "origin = 'cli', external_where = 'terminal', external_state = 'working', \
             external_seen_at = '2026-11-27T10:00:00+00:00'",
    )
    .await;
    let others = [live(
        "another",
        ExternalWhere::Terminal,
        ExternalState::Working,
    )];

    for s in [&plain, &was_open] {
        assert_eq!(decide(s, Some(&[])), GuardOutcome::Clear, "{}", s.id);
        assert_eq!(decide(s, Some(&others)), GuardOutcome::Clear, "{}", s.id);
    }
}

#[tokio::test]
async fn unknown_refuses_only_linked_or_last_seen_open_rows() {
    let pool = pool().await;
    let plain = row(&pool, "plain", "").await;
    let surfaced = row(&pool, "surfaced", "origin = 'cli'").await;
    let background = row(&pool, "background", "origin = 'claude-bg'").await;
    let open_now = row(
        &pool,
        "open-now",
        "external_where = 'terminal', external_state = 'working'",
    )
    .await;
    // One of Fleetify's own that was open in a terminal once.
    let once_open = row(
        &pool,
        "once-open",
        "external_seen_at = '2026-11-27T10:00:00+00:00'",
    )
    .await;

    assert_eq!(decide(&plain, None), GuardOutcome::Clear);
    assert_eq!(decide(&surfaced, None), unknown(None, None));
    assert_eq!(decide(&background, None), unknown(None, None));
    assert_eq!(
        decide(&open_now, None),
        unknown(Some("terminal"), Some("working"))
    );
    assert_eq!(decide(&once_open, None), unknown(None, None));
}

/// The refusal of a row whose first turn would continue whatever
/// conversation is newest in its folder, while one is open there.
fn open_in_its_folder(where_: &str, state: &str) -> GuardOutcome {
    GuardOutcome::Refuse(ExternalInfo {
        open: Some(true),
        where_: Some(where_.to_string()),
        state: Some(state.to_string()),
        release: "none".to_string(),
        can_copy: false,
    })
}

/// A row made to continue the newest conversation in `folder`: it has
/// no upstream id yet, and its first turn runs `claude --continue`.
async fn continue_row(pool: &SqlitePool, id: &str, mode: &str, folder: &str) -> Session {
    let s = row(pool, id, "claude_session_id = NULL").await;
    sqlx::query("UPDATE sessions SET session_mode = ?, project_path = ? WHERE id = ?")
        .bind(mode)
        .bind(folder)
        .bind(&s.id)
        .execute(pool)
        .await
        .expect("update session row");
    reload(pool, id).await
}

#[tokio::test]
async fn refuses_a_continue_row_while_a_session_is_open_in_its_folder() {
    let pool = pool().await;
    let elsewhere = live_in(
        "/work/other",
        "one",
        ExternalWhere::Background,
        ExternalState::Idle,
    );
    let here = live_in(
        "/work/app",
        "two",
        ExternalWhere::Terminal,
        ExternalState::Working,
    );
    let listed = [elsewhere.clone(), here];

    // However either side spells the folder's end.
    for (id, mode, folder) in [
        ("continue", "continue", "/work/app"),
        ("resume", "resume", "/work/app"),
        ("slash", "continue", "/work/app/"),
    ] {
        let s = continue_row(&pool, id, mode, folder).await;
        assert_eq!(
            decide(&s, Some(&listed)),
            open_in_its_folder("terminal", "working"),
            "{id}"
        );
        // Nothing is open in its folder.
        assert_eq!(
            decide(&s, Some(std::slice::from_ref(&elsewhere))),
            GuardOutcome::Clear,
            "{id}"
        );
        // Not tied to a terminal, so unknown says nothing against it.
        assert_eq!(decide(&s, None), GuardOutcome::Clear, "{id}");
    }

    let windows = continue_row(&pool, "windows", "continue", r"C:\work\app\").await;
    let listed = [live_in(
        r"C:\work\app",
        "three",
        ExternalWhere::Background,
        ExternalState::NeedsYou,
    )];
    assert_eq!(
        decide(&windows, Some(&listed)),
        open_in_its_folder("background", "needs_you")
    );
}

/// R56: `claude --continue` takes the newest conversation filed under
/// the project folder Claude Code names after the folder it runs in.
/// Two spellings of one folder name the same project folder, and so do
/// two folders whose names differ only in characters that aren't ASCII
/// letters or digits. On Windows and macOS, whose file systems ignore
/// case, so do two that differ only in case.
#[tokio::test]
async fn a_continue_row_is_refused_however_its_folder_is_spelled() {
    let pool = pool().await;
    let case_blind = cfg!(any(windows, target_os = "macos"));
    for (id, folder, open_in, refused) in [
        ("slashes", "C:/work/app", r"C:\work\app", true),
        ("backslashes", r"C:\work\app", "C:/work/app/", true),
        ("drive", r"c:\work\app", r"C:\work\app", case_blind),
        ("case", "/work/App", "/work/app", case_blind),
        ("underscore", "/work/my_app", "/work/my-app", true),
        ("another", "/work/app", "/work/app-2", false),
    ] {
        let s = continue_row(&pool, id, "continue", folder).await;
        let listed = [live_in(
            open_in,
            "two",
            ExternalWhere::Terminal,
            ExternalState::Idle,
        )];
        let expected = if refused {
            open_in_its_folder("terminal", "idle")
        } else {
            GuardOutcome::Clear
        };
        assert_eq!(decide(&s, Some(&listed)), expected, "{id}");
    }
}

#[test]
fn the_folder_rule_compares_the_project_folders_claude_code_files_under() {
    let case_blind = cfg!(any(windows, target_os = "macos"));
    for (cwd, folder, same) in [
        (r"C:\work\app", "C:/work/app", true),
        (r"c:\work\app", r"C:\work\app", case_blind),
        ("/work/App", "/work/app", case_blind),
        ("/work/app/", "/work/app", true),
        ("/work/app", r"/work/app\", true),
        ("/work/my-app", "/work/my_app", true),
        ("/work/app", "/work/app/sub", false),
        ("/work/app", "/work/other", false),
        // A session whose listing gave no folder is filed nowhere.
        ("", "/work/app", false),
        ("", "", false),
    ] {
        assert_eq!(same_project(cwd, folder), same, "{cwd:?} in {folder:?}");
    }
}

#[tokio::test]
async fn a_row_that_starts_a_new_conversation_is_clear_whatever_is_open_in_its_folder() {
    let pool = pool().await;
    let listed = [live_in(
        "/work/app",
        "two",
        ExternalWhere::Terminal,
        ExternalState::Working,
    )];
    let new = continue_row(&pool, "new", "new", "/work/app").await;
    // A draft has no folder yet. That is not the folder of a session
    // whose listing gave none.
    let draft = continue_row(&pool, "draft", "continue", "").await;
    let nowhere = [live_in(
        "",
        "three",
        ExternalWhere::Terminal,
        ExternalState::Idle,
    )];

    assert_eq!(decide(&new, Some(&listed)), GuardOutcome::Clear);
    assert_eq!(decide(&draft, Some(&nowhere)), GuardOutcome::Clear);
}

/// N-1: a compaction clears a row's upstream id and leaves a reseed for
/// its next turn, which starts a conversation of its own with the
/// summary in front, whatever mode the row was made in. So a Continue or
/// Resume row whose reseed waits continues nothing in its folder: it is
/// clear, and no listing is taken for it.
#[tokio::test]
async fn a_row_whose_reseed_waits_continues_nothing_in_its_folder() {
    let pool = pool().await;
    for mode in ["continue", "resume"] {
        let id = format!("compacted-{mode}");
        continue_row(&pool, &id, mode, "/work/app").await;
        sqlx::query("UPDATE sessions SET compact_reseed_pending = 1 WHERE id = ?")
            .bind(&id)
            .execute(&pool)
            .await
            .expect("leave a reseed");
        let s = reload(&pool, &id).await;

        let outcome = check_with(&s, false, async { panic!("{mode}: a listing was taken") }).await;

        assert_eq!(outcome, GuardOutcome::Clear, "{mode}");
    }
}

/// A row with a worktree runs its turns there, so that is the folder
/// `claude --continue` looks in.
#[tokio::test]
async fn a_continue_row_with_a_worktree_is_matched_by_the_worktree() {
    let pool = pool().await;
    let s = continue_row(&pool, "mine", "continue", "/work/app").await;
    sqlx::query("UPDATE sessions SET worktree_path = '/work/app/.wt/mine' WHERE id = 'mine'")
        .execute(&pool)
        .await
        .expect("give the row a worktree");
    let s = reload(&pool, &s.id).await;
    let in_project = [live_in(
        "/work/app",
        "one",
        ExternalWhere::Terminal,
        ExternalState::Idle,
    )];
    let in_worktree = [live_in(
        "/work/app/.wt/mine/",
        "two",
        ExternalWhere::Terminal,
        ExternalState::Idle,
    )];

    assert_eq!(decide(&s, Some(&in_project)), GuardOutcome::Clear);
    assert_eq!(
        decide(&s, Some(&in_worktree)),
        open_in_its_folder("terminal", "idle")
    );
}

/// The row has no upstream id, and still what is open has to be asked.
#[tokio::test]
async fn a_continue_row_is_checked_against_a_fresh_listing() {
    let pool = pool().await;
    let s = continue_row(&pool, "mine", "continue", "/work/app").await;
    let listings = || async {
        vec![listing(
            "system",
            Some(vec![live(
                "two",
                ExternalWhere::Terminal,
                ExternalState::Idle,
            )]),
        )]
    };

    assert_eq!(
        check_with(&s, false, listings()).await,
        open_in_its_folder("terminal", "idle")
    );
}

/// A session set to Auto gets its provider picked turn by turn. When
/// that is Claude Code, the turn resumes the id the row keeps from an
/// earlier Claude turn: the same way into a transcript a terminal may
/// hold as from a Claude Code row.
#[tokio::test]
async fn refuses_an_auto_row_whose_conversation_is_listed_open() {
    let pool = pool().await;
    let auto = row(&pool, "auto", "tool = 'auto', account_id = 'system'").await;
    let entry = live(UPSTREAM, ExternalWhere::Terminal, ExternalState::Working);

    assert_eq!(
        decide(&auto, Some(std::slice::from_ref(&entry))),
        open("terminal", "working", TERMINAL_RELEASE)
    );
    // So a listing is taken for it, like for a Claude Code row.
    let listings = vec![listing("system", Some(vec![entry]))];
    assert_eq!(
        check_with(&auto, false, async { listings }).await,
        open("terminal", "working", TERMINAL_RELEASE)
    );
}

#[tokio::test]
async fn refuses_an_auto_row_made_to_continue_while_a_session_is_open_in_its_folder() {
    let pool = pool().await;
    continue_row(&pool, "auto", "continue", "/work/app").await;
    sqlx::query("UPDATE sessions SET tool = 'auto' WHERE id = 'auto'")
        .execute(&pool)
        .await
        .expect("set the row to Auto");
    let auto = reload(&pool, "auto").await;
    let here = [live("two", ExternalWhere::Terminal, ExternalState::Idle)];
    let elsewhere = [live_in(
        "/work/other",
        "one",
        ExternalWhere::Terminal,
        ExternalState::Idle,
    )];

    assert_eq!(
        decide(&auto, Some(&here)),
        open_in_its_folder("terminal", "idle")
    );
    assert_eq!(decide(&auto, Some(&elsewhere)), GuardOutcome::Clear);
}

/// The id an Auto row keeps is a conversation of Claude Code's that is
/// not open anywhere. An id Claude Code has no transcript for is another
/// matter: see `an_auto_row_with_another_providers_id_is_refused_by_folder`.
#[tokio::test]
async fn an_auto_row_with_an_id_no_listed_session_has_is_clear() {
    let pool = pool().await;
    let auto = row(&pool, "auto", "tool = 'auto'").await;
    // One of Fleetify's own that was open in a terminal once.
    let once_open = row(
        &pool,
        "once-open",
        "tool = 'auto', external_seen_at = '2026-11-27T10:00:00+00:00'",
    )
    .await;
    let others = [live(
        "another",
        ExternalWhere::Terminal,
        ExternalState::Working,
    )];

    for s in [&auto, &once_open] {
        assert_eq!(decide(s, Some(&others)), GuardOutcome::Clear, "{}", s.id);
        assert_eq!(decide(s, Some(&[])), GuardOutcome::Clear, "{}", s.id);
    }
    // Unknown is read as for any row: against the one tied to a
    // terminal, and not against the other.
    assert_eq!(decide(&auto, None), GuardOutcome::Clear);
    assert_eq!(decide(&once_open, None), unknown(None, None));
}

/// The transcript of conversation `id`, started in `folder`, where the
/// account with config dir `config_dir` keeps it.
fn keep_transcript(config_dir: &Path, folder: &str, id: &str) {
    let dir = config_dir
        .join("projects")
        .join(crate::services::claude_history::encode_project_dir(folder));
    std::fs::create_dir_all(&dir).expect("the project's folder");
    std::fs::write(dir.join(format!("{id}.jsonl")), "{}\n").expect("the transcript");
}

/// One listing of the System account: a session of another conversation,
/// open in a terminal in `folder`.
fn another_open_in(folder: &str) -> Vec<AccountListing> {
    vec![listing(
        "system",
        Some(vec![live_in(
            folder,
            "another",
            ExternalWhere::Terminal,
            ExternalState::Idle,
        )]),
    )]
}

/// A row of `tool` in `/work/app` whose id Claude Code has no transcript
/// for. The bridge then gives up on the id and runs `claude --continue`,
/// so the row is refused while any session is open in its folder.
async fn assert_an_orphaned_id_is_judged_by_folder(tool: &str) {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    let pool = pool().await;
    let s = row(&pool, "mine", "account_id = 'system'").await;
    sqlx::query("UPDATE sessions SET tool = ?, project_path = '/work/app' WHERE id = 'mine'")
        .bind(tool)
        .execute(&pool)
        .await
        .expect("update session row");
    let s = reload(&pool, &s.id).await;

    let orphaned = id_is_orphaned(&pool, &s).await;

    assert!(orphaned, "{tool}: no transcript for its id");
    assert_eq!(
        check_with(&s, orphaned, async { another_open_in("/work/app") }).await,
        open_in_its_folder("terminal", "idle"),
        "{tool}"
    );
    assert_eq!(
        check_with(&s, orphaned, async { another_open_in("/work/other") }).await,
        GuardOutcome::Clear,
        "{tool}"
    );
}

/// An Auto row keeps the id of whichever provider ran its last turn.
/// When that was not Claude Code, Claude Code has no transcript for it.
// The lock serialises changes to the environment against the other
// tests; the awaited database calls never contend on it.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn an_auto_row_with_another_providers_id_is_refused_by_folder() {
    assert_an_orphaned_id_is_judged_by_folder("auto").await;
}

/// The transcript is gone, or the row's folder changed.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn a_claude_code_row_with_an_orphaned_id_is_refused_by_folder() {
    assert_an_orphaned_id_is_judged_by_folder("claude-code").await;
}

/// R33: a terminal-linked row stays on its conversation. Without a
/// transcript of its id the bridge fails the turn with the reason, and
/// continues nothing in the folder. So another session that is open
/// there is not in the way, and the turn gets to say what is wrong.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn a_linked_row_with_an_orphaned_id_is_judged_by_the_id() {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    let pool = pool().await;
    let at = "account_id = 'system', project_path = '/work/app'";

    for (id, link) in [
        ("surfaced", "origin = 'cli'"),
        ("background", "origin = 'claude-bg'"),
        ("seen", "external_seen_at = '2026-11-27T10:00:00+00:00'"),
    ] {
        let s = row(&pool, id, &format!("{at}, {link}")).await;

        let orphaned = id_is_orphaned(&pool, &s).await;

        assert!(
            !orphaned,
            "{id}: the bridge would not continue in the folder"
        );
        assert_eq!(
            check_with(&s, orphaned, async { another_open_in("/work/app") }).await,
            GuardOutcome::Clear,
            "{id}"
        );
        // The id is what counts, as for any row.
        let listed = vec![listing(
            "system",
            Some(vec![live(
                UPSTREAM,
                ExternalWhere::Terminal,
                ExternalState::Idle,
            )]),
        )];
        assert_eq!(
            check_with(&s, orphaned, async { listed }).await,
            open("terminal", "idle", TERMINAL_RELEASE),
            "{id}"
        );
    }

    // A row that is not linked is still healed by the bridge, so it is
    // still refused while a session is open in its folder.
    let plain = row(&pool, "plain", at).await;
    let orphaned = id_is_orphaned(&pool, &plain).await;
    assert!(orphaned, "plain: no transcript for its id");
    assert_eq!(
        check_with(&plain, orphaned, async { another_open_in("/work/app") }).await,
        open_in_its_folder("terminal", "idle")
    );
}

/// Under an account with a config dir of its own, the bridge doesn't
/// continue in the folder when the id has no transcript there: it starts
/// a new conversation. Nothing open in the folder is in its way.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn an_orphaned_id_under_an_account_with_its_own_config_dir_is_judged_by_the_id() {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    let pool = pool().await;
    let config_dir = home.path().join("accounts").join("work");
    sqlx::query(
        "INSERT INTO accounts (id,user_id,provider_id,label,kind,home_dir,is_default,created_at) \
             VALUES ('work','u1','claude-code','Work','cli',?,0,'2026-01-01T00:00:00Z')",
    )
    .bind(config_dir.to_string_lossy().into_owned())
    .execute(&pool)
    .await
    .expect("insert account row");
    let s = row(
        &pool,
        "mine",
        "account_id = 'work', project_path = '/work/app'",
    )
    .await;
    let in_its_folder = || async {
        vec![listing(
            "work",
            Some(vec![live(
                "another",
                ExternalWhere::Terminal,
                ExternalState::Idle,
            )]),
        )]
    };

    let orphaned = id_is_orphaned(&pool, &s).await;

    assert!(!orphaned, "the bridge would not continue in the folder");
    assert_eq!(
        check_with(&s, orphaned, in_its_folder()).await,
        GuardOutcome::Clear
    );
    // The id is what counts, as for any row.
    let listed = vec![listing(
        "work",
        Some(vec![live(
            UPSTREAM,
            ExternalWhere::Terminal,
            ExternalState::Idle,
        )]),
    )];
    assert_eq!(
        check_with(&s, orphaned, async { listed }).await,
        open("terminal", "idle", TERMINAL_RELEASE)
    );
}

/// L-3: while the accounts added in Fleetify can't be read, no listing
/// speaks for their rows, nor for a row that follows the main account.
/// A turn on such a row tied to a terminal is refused as unknown. The
/// System account's own listing still answers for its rows, and a row
/// never seen open elsewhere stays clear (R41).
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn a_linked_row_is_unknown_while_the_accounts_cannot_be_read() {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    let pool = pool().await;
    let managed = row(&pool, "managed", "origin = 'cli', account_id = 'acc-0123'").await;
    let follows = row(&pool, "follows", "origin = 'cli', account_id = NULL").await;
    let system = row(&pool, "system-row", "origin = 'cli', account_id = 'system'").await;
    let plain = row(&pool, "plain", "account_id = 'acc-0123'").await;
    sqlx::query("ALTER TABLE accounts RENAME TO accounts_away")
        .execute(&pool)
        .await
        .expect("hide the accounts");

    for (case, s, expected) in [
        (
            "linked, of an account added in Fleetify",
            &managed,
            unknown(None, None),
        ),
        (
            "linked, following the main account",
            &follows,
            unknown(None, None),
        ),
        (
            "linked, of the System account",
            &system,
            GuardOutcome::Clear,
        ),
        ("never seen open elsewhere", &plain, GuardOutcome::Clear),
    ] {
        assert_eq!(
            check_with(s, false, claude::list_live(&pool)).await,
            expected,
            "{case}"
        );
    }
}

/// The usual row: Claude Code can resume its id, so only that
/// conversation being open is in the way.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn an_id_whose_transcript_exists_is_judged_by_the_id() {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    keep_transcript(&home.path().join(".claude"), "/work/app", UPSTREAM);
    let pool = pool().await;
    let s = row(
        &pool,
        "mine",
        "account_id = 'system', project_path = '/work/app'",
    )
    .await;

    let orphaned = id_is_orphaned(&pool, &s).await;

    assert!(!orphaned, "its transcript is there");
    assert_eq!(
        check_with(&s, orphaned, async { another_open_in("/work/app") }).await,
        GuardOutcome::Clear
    );
}

/// L-11: a row of the System account resumes where a `claude` started
/// with no account of its own looks: `$CLAUDE_CONFIG_DIR` when
/// Fleetify's environment sets it, `~/.claude` otherwise. The orphan
/// check looks there too, as the bridge does.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn the_orphan_check_looks_where_claude_config_dir_points() {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    let elsewhere = home.path().join("configs").join("work");
    keep_transcript(&elsewhere, "/work/app", UPSTREAM);
    let pool = pool().await;
    let s = row(
        &pool,
        "mine",
        "account_id = 'system', project_path = '/work/app'",
    )
    .await;

    std::env::set_var("CLAUDE_CONFIG_DIR", &elsewhere);
    assert!(
        !id_is_orphaned(&pool, &s).await,
        "its transcript is where the variable points"
    );

    std::env::remove_var("CLAUDE_CONFIG_DIR");
    assert!(
        id_is_orphaned(&pool, &s).await,
        "without the variable, System is ~/.claude, which has none"
    );
}

/// In a container the transcript is the container's, and the bridge
/// leaves the id to the CLI in there.
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn a_row_that_runs_in_a_container_is_judged_by_the_id() {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    let pool = pool().await;
    let s = row(
        &pool,
        "mine",
        "account_id = 'system', project_path = '/work/app', \
             exec_mode = 'docker-attach', container_id = 'c1'",
    )
    .await;

    let orphaned = id_is_orphaned(&pool, &s).await;

    assert!(!orphaned, "the bridge would not continue in the folder");
    assert_eq!(
        check_with(&s, orphaned, async { another_open_in("/work/app") }).await,
        GuardOutcome::Clear
    );
}

/// The refusal of [`open`] or [`unknown`], as what the sender is told.
fn reason(outcome: GuardOutcome) -> String {
    let GuardOutcome::Refuse(info) = outcome else {
        unreachable!("a refusal")
    };
    refusal_reason("Fix login", &info)
}

/// R40: the reason names the session and says what is true of it.
#[test]
fn refusal_reason_names_the_session_and_says_who_holds_it() {
    assert_eq!(
        reason(open("terminal", "working", TERMINAL_RELEASE)),
        "Fix login is open in a terminal"
    );
    assert_eq!(
        reason(open("background", "idle", "auto")),
        "Fix login is running in the background"
    );
    // The folder rule's refusal, which is about another session in the
    // row's folder, says where that one is held too.
    assert_eq!(
        reason(open_in_its_folder("background", "working")),
        "Fix login is running in the background"
    );
    assert_eq!(
        reason(open_in_its_folder("terminal", "idle")),
        "Fix login is open in a terminal"
    );
}

/// Unknown is not "open": whether it is could not be checked. That is
/// what is said, whatever the row was last seen as.
#[test]
fn refusal_reason_says_when_it_could_not_be_checked() {
    let could_not_check = "Couldn't check whether Fix login is open in a terminal";
    assert_eq!(reason(unknown(None, None)), could_not_check);
    assert_eq!(
        reason(unknown(Some("terminal"), Some("working"))),
        could_not_check
    );
    assert_eq!(
        reason(unknown(Some("background"), Some("idle"))),
        could_not_check
    );
}

#[tokio::test]
async fn adoption_marks_surfaced_rows_once() {
    let pool = pool().await;
    let sm = SessionManager::for_tests();
    let surfaced = row(&pool, "surfaced", "origin = 'cli'").await;
    let background = row(&pool, "background", "origin = 'claude-bg'").await;
    let plain = row(&pool, "plain", "").await;
    // One of Fleetify's own that was open in a terminal: not surfaced.
    let linked = row(
        &pool,
        "linked",
        "external_seen_at = '2026-11-27T10:00:00+00:00'",
    )
    .await;

    for s in [&surfaced, &background, &plain, &linked] {
        mark_adopted(&pool, &sm, s)
            .await
            .expect("the row is marked");
    }
    let first = reload(&pool, "surfaced").await.adopted_at;
    assert!(first.is_some(), "a surfaced row is adopted");
    assert!(reload(&pool, "background").await.adopted_at.is_some());
    assert_eq!(reload(&pool, "plain").await.adopted_at, None);
    assert_eq!(reload(&pool, "linked").await.adopted_at, None);

    // A later send, with the row as it was loaded before the first one
    // and as it is now: the time of the first send stays.
    tokio::time::sleep(Duration::from_millis(5)).await;
    for s in [&surfaced, &reload(&pool, "surfaced").await] {
        mark_adopted(&pool, &sm, s)
            .await
            .expect("a second send is fine");
        assert_eq!(reload(&pool, "surfaced").await.adopted_at, first);
    }

    // R57: telemetry hears of a surfaced row from its adoption on,
    // starting with its session start: one for each, once.
    let started: Vec<Value> = sm
        .reported_session_starts()
        .iter()
        .map(|start| start["session_id"].clone())
        .collect();
    assert_eq!(started, [json!("surfaced"), json!("background")]);
}

/// R57: an adopted row's session start says what one of a session made
/// in Fleetify says: its id, tool, model, status and folder, and when,
/// which is its adoption. It is named by its folder: the row's own
/// title comes from the user's conversation in the terminal (the title
/// Claude Code gave it, or the start of its first prompt), and that is
/// not sent.
#[tokio::test]
async fn an_adopted_rows_session_start_names_it_by_its_folder() {
    let pool = pool().await;
    let sm = SessionManager::for_tests();
    let s = row(
        &pool,
        "surfaced",
        "origin = 'cli', title = 'Fix the login page', \
             project_path = '/home/u/notes/', status = 'idle'",
    )
    .await;

    mark_adopted(&pool, &sm, &s)
        .await
        .expect("the row is marked");

    let adopted_at = reload(&pool, "surfaced").await.adopted_at;
    assert_eq!(
        sm.reported_session_starts(),
        [json!({
            "session_id": "surfaced",
            "tool": "claude-code",
            "model": null,
            "status": "idle",
            "title": "notes",
            "project_path": "/home/u/notes/",
            "started_at": adopted_at.expect("it is adopted"),
        })]
    );
}

#[test]
fn the_fresh_listing_is_unknown_unless_the_listings_that_speak_for_the_row_succeeded() {
    let mine = live(UPSTREAM, ExternalWhere::Terminal, ExternalState::Idle);
    let other = live("another", ExternalWhere::Background, ExternalState::Working);
    let system = || listing("system", Some(vec![mine.clone()]));
    let work = || listing("dir:work", Some(vec![other.clone()]));
    let failed = |account| listing(account, None);
    let both = Some(vec![mine.clone(), other.clone()]);

    // A row with an account: its own listing has to have succeeded.
    // What the others hold counts too, and a failed one of them doesn't
    // make the row's own unknown.
    assert_eq!(fresh_for(&[system(), work()], Some("system")), both);
    assert_eq!(
        fresh_for(&[system(), failed("dir:work")], Some("system")),
        Some(vec![mine.clone()])
    );
    assert_eq!(fresh_for(&[failed("system"), work()], Some("system")), None);

    // No listing speaks for the row's account: the account was removed,
    // or its config dir is gone. Then every listing has to have
    // succeeded, as for a row without an account, which is also what
    // closes such a row (R19). Otherwise the row could never be checked.
    assert_eq!(fresh_for(&[system(), work()], Some("gone")), both);
    assert_eq!(
        fresh_for(&[system(), failed("dir:work")], Some("gone")),
        None
    );
    assert_eq!(fresh_for(&[failed("system"), work()], Some("gone")), None);

    // A row without an account follows the main account, whichever that
    // is: every listing has to have succeeded.
    assert_eq!(fresh_for(&[system(), work()], None), both);
    assert_eq!(fresh_for(&[system(), failed("dir:work")], None), None);
    assert_eq!(fresh_for(&[failed("system"), work()], None), None);

    // No listing at all says nothing about any row.
    assert_eq!(fresh_for(&[], None), None);
    assert_eq!(fresh_for(&[], Some("system")), None);

    // Nothing open is an answer too.
    assert_eq!(
        fresh_for(&[listing("system", Some(Vec::new()))], Some("system")),
        Some(Vec::new())
    );
}

#[test]
fn the_refusal_event_carries_what_the_composer_needs() {
    let GuardOutcome::Refuse(info) = open("terminal", "working", "guided") else {
        unreachable!()
    };
    assert_eq!(
        refusal_event("row-1", &info),
        json!({
            "type": "external_open",
            "session_id": "row-1",
            "open": true,
            "where": "terminal",
            "state": "working",
            "release": "guided",
            "can_copy": true,
        })
    );

    let GuardOutcome::Refuse(info) = unknown(None, None) else {
        unreachable!()
    };
    assert_eq!(
        refusal_event("row-1", &info),
        json!({
            "type": "external_open",
            "session_id": "row-1",
            "open": null,
            "where": null,
            "state": null,
            "release": "none",
            "can_copy": false,
        })
    );
}

#[test]
fn the_external_route_answers_with_the_refusal_or_not_open() {
    let GuardOutcome::Refuse(info) = open("background", "idle", "auto") else {
        unreachable!()
    };
    assert_eq!(GuardOutcome::Refuse(info.clone()).into_info(), info);
    assert_eq!(
        serde_json::to_value(GuardOutcome::Clear.into_info()).expect("it serializes"),
        json!({
            "open": false,
            "where": null,
            "state": null,
            "release": "none",
            "can_copy": false,
        })
    );
}

#[tokio::test]
async fn a_session_open_under_another_account_is_refused_too() {
    let pool = pool().await;
    let s = row(&pool, "mine", "account_id = 'system'").await;
    let listings = vec![
        listing("system", Some(Vec::new())),
        listing(
            "dir:work",
            Some(vec![live(
                UPSTREAM,
                ExternalWhere::Terminal,
                ExternalState::Working,
            )]),
        ),
    ];

    let outcome = check_with(&s, false, async { listings }).await;

    assert_eq!(outcome, open("terminal", "working", TERMINAL_RELEASE));
}

/// One conversation can be listed more than once: here by a terminal,
/// waiting at the prompt, and by the background supervisor, working. The
/// refusal says what the row shows, whichever entry comes first.
#[tokio::test]
async fn a_terminal_next_to_a_working_background_entry_is_refused_as_a_working_terminal() {
    let pool = pool().await;
    let s = row(&pool, "mine", "account_id = 'system'").await;
    let terminal = live(UPSTREAM, ExternalWhere::Terminal, ExternalState::Idle);
    let background = live(UPSTREAM, ExternalWhere::Background, ExternalState::Working);

    for entries in [
        vec![background.clone(), terminal.clone()],
        vec![terminal.clone(), background.clone()],
    ] {
        let listings = vec![listing("system", Some(entries))];
        let outcome = check_with(&s, false, async { listings }).await;
        assert_eq!(outcome, open("terminal", "working", TERMINAL_RELEASE));
    }

    // The background entry alone under another account: still one
    // conversation.
    let listings = vec![
        listing("system", Some(vec![terminal])),
        listing("dir:work", Some(vec![background])),
    ];
    let fresh = fresh_for(&listings, Some("system")).expect("both listings succeeded");
    assert_eq!(fresh.len(), 1, "{fresh:?}");
}

/// The guard goes by what Claude Code lists as open, not by whether the
/// session's transcript was found: here the adapter's own listing, for
/// an account whose config dir holds no transcript of the conversation.
#[tokio::test]
async fn a_session_listed_without_a_transcript_is_refused() {
    let pool = pool().await;
    let s = row(&pool, "mine", "account_id = 'system'").await;
    let config = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(config.path().join("projects")).expect("the projects folder");
    let agents = json!([{
        "pid": 4242, "cwd": "/work/app", "kind": "interactive",
        "sessionId": UPSTREAM, "status": "busy",
    }])
    .to_string();
    let sessions = claude::listing_from(
        agents.as_bytes(),
        Some("system"),
        config.path(),
        spawned::since_now(),
    )
    .expect("a listing");
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(sessions[0].transcript, None);

    let listings = vec![listing("system", Some(sessions.clone()))];
    assert_eq!(
        check_with(&s, false, async { listings }).await,
        open("terminal", "working", TERMINAL_RELEASE)
    );

    // The folder rule counts it too: a row made to continue the newest
    // conversation in that folder would write into this one.
    let continues = continue_row(&pool, "continues", "continue", "/work/app").await;
    let listings = vec![listing("system", Some(sessions))];
    assert_eq!(
        check_with(&continues, false, async { listings }).await,
        open_in_its_folder("terminal", "working")
    );
}

/// L-6: an entry the adapter doesn't fully know is open all the same:
/// one of a kind it has no name for, one without a kind, one that gives
/// no folder. A row that continues its conversation is refused while it
/// is listed. Here the adapter's own listing.
///
/// Cm7b: Fleetify can make a terminal's CLI let go of a session only
/// where it knows that a terminal holds it. A holder of a kind it has
/// no name for, an IDE or a remote one say, the user has to close.
#[tokio::test]
async fn a_session_listed_by_an_entry_the_adapter_does_not_fully_know_is_refused() {
    let pool = pool().await;
    let s = row(&pool, "mine", "account_id = 'system'").await;
    let config = tempfile::tempdir().expect("a temp dir");
    std::fs::create_dir(config.path().join("projects")).expect("the projects folder");

    for (case, entry, release) in [
        (
            "a kind of its own",
            json!({"pid": 4242, "cwd": "/work/app", "kind": "ide",
                       "sessionId": UPSTREAM, "status": "busy"}),
            "guided",
        ),
        (
            "no kind",
            json!({"pid": 4242, "cwd": "/work/app",
                       "sessionId": UPSTREAM, "status": "busy"}),
            "guided",
        ),
        (
            "no folder",
            json!({"pid": 4242, "kind": "interactive",
                       "sessionId": UPSTREAM, "status": "busy"}),
            TERMINAL_RELEASE,
        ),
    ] {
        let sessions = claude::listing_from(
            json!([entry]).to_string().as_bytes(),
            Some("system"),
            config.path(),
            spawned::since_now(),
        )
        .expect("a listing");
        let listings = vec![listing("system", Some(sessions))];
        assert_eq!(
            check_with(&s, false, async { listings }).await,
            open("terminal", "working", release),
            "{case}"
        );
    }
}

/// R42: a session whose transcript Claude Code keeps under another
/// project folder is listed without one, and no row is made for it. A
/// row that continues its conversation is refused like any other: the
/// terminal has it open, wherever the file is.
#[tokio::test]
async fn a_session_filed_under_another_project_folder_is_refused() {
    let pool = pool().await;
    let s = row(&pool, "mine", "account_id = 'system'").await;
    let config = tempfile::tempdir().expect("a temp dir");
    keep_transcript(config.path(), "/work/started-here", UPSTREAM);
    let agents = json!([{
        "pid": 4242, "cwd": "/work/app", "kind": "interactive",
        "sessionId": UPSTREAM, "status": "idle",
    }])
    .to_string();
    let sessions = claude::listing_from(
        agents.as_bytes(),
        Some("system"),
        config.path(),
        spawned::since_now(),
    )
    .expect("a listing");
    assert_eq!(sessions.len(), 1, "{sessions:?}");
    assert_eq!(
        sessions[0].transcript, None,
        "not in the folder a turn would look in"
    );

    let listings = vec![listing("system", Some(sessions))];
    assert_eq!(
        check_with(&s, false, async { listings }).await,
        open("terminal", "idle", TERMINAL_RELEASE)
    );
}

/// R43: a print-mode run that nobody registered as Fleetify's own (a
/// script's or another tool's `claude -p --resume`) gets no row of its
/// own, but it is open: Claude Code lists it, and it writes the
/// transcript. A row that continues its conversation is refused while
/// it runs. Here the adapter's own listing, with the run's transcript
/// where a turn would look for it.
#[tokio::test]
async fn a_print_mode_run_on_the_rows_conversation_is_refused() {
    let pool = pool().await;
    let s = row(&pool, "mine", "account_id = 'system'").await;
    let config = tempfile::tempdir().expect("a temp dir");
    let project = config
        .path()
        .join("projects")
        .join(claude_history::encode_project_dir("/work/app"));
    std::fs::create_dir_all(&project).expect("the project folder");
    let transcript = project.join(format!("{UPSTREAM}.jsonl"));
    std::fs::write(
        &transcript,
        json!({"type": "user", "uuid": "u1", "entrypoint": "sdk-cli",
                   "message": {"content": "from a script"}})
        .to_string()
            + "\n",
    )
    .expect("write the transcript");
    let agents = json!([{
        "pid": 4242, "cwd": "/work/app", "kind": "interactive",
        "sessionId": UPSTREAM, "status": "busy",
    }])
    .to_string();
    let sessions = claude::listing_from(
        agents.as_bytes(),
        Some("system"),
        config.path(),
        spawned::since_now(),
    )
    .expect("a listing");
    assert_eq!(sessions.len(), 1, "it is listed: {sessions:?}");
    assert_eq!(
        sessions[0].transcript.as_deref(),
        Some(transcript.as_path())
    );

    let listings = vec![listing("system", Some(sessions))];
    assert_eq!(
        check_with(&s, false, async { listings }).await,
        open("terminal", "working", TERMINAL_RELEASE)
    );
}

#[tokio::test]
async fn a_failed_listing_of_the_rows_account_counts_as_unknown() {
    let pool = pool().await;
    let surfaced = row(&pool, "surfaced", "origin = 'cli', account_id = 'system'").await;
    let plain = row(&pool, "plain", "account_id = 'system'").await;
    let listings = || async { vec![listing("system", None)] };

    assert_eq!(
        check_with(&surfaced, false, listings()).await,
        unknown(None, None)
    );
    assert_eq!(
        check_with(&plain, false, listings()).await,
        GuardOutcome::Clear
    );
}

/// A terminal-linked row whose account no listing speaks for: the user
/// removed the account, or deleted its `~/.claude-<name>` folder. With
/// every listing in and its conversation in none, it is not open
/// anywhere, and the user can go on with it. Unknown is only what a
/// failed listing leaves.
#[tokio::test]
async fn a_linked_row_of_an_account_without_a_listing_is_checked_against_all_of_them() {
    let pool = pool().await;
    let s = row(
        &pool,
        "mine",
        "origin = 'cli', account_id = 'dir:.claude-gone', \
             external_seen_at = '2026-11-27T10:00:00+00:00'",
    )
    .await;
    let nothing_open = || async {
        vec![
            listing("system", Some(Vec::new())),
            listing("dir:.claude-work", Some(Vec::new())),
        ]
    };
    let one_failed = || async {
        vec![
            listing("system", Some(Vec::new())),
            listing("dir:.claude-work", None),
        ]
    };
    let open_elsewhere = || async {
        vec![
            listing("system", Some(Vec::new())),
            listing(
                "dir:.claude-work",
                Some(vec![live(
                    UPSTREAM,
                    ExternalWhere::Terminal,
                    ExternalState::Idle,
                )]),
            ),
        ]
    };

    assert_eq!(
        check_with(&s, false, nothing_open()).await,
        GuardOutcome::Clear
    );
    assert_eq!(
        check_with(&s, false, one_failed()).await,
        unknown(None, None)
    );
    assert_eq!(
        check_with(&s, false, open_elsewhere()).await,
        open("terminal", "idle", TERMINAL_RELEASE)
    );
    // With no listing at all there is nothing to go by.
    assert_eq!(
        check_with(&s, false, async { Vec::new() }).await,
        unknown(None, None)
    );
}

#[tokio::test]
async fn a_listing_that_takes_too_long_counts_as_unknown() {
    let pool = pool().await;
    let surfaced = row(&pool, "surfaced", "origin = 'cli'").await;
    let plain = row(&pool, "plain", "").await;
    // From here on only the timeout is waited for, so the clock can run
    // by itself. The database above needs the real one.
    tokio::time::pause();
    let started = tokio::time::Instant::now();

    let outcome = check_with(&surfaced, false, std::future::pending()).await;

    assert_eq!(outcome, unknown(None, None));
    // The paused clock moves in whole milliseconds.
    let waited = started.elapsed();
    let allowed = CHECK_TIMEOUT..CHECK_TIMEOUT + Duration::from_millis(50);
    assert!(allowed.contains(&waited), "waited {waited:?}");
    assert_eq!(
        check_with(&plain, false, std::future::pending()).await,
        GuardOutcome::Clear
    );
}

/// R58: a send waits for the listing as long as the poller does. A
/// listing that is slow, on a slow disk or under an antivirus that scans
/// each start, but done within the time the poller gives it, is an
/// answer, not "unknown".
#[tokio::test]
async fn a_listing_as_slow_as_the_poller_allows_is_waited_for() {
    let pool = pool().await;
    let surfaced = row(&pool, "surfaced", "origin = 'cli', account_id = 'system'").await;
    tokio::time::pause();
    let slow = async {
        tokio::time::sleep(claude::LIST_TIMEOUT - Duration::from_millis(1)).await;
        vec![listing("system", Some(Vec::new()))]
    };

    assert_eq!(
        check_with(&surfaced, false, slow).await,
        GuardOutcome::Clear
    );
}

/// An account whose `claude agents` hangs counts as unknown once its
/// run has had the listing's time, as in the poller. The runs start a
/// moment after the guard begins to wait, and the accounts that
/// answered still count: a row one of them speaks for gets its answer.
#[tokio::test]
async fn an_account_whose_listing_hangs_leaves_the_other_accounts_answers() {
    let pool = pool().await;
    let surfaced = row(&pool, "surfaced", "origin = 'cli', account_id = 'system'").await;
    tokio::time::pause();
    let one_hung = async {
        tokio::time::sleep(claude::LIST_TIMEOUT + Duration::from_millis(5)).await;
        vec![
            listing("system", Some(Vec::new())),
            listing("dir:.claude-hung", None),
        ]
    };

    assert_eq!(
        check_with(&surfaced, false, one_hung).await,
        GuardOutcome::Clear
    );
}

/// What [`shared_listing_in`] answers the checks of these tests with:
/// listing `n`, which tells one listing from another.
fn listing_number(n: usize) -> Vec<AccountListing> {
    vec![AccountListing {
        account_id: Some(format!("listing {n}")),
        sessions: Ok(Vec::new()),
    }]
}

/// How long a listing of these tests takes, on the paused clock.
const A_LISTING_TAKES: Duration = Duration::from_millis(100);

/// L-10: checks that want a listing at about the same time share one.
/// A check that comes while a listing runs waits for it, and one that
/// comes less than [`REUSE_FOR`] after it was over takes its answer: a
/// Fleet broadcast checks many rows at once, and each check would
/// otherwise start a `claude` per account. A check that comes later
/// lists again. Over a listing of the test's own, on a paused clock,
/// which runs on every platform.
#[tokio::test(start_paused = true)]
async fn checks_at_about_the_same_time_take_the_same_listing() {
    let latest = tokio::sync::Mutex::new(Latest {
        running: None,
        done: None,
    });
    let started = std::sync::atomic::AtomicUsize::new(0);
    let list = || {
        let n = started.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        async move {
            tokio::time::sleep(A_LISTING_TAKES).await;
            listing_number(n)
        }
    };

    let (first, second) = tokio::join!(
        shared_listing_in(&latest, list),
        shared_listing_in(&latest, list)
    );
    assert_eq!((first, second), (listing_number(1), listing_number(1)));

    // Right as it is over, and a moment before that stops counting.
    assert_eq!(shared_listing_in(&latest, list).await, listing_number(1));
    tokio::time::sleep(REUSE_FOR - Duration::from_millis(1)).await;
    assert_eq!(shared_listing_in(&latest, list).await, listing_number(1));

    tokio::time::sleep(Duration::from_millis(1)).await;
    assert_eq!(shared_listing_in(&latest, list).await, listing_number(2));
}

/// A check given up on while it waits for its listing (its sender is
/// gone, say) leaves that listing running. The next check takes its
/// answer instead of starting another after waiting for it. A listing
/// left that way and over long before the next check comes is no
/// answer for it: that check lists again. Over a listing of the test's
/// own, on a paused clock, which runs on every platform.
#[tokio::test(start_paused = true)]
async fn a_listing_given_up_on_answers_the_next_check_while_it_is_fresh() {
    let latest = tokio::sync::Mutex::new(Latest {
        running: None,
        done: None,
    });
    let started = std::sync::atomic::AtomicUsize::new(0);
    let list = || {
        let n = started.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        async move {
            tokio::time::sleep(A_LISTING_TAKES).await;
            listing_number(n)
        }
    };
    let given_up_on =
        |latest| tokio::time::timeout(A_LISTING_TAKES / 2, shared_listing_in(latest, list));

    assert!(
        given_up_on(&latest).await.is_err(),
        "the check was given up on"
    );
    assert_eq!(shared_listing_in(&latest, list).await, listing_number(1));

    // Past the time that answer is taken again, a check given up on
    // starts a listing of its own. It is over 100 ms after it starts,
    // and the next check comes more than REUSE_FOR after that.
    tokio::time::sleep(REUSE_FOR).await;
    assert!(
        given_up_on(&latest).await.is_err(),
        "the check was given up on"
    );
    tokio::time::sleep(A_LISTING_TAKES + REUSE_FOR).await;
    assert_eq!(shared_listing_in(&latest, list).await, listing_number(3));
}

/// The listing shared with `claude` behind it: two checks at once start
/// one `claude` per account, and a check that comes later lists again.
/// Against a stand-in `claude` on PATH, under two accounts. When a
/// listing's answer is taken again is the test above's.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn checks_at_about_the_same_time_share_one_listing() {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    // The System account and a ~/.claude-<name> one, both with
    // transcripts, so each listing runs `claude` under both.
    for config_dir in [".claude", ".claude-work"] {
        std::fs::create_dir_all(home.path().join(config_dir).join("projects"))
            .expect("a projects folder");
    }
    let cli = crate::test_support::StandInClaude::new("[]\n");
    let _path = cli.on_path();
    forget_the_shared_listing().await;
    let pool = pool().await;
    let s = row(&pool, "mine", "origin = 'cli', account_id = 'system'").await;

    // Both checks wait while the listing runs. It is let go once
    // `claude` has started under both accounts.
    let release = async {
        cli.started(2).await;
        cli.release();
    };
    let (first, second, ()) = tokio::join!(check(&pool, &s), check(&pool, &s), release);

    assert_eq!(first, GuardOutcome::Clear);
    assert_eq!(second, GuardOutcome::Clear);
    assert_eq!(cli.runs(), 2, "one run per account, for both checks");

    tokio::time::sleep(REUSE_FOR + Duration::from_millis(100)).await;
    assert_eq!(check(&pool, &s).await, GuardOutcome::Clear);
    assert_eq!(cli.runs(), 4, "a check that comes later lists again");
}

/// A check given up on while it waits for its listing (its sender is
/// gone, say) leaves that listing running. The next check takes its
/// answer instead of starting another after waiting for it. A listing
/// left that way and over long before the next check comes is no
/// answer for it: that check lists again. Against stand-in `claude`s on
/// PATH, which wait until they are let go.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn a_listing_whose_check_was_given_up_on_answers_the_next_check_while_it_is_fresh() {
    let home = tempfile::tempdir().expect("a temp dir");
    let _pin = PinnedHome::new(home.path());
    std::fs::create_dir_all(home.path().join(".claude").join("projects"))
        .expect("a projects folder");
    let cli = crate::test_support::StandInClaude::new("[]\n");
    let _path = cli.on_path();
    forget_the_shared_listing().await;
    let pool = pool().await;
    let s = row(&pool, "mine", "origin = 'cli', account_id = 'system'").await;

    // The first check is given up on once its listing runs.
    tokio::select! {
        _ = check(&pool, &s) => panic!("the listing ended before it was let go"),
        () = cli.started(1) => {}
    }
    let release = async {
        cli.release();
    };
    let (next, ()) = tokio::join!(check(&pool, &s), release);
    assert_eq!(next, GuardOutcome::Clear);
    assert_eq!(cli.runs(), 1, "the next check took the listing that ran");

    // Again, with a listing that is over long before the next check.
    // Past the time an answer is taken again, the next check lists.
    tokio::time::sleep(REUSE_FOR + Duration::from_millis(100)).await;
    let later = crate::test_support::StandInClaude::new("[]\n");
    let _later_path = later.on_path();
    tokio::select! {
        _ = check(&pool, &s) => panic!("the listing ended before it was let go"),
        () = later.started(1) => {}
    }
    later.release();
    // As long as `StandInClaude::started` waits, at most.
    let mut waited = 0;
    while !LATEST
        .lock()
        .await
        .running
        .as_ref()
        .is_some_and(|task| task.is_finished())
    {
        waited += 1;
        assert!(waited < 1500, "the listing given up on never ended");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(REUSE_FOR + Duration::from_millis(100)).await;
    assert_eq!(check(&pool, &s).await, GuardOutcome::Clear);
    assert_eq!(later.runs(), 2, "a check that comes later lists again");
}

/// Forget the guard's latest listing, so a test's checks list what its
/// own setup has. Another test's listing could otherwise answer them.
/// Only the tests against a stand-in `claude` poll the real listing,
/// and those run where the stand-in, a shell script, does.
#[cfg(unix)]
async fn forget_the_shared_listing() {
    let mut latest = LATEST.lock().await;
    latest.running = None;
    latest.done = None;
}

#[tokio::test]
async fn a_row_the_guard_has_nothing_to_say_about_is_never_listed() {
    let pool = pool().await;
    let codex = row(&pool, "codex", "tool = 'codex-cli', origin = 'cli'").await;
    let no_upstream = row(&pool, "new", "claude_session_id = NULL").await;

    for s in [&codex, &no_upstream] {
        let outcome = check_with(s, false, async { panic!("{}: a listing was taken", s.id) }).await;
        assert_eq!(outcome, GuardOutcome::Clear, "{}", s.id);
    }
}

/// One transcript line in the key shape Claude Code writes, ended by
/// its newline: a prompt (`user`) or a reply in words (`assistant`).
fn line(uuid: &str, parent: Option<&str>, kind: &str) -> String {
    let content = match kind {
        "user" => json!(format!("prompt {uuid}")),
        _ => json!([{"type": "text", "text": format!("reply {uuid}")}]),
    };
    let mut line = json!({
        "type": kind,
        "uuid": uuid,
        "parentUuid": parent,
        "isSidechain": false,
        "timestamp": "2026-11-27T10:00:00.000Z",
        "message": {"role": kind, "content": content},
    })
    .to_string();
    line.push('\n');
    line
}

/// Link row `id` to a transcript of its own that holds `lines`.
async fn link(pool: &SqlitePool, dir: &Path, id: &str, lines: &[String]) -> PathBuf {
    let transcript = dir.join(format!("{id}.jsonl"));
    std::fs::write(&transcript, lines.concat()).expect("write the transcript");
    sqlx::query("UPDATE sessions SET transcript_path = ? WHERE id = ?")
        .bind(transcript.to_str().expect("a UTF-8 path"))
        .bind(id)
        .execute(pool)
        .await
        .expect("link the row");
    transcript
}

fn append(transcript: &Path, lines: &[String]) {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(transcript)
        .expect("open the transcript")
        .write_all(lines.concat().as_bytes())
        .expect("append to the transcript");
}

/// The transcript entries a row holds as messages, by upstream `uuid`.
async fn imported(pool: &SqlitePool, id: &str) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT upstream_uuid FROM messages \
             WHERE session_id = ? AND upstream_uuid IS NOT NULL ORDER BY timestamp, rowid",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .expect("read the messages")
}

/// A surfaced row whose terminal wrote one exchange that isn't imported
/// yet.
async fn surfaced_with_a_transcript(pool: &SqlitePool, dir: &Path) -> Session {
    row(pool, "surfaced", "origin = 'cli', account_id = 'system'").await;
    let lines = [line("A", None, "user"), line("B", Some("A"), "assistant")];
    link(pool, dir, "surfaced", &lines).await;
    reload(pool, "surfaced").await
}

#[tokio::test]
async fn a_refused_turn_leaves_the_row_as_it_was() {
    let pool = pool().await;
    let sm = SessionManager::for_tests();
    let dir = tempfile::tempdir().expect("a temp dir");
    let s = surfaced_with_a_transcript(&pool, dir.path()).await;
    let before = serde_json::to_value(&s).expect("a session serializes");
    let listings = vec![listing(
        "system",
        Some(vec![live(
            UPSTREAM,
            ExternalWhere::Terminal,
            ExternalState::Idle,
        )]),
    )];

    let outcome = begin_turn_with(&pool, &sm, &s, false, async { listings }).await;

    assert_eq!(outcome, open("terminal", "idle", TERMINAL_RELEASE));
    let after = serde_json::to_value(reload(&pool, "surfaced").await).unwrap();
    assert_eq!(after, before, "not adopted, no cursor, same status");
    assert!(imported(&pool, "surfaced").await.is_empty());
    assert_eq!(sm.reported_session_starts(), Vec::<Value>::new());
}

#[tokio::test]
async fn a_turn_that_may_start_adopts_the_row_and_catches_the_mirror_up() {
    let pool = pool().await;
    let sm = SessionManager::for_tests();
    let dir = tempfile::tempdir().expect("a temp dir");
    let s = surfaced_with_a_transcript(&pool, dir.path()).await;
    let listings = vec![listing("system", Some(Vec::new()))];

    let outcome = begin_turn_with(&pool, &sm, &s, false, async { listings }).await;

    assert_eq!(outcome, GuardOutcome::Clear);
    let after = reload(&pool, "surfaced").await;
    assert!(after.adopted_at.is_some(), "the row is adopted");
    assert_eq!(after.status, s.status, "the status is the flow's to set");
    assert_eq!(imported(&pool, "surfaced").await, ["A", "B"]);
    let started = sm.reported_session_starts();
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0]["session_id"], "surfaced");
}

/// What the terminal wrote has to be in the mirror before a turn:
/// `end_turn` moves the cursor past everything the transcript holds by
/// then. When that catch-up fails, the turn doesn't start, as when the
/// listing fails, and the user can send again.
#[tokio::test]
async fn a_turn_whose_mirror_cant_be_caught_up_is_refused_as_unknown() {
    let pool = pool().await;
    let sm = SessionManager::for_tests();
    let dir = tempfile::tempdir().expect("a temp dir");
    let s = surfaced_with_a_transcript(&pool, dir.path()).await;
    // A folder where the transcript should be: it is there, and can't
    // be read.
    let transcript = s.transcript_path.as_deref().expect("a linked row");
    std::fs::remove_file(transcript).expect("delete the transcript");
    std::fs::create_dir(transcript).expect("make a folder in its place");
    let before = serde_json::to_value(&s).expect("a session serializes");
    let listings = vec![listing("system", Some(Vec::new()))];

    let outcome = begin_turn_with(&pool, &sm, &s, false, async { listings }).await;

    assert_eq!(outcome, unknown(None, None));
    let after = serde_json::to_value(reload(&pool, "surfaced").await).unwrap();
    assert_eq!(after, before, "not adopted, no cursor, same status");
    assert_eq!(sm.reported_session_starts(), Vec::<Value>::new());
}

/// A-r1: only a row with a transcript has a mirror to catch up, and so
/// something a turn would skip for good. A row with none gets its turn
/// when the catch-up fails, as it does when the database can't be
/// read (R41): whether it may start doesn't depend on the mirror.
#[tokio::test]
async fn a_row_with_nothing_to_mirror_gets_its_turn_when_the_catch_up_fails() {
    let pool = pool().await;
    let sm = SessionManager::for_tests();
    let dir = tempfile::tempdir().expect("a temp dir");
    let linked = surfaced_with_a_transcript(&pool, dir.path()).await;
    let plain = row(&pool, "plain", "account_id = 'system'").await;
    // The catch-up reads a column that is gone.
    sqlx::query("ALTER TABLE sessions RENAME COLUMN transcript_leaf TO transcript_leaf_away")
        .execute(&pool)
        .await
        .expect("take the column away");
    let listings = || async { vec![listing("system", Some(Vec::new()))] };

    let plain_turn = begin_turn_with(&pool, &sm, &plain, false, listings()).await;
    let linked_turn = begin_turn_with(&pool, &sm, &linked, false, listings()).await;

    assert_eq!(plain_turn, GuardOutcome::Clear);
    assert_eq!(linked_turn, unknown(None, None));
}

#[tokio::test]
async fn ending_a_turn_moves_the_mirror_past_it_before_the_status_changes() {
    let pool = pool().await;
    let sm = SessionManager::for_tests();
    let dir = tempfile::tempdir().expect("a temp dir");
    let now = Utc::now();
    row(&pool, "mine", "").await;
    let before = [line("A", None, "user"), line("B", Some("A"), "assistant")];
    let transcript = link(&pool, dir.path(), "mine", &before).await;
    importer::import_session(&pool, &sm, "mine")
        .await
        .expect("the terminal's exchange is imported");
    // The session closed a moment ago, so the import tick still reads
    // the row. Then Fleetify runs a turn, which the CLI writes into the
    // same transcript.
    sqlx::query("UPDATE sessions SET status = 'running', external_closed_at = ? WHERE id = ?")
        .bind(now.to_rfc3339())
        .bind("mine")
        .execute(&pool)
        .await
        .expect("start the turn");
    append(
        &transcript,
        &[
            line("C", Some("B"), "user"),
            line("D", Some("C"), "assistant"),
        ],
    );
    let end = std::fs::metadata(&transcript)
        .expect("the transcript")
        .len() as i64;
    // Records the cursor at each moment the status changes.
    for sql in [
        "CREATE TABLE status_probe (status TEXT, transcript_offset INTEGER)",
        "CREATE TRIGGER status_probe AFTER UPDATE OF status ON sessions BEGIN \
             INSERT INTO status_probe VALUES (NEW.status, NEW.transcript_offset); END",
    ] {
        sqlx::query(sql)
            .execute(&pool)
            .await
            .expect("set the probe");
    }

    end_turn(&pool, &sm, "mine", "idle").await;

    let probe: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT status, transcript_offset FROM status_probe")
            .fetch_all(&pool)
            .await
            .expect("read the probe");
    assert_eq!(probe, [("idle".to_string(), Some(end))]);
    // The mirror is let back in, and finds nothing of the turn to take.
    let failures = importer::Failures::default();
    assert_eq!(importer::import_tick(&pool, &sm, &failures, now).await, 0);
    assert_eq!(imported(&pool, "mine").await, ["A", "B"]);
}

#[tokio::test]
async fn ending_a_turn_on_a_row_without_a_transcript_sets_its_status() {
    let pool = pool().await;
    let sm = SessionManager::for_tests();
    row(&pool, "mine", "status = 'running'").await;

    end_turn(&pool, &sm, "mine", "error").await;

    let after = reload(&pool, "mine").await;
    assert_eq!(after.status, "error");
    assert_eq!(after.transcript_offset, None);
}
