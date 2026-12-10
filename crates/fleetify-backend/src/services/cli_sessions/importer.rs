//! The mirror: what a CLI writes into its transcript becomes messages of the
//! row linked to it, so the chat shows a terminal's conversation like any
//! other.
//!
//! A row is linked by `transcript_path`. Its cursor (`transcript_offset` and
//! `transcript_leaf`) says how far the transcript has been read. Each import
//! reads the lines after the cursor, stores the messages they add under
//! their upstream `uuid`, and moves the cursor. When the user went back on a
//! turn in the terminal, the messages of the turns left behind are taken out
//! again.
//!
//! Fleetify's own turns on such a row end up in the same transcript, written
//! by the CLI Fleetify runs. Fleetify stores those messages itself while they
//! stream, so the importer must not take them: no import reads a row while
//! such a turn runs on it, and [`advance_to_end`] moves the cursor past them
//! once the turn is over.
//!
//! An archive by the 24 h rule, or the user's Delete, takes what a row
//! mirrored, cursor and all. The tick never reads such a row again
//! (`import_listed`); only the catch-up before a turn on it does
//! ([`import_session`]).
//!
//! Nothing here reports to the activity log or to telemetry.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sqlx::{Sqlite, SqlitePool, Transaction};

use super::settings;
use super::transcript::{self, Cursor, ReadOutcome};
use crate::models::session::{is_turn_status, TURN_STATUSES_SQL};
use crate::services::claude_history::HistoryMessage;
use crate::session_manager::SessionManager;

/// Rows written per transaction: messages stored or deleted. A long
/// transcript's first import is tens of thousands of them, and the commit
/// after each batch lets the app's other writers in.
const BATCH: usize = 500;

/// How long after its session closed a row is still read: the final pass,
/// for what the CLI wrote on its way out.
const FINAL_PASS_SECS: i64 = 30;

/// What a transcript holds for its row.
enum Read {
    /// Nothing: the file is missing.
    Missing,
    /// The lines after the cursor continue the conversation.
    Appended {
        messages: Vec<HistoryMessage>,
        cursor: Cursor,
    },
    /// The whole conversation, read from the start.
    Whole {
        messages: Vec<HistoryMessage>,
        cursor: Cursor,
        /// What the row imported so far no longer matches the transcript:
        /// the user went back on it, or it is another file.
        stale: bool,
    },
}

/// Read `path` from `cursor` on, or all of it for a row that has none.
/// Blocking file work.
fn read(path: &Path, cursor: Option<&Cursor>) -> io::Result<Read> {
    let whole = |stale| {
        Ok(match transcript::rebuild(path)? {
            Some((messages, cursor)) => Read::Whole {
                messages,
                cursor,
                stale,
            },
            None => Read::Missing,
        })
    };
    let Some(cursor) = cursor else {
        return whole(false);
    };
    match transcript::read_since(path, cursor)? {
        ReadOutcome::Appended { messages, cursor } => Ok(Read::Appended { messages, cursor }),
        ReadOutcome::Rebuild => whole(true),
        ReadOutcome::Missing => Ok(Read::Missing),
    }
}

