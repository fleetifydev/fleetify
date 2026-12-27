//! Rows for the sessions that are open outside Fleetify: one row per
//! conversation, kept current from the adapters' listings.
//!
//! A tick takes one listing per account. It writes what is open into the
//! `external_*` columns of the conversation's row, creates the row when the
//! conversation has none, closes the rows whose session is gone, and archives
//! the surfaced rows the user never touched a day after they closed.
//!
//! A listing that failed says nothing about its account, so no row is closed
//! on its word. Nor does one provider's listing say anything about another
//! provider's rows ([`Round`]).
//!
//! Whether a session is open is the listing's word alone. Its transcript
//! only decides whether a row is made for it: a row that has one stays open
//! for as long as its session is listed, found transcript or not. A row is
//! made for a session that has a transcript where a turn would look for it,
//! and that someone runs in a terminal: Claude Code also lists print-mode
//! runs (`claude -p`), which are a script's or another tool's. Nor is one
//! made of an entry the adapter doesn't fully know (`surfaceable`), which
//! keeps its conversation's row open all the same.
//!
//! The other providers' adapters read no conversation: their rows show what
//! the listing says (the title the provider gave the session, the folder,
//! what it is doing there), and nothing is mirrored into them.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Context;
use chrono::{DateTime, Duration, Utc};
use sqlx::SqlitePool;

use super::{
    claude, is_terminal_linked, AccountListing, ExternalState, ExternalWhere, LiveSession, Round,
    UNTOUCHED_SQL,
};
use crate::config::AppConfig;
use crate::models::session::{is_turn_status, Session, SessionCreate, TURN_STATUSES_SQL};
use crate::session_manager::SessionManager;

/// A surfaced row the user never touched is archived this long after its
/// session closed.
const AUTO_ARCHIVE_AFTER_HOURS: i64 = 24;

/// Closes every row that is open elsewhere; `AND id = ?` narrows it to one.
/// `external_seen_at` stays: it records that the row was once open elsewhere,
/// which is what keeps it terminal-linked. The status is handled as in
/// [`mark_open`]; its list is [`TURN_STATUSES_SQL`], written out to keep
/// this a constant.
const CLOSE_SQL: &str = "UPDATE sessions SET external_where = NULL, external_state = NULL, \
     external_pid = NULL, external_short_id = NULL, external_closed_at = ?, \
     status = CASE WHEN status IN ('running','waiting') THEN status ELSE 'idle' END \
     WHERE external_where IS NOT NULL";

/// What one tick changed, in rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Rows created for a conversation that had none.
    pub created: usize,
    /// Rows that were there already and got this tick's external state.
    pub updated: usize,
    /// Rows whose session is no longer open elsewhere.
    pub closed: usize,
    /// Rows archived by the 24 h rule.
    pub archived: usize,
    /// Rows the 24 h rule had archived, brought back because their session
    /// is open again.
    pub revived: usize,
}

/// One tick over the listings of Claude Code alone: [`reconcile_round`]
/// with `listings` as the round's only provider.
pub async fn reconcile(
    pool: &SqlitePool,
    sm: &SessionManager,
    cfg: &AppConfig,
    listings: &[AccountListing],
    running_before: &HashSet<String>,
    failures: &Failures,
    now: DateTime<Utc>,
) -> anyhow::Result<ReconcileReport> {
    let mut round = Round::default();
    round.push(claude::TOOL, claude::LABEL, listings.to_vec());
    reconcile_round(pool, sm, cfg, &round, running_before, failures, now).await
}

