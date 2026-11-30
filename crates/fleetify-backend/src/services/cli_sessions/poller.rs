//! Starts the work on the sessions that are open outside Fleetify, and
//! holds the switch that stops it.
//!
//! Two loops run for as long as the backend does:
//!
//! - The listing loop asks the adapters what is open and brings the rows in
//!   line with the answer ([`reconcile`]).
//! - The import loop copies what the transcripts gained into the rows'
//!   messages ([`importer`]).
//!
//! Each loop is one task that finishes a pass before it waits for the next.
//! Two listing passes at once could give one conversation two rows: a pass
//! looks for the conversation's row first and creates it afterwards. A pass
//! that panics is logged and given up, and its loop goes on with the next.
//! So does the listing loop when the step before its passes panics.
//!
//! "Show sessions from terminals" in Settings is a row in `app_flags`. Both
//! loops read it on every pass, so a change takes effect within one pass.
//!
//! `FLEETIFY_CLAUDE_BG_AUTODETECT=0` is the hard off for these loops.
//! Neither starts, so no row is surfaced, kept current or mirrored. The
//! rows an earlier run left are put right once ([`tidy_up_once`]).
//!
//! The hard off stops the poller, not the send guard. Before each turn it
//! covers, the guard still runs `claude agents --json` to see what is open
//! (`guard::check`).

use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures_util::FutureExt;
use sqlx::SqlitePool;
use tokio::time::MissedTickBehavior;

use super::{claude, importer, reconcile, AccountListing};
use crate::config::AppConfig;
use crate::models::account::SYSTEM_ACCOUNT_ID;
use crate::services::accounts;
use crate::session_manager::SessionManager;

/// The `app_flags` key of "Show sessions from terminals".
pub const FLAG_KEY: &str = "cli_sessions.enabled";

/// How often the listing loop runs unless `FLEETIFY_CLAUDE_BG_POLL_MS` says
/// otherwise, and the least it accepts: each pass starts a `claude` process
/// per account.
const DEFAULT_POLL_MS: u64 = 5000;
const MIN_POLL_MS: u64 = 2000;

/// How often the import loop looks at the transcripts.
const IMPORT_INTERVAL_MS: u64 = 1000;

/// What `app_flags` holds for the switch. With nothing stored it is on, and
/// only a stored `0` turns it off.
async fn read_enabled(pool: &SqlitePool) -> sqlx::Result<bool> {
    let stored: Option<String> = sqlx::query_scalar("SELECT value FROM app_flags WHERE key = ?")
        .bind(FLAG_KEY)
        .fetch_optional(pool)
        .await?;
    Ok(stored.as_deref() != Some("0"))
}

/// Whether "Show sessions from terminals" is on. It is until the user turns
/// it off: with nothing stored, and also when what is stored can't be read.
///
/// The loops don't use this. For them a switch that can't be read is
/// unknown, and a pass that can't read it changes nothing.
pub async fn enabled(pool: &SqlitePool) -> bool {
    read_enabled(pool).await.unwrap_or_else(|e| {
        tracing::warn!("could not read the terminal sessions switch: {e}");
        true
    })
}

/// Turn "Show sessions from terminals" on or off.
pub async fn set_enabled(pool: &SqlitePool, on: bool) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO app_flags (key, value) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(FLAG_KEY)
    .bind(if on { "1" } else { "0" })
    .execute(pool)
    .await?;
    Ok(())
}

/// The listing loop's interval in milliseconds, from what
/// `FLEETIFY_CLAUDE_BG_POLL_MS` holds: 5000 when it is unset or no number,
/// and never under 2000.
pub fn poll_interval_ms(raw: Option<&str>) -> u64 {
    raw.and_then(|ms| ms.parse().ok())
        .unwrap_or(DEFAULT_POLL_MS)
        .max(MIN_POLL_MS)
}