/// Bring the messages of one row up to date with its transcript. Returns how
/// many it stored.
///
/// When it changed any, the row's viewers get a `transcript_imported` event
/// with how many messages it stored (`count`) and how many it took away
/// (`removed`).
///
/// A row that is linked to no transcript, or whose transcript is missing, is
/// left as it is. A transcript that is there and can't be read is an error,
/// and the row is left as it is too.
///
/// So is a row Fleetify runs a turn on, whoever asks: what its transcript
/// gains meanwhile is that turn, which Fleetify stores itself, and the
/// turn's end moves the cursor past it ([`advance_to_end`]). `running` (or
/// `waiting`, while the turn waits for approval) in `status` says so, and
/// only a turn of Fleetify's sets it.
///
/// The cursor moves only from where this import found it. When something
/// else moved it in the meantime, it stays where that put it: the end of a
/// turn may have moved it past lines this import never read, and going back
/// would hand those lines to the next import.
///
/// Three cases:
///
/// - The row has a cursor and the lines after it continue the conversation:
///   their messages are added.
/// - The row has no cursor yet. The whole conversation is read, and what is
///   newer than the newest message Fleetify wrote itself is added.
/// - The lines after the cursor go back on what was imported (a rewind), or
///   the file is another one. The whole conversation is read again. The
///   imported messages whose entry is no longer part of it are deleted, and
///   the others stay as they are. Added is what the row doesn't hold yet and
///   is newer than the newest message Fleetify wrote itself.
///
/// The messages Fleetify wrote itself are never deleted.
///
/// "Newer than Fleetify's newest" is what keeps Fleetify's own turns from
/// coming in a second time: the transcript holds them too, and nothing in it
/// tells them from the terminal's. A row without a cursor therefore gets
/// none of the terminal's messages from before that point either. After a
/// rewind those are in the row already, and stay.
///
/// A prompt Fleetify stored ahead of a turn that the transcript doesn't hold
/// yet is not that newest message: see `newest_own`.
///
/// An archived row is read too. This is the import that brings the mirror
/// up to date before a turn (`guard::begin_turn`), archived row or not, and
/// the turn's end moves the cursor past everything the transcript holds by
/// then: what isn't imported now would be skipped for good. The tick's
/// import leaves an archived row alone (`import_listed`).
pub async fn import_session(
    pool: &SqlitePool,
    sm: &SessionManager,
    session_id: &str,
) -> anyhow::Result<usize> {
    import(pool, sm, session_id, Archived::Read).await
}

/// What an import does with a row that is archived.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Archived {
    /// It reads the row like any other ([`import_session`]).
    Read,
    /// It leaves the row alone, also when the row is archived while the
    /// import runs: from then on nothing more is written to it
    /// ([`import_listed`]). So it does when a turn of Fleetify's starts on
    /// the row meanwhile.
    Skip,
}

/// [`import_session`], doing what `archived` says with an archived row.
async fn import(
    pool: &SqlitePool,
    sm: &SessionManager,
    session_id: &str,
    archived: Archived,
) -> anyhow::Result<usize> {
    let Some(Link {
        path,
        cursor: before,
        running,
        archived: is_archived,
    }) = link(pool, session_id).await?
    else {
        return Ok(0);
    };
    if running || (is_archived && archived == Archived::Skip) {
        return Ok(0);
    }
    let from = before.clone();
    let read = tokio::task::spawn_blocking(move || read(&path, from.as_ref())).await??;

    let (abandoned, messages, cursor) = match read {
        Read::Missing => return Ok(0),
        Read::Appended { messages, cursor } => (Vec::new(), messages, cursor),
        Read::Whole {
            mut messages,
            cursor,
            stale,
        } => {
            // Taken before the entries the row holds already are set aside.
            let newest_entry = messages
                .iter()
                .filter_map(|message| instant(&message.timestamp))
                .max();
            let abandoned = if stale {
                tracing::debug!(
                    session = %session_id,
                    "the transcript no longer continues what was imported: reading it afresh"
                );
                settle_imported(pool, session_id, &mut messages).await?
            } else {
                Vec::new()
            };
            if let Some(newest) = newest_own(pool, session_id, newest_entry).await? {
                messages.retain(|message| is_after(&message.timestamp, newest));
            }
            (abandoned, messages, cursor)
        }
    };

    let changed = store(pool, session_id, &abandoned, &messages, archived).await?;
    if changed.cut_short {
        tracing::debug!(
            session = %session_id,
            "the row was archived, or a turn of Fleetify's started on it, while its transcript \
             was read: the rest is not written, and the cursor stays"
        );
        return Ok(0);
    }
    // Most passes find nothing new. They write nothing.
    if before.as_ref() != Some(&cursor)
        && !move_cursor(pool, session_id, before.as_ref(), &cursor, archived).await?
    {
        tracing::debug!(
            session = %session_id,
            "the cursor moved, or the row was archived, while the transcript was read: \
             the cursor stays where it is"
        );
    }
    if changed.stored > 0 || changed.removed > 0 {
        sm.send_to_session_ws(
            session_id,
            json!({
                "type": "transcript_imported",
                "session_id": session_id,
                "count": changed.stored,
                "removed": changed.removed,
            }),
        );
    }
    Ok(changed.stored)
}