/// One tick: bring the rows in line with what the adapters listed in
/// `round`, as of `now`. `running_before` holds the rows that ran a turn of
/// Fleetify's when the listings were started ([`running_turns`]).
///
/// A row that can't be written, created or closed is logged and left for
/// the next tick. It never keeps the other rows from being handled, nor the
/// 24 h rule from running. `failures` holds what earlier ticks warned
/// about, which the listing loop keeps from tick to tick ([`Failures`]).
pub async fn reconcile_round(
    pool: &SqlitePool,
    sm: &SessionManager,
    cfg: &AppConfig,
    round: &Round,
    running_before: &HashSet<String>,
    failures: &Failures,
    now: DateTime<Utc>,
) -> anyhow::Result<ReconcileReport> {
    let stamp = now.to_rfc3339();
    let live = collapse(round.listings());
    let mut report = ReconcileReport::default();

    for session in &live {
        let surfaced = match surface(pool, sm, cfg, session, running_before, &stamp).await {
            Ok(surfaced) => surfaced,
            Err(e) => {
                failures.unsurfaced(session, &e);
                continue;
            }
        };
        failures.surfaced(session);
        match surfaced {
            Surfaced::Created => report.created += 1,
            Surfaced::Updated => report.updated += 1,
            Surfaced::Revived => report.revived += 1,
            Surfaced::Dismissed
            | Surfaced::FleetifysTurn
            | Surfaced::HeldByAuto
            | Surfaced::NotSurfaceable
            | Surfaced::NothingToShow
            | Surfaced::NotInteractive => {}
        }
    }

    report.closed = close_gone(pool, round, &live, failures, &stamp).await;
    report.archived = archive_untouched(pool, now).await?;
    Ok(report)
}

/// Close the rows whose session is no longer open elsewhere, as of `stamp`.
/// Returns how many it closed.
///
/// A session listed under any account keeps its row open, whatever account
/// the row has, and whether or not its transcript was found. What closes a
/// row is `listed_for_certain`: the listings that speak for its account
/// succeeded, and none has its session (`live`). Only the listings of the
/// row's own provider speak for it. A row of a provider the round has no
/// listings of goes by all of them, so that something can still close it.
///
/// A row that can't be closed is logged and left for the next tick, and the
/// others are closed all the same: a warning the first time, debug from then
/// on until it closes or fails another way ([`Failures`]). When the open
/// rows can't be read, none is closed this tick.
async fn close_gone(
    pool: &SqlitePool,
    round: &Round,
    live: &[LiveSession],
    failures: &Failures,
    stamp: &str,
) -> usize {
    let open: HashSet<(&str, &str)> = live
        .iter()
        .map(|session| (session.tool, session.upstream_id.as_str()))
        .collect();
    let rows: Vec<(String, String, Option<String>, Option<String>)> = match sqlx::query_as(
        "SELECT id, tool, claude_session_id, account_id FROM sessions \
         WHERE external_where IS NOT NULL",
    )
    .fetch_all(pool)
    .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(
                "could not read the rows of sessions open elsewhere, so none is closed this tick: {e}"
            );
            return 0;
        }
    };
    let close_one = format!("{CLOSE_SQL} AND id = ?");
    let mut closed = 0;
    for (id, tool, upstream_id, account_id) in rows {
        let listed = upstream_id
            .as_deref()
            .is_some_and(|upstream_id| open.contains(&(tool.as_str(), upstream_id)));
        let speaking = round.of(&tool).unwrap_or(round.listings());
        if listed || !listed_for_certain(speaking, account_id.as_deref()) {
            continue;
        }
        // Safe: only a constant is formatted in; every value is bound.
        match sqlx::query(sqlx::AssertSqlSafe(close_one.as_str()))
            .bind(stamp)
            .bind(&id)
            .execute(pool)
            .await
        {
            Ok(done) => {
                closed += done.rows_affected() as usize;
                failures.closed(&id);
            }
            Err(e) => failures.unclosed(&id, &e),
        }
    }
    closed
}

/// What the ticks have warned about, so that a failure that comes back on
/// every tick, every few seconds, is warned about once and logged at debug
/// after that. The listing loop holds it from tick to tick, and passes it
/// to every [`reconcile`].
#[derive(Default)]
pub struct Failures {
    /// The conversations whose surfacing failed, from the first failure
    /// until they surface. One that is never listed again keeps its entry
    /// for as long as the loop runs: a few bytes.
    unsurfaced: Mutex<HashSet<String>>,
    /// The rows whose close failed, each with the error it last failed
    /// with, from the first failure until they close.
    unclosed: Mutex<HashMap<String, String>>,
}

impl Failures {
    /// Log that `session` couldn't be brought into its row this tick, and
    /// why: a warning the first time, debug from then on until it surfaces.
    fn unsurfaced(&self, session: &LiveSession, error: &anyhow::Error) {
        let first = lock(&self.unsurfaced).insert(session.upstream_id.clone());
        if first {
            tracing::warn!(
                conversation = %session.upstream_id,
                "could not bring a session open elsewhere into its row: {error:#}"
            );
        } else {
            tracing::debug!(
                conversation = %session.upstream_id,
                "could not bring a session open elsewhere into its row, as on the last tick: {error:#}"
            );
        }
    }

