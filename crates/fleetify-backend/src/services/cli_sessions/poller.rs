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
//! "Show sessions from other apps" in Settings is a row in `app_flags`, and
//! so is the switch of each provider adapter under it (`settings`). Both
//! loops read them on every pass, so a change takes effect within one pass.
//!
//! `FLEETIFY_CLAUDE_BG_AUTODETECT=0` is the hard off for these loops.
//! Neither starts, so no row is surfaced, kept current or mirrored. The
//! rows an earlier run left are put right once (`tidy_up_once`).
//!
//! The hard off stops the poller, not the send guard. Before each turn it
//! covers, the guard still runs `claude agents --json` to see what is open
//! (`guard::check`). The other providers' rows are closed, and their turns
//! go by those rows (`guard::held_elsewhere`), so none of them is refused.

use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures_util::FutureExt;
use sqlx::SqlitePool;
use tokio::time::MissedTickBehavior;

use super::{claude, importer, reconcile, settings, AccountListing, Round, ADAPTERS};
use crate::config::AppConfig;
use crate::models::account::SYSTEM_ACCOUNT_ID;
use crate::services::accounts;
use crate::session_manager::SessionManager;

/// The `app_flags` key of "Show sessions from other apps".
pub const FLAG_KEY: &str = "cli_sessions.enabled";

/// How often the listing loop runs unless `FLEETIFY_CLAUDE_BG_POLL_MS` says
/// otherwise, and the least it accepts: each pass starts a `claude` process
/// per account.
const DEFAULT_POLL_MS: u64 = 5000;
const MIN_POLL_MS: u64 = 2000;

/// How often the import loop looks at the transcripts.
const IMPORT_INTERVAL_MS: u64 = 1000;

/// What an earlier build of the question stored for the switch while the
/// user had not been asked yet. Still read as off, and as a question.
pub const ASK: &str = "ask";

/// The `app_flags` key that marks the switch as not answered yet: a new
/// install, until the user answers the question on the Fleet page. The
/// switch itself is stored as `0` meanwhile, so that nothing from the
/// terminals shows up first, also for a build that knows no question.
const ASK_KEY: &str = "cli_sessions.ask";

/// What `app_flags` holds for the switch, as stored.
async fn read_stored(pool: &SqlitePool) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT value FROM app_flags WHERE key = ?")
        .bind(FLAG_KEY)
        .fetch_optional(pool)
        .await
}

/// What `app_flags` holds for the switch. With nothing stored it is on; a
/// stored `0` turns it off (also while the user is still to be asked), and
/// so does an earlier build's [`ASK`].
pub(super) async fn read_enabled(pool: &SqlitePool) -> sqlx::Result<bool> {
    let stored = read_stored(pool).await?;
    Ok(!matches!(stored.as_deref(), Some("0") | Some(ASK)))
}

/// Whether the user is still to be asked if Fleet should show the sessions
/// open in their terminals ([`ASK_KEY`]): only while the switch is still the
/// `0` the mark came with. A build that knows no mark leaves it in place when
/// it stores an answer, and that answer stands.
pub async fn asking(pool: &SqlitePool) -> sqlx::Result<bool> {
    let marked: Option<i64> = sqlx::query_scalar("SELECT 1 FROM app_flags WHERE key = ?")
        .bind(ASK_KEY)
        .fetch_optional(pool)
        .await?;
    let stored = read_stored(pool).await?;
    Ok((marked.is_some() && stored.as_deref() == Some("0")) || stored.as_deref() == Some(ASK))
}

/// Where the listing loop is with the question of a new install: not looked
/// yet, a new install still to be marked ([`ASK_KEY`]), or done (marked, or
/// no new install). What the first look found stands for the tries after it:
/// a session made meanwhile doesn't make a new install an existing one.
#[derive(Default)]
pub(super) struct Seed(AtomicU8);

const NOT_LOOKED: u8 = 0;
const TO_MARK: u8 = 1;
const SEEDED: u8 = 2;

impl Seed {
    pub(super) fn done(&self) -> bool {
        self.0.load(Ordering::Relaxed) == SEEDED
    }
}

/// Whether this is a new install: nothing stored for the switch and no
/// session at all.
async fn is_new_install(pool: &SqlitePool) -> sqlx::Result<bool> {
    if read_stored(pool).await?.is_some() {
        return Ok(false);
    }
    let any: Option<i64> = sqlx::query_scalar("SELECT 1 FROM sessions LIMIT 1")
        .fetch_optional(pool)
        .await?;
    Ok(any.is_none())
}