/// Move the row's cursor to the end of its transcript without importing
/// what lies before it. Call it when a turn Fleetify ran on the row is over:
/// Fleetify stored that turn's messages itself.
///
/// A row that is linked to no transcript, or whose transcript is missing, is
/// left as it is. A transcript that is there and can't be read is an error,
/// and the row is left as it is too.
///
/// The row's status doesn't matter here, and the cursor moves from wherever
/// it is: a turn's end comes while the status is still `running`.
pub async fn advance_to_end(pool: &SqlitePool, session_id: &str) -> anyhow::Result<()> {
    let Some(Link { path, .. }) = link(pool, session_id).await? else {
        return Ok(());
    };
    let end = tokio::task::spawn_blocking(move || transcript::end_cursor(&path)).await??;
    match end {
        Some(cursor) => save_cursor(pool, session_id, &cursor).await,
        None => Ok(()),
    }
}

/// One pass over the rows whose session is open outside Fleetify, or closed
/// within the last half minute. Returns how many messages it stored.
///
/// The rows of a provider whose switch is off in Settings are left out
/// (`settings::providers_off`). Turning it off closes them, but their
/// sessions may still run: the half minute after a close is for what a CLI
/// writes on its way out, not for a session that goes on. When the
/// switches can't be read, the pass reads nothing.
///
/// A row Fleetify runs a turn on is skipped, whoever else holds it: what its
/// transcript gains meanwhile is that turn, which Fleetify stores itself.
/// `running` (or `waiting`) in `status` says so, and only a turn of
/// Fleetify's sets it. The rows are listed without those, and `import_listed` asks again
/// right before it reads each one: a long import of one row gives a turn
/// time to start on the next. So it does for an archived row: the user can
/// delete a row, or the 24 h rule archive it, after it was listed.
///
/// A row that fails is logged and left for the next pass. It never keeps the
/// other rows from being read. One that fails the same way on every pass
/// is warned about once: `failures` holds what was warned about, and the
/// import loop keeps it from pass to pass ([`Failures`]).
pub async fn import_tick(
    pool: &SqlitePool,
    sm: &SessionManager,
    failures: &Failures,
    now: DateTime<Utc>,
) -> usize {
    let off = match settings::providers_off(pool).await {
        Ok(off) => off,
        Err(e) => {
            tracing::warn!(
                "could not read the provider switches, so no transcript is mirrored: {e:#}"
            );
            return 0;
        }
    };
    // Both sides are `to_rfc3339` of a UTC time, which sorts as text.
    let final_pass_from = (now - Duration::seconds(FINAL_PASS_SECS)).to_rfc3339();
    let rows: Vec<(String, String, Option<i64>, Option<String>)> =
        match sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT id, tool, transcript_offset, transcript_leaf FROM sessions \
         WHERE transcript_path IS NOT NULL AND archived_at IS NULL \
         AND (external_where IS NOT NULL OR external_closed_at >= ?) \
         AND status NOT IN {TURN_STATUSES_SQL}"
        )))
        .bind(final_pass_from)
        .fetch_all(pool)
        .await
        {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!("could not list the rows to mirror: {e:#}");
                return 0;
            }
        };

    let mut stored = 0;
    for (id, tool, offset, leaf) in rows {
        if off.contains(&tool.as_str()) {
            continue;
        }
        match import_listed(pool, sm, &id).await {
            Ok(count) => {
                stored += count;
                failures.forget(&id);
            }
            Err(e) => failures.note(&id, &e, (offset, leaf)),
        }
    }
    stored
}