    /// `session` was brought into its row: a failure after this is warned
    /// about again.
    fn surfaced(&self, session: &LiveSession) {
        lock(&self.unsurfaced).remove(&session.upstream_id);
    }

    /// Log that row `id` couldn't be closed this tick, with `error`: a
    /// warning when it is the row's first failure, or another than its
    /// last, and debug when it is the same again.
    fn unclosed(&self, id: &str, error: &sqlx::Error) {
        let error = error.to_string();
        let mut unclosed = lock(&self.unclosed);
        if unclosed.get(id) == Some(&error) {
            tracing::debug!(
                session = %id,
                "could not close the row of a session that is no longer open elsewhere, \
                 as on the last tick: {error}"
            );
        } else {
            tracing::warn!(
                session = %id,
                "could not close the row of a session that is no longer open elsewhere: {error}"
            );
            unclosed.insert(id.to_string(), error);
        }
    }

    /// Row `id` closed: a failure after this is warned about again.
    fn closed(&self, id: &str) {
        lock(&self.unclosed).remove(id);
    }
}

/// What `mutex` holds. A panic while it was held can't leave it half
/// changed: each change made under it is one insert or one remove.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The rows Fleetify runs a turn on now. Their `status` is `running` (or
/// `waiting`, while the turn waits for approval), and only a turn of
/// Fleetify's sets that. The listing loop asks before it
/// starts the listings, for [`reconcile`]: a turn that ends while they run
/// may still be in them.
pub async fn running_turns(pool: &SqlitePool) -> anyhow::Result<HashSet<String>> {
    let ids: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM sessions WHERE status IN {TURN_STATUSES_SQL}"
    )))
    .fetch_all(pool)
    .await?;
    Ok(ids.into_iter().collect())
}

/// Close every row that is open elsewhere, then apply the 24 h rule. This is
/// the tick while "Show sessions from other apps" is off: nothing is listed,
/// and the session list leaves out the rows already surfaced
/// (`settings::leave_out_switched_off`).
pub async fn close_all_and_archive(
    pool: &SqlitePool,
    now: DateTime<Utc>,
) -> anyhow::Result<ReconcileReport> {
    let done = sqlx::query(CLOSE_SQL)
        .bind(now.to_rfc3339())
        .execute(pool)
        .await?;
    Ok(ReconcileReport {
        closed: done.rows_affected() as usize,
        archived: archive_untouched(pool, now).await?,
        ..Default::default()
    })
}

/// Close every row of provider `tool` that is open elsewhere, as of `now`,
/// and return how many it closed. This is what a pass does for a provider
/// whose adapter was turned off in Settings: nothing lists its sessions any
/// more, so nothing else would close them. The 24 h rule takes the rows
/// from there, as after the main switch is turned off.
///
/// A row's provider is the one it was marked open for: a row set to Auto
/// is never marked open, and an open row can't move to another provider.
pub async fn close_provider(
    pool: &SqlitePool,
    tool: &str,
    now: DateTime<Utc>,
) -> anyhow::Result<usize> {
    // Safe: only a constant is formatted in; every value is bound.
    let done = sqlx::query(sqlx::AssertSqlSafe(format!("{CLOSE_SQL} AND tool = ?")))
        .bind(now.to_rfc3339())
        .bind(tool)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() as usize)
}

/// The user's own archive or delete of a row. Unlike the 24 h rule's archive
/// it is a dismissal: the poller never brings the conversation back.
///
/// Only the row's archive columns change. What else a delete takes is the
/// caller's to say: on `db`, a transaction it runs, or the pool.
pub async fn dismiss<'e, E>(db: E, session_id: &str, now: DateTime<Utc>) -> anyhow::Result<()>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query("UPDATE sessions SET archived_at = ?, archived_by = 'user' WHERE id = ?")
        .bind(now.to_rfc3339())
        .bind(session_id)
        .execute(db)
        .await?;
    Ok(())
}

