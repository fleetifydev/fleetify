//! Rows for the sessions that are open outside Fleetify: one row per
//! conversation, kept current from the adapters' listings.
//!
//! A tick takes one listing per account. It writes what is open into the
//! `external_*` columns of the conversation's row, creates the row when the
//! conversation has none, closes the rows whose session is gone, and archives
//! the surfaced rows the user never touched a day after they closed.
//!
//! A listing that failed says nothing about its account, so no row is closed
//! on its word.
//!
//! Whether a session is open is the listing's word alone. Its transcript
//! only decides whether a row is made for it: a row that has one stays open
//! for as long as its session is listed, found transcript or not. A row is
//! made for a session that has a transcript where a turn would look for it,
//! and that someone runs in a terminal: Claude Code also lists print-mode
//! runs (`claude -p`), which are a script's or another tool's. Nor is one
//! made of an entry the adapter doesn't fully know (`surfaceable`), which
//! keeps its conversation's row open all the same.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::Context;
use chrono::{DateTime, Duration, Utc};
use sqlx::SqlitePool;

use super::{
    claude, is_terminal_linked, AccountListing, ExternalState, ExternalWhere, LiveSession,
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

/// One tick: bring the rows in line with `listings`, as of `now`.
/// `running_before` holds the rows that ran a turn of Fleetify's when the
/// listings were started ([`running_turns`]).
///
/// A row that can't be written, created or closed is logged and left for
/// the next tick. It never keeps the other rows from being handled, nor the
/// 24 h rule from running. `failures` holds what earlier ticks warned
/// about, which the listing loop keeps from tick to tick ([`Failures`]).
pub async fn reconcile(
    pool: &SqlitePool,
    sm: &SessionManager,
    cfg: &AppConfig,
    listings: &[AccountListing],
    running_before: &HashSet<String>,
    failures: &Failures,
    now: DateTime<Utc>,
) -> anyhow::Result<ReconcileReport> {
    let stamp = now.to_rfc3339();
    let live = collapse(listings);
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

    report.closed = close_gone(pool, listings, &live, failures, &stamp).await;
    report.archived = archive_untouched(pool, now).await?;
    Ok(report)
}

/// Close the rows whose session is no longer open elsewhere, as of `stamp`.
/// Returns how many it closed.
///
/// A session listed under any account keeps its row open, whatever account
/// the row has, and whether or not its transcript was found. What closes a
/// row is `listed_for_certain`: the listings that speak for its account
/// succeeded, and none has its session (`live`).
///
/// A row that can't be closed is logged and left for the next tick, and the
/// others are closed all the same: a warning the first time, debug from then
/// on until it closes or fails another way ([`Failures`]). When the open
/// rows can't be read, none is closed this tick.
async fn close_gone(
    pool: &SqlitePool,
    listings: &[AccountListing],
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
        if listed || !listed_for_certain(listings, account_id.as_deref()) {
            continue;
        }
        match sqlx::query(&close_one)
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
    let ids: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT id FROM sessions WHERE status IN {TURN_STATUSES_SQL}"
    ))
    .fetch_all(pool)
    .await?;
    Ok(ids.into_iter().collect())
}