/// The import tick's import of one row it listed ([`import_tick`]):
/// [`import_session`], except that it leaves an archived row alone, also
/// when the row is archived while it runs.
///
/// The 24 h rule and the user's Delete take what a row mirrored with the
/// archive, cursor and all. A row the tick listed a moment before
/// would otherwise be read again from the start: it would get its whole
/// copy back, and its cursor, and no later tick would take them away.
/// So the row is looked at again before it is read, each batch of writes
/// asks again under the database's write lock, and the cursor moves only
/// while the row is not archived.
///
/// Each batch also asks whether a turn of Fleetify's started on the row
/// since it was looked at: a long first import reads for seconds, and what
/// the turn's CLI writes meanwhile is the turn's, which Fleetify stores
/// itself. The import stops there, and leaves the cursor for the turn's
/// end to move ([`advance_to_end`]).
pub(crate) async fn import_listed(
    pool: &SqlitePool,
    sm: &SessionManager,
    session_id: &str,
) -> anyhow::Result<usize> {
    import(pool, sm, session_id, Archived::Skip).await
}

/// What the import tick has warned about: how each row's import last
/// failed, from its first failure until it imports again. The import loop
/// holds it from pass to pass ([`import_tick`]). A row that never imports
/// again keeps its entry for as long as the loop runs.
#[derive(Default)]
pub struct Failures {
    rows: Mutex<HashMap<String, Failure>>,
}

/// How a row's import failed, as [`Failures`] keeps it.
#[derive(PartialEq)]
struct Failure {
    /// The error, with its causes.
    error: String,
    /// The row's cursor when the tick listed it: `transcript_offset` and
    /// `transcript_leaf`.
    cursor: (Option<i64>, Option<String>),
}

impl Failures {
    /// Log that row `session_id`'s import failed with `error`. `cursor` is
    /// the row's, as the tick listed it before the import.
    ///
    /// The tick reads each row every second, and a row that can't be read
    /// fails the same way each time. So a failure is a warning when it is
    /// the row's first, or another than its last, and goes to debug when it
    /// is the same again.
    ///
    /// It isn't the same again when the row imported since. A pass of the
    /// tick that imports it forgets its failure. The catch-up before a turn
    /// imports it too ([`import_session`]), but only the cursor tells the
    /// tick: what imports something moves it, and so does a turn's end. A
    /// failure on a row whose cursor moved is warned about again.
    fn note(&self, session_id: &str, error: &anyhow::Error, cursor: (Option<i64>, Option<String>)) {
        let failure = Failure {
            error: format!("{error:#}"),
            cursor,
        };
        let mut rows = self.rows();
        if rows.get(session_id) == Some(&failure) {
            tracing::debug!(
                session = %session_id,
                "could not mirror a transcript, as on the last pass: {}",
                failure.error
            );
        } else {
            tracing::warn!(
                session = %session_id,
                "could not mirror a transcript: {}",
                failure.error
            );
            rows.insert(session_id.to_string(), failure);
        }
    }

    /// Forget how row `session_id` failed: it imported.
    fn forget(&self, session_id: &str) {
        self.rows().remove(session_id);
    }