/// The user opened a row in the chat view. Only the first time is recorded.
/// From then on the row counts as touched, and the 24 h rule leaves it
/// alone.
pub async fn mark_viewed(pool: &SqlitePool, session_id: &str) -> anyhow::Result<()> {
    sqlx::query("UPDATE sessions SET viewed_at = ? WHERE id = ? AND viewed_at IS NULL")
        .bind(Utc::now().to_rfc3339())
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Mark the surfaced rows the user already sent to from Fleetify as adopted.
/// Returns how many rows that were.
///
/// The background rows of earlier versions have no `adopted_at`: the column
/// is newer than they are. One the user chatted with holds a prompt that
/// Fleetify wrote, which is a user message without an upstream uuid. What
/// the mirror imports always has one. Such a row gets its own start as the
/// time, the only time known for it. A row that has a time keeps it, so
/// running this again changes nothing.
pub async fn backfill_adopted(pool: &SqlitePool) -> anyhow::Result<u64> {
    let done = sqlx::query(
        "UPDATE sessions SET adopted_at = created_at \
         WHERE origin IN ('cli','claude-bg') AND adopted_at IS NULL \
         AND EXISTS (SELECT 1 FROM messages m WHERE m.session_id = sessions.id \
                     AND m.role = 'user' AND m.upstream_uuid IS NULL)",
    )
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

/// The sessions of every listing that succeeded, one per conversation, in
/// the order they were first listed.
///
/// As a rule a conversation is listed once: every entry is the conversation
/// its own id names, a background one too. One id can still come up more
/// than once: under two accounts that share a config dir, or held by a
/// terminal and by the background supervisor at once. Its entries are then
/// merged field by field, so the row shows all of it at once:
///
/// - It is held by a terminal if any entry is one, else by the background.
/// - Its state is the busiest of all: Working before NeedsYou before Idle.
/// - The pid is the first terminal's, the short id the first background
///   entry's. Both stay usable, each for letting go of its own holder.
/// - The name, the account and the folder come from the entry that says who
///   holds it: the first terminal, or the first background entry when there
///   is none. So do whether its kind is known (`known_kind`) and whether a
///   row may be made of it (`surfaceable`): an entry of a kind the adapter
///   has no name for counts as a terminal, and when it is the one that
///   holds the conversation, what holds it isn't known.
/// - The transcript is the one filed under that folder, which a row made
///   from the entry runs in and a turn looks in: that entry's, or else one
///   another entry in the same folder has. The entries are merged in one
///   pass, so one the pass met while the conversation was still in another
///   folder gives none. One found under another folder is never taken.
pub(super) fn collapse(listings: &[AccountListing]) -> Vec<LiveSession> {
    fn busy(state: ExternalState) -> u8 {
        match state {
            ExternalState::Working => 2,
            ExternalState::NeedsYou => 1,
            ExternalState::Idle => 0,
        }
    }

    let mut merged: Vec<LiveSession> = Vec::new();
    // Per conversation: its place in `merged`, and whether a background
    // entry has given its short id yet.
    let mut place: HashMap<(&str, &str), (usize, bool)> = HashMap::new();
    let sessions = listings
        .iter()
        .filter_map(|listing| listing.sessions.as_deref().ok())
        .flatten();
    for session in sessions {
        let background = session.where_ == ExternalWhere::Background;
        let key = (session.tool, session.upstream_id.as_str());
        let Some((at, has_short_id)) = place.get_mut(&key) else {
            place.insert(key, (merged.len(), background));
            merged.push(session.clone());
            continue;
        };
        let kept = &mut merged[*at];
        if busy(session.state) > busy(kept.state) {
            kept.state = session.state;
        }
        if background {
            if !*has_short_id {
                kept.short_id = session.short_id.clone();
                *has_short_id = true;
            }
        } else if kept.where_ == ExternalWhere::Background {
            // The first terminal after background entries: from here on a
            // terminal holds it, in its folder. The transcript goes with
            // the folder, unless this entry brings none for the same one.
            if session.transcript.is_some() || session.cwd != kept.cwd {
                kept.transcript = session.transcript.clone();
            }
            kept.where_ = ExternalWhere::Terminal;
            kept.pid = session.pid;
            kept.name = session.name.clone();
            kept.account_id = session.account_id.clone();
            kept.cwd = session.cwd.clone();
            kept.known_kind = session.known_kind;
            kept.surfaceable = session.surfaceable;
        }
        if kept.transcript.is_none() && session.cwd == kept.cwd {
            kept.transcript = session.transcript.clone();
        }
    }
    merged
}

/// Whether this tick's listings say for certain what is open for a row of
/// `account_id`.
///
/// A row with an account is settled by that account's own listing. A row
/// without one follows the user's main account, and which listing that is
/// isn't known here, so every listing has to have succeeded. The same goes
/// for a row whose account no listing speaks for (an account that was
/// deleted): otherwise nothing could ever close it. With no listing at all,
/// nothing is certain.
///
/// The guard asks the same before a turn (`guard::fresh_for`): what would
/// close a row is what lets a turn start on it.
pub(super) fn listed_for_certain(listings: &[AccountListing], account_id: Option<&str>) -> bool {
    let succeeded = |listing: &AccountListing| listing.sessions.is_ok();
    let mut own = listings
        .iter()
        .filter(|listing| account_id.is_some() && listing.account_id.as_deref() == account_id)
        .peekable();
    if own.peek().is_some() {
        own.all(succeeded)
    } else {
        !listings.is_empty() && listings.iter().all(succeeded)
    }
}

/// What became of one session open elsewhere.
enum Surfaced {
    Created,
    Updated,
    Revived,
    /// Its row was dismissed, so nothing is written.
    Dismissed,
    /// What is listed may be the CLI of a turn Fleetify runs on its row, so
    /// nothing is written.
    FleetifysTurn,
    /// Its conversation is held by a row set to Auto, which is not marked
    /// open, so nothing is written.
    HeldByAuto,
    /// It has no row, and its entry is one the adapter doesn't fully know:
    /// of a kind it has no name for, or without a folder. What holds it, or
    /// where a row of it would run, isn't known. It is open all the same.
    NotSurfaceable,
    /// It has no row and no transcript, so there is nothing to make a row
    /// of yet.
    NothingToShow,
    /// It has no row, and its transcript doesn't say that someone runs it
    /// in a terminal: a print-mode or SDK run.
    NotInteractive,
}

/// Bring one session open elsewhere into the row of its conversation.
///
/// That row is the oldest one that isn't archived. Only when every row of
/// the conversation is archived does the oldest of those decide: one the
/// 24 h rule archived comes back, one the user archived stays away.
///
/// A row set to Auto can hold the conversation too: it keeps the id of its
/// last Claude turn, and the guard covers it by that id. When only such a
/// row has the conversation, that is its row, and nothing is written: no
/// row is made beside it, and it is not marked open, which would tie it to
/// a terminal for good. The provider's own rows come first.
///
/// A conversation without a row gets one only from an entry the adapter
/// fully knows (`surfaceable`). One of a kind it has no name for, or one
/// that gives no folder, gets none: the guard and the close pass count it
/// as open, and a row the conversation has already is marked open above.
///
/// Another provider's session gets its row from the entry alone: titled by
/// the name the provider gave it, else by its folder ([`claude::title_for`]
/// without a transcript). Its adapter reads no conversation, so there is
/// no transcript to wait for, and nothing to mirror. What follows is
/// Claude Code's.
///
/// It gets one only once it has a transcript in
/// the project folder of its own `cwd` ([`claude::transcript_in`]). Without
/// one there is nothing to show or to mirror: it is a `claude` nobody has
/// sent a message to. Or Claude Code keeps its file under another project
/// folder, where no turn of Fleetify's would find it: a row for it could
/// be looked at and never continued.
///
/// And it gets one only when someone runs it in a terminal. Claude Code
/// lists a running `claude -p` as an interactive session too, so an entry
/// listed as one needs a transcript whose newest entry says it was started
/// from a terminal ([`claude::is_interactive`]). A script's or another
/// tool's run gets no row, however long it runs. It is open all the same:
/// a row its conversation already has is marked open above, and the guard
/// counts it. A background entry is the supervisor's own session, never
/// such a run, and what its worker stamps depends on who started the
/// supervisor, so it is not asked.
///
/// A row that isn't terminal-linked yet is not marked open while Fleetify
/// runs a turn on it, or ran one when the listings started
/// (`running_before`): what is listed may be that turn's CLI
/// ([`is_fleetifys_turn`]).
async fn surface(
    pool: &SqlitePool,
    sm: &SessionManager,
    cfg: &AppConfig,
    live: &LiveSession,
    running_before: &HashSet<String>,
    stamp: &str,
) -> anyhow::Result<Surfaced> {
    let row: Option<Session> = sqlx::query_as(
        "SELECT * FROM sessions \
         WHERE tool IN (?, 'auto') AND claude_session_id = ? \
         ORDER BY tool = 'auto', (archived_at IS NOT NULL), created_at, rowid LIMIT 1",
    )
    .bind(live.tool)
    .bind(&live.upstream_id)
    .fetch_optional(pool)
    .await?;

    match row {
        Some(row) if row.tool == "auto" => Ok(Surfaced::HeldByAuto),
        Some(row) if is_fleetifys_turn(&row, running_before) => Ok(Surfaced::FleetifysTurn),
        Some(row) if row.archived_at.is_none() => {
            mark_open(pool, &row.id, live, stamp, false).await?;
            Ok(Surfaced::Updated)
        }
        Some(row) if row.archived_by.as_deref() == Some("auto") => {
            mark_open(pool, &row.id, live, stamp, true).await?;
            Ok(Surfaced::Revived)
        }
        // Archived by the user, or before `archived_by` existed.
        Some(_) => Ok(Surfaced::Dismissed),
        None => {
            if !live.surfaceable {
                return Ok(Surfaced::NotSurfaceable);
            }
            let title = if live.tool == claude::TOOL {
                let Some(transcript) = live.transcript.clone() else {
                    return Ok(Surfaced::NothingToShow);
                };
                let Some(title) = new_row_title(live, transcript).await else {
                    return Ok(Surfaced::NotInteractive);
                };
                title
            } else {
                claude::title_for(None, live.name.as_deref(), &live.cwd)
            };
            let created = sm
                .create_session(pool, cfg, &new_row(live, title), None)
                .await
                .context("could not make a row for it")?;
            mark_open(pool, &created.id, live, stamp, false).await?;
            tracing::info!(
                conversation = %live.upstream_id,
                held_by = live.where_.as_str(),
                "surfaced a session that is open outside Fleetify"
            );
            Ok(Surfaced::Created)
        }
    }
}

/// Whether what a listing has for `row`'s conversation may be the CLI of a
/// turn Fleetify runs on the row, which no row is to be marked open for.
///
/// Fleetify knows its own CLIs by the pid of the process it started
/// (`spawned`). Where the `claude` on PATH is a launcher that starts the
/// CLI as its child instead of becoming it, the pid it registered is the
/// launcher's, and the turn's CLI is listed like a terminal session. Marked
/// open, a row of Fleetify's own would be tied to a terminal for good
/// (`external_seen_at` stays). So a row that isn't terminal-linked yet
/// counts as running a turn of Fleetify's while its status is `running` or
/// `waiting`, and when it was so as the listings started (`running_before`): a turn
/// that ended while they ran may be in them.
///
/// A row that is terminal-linked already has no tie left to make, and is
/// marked open as ever. A terminal that opens a row's conversation during
/// a turn is marked open once the turn is over.
fn is_fleetifys_turn(row: &Session, running_before: &HashSet<String>) -> bool {
    !is_terminal_linked(row) && (is_turn_status(&row.status) || running_before.contains(&row.id))
}

/// The title of a new row for `live`, from its transcript
/// ([`claude::title_for`]), read off the async runtime. It reads the whole
/// transcript, so only a new row gets one: a tick that updates a row never
/// reads it for a title again.
///
/// `None` when no row is to be made: the session is listed in a terminal,
/// and its transcript says no one runs it there ([`claude::is_interactive`]).
/// A read that could not be finished says nothing, so no row either.
async fn new_row_title(live: &LiveSession, transcript: PathBuf) -> Option<String> {
    let ask_how_started = live.where_ == ExternalWhere::Terminal;
    let (name, cwd) = (live.name.clone(), live.cwd.clone());
    tokio::task::spawn_blocking(move || {
        if ask_how_started && !claude::is_interactive(&transcript) {
            return None;
        }
        Some(claude::title_for(Some(&transcript), name.as_deref(), &cwd))
    })
    .await
    .unwrap_or_else(|e| {
        tracing::warn!("could not read a session's transcript for its row: {e}");
        None
    })
}

/// The row for a conversation that has none: a plain row in the session's
/// folder, under the account that listed it, marked with where it came from.
/// Its title, from the conversation's first prompt or the title its provider
/// gave it, goes in neutralised: titles go into Fleet's prompts.
fn new_row(live: &LiveSession, title: String) -> SessionCreate {
    SessionCreate {
        title: crate::services::brackets::neutralize(&title),
        project_path: live.cwd.clone(),
        tool: live.tool.to_string(),
        group_path: String::new(),
        notes: None,
        model_name: None,
        permission_mode: "default".to_string(),
        session_mode: "new".to_string(),
        claude_session_id: Some(live.upstream_id.clone()),
        // The session already runs in the user's own working directory.
        use_worktree: false,
        agent_template: None,
        account_id: live.account_id.clone(),
        origin: Some(
            match live.where_ {
                ExternalWhere::Terminal => "cli",
                ExternalWhere::Background => "claude-bg",
            }
            .to_string(),
        ),
        effort: None,
        base_branch: None,
        exec_mode: None,
        container_id: None,
        container_workdir: None,
        container_image: None,
        container_mount_credentials: None,
        container_source: None,
        container_file: None,
        container_service: None,
        remote_connection_id: None,
        remote_workdir: None,
    }
}

/// Write what `live` reports into its row. `revive` also takes the row out
/// of the archive.
///
/// What the session is doing goes into `external_state` only. `running` or
/// `waiting` in `status` means that Fleetify runs a turn on the row: this never writes
/// it, and never overwrites it, because the turn owns it until it ends.
/// Every other status becomes `idle`.
async fn mark_open(
    pool: &SqlitePool,
    id: &str,
    live: &LiveSession,
    stamp: &str,
    revive: bool,
) -> anyhow::Result<()> {
    let unarchive = if revive {
        "archived_at = NULL, archived_by = NULL, "
    } else {
        ""
    };
    // Safe: only one of two constants is formatted in; every value is bound.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET {unarchive}external_where = ?, external_state = ?, \
         external_pid = ?, external_short_id = ?, external_seen_at = ?, \
         external_closed_at = NULL, transcript_path = COALESCE(transcript_path, ?), \
         status = CASE WHEN status IN {TURN_STATUSES_SQL} THEN status ELSE 'idle' END \
         WHERE id = ?"
    )))
    .bind(live.where_.as_str())
    .bind(live.state.as_str())
    .bind(live.pid)
    .bind(&live.short_id)
    .bind(stamp)
    // A path that isn't UTF-8 can't be stored as it is, so none is stored.
    .bind(live.transcript.as_deref().and_then(|path| path.to_str()))
    .bind(id)
    .execute(pool)
    .await
    .context("could not write what is open into its row")?;
    Ok(())
}