/// Close every row that is open elsewhere, then apply the 24 h rule. This is
/// the tick while "Show sessions from terminals" is off: nothing is listed,
/// and the rows already surfaced stay until that rule archives them.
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
            let Some(transcript) = live.transcript.clone() else {
                return Ok(Surfaced::NothingToShow);
            };
            let Some(title) = new_row_title(live, transcript).await else {
                return Ok(Surfaced::NotInteractive);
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
/// Its title, from the conversation's first prompt or Claude's own title,
/// goes in neutralised: titles go into Fleet's prompts.
fn new_row(live: &LiveSession, title: String) -> SessionCreate {
    SessionCreate {
        title: crate::services::dispatch::neutralize_directives(&title),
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
    sqlx::query(&format!(
        "UPDATE sessions SET {unarchive}external_where = ?, external_state = ?, \
         external_pid = ?, external_short_id = ?, external_seen_at = ?, \
         external_closed_at = NULL, transcript_path = COALESCE(transcript_path, ?), \
         status = CASE WHEN status IN {TURN_STATUSES_SQL} THEN status ELSE 'idle' END \
         WHERE id = ?"
    ))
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
    let archived: Vec<String> = sqlx::query_scalar(&format!(
        "UPDATE sessions SET archived_at = ?, archived_by = 'auto', \
         transcript_offset = NULL, transcript_leaf = NULL \
         WHERE origin IN ('cli','claude-bg') AND archived_at IS NULL \
         AND external_where IS NULL AND {UNTOUCHED_SQL} AND external_closed_at <= ? \
         RETURNING id"
    ))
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
mod tests {
    use super::*;
    use crate::services::cli_sessions::{importer, spawned};
    use ExternalState::{Idle, NeedsYou, Working};
    use ExternalWhere::{Background, Terminal};

    const CONV: &str = "aaaaaaaa-1111-4111-8111-111111111111";
    const OTHER: &str = "bbbbbbbb-2222-4222-8222-222222222222";
    const SYSTEM: &str = "system";
    const WORK: &str = "acc-work";

    fn t0() -> DateTime<Utc> {
        "2026-11-27T10:00:00Z".parse().expect("a timestamp")
    }

    fn listing(account: &str, sessions: Option<Vec<LiveSession>>) -> AccountListing {
        AccountListing {
            account_id: Some(account.to_string()),
            sessions: sessions.ok_or_else(|| "the listing failed".to_string()),
        }
    }

    /// A System listing that succeeded and has nothing open.
    fn nothing_open() -> Vec<AccountListing> {
        vec![listing(SYSTEM, Some(Vec::new()))]
    }

    /// Every column of a row, to tell whether a tick changed it.
    fn snapshot(row: &Session) -> serde_json::Value {
        serde_json::to_value(row).expect("a session serializes")
    }

    /// One prompt of a transcript, with its newline: a chain entry, stamped
    /// with how the CLI that wrote it was started when `entrypoint` says so.
    fn prompt(uuid: &str, text: &str, entrypoint: Option<&str>) -> String {
        let mut entry = serde_json::json!({
            "type": "user",
            "uuid": uuid,
            "message": {"content": text},
        });
        if let Some(entrypoint) = entrypoint {
            entry["entrypoint"] = entrypoint.into();
        }
        format!("{entry}\n")
    }

    struct Fixture {
        pool: SqlitePool,
        sm: SessionManager,
        cfg: AppConfig,
        /// What the listing loop would hold from tick to tick.
        failures: Failures,
        dir: tempfile::TempDir,
    }

    impl Fixture {
        async fn new() -> Self {
            Self {
                pool: crate::db::init_pool("sqlite::memory:")
                    .await
                    .expect("open in-memory db"),
                sm: SessionManager::for_tests(),
                cfg: AppConfig::load(None).expect("the built-in config"),
                failures: Failures::default(),
                dir: tempfile::tempdir().expect("a temp dir"),
            }
        }

        /// A session open elsewhere whose transcript is a temp file, as a
        /// `claude` someone runs in a terminal writes it. A terminal
        /// session has a pid, a background one a short id.
        fn live(
            &self,
            id: &str,
            where_: ExternalWhere,
            state: ExternalState,
            account: Option<&str>,
        ) -> LiveSession {
            self.live_started_as(id, where_, state, account, Some("cli"))
        }

        /// [`Self::live`] for a CLI that stamps its entries `entrypoint`,
        /// or doesn't stamp them at all.
        fn live_started_as(
            &self,
            id: &str,
            where_: ExternalWhere,
            state: ExternalState,
            account: Option<&str>,
            entrypoint: Option<&str>,
        ) -> LiveSession {
            let transcript = self.dir.path().join(format!("{id}.jsonl"));
            std::fs::write(&transcript, prompt("u1", "Fix the login page", entrypoint))
                .expect("write the transcript");
            let background = where_ == Background;
            LiveSession {
                tool: "claude-code",
                upstream_id: id.to_string(),
                cwd: "/home/u/project".to_string(),
                where_,
                state,
                pid: (!background).then_some(4242),
                short_id: background.then(|| id.chars().take(8).collect()),
                name: Some("demo-app-07".to_string()),
                account_id: account.map(str::to_string),
                transcript: Some(transcript),
                known_kind: true,
                surfaceable: true,
            }
        }

        async fn tick(&self, listings: &[AccountListing], now: DateTime<Utc>) -> ReconcileReport {
            self.tick_after(listings, &[], now).await
        }

        /// [`Self::tick`] over listings that were started while the rows
        /// `running` ran a turn of Fleetify's.
        async fn tick_after(
            &self,
            listings: &[AccountListing],
            running: &[&str],
            now: DateTime<Utc>,
        ) -> ReconcileReport {
            let running = running.iter().map(|id| id.to_string()).collect();
            reconcile(
                &self.pool,
                &self.sm,
                &self.cfg,
                listings,
                &running,
                &self.failures,
                now,
            )
            .await
            .expect("the tick succeeds")
        }

        /// A row Fleetify already has, with only the columns that matter here.
        async fn insert(
            &self,
            id: &str,
            origin: Option<&str>,
            upstream: Option<&str>,
            account: Option<&str>,
        ) {
            sqlx::query(
                "INSERT INTO sessions \
                 (id,title,tool,command,created_at,origin,claude_session_id,account_id) \
                 VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z',?,?,?)",
            )
            .bind(id)
            .bind(id)
            .bind(origin)
            .bind(upstream)
            .bind(account)
            .execute(&self.pool)
            .await
            .expect("insert session row");
        }

        /// `UPDATE sessions SET <assignment>` on one row.
        async fn set(&self, id: &str, assignment: &str) {
            let done = sqlx::query(&format!("UPDATE sessions SET {assignment} WHERE id = ?"))
                .bind(id)
                .execute(&self.pool)
                .await
                .expect("update session row");
            assert_eq!(done.rows_affected(), 1, "no row {id}");
        }

        async fn row(&self, id: &str) -> Session {
            sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .expect("the row exists")
        }

        /// Every row of a conversation, oldest first.
        async fn rows_for(&self, upstream: &str) -> Vec<Session> {
            sqlx::query_as::<_, Session>(
                "SELECT * FROM sessions WHERE claude_session_id = ? ORDER BY created_at, rowid",
            )
            .bind(upstream)
            .fetch_all(&self.pool)
            .await
            .expect("read the rows")
        }

        /// The row of a conversation that must have exactly one.
        async fn only_row_for(&self, upstream: &str) -> Session {
            let mut rows = self.rows_for(upstream).await;
            assert_eq!(rows.len(), 1, "rows of conversation {upstream}");
            rows.remove(0)
        }

        /// A message of `session`. One the mirror imported carries the
        /// `upstream` uuid of its transcript entry; one Fleetify wrote
        /// itself has none.
        async fn message(&self, id: &str, session: &str, role: &str, upstream: Option<&str>) {
            sqlx::query(
                "INSERT INTO messages (id,session_id,role,content,timestamp,upstream_uuid) \
                 VALUES (?,?,?,'[]','2026-11-27T09:00:00Z',?)",
            )
            .bind(id)
            .bind(session)
            .bind(role)
            .bind(upstream)
            .execute(&self.pool)
            .await
            .expect("insert message");
        }

        /// The messages of `session`, by id.
        async fn messages(&self, session: &str) -> Vec<String> {
            sqlx::query_scalar("SELECT id FROM messages WHERE session_id = ? ORDER BY id")
                .bind(session)
                .fetch_all(&self.pool)
                .await
                .expect("read the messages")
        }

        /// The upstream uuids of the messages the mirror imported into
        /// `session`, in transcript order.
        async fn imported(&self, session: &str) -> Vec<String> {
            sqlx::query_scalar(
                "SELECT upstream_uuid FROM messages \
                 WHERE session_id = ? AND upstream_uuid IS NOT NULL ORDER BY timestamp, rowid",
            )
            .bind(session)
            .fetch_all(&self.pool)
            .await
            .expect("read the messages")
        }

        /// `session`'s cursor in its transcript.
        async fn cursor(&self, session: &str) -> (Option<i64>, Option<String>) {
            let row = self.row(session).await;
            (row.transcript_offset, row.transcript_leaf)
        }
    }

    /// A transcript a terminal's `claude` wrote: one exchange, prompt `u1`
    /// and reply `a1`.
    fn exchange() -> String {
        let prompt = serde_json::json!({
            "type": "user", "uuid": "u1", "parentUuid": null, "isSidechain": false,
            "timestamp": "2026-11-27T09:59:00.000Z", "entrypoint": "cli",
            "message": {"role": "user", "content": "Fix the login page"},
        });
        let reply = serde_json::json!({
            "type": "assistant", "uuid": "a1", "parentUuid": "u1", "isSidechain": false,
            "timestamp": "2026-11-27T09:59:30.000Z", "entrypoint": "cli",
            "message": {
                "role": "assistant", "model": "claude-test-1",
                "content": [{"type": "text", "text": "Done."}],
            },
        });
        format!("{prompt}\n{reply}\n")
    }

    #[tokio::test]
    async fn surfaces_interactive_session_as_cli_row() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        let transcript = live.transcript.clone().unwrap();

        let report = fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;

        assert_eq!(
            report,
            ReconcileReport {
                created: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.origin.as_deref(), Some("cli"));
        assert_eq!(row.claude_session_id.as_deref(), Some(CONV));
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_state.as_deref(), Some("idle"));
        assert_eq!(row.external_pid, Some(4242));
        assert_eq!(row.external_short_id, None);
        assert_eq!(row.external_seen_at, Some(t0().to_rfc3339()));
        assert_eq!(row.external_closed_at, None);
        assert_eq!(row.transcript_path.as_deref(), transcript.to_str());
        // The row itself.
        assert_eq!(row.title, "Fix the login page");
        assert_eq!(row.tool, "claude-code");
        assert_eq!(row.project_path, "/home/u/project");
        assert_eq!(row.account_id.as_deref(), Some(SYSTEM));
        assert_eq!(row.status, "idle");
        assert_eq!(row.permission_mode, "default");
        assert!(!row.use_worktree);
        assert_eq!(row.user_id, None);
        assert_eq!(row.archived_at, None);
    }

    #[tokio::test]
    async fn surfaces_background_session_as_claude_bg_row() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Background, Working, Some(WORK));

        fx.tick(&[listing(WORK, Some(vec![live]))], t0()).await;

        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.origin.as_deref(), Some("claude-bg"));
        assert_eq!(row.external_where.as_deref(), Some("background"));
        assert_eq!(row.external_state.as_deref(), Some("working"));
        assert_eq!(row.external_pid, None);
        assert_eq!(row.external_short_id.as_deref(), Some("aaaaaaaa"));
        assert_eq!(row.account_id.as_deref(), Some(WORK));
        // That it is at work is in `external_state`, not in the status.
        assert_eq!(row.status, "idle");
    }

    /// R47: a surfaced row runs in the user's own folder, where Fleetify
    /// carves no branch (R45). It plans none either: a planned `fleet/…`
    /// name would show in the breadcrumb and the preview card as the
    /// session's branch. A session made in Fleetify still plans one, in the
    /// same folder too.
    #[tokio::test]
    async fn a_surfaced_row_plans_no_fleet_branch() {
        let fx = Fixture::new().await;
        let terminal = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        let background = fx.live(OTHER, Background, Working, Some(SYSTEM));
        let mut ordinary = new_row(&terminal, "Ordinary".to_string());

        fx.tick(&[listing(SYSTEM, Some(vec![terminal, background]))], t0())
            .await;

        for conversation in [CONV, OTHER] {
            let row = fx.only_row_for(conversation).await;
            assert_eq!(row.worktree_branch, None, "origin {:?}", row.origin);
            assert_eq!(row.worktree_path, None, "origin {:?}", row.origin);
        }

        ordinary.origin = None;
        ordinary.claude_session_id = None;
        let made = fx
            .sm
            .create_session(&fx.pool, &fx.cfg, &ordinary, None)
            .await
            .expect("an ordinary session is made");
        let planned = made.worktree_branch.expect("a planned branch");
        assert!(planned.starts_with("fleet/"), "{planned}");
    }

    #[tokio::test]
    async fn a_session_that_waits_for_the_user_is_idle_and_needs_you() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, NeedsYou, Some(SYSTEM));

        fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;

        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_state.as_deref(), Some("needs_you"));
        assert_eq!(row.status, "idle");
    }

    #[tokio::test]
    async fn existing_row_gets_external_state_instead_of_a_duplicate() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), None).await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        let transcript = live.transcript.clone().unwrap();

        let report = fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;

        assert_eq!(
            report,
            ReconcileReport {
                updated: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.id, "mine");
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_state.as_deref(), Some("idle"));
        assert_eq!(row.external_seen_at, Some(t0().to_rfc3339()));
        assert_eq!(row.transcript_path.as_deref(), transcript.to_str());
        assert_eq!(row.status, "idle");
        // It stays the row it was.
        assert_eq!(row.origin, None);
        assert_eq!(row.title, "mine");
        assert_eq!(row.account_id, None);
    }

    #[tokio::test]
    async fn a_stored_transcript_path_is_kept() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), None).await;
        fx.set("mine", "transcript_path = '/elsewhere/t.jsonl'")
            .await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));

        fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;

        let row = fx.row("mine").await;
        assert_eq!(row.transcript_path.as_deref(), Some("/elsewhere/t.jsonl"));
    }

    /// A title Fleetify makes from a terminal session's first prompt can hold
    /// double brackets (`fix [[ -f x ]]`, `[[bin]]`). The session is still
    /// surfaced, with them neutralised, since titles go into Fleet's prompts.
    #[tokio::test]
    async fn a_title_with_double_brackets_is_surfaced_neutralised() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        std::fs::write(
            live.transcript.as_deref().unwrap(),
            prompt("u1", "fix [[ -f x ]] in deploy.sh", Some("cli")),
        )
        .unwrap();

        let report = fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;

        assert_eq!(report.created, 1, "{report:?}");
        let title = fx.only_row_for(CONV).await.title;
        assert!(!title.contains("[[") && !title.contains("]]"), "{title}");
        assert!(title.contains("-f x"), "{title}");
    }

    #[tokio::test]
    async fn the_title_is_taken_once_when_the_row_is_created() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![live.clone()]))], t0())
            .await;
        assert_eq!(fx.only_row_for(CONV).await.title, "Fix the login page");

        // Claude Code titles the conversation later on. A tick that only
        // updates the row never reads the transcript for a title again.
        std::fs::write(
            live.transcript.as_deref().unwrap(),
            "{\"type\":\"ai-title\",\"aiTitle\":\"Login flow\",\"sessionId\":\"s\"}\n",
        )
        .unwrap();
        fx.tick(
            &[listing(SYSTEM, Some(vec![live]))],
            t0() + Duration::seconds(5),
        )
        .await;

        assert_eq!(fx.only_row_for(CONV).await.title, "Fix the login page");
    }

    /// R-9: an Auto row keeps the Claude conversation of its last Claude
    /// turn, and the guard covers it by that id. Resumed in a terminal, the
    /// conversation is the Auto row's: no second row is made for it, and
    /// the Auto row is left as it is. A Claude Code row of the conversation
    /// is its row all the same, however new.
    #[tokio::test]
    async fn a_conversation_an_auto_row_holds_gets_no_row_of_its_own() {
        let fx = Fixture::new().await;
        fx.insert("auto", None, Some(CONV), Some(SYSTEM)).await;
        fx.set("auto", "tool = 'auto'").await;
        let before = snapshot(&fx.row("auto").await);
        let listed = [listing(
            SYSTEM,
            Some(vec![fx.live(CONV, Terminal, Idle, Some(SYSTEM))]),
        )];

        let report = fx.tick(&listed, t0()).await;

        assert_eq!(report, ReconcileReport::default());
        assert_eq!(fx.rows_for(CONV).await.len(), 1, "no second row");
        assert_eq!(snapshot(&fx.row("auto").await), before);

        fx.insert("claude", None, Some(CONV), Some(SYSTEM)).await;
        fx.set("claude", "created_at = '2026-02-01T00:00:00Z'")
            .await;
        let report = fx.tick(&listed, t0() + Duration::seconds(5)).await;

        assert_eq!(report.updated, 1);
        assert_eq!(
            fx.row("claude").await.external_where.as_deref(),
            Some("terminal")
        );
        assert_eq!(snapshot(&fx.row("auto").await), before);
    }

    #[tokio::test]
    async fn the_oldest_row_that_is_not_archived_holds_the_external_state() {
        let fx = Fixture::new().await;
        // The user dismissed the surfaced row, then brought the conversation
        // back twice from the picker.
        fx.insert("dismissed", Some("cli"), Some(CONV), None).await;
        fx.set(
            "dismissed",
            "archived_at = '2026-01-02T00:00:00Z', archived_by = 'user'",
        )
        .await;
        fx.insert("first", None, Some(CONV), None).await;
        fx.set("first", "created_at = '2026-02-01T00:00:00Z'").await;
        fx.insert("second", None, Some(CONV), None).await;
        fx.set("second", "created_at = '2026-03-01T00:00:00Z'")
            .await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));

        let report = fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;

        assert_eq!(
            report,
            ReconcileReport {
                updated: 1,
                ..Default::default()
            }
        );
        assert_eq!(fx.rows_for(CONV).await.len(), 3);
        assert_eq!(
            fx.row("first").await.external_where.as_deref(),
            Some("terminal")
        );
        assert_eq!(fx.row("second").await.external_where, None);
        let dismissed = fx.row("dismissed").await;
        assert_eq!(dismissed.external_where, None);
        assert_eq!(dismissed.archived_by.as_deref(), Some("user"));
    }

    /// Refuse every write to row `id`, with `refusal` as the database's
    /// message, until [`accept_writes`] is called for it.
    async fn refuse_writes(fx: &Fixture, id: &str, refusal: &str) {
        sqlx::query(&format!(
            "CREATE TRIGGER refuse_{id} BEFORE UPDATE ON sessions WHEN OLD.id = '{id}' \
             BEGIN SELECT RAISE(ABORT, '{refusal}'); END"
        ))
        .execute(&fx.pool)
        .await
        .expect("make the row refuse writes");
    }

    /// Take back [`refuse_writes`] for row `id`.
    async fn accept_writes(fx: &Fixture, id: &str) {
        sqlx::query(&format!("DROP TRIGGER refuse_{id}"))
            .execute(&fx.pool)
            .await
            .expect("let the row be written again");
    }

    /// The lines `logs` holds that say a session couldn't be brought into
    /// its row, for conversation `conversation`, by level.
    fn unsurfaced_lines(logs: &str, conversation: &str) -> (Vec<String>, Vec<String>) {
        let lines: Vec<&str> = logs
            .lines()
            .filter(|line| line.contains("could not bring a session open elsewhere into its row"))
            .filter(|line| line.contains(&format!("conversation={conversation}")))
            .collect();
        let at = |level: &str| {
            lines
                .iter()
                .filter(|line| line.contains(level))
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
        };
        (at("WARN"), at("DEBUG"))
    }

    /// R-5: a tick comes every few seconds, and a session whose row can't be
    /// written fails the same way on each. It is warned about once, with
    /// what went wrong, and logged at debug on the ticks after that. Once it
    /// surfaces, a later failure is warned about again.
    #[tokio::test]
    async fn a_session_that_keeps_failing_to_surface_is_warned_about_once() {
        let logs = crate::test_support::LogCapture::start();
        let fx = Fixture::new().await;
        let stuck = CONV;
        fx.insert("stuck", None, Some(stuck), Some(SYSTEM)).await;
        refuse_writes(&fx, "stuck", "the disk is full").await;
        let listed = [listing(
            SYSTEM,
            Some(vec![fx.live(stuck, Terminal, Idle, Some(SYSTEM))]),
        )];

        for n in 0..3 {
            fx.tick(&listed, t0() + Duration::seconds(5 * n)).await;
        }

        let (warned, debug) = unsurfaced_lines(&logs.text(), stuck);
        assert_eq!((warned.len(), debug.len()), (1, 2), "{}", logs.text());
        for line in warned.iter().chain(&debug) {
            assert!(line.contains("the disk is full"), "the cause: {line}");
        }

        accept_writes(&fx, "stuck").await;
        let report = fx.tick(&listed, t0() + Duration::seconds(15)).await;
        assert_eq!(report.updated, 1);
        refuse_writes(&fx, "stuck", "the disk is full").await;
        fx.tick(&listed, t0() + Duration::seconds(20)).await;

        let (warned, debug) = unsurfaced_lines(&logs.text(), stuck);
        assert_eq!((warned.len(), debug.len()), (2, 2), "{}", logs.text());
    }

    /// R-4: a row that can't be closed is logged and left for the next
    /// tick. The other rows still close, and the 24 h rule still runs.
    #[tokio::test]
    async fn a_row_that_cannot_be_closed_does_not_stop_the_tick() {
        let logs = crate::test_support::LogCapture::start();
        let fx = Fixture::new().await;
        fx.tick(
            &[listing(
                SYSTEM,
                Some(vec![
                    fx.live(CONV, Terminal, Idle, Some(SYSTEM)),
                    fx.live(OTHER, Terminal, Idle, Some(SYSTEM)),
                ]),
            )],
            t0(),
        )
        .await;
        // A surfaced row nobody touched, closed more than a day ago.
        fx.insert(
            "stale",
            Some("cli"),
            Some("stale-conversation"),
            Some(SYSTEM),
        )
        .await;
        fx.set("stale", "external_closed_at = '2026-11-26T09:00:00+00:00'")
            .await;
        // Its id is no name for a trigger.
        let broken = fx.only_row_for(CONV).await.id;
        sqlx::query(&format!(
            "CREATE TRIGGER refuse_close BEFORE UPDATE ON sessions WHEN OLD.id = '{broken}' \
             BEGIN SELECT RAISE(ABORT, 'this row cannot be closed'); END"
        ))
        .execute(&fx.pool)
        .await
        .unwrap();

        let report = fx.tick(&nothing_open(), t0() + Duration::seconds(5)).await;

        assert_eq!(
            report,
            ReconcileReport {
                closed: 1,
                archived: 1,
                ..Default::default()
            }
        );
        assert_eq!(
            fx.row(&broken).await.external_where.as_deref(),
            Some("terminal")
        );
        assert_eq!(fx.only_row_for(OTHER).await.external_where, None);
        assert_eq!(fx.row("stale").await.archived_by.as_deref(), Some("auto"));
        let logged = logs.text();
        assert!(
            logged.lines().any(|line| line.contains("WARN")
                && line.contains(&format!("session={broken}"))
                && line.contains("this row cannot be closed")),
            "{logged}"
        );
    }

    /// Bm5: a row whose close fails fails the same way on every tick,
    /// every few seconds. It is warned about once, with what went wrong,
    /// and logged at debug on the ticks after that. It is warned about
    /// again when it fails another way, and when it fails after it closed.
    #[tokio::test]
    async fn a_row_whose_close_keeps_failing_is_warned_about_once() {
        let logs = crate::test_support::LogCapture::start();
        let fx = Fixture::new().await;
        let open = [listing(
            SYSTEM,
            Some(vec![fx.live(CONV, Terminal, Idle, Some(SYSTEM))]),
        )];
        fx.tick(&open, t0()).await;
        let row = fx.only_row_for(CONV).await.id;
        // Its id is no name for a trigger.
        let refuse_close = |why: &'static str| {
            let (pool, row) = (&fx.pool, &row);
            async move {
                sqlx::query("DROP TRIGGER IF EXISTS refuse_close")
                    .execute(pool)
                    .await
                    .unwrap();
                sqlx::query(&format!(
                    "CREATE TRIGGER refuse_close BEFORE UPDATE ON sessions WHEN OLD.id = '{row}' \
                     BEGIN SELECT RAISE(ABORT, '{why}'); END"
                ))
                .execute(pool)
                .await
                .unwrap();
            }
        };
        // The lines logged about the row's close so far: warnings, and the
        // lines at debug level.
        let logged = || {
            let text = logs.text();
            let count = |level: &str| {
                text.lines()
                    .filter(|line| line.contains("could not close the row"))
                    .filter(|line| line.contains(&format!("session={row}")))
                    .filter(|line| line.contains(level))
                    .count()
            };
            (count("WARN"), count("DEBUG"))
        };
        let at = |n: i64| t0() + Duration::seconds(5 * n);

        refuse_close("the disk is full").await;
        for n in 1..=3 {
            fx.tick(&nothing_open(), at(n)).await;
        }
        assert_eq!(logged(), (1, 2), "the same failure three times");

        refuse_close("the database is locked").await;
        fx.tick(&nothing_open(), at(4)).await;
        assert_eq!(logged(), (2, 2), "another failure");

        sqlx::query("DROP TRIGGER refuse_close")
            .execute(&fx.pool)
            .await
            .unwrap();
        assert_eq!(fx.tick(&nothing_open(), at(5)).await.closed, 1);
        fx.tick(&open, at(6)).await;
        refuse_close("the database is locked").await;
        fx.tick(&nothing_open(), at(7)).await;
        assert_eq!(logged(), (3, 2), "the same failure after it closed");
    }

    #[tokio::test]
    async fn a_session_that_cannot_be_written_does_not_stop_the_others() {
        // It reaches the log lines the test above reads.
        let _logs = crate::test_support::LogCapture::start();
        let fx = Fixture::new().await;
        fx.insert("broken", None, Some(CONV), None).await;
        sqlx::query(
            "CREATE TRIGGER refuse_broken BEFORE UPDATE ON sessions WHEN OLD.id = 'broken' \
             BEGIN SELECT RAISE(ABORT, 'this row cannot be written'); END",
        )
        .execute(&fx.pool)
        .await
        .unwrap();
        let broken = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        let fine = fx.live(OTHER, Terminal, Idle, Some(SYSTEM));

        let report = fx
            .tick(&[listing(SYSTEM, Some(vec![broken, fine]))], t0())
            .await;

        assert_eq!(
            report,
            ReconcileReport {
                created: 1,
                ..Default::default()
            }
        );
        assert_eq!(fx.row("broken").await.external_where, None);
        assert_eq!(
            fx.only_row_for(OTHER).await.external_where.as_deref(),
            Some("terminal")
        );
    }

    /// A session with no transcript has nothing to show yet: a `claude`
    /// nobody has sent a message to. It gets its row once it has one.
    #[tokio::test]
    async fn a_session_without_a_transcript_gets_no_row_until_it_has_one() {
        let fx = Fixture::new().await;
        let with_transcript = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        let without = LiveSession {
            transcript: None,
            ..with_transcript.clone()
        };

        let report = fx.tick(&[listing(SYSTEM, Some(vec![without]))], t0()).await;

        assert_eq!(report, ReconcileReport::default());
        assert!(fx.rows_for(CONV).await.is_empty());

        let report = fx
            .tick(
                &[listing(SYSTEM, Some(vec![with_transcript]))],
                t0() + Duration::seconds(5),
            )
            .await;
        assert_eq!(report.created, 1);
        assert_eq!(
            fx.only_row_for(CONV).await.external_where.as_deref(),
            Some("terminal")
        );
    }

    /// What `claude agents --json` prints for one session that waits at its
    /// prompt in a terminal.
    fn agents_json(conversation: &str) -> String {
        serde_json::json!([{
            "pid": 4242, "cwd": "/home/u/project", "kind": "interactive",
            "sessionId": conversation, "name": "demo-app-07", "status": "idle",
        }])
        .to_string()
    }

    /// The session is open, whatever is known about its transcript: Claude
    /// Code's listing has it. Its row must not be closed over a transcript
    /// that isn't where it was looked for, or the guard would let a turn of
    /// Fleetify's write into a conversation a terminal holds.
    #[tokio::test]
    async fn a_listed_session_whose_transcript_is_not_found_keeps_its_row_open() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;
        let before = fx.only_row_for(CONV).await;
        assert_eq!(before.external_where.as_deref(), Some("terminal"));

        // The next listing, as the adapter builds it for an account whose
        // config dir holds no transcript of this conversation.
        let config = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir(config.path().join("projects")).expect("the projects folder");
        let sessions = claude::listing_from(
            agents_json(CONV).as_bytes(),
            Some(SYSTEM),
            config.path(),
            spawned::since_now(),
        )
        .expect("a listing");
        let later = t0() + Duration::seconds(5);
        let report = fx.tick(&[listing(SYSTEM, Some(sessions))], later).await;

        assert_eq!(
            report,
            ReconcileReport {
                updated: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_closed_at, None);
        assert_eq!(row.external_seen_at, Some(later.to_rfc3339()));
        // The path it was found at before stays.
        assert_eq!(row.transcript_path, before.transcript_path);
    }

    /// R42: Claude Code can keep a session's transcript under another
    /// project folder than the one its `cwd` encodes to: a conversation
    /// resumed from another worktree stays where it was started. A turn of
    /// Fleetify's looks for it only in the folder of the row's own `cwd`,
    /// so a row made for such a session could never be continued. It gets
    /// none. The session is open all the same: a row the conversation
    /// already has is marked open, and stays open while it is listed.
    #[tokio::test]
    async fn a_session_filed_under_another_project_folder_is_listed_but_gets_no_new_row() {
        let fx = Fixture::new().await;
        let config = tempfile::tempdir().expect("a temp dir");
        let elsewhere = config.path().join("projects").join("-home-u-started-here");
        std::fs::create_dir_all(&elsewhere).expect("the other project folder");
        std::fs::write(
            elsewhere.join(format!("{CONV}.jsonl")),
            prompt("u1", "Fix the login page", Some("cli")),
        )
        .expect("write the transcript");
        // The listing as the adapter builds it: the session runs in
        // `/home/u/project`.
        let listed = || {
            let sessions = claude::listing_from(
                agents_json(CONV).as_bytes(),
                Some(SYSTEM),
                config.path(),
                spawned::since_now(),
            )
            .expect("a listing");
            assert_eq!(sessions.len(), 1, "it is listed: {sessions:?}");
            vec![listing(SYSTEM, Some(sessions))]
        };

        let report = fx.tick(&listed(), t0()).await;

        assert_eq!(report, ReconcileReport::default());
        assert!(fx.rows_for(CONV).await.is_empty(), "no row is made for it");

        // A row Fleetify already has for the conversation is marked open,
        // and no tick closes it while the session is listed.
        fx.insert("mine", None, Some(CONV), Some(SYSTEM)).await;
        for seconds in [5, 10] {
            let now = t0() + Duration::seconds(seconds);
            let report = fx.tick(&listed(), now).await;
            assert_eq!(
                report,
                ReconcileReport {
                    updated: 1,
                    ..Default::default()
                }
            );
            let row = fx.only_row_for(CONV).await;
            assert_eq!(row.id, "mine");
            assert_eq!(row.external_where.as_deref(), Some("terminal"));
            assert_eq!(row.external_seen_at, Some(now.to_rfc3339()));
            assert_eq!(row.external_closed_at, None);
            assert_eq!(row.transcript_path, None, "nothing to mirror from");
        }
    }

    /// L-6: Claude Code may list an entry the adapter doesn't fully know:
    /// one of a kind it has no name for (a future IDE or remote holder,
    /// say), or one that gives no folder. Its conversation is open all the
    /// same, so the row it already has stays open. No row is made of such
    /// an entry, even with a transcript a turn could resume: what holds it,
    /// or where a row of it would run, isn't known. Here the listings as
    /// the adapter builds them.
    #[tokio::test]
    async fn an_entry_the_adapter_does_not_fully_know_keeps_its_row_open_and_makes_none() {
        let fx = Fixture::new().await;
        let config = tempfile::tempdir().expect("a temp dir");
        let project = config.path().join("projects").join("-home-u-project");
        std::fs::create_dir_all(&project).expect("the project folder");
        for conversation in [CONV, OTHER] {
            std::fs::write(
                project.join(format!("{conversation}.jsonl")),
                prompt("u1", "Fix the login page", Some("cli")),
            )
            .expect("write the transcript");
        }
        // The conversation's row, open in a terminal as an earlier tick
        // left it.
        let first = serde_json::json!([{
            "pid": 4242, "cwd": "/home/u/project", "kind": "interactive",
            "sessionId": CONV, "status": "idle",
        }]);
        let listed = |agents: serde_json::Value| {
            let sessions = claude::listing_from(
                agents.to_string().as_bytes(),
                Some(SYSTEM),
                config.path(),
                spawned::since_now(),
            )
            .expect("a listing");
            vec![listing(SYSTEM, Some(sessions))]
        };
        let report = fx.tick(&listed(first), t0()).await;
        assert_eq!(report.created, 1);

        // Now a holder of a kind the adapter has no name for has it, and
        // another conversation is held by one as well. Its transcript is
        // where a turn would look, and says someone runs it in a terminal.
        let later = t0() + Duration::seconds(5);
        let unknown = serde_json::json!([
            {"pid": 4242, "cwd": "/home/u/project", "kind": "ide",
             "sessionId": CONV, "status": "busy"},
            {"pid": 4343, "cwd": "/home/u/project", "kind": "ide",
             "sessionId": OTHER, "status": "idle"},
        ]);
        let report = fx.tick(&listed(unknown), later).await;

        assert_eq!(
            report,
            ReconcileReport {
                updated: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_state.as_deref(), Some("working"));
        assert_eq!(row.external_closed_at, None);
        assert_eq!(row.external_seen_at, Some(later.to_rfc3339()));
        assert!(fx.rows_for(OTHER).await.is_empty(), "no row is made of it");

        // An entry that gives no folder keeps the row open just as well.
        let even_later = t0() + Duration::seconds(10);
        let no_folder = serde_json::json!([{
            "pid": 4242, "kind": "interactive", "sessionId": CONV, "status": "idle",
        }]);
        let report = fx.tick(&listed(no_folder), even_later).await;
        assert_eq!(report.closed, 0);
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_seen_at, Some(even_later.to_rfc3339()));
    }

    /// R43: Claude Code lists a running `claude -p` like a session in a
    /// terminal. A print-mode or SDK run is a script's or another tool's,
    /// not a conversation someone has open: it gets no row, however long
    /// it runs.
    #[tokio::test]
    async fn a_print_mode_run_gets_no_row() {
        let fx = Fixture::new().await;
        let run = fx.live_started_as(CONV, Terminal, Working, Some(SYSTEM), Some("sdk-cli"));

        for seconds in [0, 5, 10] {
            let now = t0() + Duration::seconds(seconds);
            let report = fx
                .tick(&[listing(SYSTEM, Some(vec![run.clone()]))], now)
                .await;
            assert_eq!(report, ReconcileReport::default());
            assert!(fx.rows_for(CONV).await.is_empty(), "no row is made for it");
        }
    }

    /// A transcript that doesn't say how its CLI was started doesn't say
    /// that someone runs it in a terminal either.
    #[tokio::test]
    async fn a_session_whose_transcript_has_no_entrypoint_gets_no_row() {
        let fx = Fixture::new().await;
        let unstamped = fx.live_started_as(CONV, Terminal, Idle, Some(SYSTEM), None);

        let report = fx
            .tick(&[listing(SYSTEM, Some(vec![unstamped]))], t0())
            .await;

        assert_eq!(report, ReconcileReport::default());
        assert!(fx.rows_for(CONV).await.is_empty());
    }

    /// The run is open all the same. When it continues a conversation that
    /// already has a row, that row is marked open for as long as the run is
    /// listed, so the guard and the row agree: on the safe side, whoever
    /// runs it.
    #[tokio::test]
    async fn a_print_mode_run_keeps_the_row_its_conversation_already_has_open() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), Some(SYSTEM)).await;
        let run = fx.live_started_as(CONV, Terminal, Working, Some(SYSTEM), Some("sdk-cli"));

        for seconds in [0, 5] {
            let now = t0() + Duration::seconds(seconds);
            let report = fx
                .tick(&[listing(SYSTEM, Some(vec![run.clone()]))], now)
                .await;
            assert_eq!(
                report,
                ReconcileReport {
                    updated: 1,
                    ..Default::default()
                }
            );
            let row = fx.only_row_for(CONV).await;
            assert_eq!(row.id, "mine");
            assert_eq!(row.external_where.as_deref(), Some("terminal"));
            assert_eq!(row.external_state.as_deref(), Some("working"));
            assert_eq!(row.external_seen_at, Some(now.to_rfc3339()));
        }

        // The run ends: the row closes like any other.
        let report = fx.tick(&nothing_open(), t0() + Duration::seconds(10)).await;
        assert_eq!(report.closed, 1);
        assert_eq!(fx.only_row_for(CONV).await.external_where, None);
    }

    /// Whoever continues a conversation stamps what they add. Once someone
    /// takes what a script began into a terminal, the newest entry says so,
    /// and the session gets its row.
    #[tokio::test]
    async fn a_conversation_a_script_began_gets_its_row_once_a_terminal_continues_it() {
        let fx = Fixture::new().await;
        let live = fx.live_started_as(CONV, Terminal, Idle, Some(SYSTEM), Some("sdk-cli"));
        let transcript = live.transcript.clone().expect("it has a transcript");

        let report = fx
            .tick(&[listing(SYSTEM, Some(vec![live.clone()]))], t0())
            .await;
        assert_eq!(report.created, 0);

        let mut lines = std::fs::read_to_string(&transcript).expect("read the transcript");
        lines.push_str(&prompt("u2", "and now by hand", Some("cli")));
        std::fs::write(&transcript, lines).expect("extend the transcript");
        let report = fx
            .tick(
                &[listing(SYSTEM, Some(vec![live]))],
                t0() + Duration::seconds(5),
            )
            .await;

        assert_eq!(report.created, 1);
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.origin.as_deref(), Some("cli"));
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
    }

    /// The rule is for the entries Claude Code lists as interactive, which
    /// is where a print-mode run shows up. A background entry is the
    /// supervisor's own session, never such a run, and what its worker
    /// stamps depends on who started the supervisor: it gets its row
    /// whatever its transcript says.
    #[tokio::test]
    async fn a_background_session_gets_its_row_whatever_its_transcript_says() {
        for (conversation, entrypoint) in [(CONV, Some("sdk-cli")), (OTHER, None)] {
            let fx = Fixture::new().await;
            let live = fx.live_started_as(conversation, Background, Idle, Some(SYSTEM), entrypoint);

            let report = fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;

            assert_eq!(report.created, 1, "{entrypoint:?}");
            let row = fx.only_row_for(conversation).await;
            assert_eq!(row.origin.as_deref(), Some("claude-bg"));
        }
    }

    #[tokio::test]
    async fn closing_clears_external_columns_and_keeps_row() {
        let fx = Fixture::new().await;
        let live = LiveSession {
            short_id: Some("short".to_string()),
            ..fx.live(CONV, Terminal, Idle, Some(SYSTEM))
        };
        let transcript = live.transcript.clone().unwrap();
        fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;
        let open = fx.only_row_for(CONV).await;
        assert_eq!(open.external_pid, Some(4242));
        assert_eq!(open.external_short_id.as_deref(), Some("short"));

        let later = t0() + Duration::seconds(5);
        let report = fx.tick(&nothing_open(), later).await;

        assert_eq!(
            report,
            ReconcileReport {
                closed: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.id, open.id);
        assert_eq!(row.archived_at, None);
        assert_eq!(row.external_where, None);
        assert_eq!(row.external_state, None);
        assert_eq!(row.external_pid, None);
        assert_eq!(row.external_short_id, None);
        assert_eq!(row.external_closed_at, Some(later.to_rfc3339()));
        // The mark that it was once open elsewhere is never cleared.
        assert_eq!(row.external_seen_at, Some(t0().to_rfc3339()));
        assert_eq!(row.transcript_path.as_deref(), transcript.to_str());
        assert_eq!(row.status, "idle");

        // Closed is closed: the next tick has nothing left to do.
        let report = fx.tick(&nothing_open(), later + Duration::seconds(5)).await;
        assert_eq!(report, ReconcileReport::default());
        assert_eq!(
            fx.only_row_for(CONV).await.external_closed_at,
            Some(later.to_rfc3339())
        );
    }

    #[tokio::test]
    async fn a_session_that_is_open_again_is_no_longer_closed() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![live.clone()]))], t0())
            .await;
        fx.tick(&nothing_open(), t0() + Duration::seconds(5)).await;

        let back = t0() + Duration::seconds(10);
        let report = fx.tick(&[listing(SYSTEM, Some(vec![live]))], back).await;

        assert_eq!(
            report,
            ReconcileReport {
                updated: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_closed_at, None);
        assert_eq!(row.external_seen_at, Some(back.to_rfc3339()));
    }

    #[tokio::test]
    async fn closing_leaves_a_row_idle() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;
        let row = fx.only_row_for(CONV).await;
        fx.set(&row.id, "status = 'error'").await;

        fx.tick(&nothing_open(), t0() + Duration::seconds(5)).await;

        assert_eq!(fx.row(&row.id).await.status, "idle");
    }

    #[tokio::test]
    async fn unknown_listing_changes_nothing() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Working, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;
        let before = snapshot(&fx.only_row_for(CONV).await);

        let report = fx
            .tick(&[listing(SYSTEM, None)], t0() + Duration::seconds(5))
            .await;

        assert_eq!(report, ReconcileReport::default());
        assert_eq!(snapshot(&fx.only_row_for(CONV).await), before);
    }

    #[tokio::test]
    async fn failed_account_listing_leaves_its_rows_untouched() {
        let fx = Fixture::new().await;
        let system = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        let work = fx.live(OTHER, Terminal, Idle, Some(WORK));
        fx.tick(
            &[
                listing(SYSTEM, Some(vec![system])),
                listing(WORK, Some(vec![work])),
            ],
            t0(),
        )
        .await;
        let before = snapshot(&fx.only_row_for(OTHER).await);

        let later = t0() + Duration::seconds(5);
        let report = fx
            .tick(
                &[listing(SYSTEM, Some(Vec::new())), listing(WORK, None)],
                later,
            )
            .await;

        assert_eq!(
            report,
            ReconcileReport {
                closed: 1,
                ..Default::default()
            }
        );
        let closed = fx.only_row_for(CONV).await;
        assert_eq!(closed.external_where, None);
        assert_eq!(closed.external_closed_at, Some(later.to_rfc3339()));
        assert_eq!(snapshot(&fx.only_row_for(OTHER).await), before);
    }

    // R15: a row without an account follows the user's main account, and
    // which listing that is isn't known here.
    #[tokio::test]
    async fn a_row_without_an_account_stays_open_while_any_listing_is_unknown() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), None).await;
        let live = fx.live(CONV, Terminal, Idle, Some(WORK));
        fx.tick(
            &[
                listing(SYSTEM, Some(Vec::new())),
                listing(WORK, Some(vec![live])),
            ],
            t0(),
        )
        .await;
        let before = snapshot(&fx.row("mine").await);
        assert_eq!(before["external_where"], "terminal");
        assert_eq!(before["account_id"], serde_json::Value::Null);

        let report = fx
            .tick(
                &[listing(SYSTEM, Some(Vec::new())), listing(WORK, None)],
                t0() + Duration::seconds(5),
            )
            .await;
        assert_eq!(report, ReconcileReport::default());
        assert_eq!(snapshot(&fx.row("mine").await), before);

        // No listing at all says as little as a failed one.
        let report = fx.tick(&[], t0() + Duration::seconds(10)).await;
        assert_eq!(report, ReconcileReport::default());
        assert_eq!(snapshot(&fx.row("mine").await), before);

        let later = t0() + Duration::seconds(15);
        let report = fx
            .tick(
                &[
                    listing(SYSTEM, Some(Vec::new())),
                    listing(WORK, Some(Vec::new())),
                ],
                later,
            )
            .await;
        assert_eq!(
            report,
            ReconcileReport {
                closed: 1,
                ..Default::default()
            }
        );
        let row = fx.row("mine").await;
        assert_eq!(row.external_where, None);
        assert_eq!(row.external_closed_at, Some(later.to_rfc3339()));
    }

    // R19: no listing speaks for an account that is gone (a deleted account
    // a row still names), so such a row closes like one without an account.
    #[tokio::test]
    async fn a_row_whose_account_is_not_listed_closes_once_every_listing_succeeded() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), Some("deleted-account"))
            .await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        fx.tick(
            &[
                listing(SYSTEM, Some(vec![live])),
                listing(WORK, Some(Vec::new())),
            ],
            t0(),
        )
        .await;
        let before = snapshot(&fx.row("mine").await);
        assert_eq!(before["external_where"], "terminal");
        assert_eq!(before["account_id"], "deleted-account");

        // One listing failed: the session may be open under that account.
        let report = fx
            .tick(
                &[listing(SYSTEM, Some(Vec::new())), listing(WORK, None)],
                t0() + Duration::seconds(5),
            )
            .await;
        assert_eq!(report, ReconcileReport::default());
        assert_eq!(snapshot(&fx.row("mine").await), before);

        // No listing at all says as little.
        let report = fx.tick(&[], t0() + Duration::seconds(10)).await;
        assert_eq!(report, ReconcileReport::default());
        assert_eq!(snapshot(&fx.row("mine").await), before);

        let later = t0() + Duration::seconds(15);
        let report = fx
            .tick(
                &[
                    listing(SYSTEM, Some(Vec::new())),
                    listing(WORK, Some(Vec::new())),
                ],
                later,
            )
            .await;
        assert_eq!(
            report,
            ReconcileReport {
                closed: 1,
                ..Default::default()
            }
        );
        let row = fx.row("mine").await;
        assert_eq!(row.external_where, None);
        assert_eq!(row.external_closed_at, Some(later.to_rfc3339()));
    }

    // R15: where a session is listed doesn't have to be the row's account.
    #[tokio::test]
    async fn a_listed_session_matches_a_row_of_any_account() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), Some(WORK)).await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));

        let report = fx
            .tick(
                &[
                    listing(SYSTEM, Some(vec![live])),
                    listing(WORK, Some(Vec::new())),
                ],
                t0(),
            )
            .await;

        assert_eq!(
            report,
            ReconcileReport {
                updated: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.id, "mine");
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.account_id.as_deref(), Some(WORK));
    }

    // R16: one conversation listed twice in the background, the second
    // entry at work.
    #[tokio::test]
    async fn entries_sharing_an_upstream_id_make_one_row_with_the_winning_state() {
        let fx = Fixture::new().await;
        let resting = LiveSession {
            short_id: Some("resting".to_string()),
            ..fx.live(CONV, Background, Idle, Some(SYSTEM))
        };
        let working = LiveSession {
            short_id: Some("working".to_string()),
            ..fx.live(CONV, Background, Working, Some(SYSTEM))
        };

        let report = fx
            .tick(&[listing(SYSTEM, Some(vec![resting, working]))], t0())
            .await;

        assert_eq!(
            report,
            ReconcileReport {
                created: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.origin.as_deref(), Some("claude-bg"));
        assert_eq!(row.external_where.as_deref(), Some("background"));
        // The busiest state of the two, and the short id of the first.
        assert_eq!(row.external_state.as_deref(), Some("working"));
        assert_eq!(row.external_short_id.as_deref(), Some("resting"));
    }

    // R16: one conversation held by the background supervisor, at work, and
    // by a terminal at its prompt. The row shows both at once.
    #[tokio::test]
    async fn an_idle_terminal_beside_a_working_background_entry_is_a_working_terminal_session() {
        let fx = Fixture::new().await;
        let background = LiveSession {
            short_id: Some("bg-short".to_string()),
            ..fx.live(CONV, Background, Working, Some(SYSTEM))
        };
        let terminal = fx.live(CONV, Terminal, Idle, Some(SYSTEM));

        let report = fx
            .tick(&[listing(SYSTEM, Some(vec![background, terminal]))], t0())
            .await;

        assert_eq!(
            report,
            ReconcileReport {
                created: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.origin.as_deref(), Some("cli"));
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_state.as_deref(), Some("working"));
        assert_eq!(row.external_pid, Some(4242));
        assert_eq!(row.external_short_id.as_deref(), Some("bg-short"));
        assert_eq!(row.status, "idle");
    }

    fn entry(
        id: &str,
        where_: ExternalWhere,
        state: ExternalState,
        transcript: Option<&str>,
    ) -> LiveSession {
        let background = where_ == Background;
        LiveSession {
            tool: "claude-code",
            upstream_id: id.to_string(),
            cwd: "/home/u/project".to_string(),
            where_,
            state,
            pid: (!background).then_some(7),
            short_id: background.then(|| "short".to_string()),
            name: None,
            account_id: Some(SYSTEM.to_string()),
            transcript: transcript.map(std::path::PathBuf::from),
            known_kind: true,
            surfaceable: true,
        }
    }

    #[test]
    fn collapse_keeps_one_entry_per_conversation_in_listing_order() {
        let listings = [
            listing(
                SYSTEM,
                Some(vec![
                    entry(OTHER, Terminal, Idle, Some("/t/other")),
                    entry(CONV, Background, Idle, Some("/t/conv")),
                ]),
            ),
            listing("unknown", None),
            // The same conversation, listed under a second account.
            listing(WORK, Some(vec![entry(CONV, Background, Working, None)])),
        ];

        let merged = collapse(&listings);

        let ids: Vec<&str> = merged.iter().map(|l| l.upstream_id.as_str()).collect();
        assert_eq!(ids, vec![OTHER, CONV]);
        assert_eq!(merged[1].state, Working);
        // The transcript of the first entry that has one.
        assert_eq!(
            merged[1].transcript.as_deref(),
            Some(std::path::Path::new("/t/conv"))
        );
    }

    #[test]
    fn collapse_merges_the_entries_of_one_conversation_field_by_field() {
        let merge = |entries: Vec<LiveSession>| {
            let mut merged = collapse(&[listing(SYSTEM, Some(entries))]);
            assert_eq!(merged.len(), 1);
            merged.remove(0)
        };

        // A background entry at work and an idle terminal entry of the same
        // conversation, listed in either order.
        let background = LiveSession {
            cwd: "/background".to_string(),
            short_id: Some("bg-short".to_string()),
            name: Some("background".to_string()),
            account_id: Some(WORK.to_string()),
            ..entry(CONV, Background, Working, Some("/t/background"))
        };
        let terminal = LiveSession {
            cwd: "/terminal".to_string(),
            pid: Some(11),
            name: Some("terminal".to_string()),
            ..entry(CONV, Terminal, Idle, Some("/t/terminal"))
        };
        for entries in [
            vec![background.clone(), terminal.clone()],
            vec![terminal, background],
        ] {
            let got = merge(entries);
            assert_eq!((got.where_, got.state), (Terminal, Working));
            assert_eq!(got.pid, Some(11));
            assert_eq!(got.short_id.as_deref(), Some("bg-short"));
            // The terminal supplies who holds it, so also where and as whom,
            // and with that the transcript filed under its folder.
            assert_eq!(got.name.as_deref(), Some("terminal"));
            assert_eq!(got.account_id.as_deref(), Some(SYSTEM));
            assert_eq!(got.cwd, "/terminal");
            assert_eq!(
                got.transcript.as_deref(),
                Some(std::path::Path::new("/t/terminal"))
            );
        }

        // The state is the busiest of all: Working > NeedsYou > Idle.
        let got = merge(vec![
            entry(CONV, Terminal, Idle, None),
            entry(CONV, Terminal, NeedsYou, None),
            entry(CONV, Background, Working, None),
        ]);
        assert_eq!((got.state, got.where_), (Working, Terminal));
        assert_eq!((got.pid, got.short_id.as_deref()), (Some(7), Some("short")));
        let got = merge(vec![
            entry(CONV, Background, Idle, None),
            entry(CONV, Terminal, NeedsYou, None),
            entry(CONV, Terminal, Idle, None),
        ]);
        assert_eq!(got.state, NeedsYou);

        // Of several terminals the first gives the pid, of several background
        // entries the first gives the short id.
        let pid = |pid| LiveSession {
            pid: Some(pid),
            ..entry(CONV, Terminal, Idle, None)
        };
        let short = |short_id: &str, state| LiveSession {
            short_id: Some(short_id.to_string()),
            ..entry(CONV, Background, state, None)
        };
        let got = merge(vec![short("a", Idle), pid(1), short("b", Working), pid(2)]);
        assert_eq!((got.pid, got.short_id.as_deref()), (Some(1), Some("a")));
        assert_eq!((got.where_, got.state), (Terminal, Working));

        // Background entries only: still in the background.
        let got = merge(vec![short("a", Idle), short("b", Idle)]);
        assert_eq!((got.where_, got.pid), (Background, None));
        assert_eq!(got.short_id.as_deref(), Some("a"));

        // The transcript of the first entry that has one.
        let got = merge(vec![
            entry(CONV, Terminal, Idle, None),
            entry(CONV, Background, Idle, Some("/t/second")),
            entry(CONV, Terminal, Idle, Some("/t/third")),
        ]);
        assert_eq!(
            got.transcript.as_deref(),
            Some(std::path::Path::new("/t/second"))
        );

        // Another provider's session with the same id is another conversation.
        let codex = LiveSession {
            tool: "codex-cli",
            ..entry(CONV, Terminal, Idle, None)
        };
        let merged = collapse(&[listing(
            SYSTEM,
            Some(vec![entry(CONV, Terminal, Idle, None), codex]),
        )]);
        assert_eq!(merged.len(), 2);
    }

    /// R-10: one conversation listed with two folders (a terminal's and
    /// the background supervisor's, say) is merged into the folder of the
    /// entry that says who holds it. A row made from it runs in that folder,
    /// and a turn looks for the transcript there, so the transcript has to
    /// be the one filed under it: taken with the folder, and filled only
    /// from an entry in the same folder.
    #[test]
    fn collapse_keeps_the_transcript_of_the_folder_it_keeps() {
        let merge = |entries: Vec<LiveSession>| {
            let mut merged = collapse(&[listing(SYSTEM, Some(entries))]);
            assert_eq!(merged.len(), 1);
            merged.remove(0)
        };
        let held = |where_, cwd: &str, transcript| LiveSession {
            cwd: cwd.to_string(),
            ..entry(CONV, where_, Idle, transcript)
        };
        let transcript = |got: &LiveSession| got.transcript.clone();
        let path = |p: &str| Some(std::path::PathBuf::from(p));

        // The terminal's folder is kept, and none of its transcript is
        // known: none is taken from the other folder, before or after.
        for entries in [
            vec![
                held(Background, "/a", Some("/t/a")),
                held(Terminal, "/b", None),
            ],
            vec![
                held(Terminal, "/b", None),
                held(Background, "/a", Some("/t/a")),
            ],
        ] {
            let got = merge(entries);
            assert_eq!((got.cwd.as_str(), transcript(&got)), ("/b", None));
        }
        // An entry in the folder kept fills it.
        let got = merge(vec![
            held(Terminal, "/b", None),
            held(Background, "/a", Some("/t/a")),
            held(Background, "/b", Some("/t/b")),
        ]);
        assert_eq!(transcript(&got), path("/t/b"));
        // The background entry's transcript stays when the terminal runs in
        // the same folder and brings none.
        let got = merge(vec![
            held(Background, "/b", Some("/t/b")),
            held(Terminal, "/b", None),
        ]);
        assert_eq!(transcript(&got), path("/t/b"));
    }

    /// L-6: whether a row may be made of a merged conversation goes with
    /// the entry that says who holds it, like its folder. An entry of a
    /// kind the adapter has no name for counts as a terminal.
    #[test]
    fn collapse_takes_whether_a_row_may_be_made_from_the_entry_that_holds_it() {
        let merge = |entries: Vec<LiveSession>| {
            let mut merged = collapse(&[listing(SYSTEM, Some(entries))]);
            assert_eq!(merged.len(), 1);
            merged.remove(0)
        };
        let unknown = |where_| LiveSession {
            surfaceable: false,
            ..entry(CONV, where_, Idle, None)
        };

        // A holder the adapter doesn't fully know takes over from the
        // background, in either order.
        for entries in [
            vec![entry(CONV, Background, Idle, None), unknown(Terminal)],
            vec![unknown(Terminal), entry(CONV, Background, Idle, None)],
        ] {
            let got = merge(entries);
            assert_eq!((got.where_, got.surfaceable), (Terminal, false));
        }
        // A terminal the adapter knows, listed first, holds it.
        let got = merge(vec![entry(CONV, Terminal, Idle, None), unknown(Terminal)]);
        assert!(got.surfaceable);
        // A background entry without a folder gives way to a terminal.
        let got = merge(vec![unknown(Background), entry(CONV, Terminal, Idle, None)]);
        assert_eq!((got.where_, got.surfaceable), (Terminal, true));
        // A holder of a kind the adapter has no name for, which counts as a
        // terminal, takes over from the background with its kind unknown:
        // nothing can make it let go but the user (Cm7b).
        let of_no_known_kind = LiveSession {
            known_kind: false,
            surfaceable: false,
            ..entry(CONV, Terminal, Idle, None)
        };
        let got = merge(vec![entry(CONV, Background, Idle, None), of_no_known_kind]);
        assert_eq!((got.where_, got.known_kind), (Terminal, false));
    }

    #[test]
    fn only_a_listing_that_succeeded_is_certain() {
        let listings = [listing(SYSTEM, Some(Vec::new())), listing(WORK, None)];
        assert!(listed_for_certain(&listings, Some(SYSTEM)));
        assert!(!listed_for_certain(&listings, Some(WORK)));
        assert!(!listed_for_certain(&listings, Some("not-listed")));
        assert!(!listed_for_certain(&listings, None));

        let all = [
            listing(SYSTEM, Some(Vec::new())),
            listing(WORK, Some(Vec::new())),
        ];
        assert!(listed_for_certain(&all, None));
        assert!(listed_for_certain(&all, Some("not-listed")));
        assert!(!listed_for_certain(&[], None));
        assert!(!listed_for_certain(&[], Some("not-listed")));
    }

    #[tokio::test]
    async fn untouched_rows_are_auto_archived_after_24h() {
        let fx = Fixture::new().await;
        let terminal = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        let background = fx.live(OTHER, Background, Idle, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![terminal, background]))], t0())
            .await;
        let closed = t0() + Duration::seconds(5);
        fx.tick(&nothing_open(), closed).await;

        let early = closed + Duration::hours(24) - Duration::minutes(1);
        let report = fx.tick(&nothing_open(), early).await;
        assert_eq!(report, ReconcileReport::default());
        assert_eq!(fx.only_row_for(CONV).await.archived_at, None);
        assert_eq!(fx.only_row_for(OTHER).await.archived_at, None);

        let due = closed + Duration::hours(24);
        let report = fx.tick(&nothing_open(), due).await;
        assert_eq!(
            report,
            ReconcileReport {
                archived: 2,
                ..Default::default()
            }
        );
        for (conversation, origin) in [(CONV, "cli"), (OTHER, "claude-bg")] {
            let row = fx.only_row_for(conversation).await;
            assert_eq!(row.origin.as_deref(), Some(origin));
            assert_eq!(row.archived_at, Some(due.to_rfc3339()));
            assert_eq!(row.archived_by.as_deref(), Some("auto"));
        }
    }

    // A background row from before this change whose session ended while
    // nothing watched it: it isn't open and nothing ever closed it, so it has
    // no close time for the 24 h rule to count from.
    #[tokio::test]
    async fn a_surfaced_row_with_no_close_time_gets_one_and_falls_under_the_24h_rule() {
        let fx = Fixture::new().await;
        fx.insert("legacy", Some("claude-bg"), Some(CONV), None)
            .await;
        // Not for a row of Fleetify's own, nor for an archived one.
        fx.insert("mine", None, Some(OTHER), None).await;
        fx.insert(
            "dismissed",
            Some("cli"),
            Some("dismissed-conversation"),
            None,
        )
        .await;
        fx.set("dismissed", "archived_at = '2026-11-01T00:00:00Z'")
            .await;

        let report = fx.tick(&nothing_open(), t0()).await;

        assert_eq!(report, ReconcileReport::default());
        let row = fx.row("legacy").await;
        assert_eq!(row.external_closed_at, Some(t0().to_rfc3339()));
        assert_eq!(row.external_where, None);
        assert_eq!(row.external_seen_at, None);
        assert_eq!(row.archived_at, None);
        assert_eq!(fx.row("mine").await.external_closed_at, None);
        assert_eq!(fx.row("dismissed").await.external_closed_at, None);

        // The clock starts once.
        fx.tick(&nothing_open(), t0() + Duration::hours(1)).await;
        assert_eq!(
            fx.row("legacy").await.external_closed_at,
            Some(t0().to_rfc3339())
        );

        let due = t0() + Duration::hours(24);
        let report = fx.tick(&nothing_open(), due).await;
        assert_eq!(
            report,
            ReconcileReport {
                archived: 1,
                ..Default::default()
            }
        );
        let row = fx.row("legacy").await;
        assert_eq!(row.archived_at, Some(due.to_rfc3339()));
        assert_eq!(row.archived_by.as_deref(), Some("auto"));

        // The same while the switch is off.
        fx.insert("later", Some("cli"), Some("later-conversation"), None)
            .await;
        close_all_and_archive(&fx.pool, due).await.unwrap();
        assert_eq!(
            fx.row("later").await.external_closed_at,
            Some(due.to_rfc3339())
        );
    }

    #[tokio::test]
    async fn touched_rows_are_never_auto_archived() {
        let fx = Fixture::new().await;
        let touches = [
            (
                "adopted-conversation",
                "adopted_at = '2026-11-27T10:00:01Z'",
            ),
            ("viewed-conversation", "viewed_at = '2026-11-27T10:00:01Z'"),
            ("pinned-conversation", "pinned = 1"),
        ];
        let untouched = "untouched-conversation";
        let mut open = vec![fx.live(untouched, Terminal, Idle, Some(SYSTEM))];
        for (conversation, _) in touches {
            open.push(fx.live(conversation, Terminal, Idle, Some(SYSTEM)));
        }
        fx.tick(&[listing(SYSTEM, Some(open))], t0()).await;
        for (conversation, touch) in touches {
            fx.set(&fx.only_row_for(conversation).await.id, touch).await;
        }
        fx.tick(&nothing_open(), t0() + Duration::seconds(5)).await;

        let report = fx.tick(&nothing_open(), t0() + Duration::hours(48)).await;

        assert_eq!(
            report,
            ReconcileReport {
                archived: 1,
                ..Default::default()
            }
        );
        assert!(fx.only_row_for(untouched).await.archived_at.is_some());
        for (conversation, _) in touches {
            let row = fx.only_row_for(conversation).await;
            assert_eq!(row.archived_at, None, "{conversation}");
            assert_eq!(row.archived_by, None, "{conversation}");
        }
    }

    /// R53: what a surfaced row holds is a copy of its transcript, made
    /// whether or not anyone looks at it. When the 24 h rule archives a row
    /// nobody touched, the copy goes with it: its imported messages and its
    /// cursor. A row the user viewed or sent to keeps all of it.
    #[tokio::test]
    async fn the_24h_rule_takes_an_untouched_rows_mirror_with_it() {
        let fx = Fixture::new().await;
        let conversations = ["untouched", "viewed", "adopted"];
        let open = conversations
            .iter()
            .map(|conversation| fx.live(conversation, Terminal, Idle, Some(SYSTEM)))
            .collect();
        fx.tick(&[listing(SYSTEM, Some(open))], t0()).await;
        let mut ids = Vec::new();
        for conversation in conversations {
            let row = fx.only_row_for(conversation).await;
            fx.message(&format!("{conversation}-1"), &row.id, "user", Some("u1"))
                .await;
            fx.message(
                &format!("{conversation}-2"),
                &row.id,
                "assistant",
                Some("a1"),
            )
            .await;
            fx.set(&row.id, "transcript_offset = 120, transcript_leaf = 'a1'")
                .await;
            ids.push(row.id);
        }
        let [untouched, viewed, adopted] = <[String; 3]>::try_from(ids).expect("three rows");
        fx.set(&viewed, "viewed_at = '2026-11-27T10:00:01Z'").await;
        fx.set(&adopted, "adopted_at = '2026-11-27T10:00:01Z'")
            .await;
        // The user's own prompt, sent from Fleetify.
        fx.message("adopted-3", &adopted, "user", None).await;
        let closed = t0() + Duration::seconds(5);
        fx.tick(&nothing_open(), closed).await;

        let report = fx.tick(&nothing_open(), closed + Duration::hours(24)).await;

        assert_eq!(report.archived, 1);
        let archived = fx.row(&untouched).await;
        assert_eq!(archived.archived_by.as_deref(), Some("auto"));
        assert_eq!(fx.messages(&untouched).await, Vec::<String>::new());
        assert_eq!(fx.cursor(&untouched).await, (None, None));
        assert!(archived.transcript_path.is_some(), "it can be read again");
        for (id, messages) in [
            (&viewed, vec!["viewed-1", "viewed-2"]),
            (&adopted, vec!["adopted-1", "adopted-2", "adopted-3"]),
        ] {
            assert_eq!(fx.row(id).await.archived_at, None, "{id}");
            assert_eq!(fx.messages(id).await, messages, "{id}");
            assert_eq!(
                fx.cursor(id).await,
                (Some(120), Some("a1".to_string())),
                "{id}"
            );
        }
    }

    /// The copy can be made again: a row the 24 h rule archived comes back
    /// when its session is open again, and the mirror reads its transcript
    /// from the start.
    #[tokio::test]
    async fn a_revived_row_mirrors_its_transcript_again() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        std::fs::write(live.transcript.as_deref().unwrap(), exchange())
            .expect("write the transcript");
        fx.tick(&[listing(SYSTEM, Some(vec![live.clone()]))], t0())
            .await;
        let id = fx.only_row_for(CONV).await.id;
        let import = || importer::import_session(&fx.pool, &fx.sm, &id);
        assert_eq!(import().await.expect("the first import"), 2);
        let closed = t0() + Duration::seconds(5);
        fx.tick(&nothing_open(), closed).await;
        fx.tick(&nothing_open(), closed + Duration::hours(24)).await;
        assert_eq!(fx.imported(&id).await, Vec::<String>::new());

        let report = fx
            .tick(
                &[listing(SYSTEM, Some(vec![live]))],
                closed + Duration::hours(25),
            )
            .await;

        assert_eq!(report.revived, 1);
        assert_eq!(import().await.expect("the import after the revival"), 2);
        assert_eq!(fx.imported(&id).await, ["u1", "a1"]);
        assert!(fx.cursor(&id).await.0.is_some(), "the cursor is back");
    }

    #[tokio::test]
    async fn rows_fleetify_already_had_are_never_auto_archived() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), None).await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;
        fx.tick(&nothing_open(), t0() + Duration::seconds(5)).await;

        let report = fx.tick(&nothing_open(), t0() + Duration::hours(48)).await;

        assert_eq!(report, ReconcileReport::default());
        let row = fx.row("mine").await;
        assert!(row.external_closed_at.is_some());
        assert_eq!(row.archived_at, None);
    }

    #[tokio::test]
    async fn auto_archived_row_comes_back_when_open_again() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![live.clone()]))], t0())
            .await;
        fx.tick(&nothing_open(), t0() + Duration::seconds(5)).await;
        fx.tick(&nothing_open(), t0() + Duration::hours(25)).await;
        let archived = fx.only_row_for(CONV).await;
        assert_eq!(archived.archived_by.as_deref(), Some("auto"));

        let back = t0() + Duration::hours(26);
        let report = fx.tick(&[listing(SYSTEM, Some(vec![live]))], back).await;

        assert_eq!(
            report,
            ReconcileReport {
                revived: 1,
                ..Default::default()
            }
        );
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.id, archived.id);
        assert_eq!(row.archived_at, None);
        assert_eq!(row.archived_by, None);
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_seen_at, Some(back.to_rfc3339()));
        assert_eq!(row.external_closed_at, None);
    }

    #[tokio::test]
    async fn dismissed_rows_stay_dismissed() {
        let fx = Fixture::new().await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        fx.tick(&[listing(SYSTEM, Some(vec![live.clone()]))], t0())
            .await;
        let id = fx.only_row_for(CONV).await.id;

        let dismissed_at = t0() + Duration::seconds(3);
        dismiss(&fx.pool, &id, dismissed_at).await.unwrap();

        let row = fx.row(&id).await;
        assert_eq!(row.archived_at, Some(dismissed_at.to_rfc3339()));
        assert_eq!(row.archived_by.as_deref(), Some("user"));

        // A background row archived before `archived_by` existed.
        fx.insert("legacy", Some("claude-bg"), Some(OTHER), None)
            .await;
        fx.set("legacy", "archived_at = '2026-11-01T00:00:00Z'")
            .await;
        let legacy = fx.live(OTHER, Background, Idle, Some(SYSTEM));

        // Both sessions are still open: no row comes back, and none is made.
        let open = [listing(SYSTEM, Some(vec![live, legacy]))];
        let before = [
            snapshot(&fx.row(&id).await),
            snapshot(&fx.row("legacy").await),
        ];
        let report = fx.tick(&open, t0() + Duration::seconds(5)).await;
        assert_eq!(report, ReconcileReport::default());
        assert_eq!(snapshot(&fx.only_row_for(CONV).await), before[0]);
        assert_eq!(snapshot(&fx.only_row_for(OTHER).await), before[1]);

        // Nor does the 24 h rule ever turn a dismissal into its own archive.
        fx.tick(&nothing_open(), t0() + Duration::seconds(10)).await;
        fx.tick(&nothing_open(), t0() + Duration::hours(48)).await;
        let report = fx.tick(&open, t0() + Duration::hours(49)).await;
        assert_eq!(report, ReconcileReport::default());
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.archived_at, Some(dismissed_at.to_rfc3339()));
        assert_eq!(row.archived_by.as_deref(), Some("user"));
        let legacy = fx.only_row_for(OTHER).await;
        assert_eq!(legacy.archived_at.as_deref(), Some("2026-11-01T00:00:00Z"));
        assert_eq!(legacy.archived_by, None);
    }

    #[tokio::test]
    async fn running_status_is_not_overwritten() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), None).await;
        // A turn Fleetify itself runs on a row that a terminal had open
        // before.
        fx.set(
            "mine",
            "status = 'running', external_seen_at = '2026-11-27T09:00:00+00:00'",
        )
        .await;
        let live = fx.live(CONV, Terminal, Idle, Some(SYSTEM));

        fx.tick(&[listing(SYSTEM, Some(vec![live]))], t0()).await;

        let row = fx.row("mine").await;
        assert_eq!(row.external_state.as_deref(), Some("idle"));
        assert_eq!(row.status, "running");

        // Nor when the session closes under the turn.
        fx.tick(&nothing_open(), t0() + Duration::seconds(5)).await;

        let row = fx.row("mine").await;
        assert_eq!(row.external_where, None);
        assert_eq!(row.status, "running");
    }

    /// R55: where the `claude` on PATH is a launcher that starts the CLI as
    /// its child instead of becoming it, Fleetify registers the launcher's
    /// pid, and the CLI of its own turn is listed like a terminal's. Marked
    /// open, the row would be tied to a terminal for good. So a row that
    /// isn't terminal-linked yet is not marked open while Fleetify runs a
    /// turn on it, and no second row is made for what is listed.
    #[tokio::test]
    async fn a_row_running_a_turn_of_fleetifys_is_not_marked_open() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), Some(SYSTEM)).await;
        fx.set("mine", "status = 'running'").await;
        let turn = fx.live(CONV, Terminal, Working, Some(SYSTEM));

        let report = fx.tick(&[listing(SYSTEM, Some(vec![turn]))], t0()).await;

        assert_eq!(report, ReconcileReport::default());
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_seen_at, None);
        assert_eq!(row.external_where, None);
        assert_eq!(row.status, "running");
    }

    /// The listing may have caught the CLI of a turn that ended while it
    /// ran: the row was running when the listing started, and is idle by
    /// now. A listing started after the turn marks it open: then a
    /// terminal has the conversation.
    #[tokio::test]
    async fn a_row_whose_turn_ended_while_the_listing_ran_is_not_marked_open() {
        let fx = Fixture::new().await;
        fx.insert("mine", None, Some(CONV), Some(SYSTEM)).await;
        let listed = [listing(
            SYSTEM,
            Some(vec![fx.live(CONV, Terminal, Working, Some(SYSTEM))]),
        )];

        let report = fx.tick_after(&listed, &["mine"], t0()).await;

        assert_eq!(report, ReconcileReport::default());
        assert_eq!(fx.row("mine").await.external_seen_at, None);

        let later = t0() + Duration::seconds(5);
        let report = fx.tick(&listed, later).await;

        assert_eq!(report.updated, 1);
        let row = fx.row("mine").await;
        assert_eq!(row.external_where.as_deref(), Some("terminal"));
        assert_eq!(row.external_seen_at, Some(later.to_rfc3339()));
    }

    /// A row that is terminal-linked already is marked open whatever runs
    /// on it: there is no tie left to make.
    #[tokio::test]
    async fn a_linked_row_is_marked_open_while_fleetify_runs_a_turn_on_it() {
        let fx = Fixture::new().await;
        fx.insert("surfaced", Some("cli"), Some(CONV), Some(SYSTEM))
            .await;
        fx.set("surfaced", "status = 'running'").await;
        fx.insert("seen", None, Some(OTHER), Some(SYSTEM)).await;
        fx.set("seen", "external_seen_at = '2026-11-27T09:00:00+00:00'")
            .await;
        let listed = [listing(
            SYSTEM,
            Some(vec![
                fx.live(CONV, Terminal, Idle, Some(SYSTEM)),
                fx.live(OTHER, Terminal, Idle, Some(SYSTEM)),
            ]),
        )];

        let report = fx.tick_after(&listed, &["surfaced", "seen"], t0()).await;

        assert_eq!(report.updated, 2);
        for (id, status) in [("surfaced", "running"), ("seen", "idle")] {
            let row = fx.row(id).await;
            assert_eq!(row.external_where.as_deref(), Some("terminal"), "{id}");
            assert_eq!(row.external_seen_at, Some(t0().to_rfc3339()), "{id}");
            assert_eq!(row.status, status, "{id}");
        }
    }

    // `running` means Fleetify runs a turn on the row. A terminal at work is
    // not that, and a `running` the poller wrote is one it could never take
    // back: it can't tell it from a turn's.
    #[tokio::test]
    async fn a_working_terminal_session_never_leaves_its_row_running() {
        let fx = Fixture::new().await;
        let working = fx.live(CONV, Terminal, Working, Some(SYSTEM));
        let idle = fx.live(CONV, Terminal, Idle, Some(SYSTEM));

        fx.tick(&[listing(SYSTEM, Some(vec![working]))], t0()).await;
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_state.as_deref(), Some("working"));
        assert_eq!(row.status, "idle", "while it works");

        fx.tick(
            &[listing(SYSTEM, Some(vec![idle]))],
            t0() + Duration::seconds(5),
        )
        .await;
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_state.as_deref(), Some("idle"));
        assert_eq!(row.status, "idle", "while it rests");

        fx.tick(&nothing_open(), t0() + Duration::seconds(10)).await;
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.external_where, None);
        assert_eq!(row.status, "idle", "once it closed");

        fx.tick(&nothing_open(), t0() + Duration::hours(30)).await;
        let row = fx.only_row_for(CONV).await;
        assert_eq!(row.archived_by.as_deref(), Some("auto"));
        assert_eq!(row.status, "idle", "30 h later");
    }

    #[tokio::test]
    async fn close_all_and_archive_closes_every_open_row() {
        let fx = Fixture::new().await;
        let gone = fx.live("closed-a-day-ago", Terminal, Idle, Some(SYSTEM));
        let system = fx.live(CONV, Terminal, Idle, Some(SYSTEM));
        let work = fx.live(OTHER, Background, Working, Some(WORK));
        fx.tick(
            &[
                listing(SYSTEM, Some(vec![gone, system.clone()])),
                listing(WORK, Some(vec![work.clone()])),
            ],
            t0(),
        )
        .await;
        let seen = t0() + Duration::seconds(5);
        fx.tick(
            &[
                listing(SYSTEM, Some(vec![system])),
                listing(WORK, Some(vec![work])),
            ],
            seen,
        )
        .await;

        let off = seen + Duration::hours(24);
        let report = close_all_and_archive(&fx.pool, off).await.unwrap();

        assert_eq!(
            report,
            ReconcileReport {
                closed: 2,
                archived: 1,
                ..Default::default()
            }
        );
        for conversation in [CONV, OTHER] {
            let row = fx.only_row_for(conversation).await;
            assert_eq!(row.external_where, None, "{conversation}");
            assert_eq!(row.external_state, None, "{conversation}");
            assert_eq!(row.external_pid, None, "{conversation}");
            assert_eq!(row.external_short_id, None, "{conversation}");
            assert_eq!(row.external_closed_at, Some(off.to_rfc3339()));
            assert_eq!(row.external_seen_at, Some(seen.to_rfc3339()));
            assert_eq!(row.archived_at, None, "{conversation}");
        }
        let row = fx.only_row_for("closed-a-day-ago").await;
        assert_eq!(row.archived_at, Some(off.to_rfc3339()));
        assert_eq!(row.archived_by.as_deref(), Some("auto"));

        let report = close_all_and_archive(&fx.pool, off + Duration::seconds(5))
            .await
            .unwrap();
        assert_eq!(report, ReconcileReport::default());
    }

    #[tokio::test]
    async fn viewed_is_set_once() {
        let fx = Fixture::new().await;
        fx.insert("row", Some("cli"), Some(CONV), None).await;
        fx.insert("other", Some("cli"), Some(OTHER), None).await;

        let before = Utc::now();
        mark_viewed(&fx.pool, "row").await.unwrap();

        let first = fx.row("row").await.viewed_at;
        let first = first.expect("the first view is recorded");
        let at: DateTime<Utc> = first.parse().expect("an RFC 3339 time");
        assert!(before <= at && at <= Utc::now(), "{first}");
        assert_eq!(fx.row("other").await.viewed_at, None, "another row");

        // By the second view the clock has moved on. The stored time hasn't.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        mark_viewed(&fx.pool, "row").await.unwrap();
        assert_eq!(fx.row("row").await.viewed_at, Some(first));
    }

    /// R22: a background row from before `adopted_at` existed that the user
    /// chatted with from Fleetify was brought into Fleetify back then. What
    /// says so is a prompt Fleetify wrote: a user message without an
    /// upstream uuid.
    #[tokio::test]
    async fn backfill_adopts_the_surfaced_rows_the_user_already_sent_to() {
        let fx = Fixture::new().await;
        /// A row's messages, each as (role, upstream uuid).
        type Messages = &'static [(&'static str, Option<&'static str>)];
        // (row, origin, its messages)
        let rows: [(&str, Option<&str>, Messages); 7] = [
            ("sent-to", Some("claude-bg"), &[("user", None)]),
            (
                "mirrored-and-sent-to",
                Some("cli"),
                &[
                    ("user", Some("u1")),
                    ("assistant", Some("u2")),
                    ("user", None),
                ],
            ),
            (
                "mirrored",
                Some("cli"),
                &[("user", Some("u1")), ("assistant", Some("u2"))],
            ),
            ("empty", Some("claude-bg"), &[]),
            // Not a prompt: nobody sent to this row.
            ("no-prompt", Some("claude-bg"), &[("assistant", None)]),
            // One of Fleetify's own rows was never surfaced.
            ("own", None, &[("user", None)]),
            ("adopted", Some("cli"), &[("user", None)]),
        ];
        for (id, origin, messages) in rows {
            fx.insert(id, origin, None, None).await;
            for (n, (role, upstream)) in messages.iter().enumerate() {
                fx.message(&format!("{id}-{n}"), id, role, *upstream).await;
            }
        }
        fx.set("adopted", "adopted_at = '2026-06-01T00:00:00+00:00'")
            .await;

        assert_eq!(backfill_adopted(&fx.pool).await.unwrap(), 2);

        // The row's own start: when the user first sent to it isn't known.
        let created = Some("2026-01-01T00:00:00Z".to_string());
        for id in ["sent-to", "mirrored-and-sent-to"] {
            assert_eq!(fx.row(id).await.adopted_at, created, "{id}");
        }
        for id in ["mirrored", "empty", "no-prompt", "own"] {
            assert_eq!(fx.row(id).await.adopted_at, None, "{id}");
        }
        assert_eq!(
            fx.row("adopted").await.adopted_at.as_deref(),
            Some("2026-06-01T00:00:00+00:00"),
            "a row that has its time keeps it"
        );

        // A second run finds nothing left to do.
        let before = sqlx::query_as::<_, Session>("SELECT * FROM sessions ORDER BY id")
            .fetch_all(&fx.pool)
            .await
            .unwrap();
        assert_eq!(backfill_adopted(&fx.pool).await.unwrap(), 0);
        let after = sqlx::query_as::<_, Session>("SELECT * FROM sessions ORDER BY id")
            .fetch_all(&fx.pool)
            .await
            .unwrap();
        let snapshots = |rows: &[Session]| rows.iter().map(snapshot).collect::<Vec<_>>();
        assert_eq!(snapshots(&before), snapshots(&after));
    }
}