    fn rows(&self) -> std::sync::MutexGuard<'_, HashMap<String, Failure>> {
        // A panic while it was held can't leave the map half changed: each
        // change is one insert or one remove.
        self.rows.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What [`link`] finds for a row linked to a transcript.
struct Link {
    /// The transcript.
    path: PathBuf,
    /// How far it has been read. A row that was never imported has none.
    cursor: Option<Cursor>,
    /// Whether Fleetify runs a turn on the row: its `status` is `running` or
    /// `waiting`.
    running: bool,
    /// Whether the row is archived.
    archived: bool,
}

/// What [`link`] reads of a row: `transcript_path`, `transcript_offset`,
/// `transcript_leaf`, `status` and `archived_at`.
type LinkRow = (
    Option<String>,
    Option<i64>,
    Option<String>,
    String,
    Option<String>,
);

/// The transcript a row is linked to, its cursor, whether a turn of
/// Fleetify's runs on it, and whether it is archived. `None` when the row is
/// linked to none, or doesn't exist.
async fn link(pool: &SqlitePool, session_id: &str) -> anyhow::Result<Option<Link>> {
    let row: Option<LinkRow> = sqlx::query_as(
        "SELECT transcript_path, transcript_offset, transcript_leaf, status, archived_at \
         FROM sessions WHERE id = ?",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await?;
    let Some((Some(path), offset, leaf, status, archived_at)) = row else {
        return Ok(None);
    };
    let cursor = offset.map(|offset| Cursor {
        // Never negative: only `save_cursor` and `move_cursor` write it.
        offset: u64::try_from(offset).unwrap_or(0),
        leaf,
    });
    Ok(Some(Link {
        path: PathBuf::from(path),
        cursor,
        running: is_turn_status(&status),
        archived: archived_at.is_some(),
    }))
}

/// Set the row's cursor, wherever it is.
async fn save_cursor(pool: &SqlitePool, session_id: &str, cursor: &Cursor) -> anyhow::Result<()> {
    sqlx::query("UPDATE sessions SET transcript_offset = ?, transcript_leaf = ? WHERE id = ?")
        .bind(i64::try_from(cursor.offset)?)
        .bind(&cursor.leaf)
        .bind(session_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Move the row's cursor from `from` to `to`, only if it is still `from`.
/// Returns whether it moved.
///
/// The two columns are only ever written together, by this and by
/// `save_cursor`, so a row without a cursor holds NULL in both, and a
/// `from` of `None` matches exactly that.
///
/// With [`Archived::Skip`] the row also has to be unarchived still. The
/// 24 h rule and the user's Delete reset the cursor with the archive, and
/// an import must not undo that.
///
/// The user's plain Archive leaves the cursor as it is, and stops the
/// tick's import of the row all the same ([`store`]). An archive that comes
/// in the middle of a long first import so leaves a partial copy, and no
/// cursor, until the row is un-archived: the next import then reads it
/// whole, and adds what is missing. That is a known limit.
async fn move_cursor(
    pool: &SqlitePool,
    session_id: &str,
    from: Option<&Cursor>,
    to: &Cursor,
    archived: Archived,
) -> anyhow::Result<bool> {
    let from_offset = from
        .map(|cursor| i64::try_from(cursor.offset))
        .transpose()?;
    let unarchived = match archived {
        Archived::Read => "",
        Archived::Skip => " AND archived_at IS NULL",
    };
    // Safe: only one of two constants is formatted in; every value is bound.
    let moved = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET transcript_offset = ?, transcript_leaf = ? \
         WHERE id = ? AND transcript_offset IS ? AND transcript_leaf IS ?{unarchived}"
    )))
    .bind(i64::try_from(to.offset)?)
    .bind(&to.leaf)
    .bind(session_id)
    .bind(from_offset)
    .bind(from.and_then(|cursor| cursor.leaf.as_deref()))
    .execute(pool)
    .await?;
    Ok(moved.rows_affected() > 0)
}

/// Compare the whole conversation with what the row imported before.
///
/// Returns the ids of the imported messages whose entry is no longer part of
/// the conversation: the turns the user went back on. Takes out of
/// `conversation` the entries the row holds already, which stay as they are.
async fn settle_imported(
    pool: &SqlitePool,
    session_id: &str,
    conversation: &mut Vec<HistoryMessage>,
) -> anyhow::Result<Vec<String>> {
    let imported: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, upstream_uuid FROM messages \
         WHERE session_id = ? AND upstream_uuid IS NOT NULL",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;

    let entries: HashSet<&str> = conversation
        .iter()
        .map(|message| message.id.as_str())
        .collect();
    let (held, abandoned): (Vec<_>, Vec<_>) = imported
        .into_iter()
        .partition(|(_, upstream_uuid)| entries.contains(upstream_uuid.as_str()));

    let held: HashSet<String> = held
        .into_iter()
        .map(|(_, upstream_uuid)| upstream_uuid)
        .collect();
    conversation.retain(|message| !held.contains(&message.id));
    Ok(abandoned.into_iter().map(|(id, _)| id).collect())
}

/// When Fleetify last wrote a message of the row itself: the newest one that
/// was not imported. Imported messages don't count. They can't be stored
/// twice anyway, so an import that stopped halfway resumes without a gap.
///
/// A prompt that is newer than `newest_entry`, the newest entry of the
/// transcript, doesn't count either. Fleetify stores a prompt before its
/// turn starts (one from the composer, a dispatched task), and the CLI
/// writes it down after that. So no entry is that prompt's yet, and it
/// says nothing about the entries that are there.
///
/// A reply counts wherever it lies. Fleetify stamps a reply when its stream
/// ends, which is after the CLI wrote it down: a reply newer than the whole
/// transcript is the usual mark of a transcript that ends with a turn of
/// Fleetify's.
async fn newest_own(
    pool: &SqlitePool,
    session_id: &str,
    newest_entry: Option<DateTime<Utc>>,
) -> anyhow::Result<Option<DateTime<Utc>>> {
    let own: Vec<(String, String)> = sqlx::query_as(
        "SELECT role, timestamp FROM messages WHERE session_id = ? AND upstream_uuid IS NULL",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    Ok(own
        .iter()
        .filter_map(|(role, stamp)| Some((role.as_str(), instant(stamp)?)))
        .filter(|(role, time)| {
            let ahead_of_its_turn =
                *role == "user" && newest_entry.is_some_and(|entry| *time > entry);
            !ahead_of_its_turn
        })
        .map(|(_, time)| time)
        .max())
}

/// A stored timestamp as a point in time. The CLI writes `…Z` with
/// milliseconds and Fleetify `…+00:00` with nanoseconds, so the two don't
/// compare as text.
fn instant(timestamp: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(timestamp)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

/// Whether a transcript entry is newer than `newest`. One whose timestamp
/// can't be read counts as newer: better a message shown twice than one
/// missing.
fn is_after(timestamp: &str, newest: DateTime<Utc>) -> bool {
    instant(timestamp).is_none_or(|time| time > newest)
}

/// What an import changed in a row's messages.
#[derive(Default)]
struct Changed {
    /// Messages stored.
    stored: usize,
    /// Imported messages deleted.
    removed: usize,
    /// The row was archived, or a turn of Fleetify's started on it, before
    /// everything was written, and what was left wasn't
    /// ([`Archived::Skip`]).
    cut_short: bool,
}

/// One row to write.
enum Write<'a> {
    /// Delete the imported message with this id.
    Remove(&'a str),
    Store(&'a HistoryMessage),
}

/// Write an import into the row: delete the imported messages `abandoned`
/// names by id, then store `messages`, oldest first. A batch of rows per
/// transaction, so what a rewind changes is replaced in one step unless it
/// is long.
///
/// `stored` can be fewer than `messages`: the CLI now and then writes one
/// entry twice, and an entry the row holds already is skipped.
///
/// With [`Archived::Skip`], each batch first asks whether the row is still
/// unarchived and without a turn of Fleetify's ([`still_importable`]), and
/// stops the import when it isn't (`cut_short`). Its transaction takes the
/// database's write lock from its start, so neither can change between
/// that answer and the batch's writes.
async fn store(
    pool: &SqlitePool,
    session_id: &str,
    abandoned: &[String],
    messages: &[HistoryMessage],
    archived: Archived,
) -> anyhow::Result<Changed> {
    let writes: Vec<Write> = abandoned
        .iter()
        .map(|id| Write::Remove(id))
        .chain(messages.iter().map(Write::Store))
        .collect();
    let mut changed = Changed::default();
    for batch in writes.chunks(BATCH) {
        let mut tx = match archived {
            Archived::Read => pool.begin().await?,
            Archived::Skip => begin_immediate(pool).await?,
        };
        if archived == Archived::Skip && !still_importable(&mut tx, session_id).await? {
            changed.cut_short = true;
            break;
        }
        for write in batch {
            match write {
                Write::Remove(id) => changed.removed += remove(&mut tx, session_id, id).await?,
                Write::Store(message) => {
                    changed.stored += insert(&mut tx, session_id, message).await?;
                }
            }
        }
        tx.commit().await?;
    }
    Ok(changed)
}

/// A transaction that holds the database's write lock from its start
/// (`BEGIN IMMEDIATE`), for a batch of the tick's import ([`store`]).
///
/// It begins in a task of its own, which runs to its end whatever becomes
/// of the caller: this is safe to give up on at any point. `begin_with`
/// isn't. Once its `BEGIN` has run, it asks the connection whether the
/// statement took, before the `Transaction` that rolls back when dropped
/// exists. Dropped in between, it would leave the transaction open on its
/// pooled connection, write lock and all. A transaction nobody waits for
/// any more is dropped once it has begun, which rolls it back.
async fn begin_immediate(pool: &SqlitePool) -> anyhow::Result<Transaction<'static, Sqlite>> {
    let pool = pool.clone();
    let begun = tokio::spawn(async move { pool.begin_with("BEGIN IMMEDIATE").await }).await??;
    Ok(begun)
}

/// Whether row `session_id` is there, not archived, and runs no turn of
/// Fleetify's, as `tx` sees it. A turn sets `running` before its CLI writes
/// anything.
async fn still_importable(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &str,
) -> anyhow::Result<bool> {
    let found: Option<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT 1 FROM sessions WHERE id = ? AND archived_at IS NULL \
         AND status NOT IN {TURN_STATUSES_SQL}"
    )))
    .bind(session_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(found.is_some())
}

/// Delete one imported message. Returns 1, or 0 when it is gone already.
///
/// A message without an upstream `uuid` is one Fleetify wrote itself, and is
/// never deleted, whatever id is asked for.
async fn remove(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &str,
    id: &str,
) -> anyhow::Result<usize> {
    let done = sqlx::query(
        "DELETE FROM messages WHERE id = ? AND session_id = ? AND upstream_uuid IS NOT NULL",
    )
    .bind(id)
    .bind(session_id)
    .execute(&mut **tx)
    .await?;
    Ok(done.rows_affected() as usize)
}

/// Store one transcript message under its upstream `uuid`. Returns 1, or 0
/// when the row has that entry already.
///
/// The message gets an id of its own instead of the upstream one, because
/// `messages.id` is unique across all rows and one conversation can be
/// mirrored into more than one of them.
async fn insert(
    tx: &mut Transaction<'_, Sqlite>,
    session_id: &str,
    message: &HistoryMessage,
) -> anyhow::Result<usize> {
    let done = sqlx::query(
        "INSERT OR IGNORE INTO messages \
         (id, session_id, role, content, model, cost_usd, timestamp, upstream_uuid) \
         VALUES (?,?,?,?,?,0.0,?,?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(session_id)
    .bind(&message.role)
    .bind(serde_json::to_string(&message.content)?)
    .bind(&message.model)
    .bind(&message.timestamp)
    .bind(&message.id)
    .execute(&mut **tx)
    .await?;
    Ok(done.rows_affected() as usize)
}

#[cfg(test)]
mod tests;