/// The switch off and the question standing, unless something is stored for
/// the switch by now (the user set it in Settings meanwhile): in one
/// transaction, so a failed write never leaves it reading as on.
async fn mark_new_install(pool: &SqlitePool) -> sqlx::Result<()> {
    let mut tx = pool.begin().await?;
    let done = sqlx::query(
        "INSERT INTO app_flags (key, value) SELECT ?, '0' \
         WHERE NOT EXISTS (SELECT 1 FROM app_flags WHERE key = ?)",
    )
    .bind(FLAG_KEY)
    .bind(FLAG_KEY)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() > 0 {
        sqlx::query("INSERT OR REPLACE INTO app_flags (key, value) VALUES (?, '1')")
            .bind(ASK_KEY)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

/// On a new install, turn the switch off and mark it [`ASK_KEY`], so that
/// the sessions a new user already has open in their terminals don't fill
/// Fleet before they said they want them there ([`is_new_install`]). An
/// install that has sessions keeps the switch as it was: on, unless the user
/// turned it off. False when it could not be found out or stored yet: the
/// listing loop then lists nothing, and tries again before its next pass.
async fn ask_on_new_install(pool: &SqlitePool, seed: &Seed) -> bool {
    if seed.done() {
        return true;
    }
    if seed.0.load(Ordering::Relaxed) == NOT_LOOKED {
        match is_new_install(pool).await {
            Ok(false) => {
                seed.0.store(SEEDED, Ordering::Relaxed);
                return true;
            }
            Ok(true) => seed.0.store(TO_MARK, Ordering::Relaxed),
            Err(e) => {
                tracing::warn!(
                    "could not tell whether this is a new install for the terminal \
                     sessions question, so nothing is listed until it can: {e}"
                );
                return false;
            }
        }
    }
    match mark_new_install(pool).await {
        Ok(()) => {
            tracing::info!("new install: terminal sessions wait until the user is asked");
            seed.0.store(SEEDED, Ordering::Relaxed);
            true
        }
        Err(e) => {
            tracing::warn!(
                "could not mark a new install for the terminal sessions question, \
                 so nothing is listed until it can: {e}"
            );
            false
        }
    }
}

/// Whether a pass of the listing loop may list: once a new install is known
/// to be marked for the question ([`ask_on_new_install`]). Until then the
/// mark is tried again here, before each pass, and the pass lists nothing
/// while it fails: with nothing stored the switch reads as on, and a pass
/// could bring in a terminal session before the user was asked.
async fn may_list(pool: &SqlitePool, seed: &Seed) -> bool {
    ask_on_new_install(pool, seed).await
}

/// How many sessions are open in other apps that Fleetify has no row for,
/// for the question on the Fleet page: those of every adapter whose switch
/// is on ([`list_enabled`]). `None` when no listing could be read. Starts a
/// `claude` process per account.
pub async fn open_outside(pool: &SqlitePool) -> Option<usize> {
    let round = list_enabled(pool).await;
    let mut seen = false;
    let mut open = 0;
    for listing in round.listings() {
        let Ok(sessions) = &listing.sessions else {
            continue;
        };
        seen = true;
        for live in sessions {
            let known: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM sessions WHERE claude_session_id = ? LIMIT 1")
                    .bind(&live.upstream_id)
                    .fetch_optional(pool)
                    .await
                    .ok()
                    .flatten();
            if known.is_none() {
                open += 1;
            }
        }
    }
    seen.then_some(open)
}

/// Whether "Show sessions from other apps" is on. It is until the user turns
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

/// Turn "Show sessions from other apps" on or off. This answers the
/// question of a new install too.
pub async fn set_enabled(pool: &SqlitePool, on: bool) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO app_flags (key, value) VALUES (?, ?) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(FLAG_KEY)
    .bind(if on { "1" } else { "0" })
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM app_flags WHERE key = ?")
        .bind(ASK_KEY)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// What the adapters whose switch is on list ([`ADAPTERS`],
/// `settings::provider_enabled`), in their order. They are asked all at
/// once, and the round is over when the last has answered. So an adapter
/// that asks another process (a CLI, a daemon, a service) holds its whole
/// listing to a few seconds, and one that takes longer is unknown: it
/// holds up the closing of the other providers' rows no longer than that.
///
/// An adapter whose switch is off isn't asked, and its rows that are open
/// elsewhere are closed ([`reconcile::close_provider`]): nothing lists its
/// sessions any more, so nothing else would close them. The 24 h rule takes
/// the rows from there, as when the main switch is off. Nor does the import
/// loop read them, the final pass after a close included
/// (`importer::import_tick`): their sessions may still run.
///
/// An adapter whose switch can't be read is asked as if it were on, its
/// default: left out, its rows could be closed on the word of another
/// provider's listings. A pass reads the main switch first, and changes
/// nothing when that can't be read.
async fn list_enabled(pool: &SqlitePool) -> Round {
    let mut enabled = Vec::new();
    for adapter in ADAPTERS {
        let on = settings::provider_enabled(pool, adapter.tool)
            .await
            .unwrap_or_else(|e| {
                tracing::warn!(
                    provider = adapter.tool,
                    "could not read a provider's switch, so it counts as on: {e}"
                );
                true
            });
        if on {
            enabled.push(adapter);
        } else if let Err(e) = reconcile::close_provider(pool, adapter.tool, Utc::now()).await {
            tracing::warn!(
                provider = adapter.tool,
                "could not close the open rows of a provider that was turned off: {e:#}"
            );
        }
    }
    let listed: Vec<Vec<AccountListing>> =
        futures_util::future::join_all(enabled.iter().map(|adapter| adapter.list_live(pool))).await;
    let mut round = Round::default();
    for (adapter, listings) in enabled.into_iter().zip(listed) {
        round.push(adapter.tool, adapter.label, listings);
    }
    round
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
/// right, once (`tidy_up_once`). That is all it stops: the send guard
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
        let seed = Seed::default();
        ask_on_new_install(&pool, &seed).await;
        let health = ListingHealth::default();
        let failures = reconcile::Failures::default();
        listing_loop(
            listing_period,
            || reconcile::backfill_adopted(&pool),
            || async {
                if !may_list(&pool, &seed).await {
                    return;
                }
                listing_tick(&pool, sm, &cfg, &health, &failures, Utc::now(), || {
                    list_enabled(&pool)
                })
                .await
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
    /// Per provider and account, whether its last listing failed. An
    /// account that wasn't listed on the last pass isn't in it.
    failing: std::sync::Mutex<HashMap<(&'static str, Option<String>), bool>>,
}

impl ListingHealth {
    /// Note how each of a pass's listings went, and say so where that
    /// changed: a warning, with why, the first time an account's listing
    /// fails and each time it goes from working to failing; a line when it
    /// works again. Every failed listing is also logged at debug, on every
    /// pass, where it is made (`claude::list_live`, and the other adapters'
    /// `list_live`). Each provider's accounts have their own story.
    ///
    /// An account is named by its kind, never by its id.
    ///
    /// The listing of no account in particular stands for the accounts that
    /// couldn't be read (`claude::list_live`). It is there only while they
    /// can't be, so its going away is when they can be read again.
    fn note(&self, round: &Round) {
        let mut failing = self.failing.lock().unwrap_or_else(|p| p.into_inner());
        let before = std::mem::take(&mut *failing);
        for (tool, label, listings) in round.providers() {
            for listing in listings {
                let key = (tool, listing.account_id.clone());
                let was_failing = before.get(&key).copied();
                failing.insert(key, listing.sessions.is_err());
                match (
                    was_failing,
                    &listing.sessions,
                    listing.account_id.as_deref(),
                ) {
                    (None | Some(false), Err(why), Some(id)) => tracing::warn!(
                        "could not list {label}'s sessions under {}, so which of \
                         them are open stays unknown until they can be: {why}",
                        listing_kind(tool, id)
                    ),
                    (None | Some(false), Err(why), None) => tracing::warn!(
                        "could not read some of the {} accounts, so which of their \
                         sessions are open stays unknown until they can be: {why}",
                        accounts_of(tool, label)
                    ),
                    // The listing of no account in particular never
                    // succeeds: its going away is said below.
                    (Some(true), Ok(_), Some(id)) => tracing::info!(
                        "{label}'s sessions under {} can be listed again",
                        listing_kind(tool, id)
                    ),
                    _ => {}
                }
            }
            let unread = (tool, None);
            if before.get(&unread) == Some(&true) && !failing.contains_key(&unread) {
                tracing::info!(
                    "the {} accounts can be read again",
                    accounts_of(tool, label)
                );
            }
        }
    }
}

/// The account of one of provider `tool`'s listings as the log names it:
/// by its kind, never by its id.
fn listing_kind(tool: &str, id: &str) -> String {
    match id {
        SYSTEM_ACCOUNT_ID => "the System account".to_string(),
        id if id.starts_with(accounts::DISCOVERED_PREFIX) => {
            match accounts::config_dir_spec(tool) {
                Some((_, basename)) => format!("a ~/{basename}-<name> account"),
                None => "an account in a folder of its own".to_string(),
            }
        }
        _ => "an account added in Fleetify".to_string(),
    }
}

/// Whose accounts provider `tool`, named `label`, lists under, as the log
/// says it: Claude Code's are the Claude accounts.
fn accounts_of(tool: &str, label: &'static str) -> &'static str {
    if tool == claude::TOOL {
        "Claude"
    } else {
        label
    }
}

/// One pass of the listing loop, as of `now`. `list` asks the adapters what
/// is open, each provider's listings apart ([`Round`]).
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
async fn listing_tick<L, F, R>(
    pool: &SqlitePool,
    sm: &SessionManager,
    cfg: &AppConfig,
    health: &ListingHealth,
    failures: &reconcile::Failures,
    now: DateTime<Utc>,
    list: L,
) where
    L: FnOnce() -> F,
    F: Future<Output = R>,
    R: Into<Round>,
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
            let round: Round = list().await.into();
            health.note(&round);
            reconcile::reconcile_round(pool, sm, cfg, &round, &running, failures, now).await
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
/// which the listing loop reports. The rows of a provider whose switch is
/// off aren't read either ([`importer::import_tick`]). `failures` is what
/// the loop's passes have warned about ([`importer::Failures`]).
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
mod tests;