/// Start both loops on the current Tokio runtime. They run until it shuts
/// down.
///
/// `FLEETIFY_CLAUDE_BG_AUTODETECT=0` is the hard off: no loop is started,
/// whatever the switch says. Only the rows an earlier run left are put
/// right, once ([`tidy_up_once`]). That is all it stops: the send guard
/// still runs `claude agents --json` before each turn it covers
/// (`guard::check`). `FLEETIFY_CLAUDE_BG_POLL_MS` sets how often the
/// listing loop runs ([`poll_interval_ms`]).
pub fn spawn(pool: SqlitePool, sm: &'static SessionManager, cfg: Arc<AppConfig>) {
    if std::env::var("FLEETIFY_CLAUDE_BG_AUTODETECT").as_deref() == Ok("0") {
        tokio::spawn(async move { tidy_up_once(&pool, Utc::now()).await });
        return;
    }
    let listing_period = Duration::from_millis(poll_interval_ms(
        std::env::var("FLEETIFY_CLAUDE_BG_POLL_MS").ok().as_deref(),
    ));

    let listing_pool = pool.clone();
    tokio::spawn(async move {
        let pool = listing_pool;
        let health = ListingHealth::default();
        let failures = reconcile::Failures::default();
        listing_loop(
            listing_period,
            || reconcile::backfill_adopted(&pool),
            || {
                listing_tick(&pool, sm, &cfg, &health, &failures, Utc::now(), || {
                    claude::list_live(&pool)
                })
            },
        )
        .await;
    });

    tokio::spawn(async move {
        let period = Duration::from_millis(IMPORT_INTERVAL_MS);
        let failures = importer::Failures::default();
        every("import", period, || {
            import_pass(&pool, sm, &failures, Utc::now())
        })
        .await;
    });
}

/// What the hard off still does, once, as of `now`: the two things the
/// listing loop would do to the rows while nothing is listed.
///
/// - The surfaced rows the user already sent to count as adopted
///   ([`reconcile::backfill_adopted`]). This comes first, as in the loop:
///   the 24 h rule below would otherwise take them for rows nobody touched.
/// - Every row that is open elsewhere is closed, and the 24 h rule runs
///   ([`reconcile::close_all_and_archive`]). A row that was open when the
///   app last stopped has nothing else left to close it. It would stay
///   "open" for good, which keeps it out of Fleet's roster.
///
/// This reads and writes the database only, and starts no `claude`. Each
/// step is on its own: one that fails or panics is logged, and the other
/// still runs. Neither is tried again before the next start.
async fn tidy_up_once(pool: &SqlitePool, now: DateTime<Utc>) {
    let adopted = caught(
        "the adoption backfill of the hard off",
        reconcile::backfill_adopted(pool),
    )
    .await;
    match adopted {
        Some(Ok(rows)) if rows > 0 => {
            tracing::info!(rows, "surfaced rows the user had sent to are now adopted");
        }
        Some(Ok(_)) => {}
        Some(Err(e)) => tracing::warn!(
            "could not adopt the surfaced rows the user sent to; \
             it is tried again at the next start: {e:#}"
        ),
        // `caught` has logged it.
        None => {}
    }

    let closed = caught(
        "closing the rows at the hard off",
        reconcile::close_all_and_archive(pool, now),
    )
    .await;
    match closed {
        Some(Ok(report)) if report.closed + report.archived > 0 => tracing::info!(
            ?report,
            "the poller is off (FLEETIFY_CLAUDE_BG_AUTODETECT=0): \
             the rows an earlier run left open are closed"
        ),
        Some(Ok(_)) => {}
        Some(Err(e)) => tracing::warn!(
            "could not close the rows of sessions that were open outside Fleetify; \
             it is tried again at the next start: {e:#}"
        ),
        None => {}
    }
}