/// The 24 h rule: archive the surfaced rows that closed at least a day ago
/// and that the user never sent to, opened or pinned. Not a dismissal: a row
/// archived here comes back when its session is open again.
///
/// What such a row holds is a copy of its transcript: the mirror makes one
/// of every surfaced row, looked at or not, and the row was never adopted,
/// so none of its messages is Fleetify's own. The copy goes with the
/// archive, in the same transaction: the imported messages, and the cursor
/// that says how far they go. A row that comes back reads its transcript
/// from the start, as a new row does, and a row looked at in the archive
/// is shown from the transcript.
///
/// A surfaced row that isn't open and was never closed here has no close
/// time to count from, so it gets one first. Those are the background rows
/// from before this change whose session ended while nothing watched it.
async fn archive_untouched(pool: &SqlitePool, now: DateTime<Utc>) -> anyhow::Result<usize> {
    let stamp = now.to_rfc3339();
    sqlx::query(
        "UPDATE sessions SET external_closed_at = ? \
         WHERE origin IN ('cli','claude-bg') AND archived_at IS NULL \
         AND external_where IS NULL AND external_closed_at IS NULL",
    )
    .bind(&stamp)
    .execute(pool)
    .await?;

    // Both sides are `to_rfc3339` of a UTC time, which sorts as text.
    let cutoff = (now - Duration::hours(AUTO_ARCHIVE_AFTER_HOURS)).to_rfc3339();
    let mut tx = pool.begin().await?;
    // Safe: only a constant is formatted in; every value is bound.
    let archived: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET archived_at = ?, archived_by = 'auto', \
         transcript_offset = NULL, transcript_leaf = NULL \
         WHERE origin IN ('cli','claude-bg') AND archived_at IS NULL \
         AND external_where IS NULL AND {UNTOUCHED_SQL} AND external_closed_at <= ? \
         RETURNING id"
    )))
    .bind(&stamp)
    .bind(cutoff)
    .fetch_all(&mut *tx)
    .await?;
    for id in &archived {
        sqlx::query("DELETE FROM messages WHERE session_id = ? AND upstream_uuid IS NOT NULL")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(archived.len())
}

#[cfg(test)]
mod tests;