/// The listing loop: `pass` every `period`, for good.
///
/// `backfill` runs before the first pass, whose 24 h rule would otherwise
/// count the rows it adopts as ones the user never touched. While it hasn't
/// succeeded it is tried again before each later pass. It never holds a
/// pass back: after a backfill that failed, or panicked, the pass of that
/// tick runs all the same.
async fn listing_loop<B, BF, P, PF>(period: Duration, backfill: B, pass: P)
where
    B: Fn() -> BF,
    BF: Future<Output = anyhow::Result<u64>>,
    P: Fn() -> PF,
    PF: Future,
{
    let backfilled = AtomicBool::new(false);
    every("listing", period, || async {
        if !backfilled.load(Ordering::Relaxed) {
            let done = caught("the adoption backfill of the listing loop", async {
                backfill().await
            })
            .await;
            match done {
                Some(Ok(rows)) => {
                    backfilled.store(true, Ordering::Relaxed);
                    if rows > 0 {
                        tracing::info!(rows, "surfaced rows the user had sent to are now adopted");
                    }
                }
                Some(Err(e)) => tracing::warn!(
                    "could not adopt the surfaced rows the user sent to, \
                     and will try again on the next pass: {e:#}"
                ),
                // `caught` has logged it. Tried again on the next pass too.
                None => {}
            }
        }
        pass().await;
    })
    .await;
}

/// Run `pass` every `period`, for good, one pass at a time: the next one
/// starts only after this one is over. After a pass that took longer than
/// `period` the next one starts at once, and from there the loop is back on
/// its schedule. The other starts it missed are dropped, not made up for.
///
/// A pass that panics doesn't end the loop. Nothing would start it again,
/// and nothing would say that it stopped. The panic is logged as an error
/// under the loop's `name`, and the next pass runs when it is due.
async fn every<P, F>(name: &'static str, period: Duration, mut pass: P)
where
    P: FnMut() -> F,
    F: Future,
{
    let what = format!("a pass of the {name} loop");
    let mut timer = tokio::time::interval(period);
    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        timer.tick().await;
        caught(&what, async {
            pass().await;
        })
        .await;
    }
}

/// Run `work` to its end, and give what it returns. When it panics instead,
/// the panic is logged as an error that names `what`, and there is nothing
/// to give. Whoever called goes on: a loop with its next pass, the hard
/// off's tidy-up with its next step.
///
/// Nothing of the poller's work outlives it but what it committed to the
/// database, and the next pass reads that again from the start. So work cut
/// short by a panic leaves nothing broken behind here.
async fn caught<F: Future>(what: &str, work: F) -> Option<F::Output> {
    match AssertUnwindSafe(work).catch_unwind().await {
        Ok(output) => Some(output),
        Err(panic) => {
            tracing::error!(
                "{what} for sessions open outside Fleetify panicked, and the rest goes on: {}",
                panic_message(panic.as_ref())
            );
            None
        }
    }
}

/// What a panic said, if it said it in words.
fn panic_message(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

/// How each account's listing went on the listing loop's last pass, so
/// that one that fails is said at the default log level when it starts to,
/// and not on every pass ([`Self::note`]).
#[derive(Default)]
struct ListingHealth {
    /// Per account, whether its last listing failed. An account that
    /// wasn't listed on the last pass isn't in it.
    failing: std::sync::Mutex<HashMap<Option<String>, bool>>,
}

impl ListingHealth {
    /// Note how each of a pass's listings went, and say so where that
    /// changed: a warning, with why, the first time an account's listing
    /// fails and each time it goes from working to failing; a line when it
    /// works again. Every failed listing is also logged at debug, on every
    /// pass, where it is made (`claude::list_live`).
    ///
    /// An account is named by its kind, never by its id.
    ///
    /// The listing of no account in particular stands for the accounts that
    /// couldn't be read (`claude::list_live`). It is there only while they
    /// can't be, so its going away is when they can be read again.
    fn note(&self, listings: &[AccountListing]) {
        let mut failing = self.failing.lock().unwrap_or_else(|p| p.into_inner());
        let before = std::mem::take(&mut *failing);
        for listing in listings {
            let failed = listing.sessions.is_none();
            failing.insert(listing.account_id.clone(), failed);
            let why = listing.failure.as_deref().unwrap_or("no reason was given");
            match (before.get(&listing.account_id), failed) {
                (None | Some(false), true) => match listing.account_id.as_deref() {
                    Some(id) => tracing::warn!(
                        "could not list Claude Code's sessions under {}, so which of \
                         them are open stays unknown until they can be: {why}",
                        listing_kind(id)
                    ),
                    None => tracing::warn!(
                        "could not read some of the Claude accounts, so which of their \
                         sessions are open stays unknown until they can be: {why}"
                    ),
                },
                (Some(true), false) => match listing.account_id.as_deref() {
                    Some(id) => tracing::info!(
                        "Claude Code's sessions under {} can be listed again",
                        listing_kind(id)
                    ),
                    None => tracing::info!("the Claude accounts can be read again"),
                },
                _ => {}
            }
        }
        if before.get(&None) == Some(&true) && !failing.contains_key(&None) {
            tracing::info!("the Claude accounts can be read again");
        }
    }
}

/// The account of a listing as the log names it: by its kind, never by its
/// id.
fn listing_kind(id: &str) -> &'static str {
    match id {
        SYSTEM_ACCOUNT_ID => "the System account",
        id if id.starts_with(accounts::DISCOVERED_PREFIX) => "a ~/.claude-<name> account",
        _ => "an account added in Fleetify",
    }
}

/// One pass of the listing loop, as of `now`. `list` asks the adapters what
/// is open.
///
/// - Switch on: the rows are brought in line with what `list` answers. The
///   rows Fleetify runs a turn on are noted before `list` starts
///   ([`reconcile::running_turns`]): a turn that ends while it runs may be
///   in what it answers. When they can't be read, the pass changes
///   nothing. How each account's listing went is noted in `health`, and
///   the rows' failures the loop warned about are in `failures`.
/// - Switch off: nothing is listed, and every row that is open elsewhere is
///   closed. The rows stay until the 24 h rule archives them.
/// - Switch unreadable: unknown, like a listing that failed. Nothing is
///   listed and no row changes.
async fn listing_tick<L, F>(
    pool: &SqlitePool,
    sm: &SessionManager,
    cfg: &AppConfig,
    health: &ListingHealth,
    failures: &reconcile::Failures,
    now: DateTime<Utc>,
    list: L,
) where
    L: FnOnce() -> F,
    F: Future<Output = Vec<AccountListing>>,
{
    let done = match read_enabled(pool).await {
        Ok(true) => {
            let running = match reconcile::running_turns(pool).await {
                Ok(running) => running,
                Err(e) => {
                    tracing::warn!(
                        "could not tell which sessions run a turn of Fleetify's, \
                         so this pass changes nothing: {e:#}"
                    );
                    return;
                }
            };
            let listings = list().await;
            health.note(&listings);
            reconcile::reconcile(pool, sm, cfg, &listings, &running, failures, now).await
        }
        Ok(false) => reconcile::close_all_and_archive(pool, now).await,
        Err(e) => {
            tracing::warn!(
                "could not read the terminal sessions switch, so this pass changes nothing: {e}"
            );
            return;
        }
    };
    match done {
        // `updated` counts every row that is still open, on every pass.
        Ok(report) if report.created + report.closed + report.archived + report.revived > 0 => {
            tracing::debug!(?report, "rows of sessions open outside Fleetify changed");
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(
            "could not bring the rows in line with the sessions open outside Fleetify: {e:#}"
        ),
    }
}

/// One pass of the import loop, as of `now`: how many messages it stored.
/// Nothing is read while the switch is off. Nor while it can't be read,
/// which the listing loop reports. `failures` is what the loop's passes
/// have warned about ([`importer::Failures`]).
async fn import_pass(
    pool: &SqlitePool,
    sm: &SessionManager,
    failures: &importer::Failures,
    now: DateTime<Utc>,
) -> usize {
    match read_enabled(pool).await {
        Ok(true) => importer::import_tick(pool, sm, failures, now).await,
        Ok(false) | Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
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
            sessions: Some(sessions),
            failure: None,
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
        let surfaced: Session =
            sqlx::query_as("SELECT * FROM sessions WHERE claude_session_id = ?")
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
            sessions: None,
            failure: Some(why.to_string()),
        }
    }

    /// One account's listing that found nothing open.
    fn nothing_open(account: &str) -> AccountListing {
        AccountListing {
            account_id: Some(account.to_string()),
            sessions: Some(Vec::new()),
            failure: None,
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
            sessions: None,
            failure: Some(why.to_string()),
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
}
