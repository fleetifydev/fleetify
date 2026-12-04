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
    // Both sides are `to_rfc3339` of a UTC time, which sorts as text.
    let final_pass_from = (now - Duration::seconds(FINAL_PASS_SECS)).to_rfc3339();
    let rows: Vec<(String, Option<i64>, Option<String>)> = match sqlx::query_as(&format!(
        "SELECT id, transcript_offset, transcript_leaf FROM sessions \
         WHERE transcript_path IS NOT NULL AND archived_at IS NULL \
         AND (external_where IS NOT NULL OR external_closed_at >= ?) \
         AND status NOT IN {TURN_STATUSES_SQL}"
    ))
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
    for (id, offset, leaf) in rows {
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
    let moved = sqlx::query(&format!(
        "UPDATE sessions SET transcript_offset = ?, transcript_leaf = ? \
         WHERE id = ? AND transcript_offset IS ? AND transcript_leaf IS ?{unarchived}"
    ))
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
    let found: Option<i64> = sqlx::query_scalar(&format!(
        "SELECT 1 FROM sessions WHERE id = ? AND archived_at IS NULL \
         AND status NOT IN {TURN_STATUSES_SQL}"
    ))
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
mod tests {
    use super::*;
    use crate::models::message::Message;
    use crate::models::session::Session;
    use serde_json::{json, Value};
    use std::io::Write;
    use std::path::{Path, PathBuf};

    const ROW: &str = "row-1";
    const MODEL: &str = "claude-test-1";

    fn now() -> DateTime<Utc> {
        "2026-11-27T12:00:00Z".parse().expect("a timestamp")
    }

    /// One transcript line in the key shape Claude Code writes, ended by its
    /// newline. `clock` is its time of day, `HH:MM`.
    fn entry(uuid: &str, parent: Option<&str>, kind: &str, clock: &str, content: Value) -> String {
        let mut message = json!({"role": kind, "content": content});
        if kind == "assistant" {
            message["model"] = json!(MODEL);
        }
        let mut line = json!({
            "type": kind,
            "uuid": uuid,
            "parentUuid": parent,
            "isSidechain": false,
            "timestamp": format!("2026-11-27T{clock}:00.000Z"),
            "message": message,
        })
        .to_string();
        line.push('\n');
        line
    }

    /// A prompt. As in a real transcript, its content is a plain string.
    fn user(uuid: &str, parent: Option<&str>, clock: &str) -> String {
        entry(uuid, parent, "user", clock, json!(format!("prompt {uuid}")))
    }

    /// A reply in words.
    fn assistant(uuid: &str, parent: Option<&str>, clock: &str) -> String {
        let text = json!({"type": "text", "text": format!("reply {uuid}")});
        entry(uuid, parent, "assistant", clock, json!([text]))
    }

    /// An assistant entry that only calls a tool.
    fn tool_call(uuid: &str, parent: Option<&str>, clock: &str) -> String {
        let call =
            json!({"type": "tool_use", "id": format!("toolu_{uuid}"), "name": "Bash", "input": {}});
        entry(uuid, parent, "assistant", clock, json!([call]))
    }

    /// A user entry that only carries the result of the call made in entry
    /// `call`. As in a real transcript, that entry is its parent.
    fn tool_result(uuid: &str, call: &str, clock: &str) -> String {
        let result = json!({"type": "tool_result", "tool_use_id": format!("toolu_{call}"), "content": "done"});
        entry(uuid, Some(call), "user", clock, json!([result]))
    }

    /// A conversation of `count` entries `u0`, `u1`, …, prompts and replies
    /// in turn, all with the same timestamp.
    fn chain(count: usize) -> Vec<String> {
        (0..count)
            .map(|n| {
                let uuid = format!("u{n}");
                let parent = n.checked_sub(1).map(|before| format!("u{before}"));
                if n % 2 == 0 {
                    user(&uuid, parent.as_deref(), "10:00")
                } else {
                    assistant(&uuid, parent.as_deref(), "10:00")
                }
            })
            .collect()
    }

    /// `line` with another timestamp.
    fn stamped(line: &str, timestamp: &str) -> String {
        let mut entry: Value = serde_json::from_str(line).expect("a transcript line");
        entry["timestamp"] = json!(timestamp);
        format!("{entry}\n")
    }

    fn append(transcript: &Path, lines: &[String]) {
        std::fs::OpenOptions::new()
            .append(true)
            .open(transcript)
            .expect("open the transcript")
            .write_all(lines.concat().as_bytes())
            .expect("append to the transcript");
    }

    /// The transcript's size, as a stored cursor holds it.
    fn len(transcript: &Path) -> i64 {
        std::fs::metadata(transcript).expect("the transcript").len() as i64
    }

    struct Fixture {
        pool: SqlitePool,
        sm: SessionManager,
        /// What the import loop would hold from tick to tick.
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
                failures: Failures::default(),
                dir: tempfile::tempdir().expect("a temp dir"),
            }
        }

        /// A row with only the NOT NULL columns of `sessions` that have no
        /// default: it is linked to no transcript.
        async fn unlinked(&self, id: &str) {
            sqlx::query(
                "INSERT INTO sessions (id,title,tool,command,created_at) \
                 VALUES (?,?,'claude-code','claude-code','2026-11-27T08:00:00Z')",
            )
            .bind(id)
            .bind(id)
            .execute(&self.pool)
            .await
            .expect("insert session row");
        }

        /// A row linked to a transcript of its own that holds `lines`, never
        /// imported so far. Returns the transcript.
        async fn linked(&self, id: &str, lines: &[String]) -> PathBuf {
            let transcript = self.dir.path().join(format!("{id}.jsonl"));
            std::fs::write(&transcript, lines.concat()).expect("write the transcript");
            self.unlinked(id).await;
            sqlx::query("UPDATE sessions SET transcript_path = ? WHERE id = ?")
                .bind(transcript.to_str().expect("a UTF-8 path"))
                .bind(id)
                .execute(&self.pool)
                .await
                .expect("link the row");
            transcript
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

        /// A message of `session` that Fleetify wrote itself: it has no
        /// upstream `uuid`. This one is a prompt.
        async fn own_message(&self, id: &str, session: &str, timestamp: &str) {
            self.own_as("user", id, session, timestamp).await;
        }

        /// A reply Fleetify stored itself while it streamed.
        async fn own_reply(&self, id: &str, session: &str, timestamp: &str) {
            self.own_as("assistant", id, session, timestamp).await;
        }

        async fn own_as(&self, role: &str, id: &str, session: &str, timestamp: &str) {
            sqlx::query(
                "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
                 VALUES (?,?,?,'[]',0.0,?)",
            )
            .bind(id)
            .bind(session)
            .bind(role)
            .bind(timestamp)
            .execute(&self.pool)
            .await
            .expect("insert message");
        }

        async fn import(&self, session: &str) -> usize {
            import_session(&self.pool, &self.sm, session)
                .await
                .expect("the import succeeds")
        }

        /// The transcript entries `session` holds as messages, by their
        /// upstream `uuid`, in the order the chat shows them.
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

        /// The id of the message `session` holds for one transcript entry.
        async fn message_id(&self, session: &str, upstream_uuid: &str) -> String {
            sqlx::query_scalar("SELECT id FROM messages WHERE session_id = ? AND upstream_uuid = ?")
                .bind(session)
                .bind(upstream_uuid)
                .fetch_one(&self.pool)
                .await
                .expect("the entry is imported")
        }

        /// The ids of the messages of `session` that Fleetify wrote itself.
        async fn own(&self, session: &str) -> Vec<String> {
            sqlx::query_scalar(
                "SELECT id FROM messages \
                 WHERE session_id = ? AND upstream_uuid IS NULL ORDER BY timestamp, rowid",
            )
            .bind(session)
            .fetch_all(&self.pool)
            .await
            .expect("read the messages")
        }

        /// The stored cursor: `transcript_offset` and `transcript_leaf`.
        async fn cursor(&self, session: &str) -> (Option<i64>, Option<String>) {
            sqlx::query_as("SELECT transcript_offset, transcript_leaf FROM sessions WHERE id = ?")
                .bind(session)
                .fetch_one(&self.pool)
                .await
                .expect("the row exists")
        }

        /// Every column of a row, to tell whether something changed it.
        async fn row(&self, session: &str) -> Value {
            let row = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
                .bind(session)
                .fetch_one(&self.pool)
                .await
                .expect("the row exists");
            serde_json::to_value(row).expect("a session serializes")
        }
    }

    /// The event an import sends: `count` messages stored, `removed` taken
    /// away.
    fn announcement(session: &str, count: usize, removed: usize) -> Value {
        json!({
            "type": "transcript_imported",
            "session_id": session,
            "count": count,
            "removed": removed,
        })
    }

    #[tokio::test]
    async fn first_import_copies_the_main_chain() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;

        assert_eq!(fx.import(ROW).await, 2);

        assert_eq!(fx.imported(ROW).await, ["A", "B"]);
        assert_eq!(
            fx.cursor(ROW).await,
            (Some(len(&transcript)), Some("B".to_string()))
        );

        // Nothing new in the transcript: nothing is stored twice.
        assert_eq!(fx.import(ROW).await, 0);
        assert_eq!(fx.imported(ROW).await, ["A", "B"]);
    }

    #[tokio::test]
    async fn an_imported_message_is_stored_as_the_chat_reads_it() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        fx.linked(ROW, &lines).await;

        fx.import(ROW).await;

        let stored = sqlx::query_as::<_, Message>(
            "SELECT * FROM messages WHERE session_id = ? ORDER BY timestamp, rowid",
        )
        .bind(ROW)
        .fetch_all(&fx.pool)
        .await
        .expect("read the messages");
        let [prompt, reply] = stored.as_slice() else {
            panic!("two messages, got {stored:?}");
        };

        assert_eq!(prompt.role, "user");
        assert_eq!(
            serde_json::from_str::<Value>(&prompt.content).expect("blocks as JSON"),
            json!([{"type": "text", "text": "prompt A"}])
        );
        assert_eq!(prompt.model, None);
        assert_eq!(prompt.timestamp, "2026-11-27T10:00:00.000Z");
        assert_eq!(prompt.cost_usd, 0.0);

        assert_eq!(reply.role, "assistant");
        assert_eq!(
            serde_json::from_str::<Value>(&reply.content).expect("blocks as JSON"),
            json!([{"type": "text", "text": "reply B"}])
        );
        assert_eq!(reply.model.as_deref(), Some(MODEL));
        assert_eq!(reply.cost_usd, 0.0);

        // A message id is Fleetify's own: the same upstream entry can be a
        // message of more than one row.
        for message in [prompt, reply] {
            assert!(
                uuid::Uuid::parse_str(&message.id).is_ok(),
                "{} is no UUID",
                message.id
            );
        }
        assert_ne!(prompt.id, reply.id);
    }

    #[tokio::test]
    async fn new_lines_are_appended_and_announced() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        let mut events = fx.sm.subscribe_session(ROW);

        fx.import(ROW).await;
        assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 2, 0)));

        // Nothing new is not announced.
        assert_eq!(fx.import(ROW).await, 0);
        assert!(events.try_recv().is_err());

        append(&transcript, &[user("C", Some("B"), "10:02")]);
        assert_eq!(fx.import(ROW).await, 1);

        assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);
        assert_eq!(
            fx.cursor(ROW).await,
            (Some(len(&transcript)), Some("C".to_string()))
        );
        assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 1, 0)));
        assert!(events.try_recv().is_err(), "one event per import");
    }

    #[tokio::test]
    async fn an_entry_written_twice_is_stored_and_counted_once() {
        let fx = Fixture::new().await;
        let result = tool_result("R", "T", "10:02");
        let lines = [
            user("A", None, "10:00"),
            tool_call("T", Some("A"), "10:01"),
            result.clone(),
            result,
        ];
        let transcript = fx.linked(ROW, &lines).await;
        let mut events = fx.sm.subscribe_session(ROW);

        assert_eq!(fx.import(ROW).await, 3);
        assert_eq!(fx.imported(ROW).await, ["A", "T", "R"]);
        assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 3, 0)));

        // The same among lines read after the cursor.
        let again = tool_result("R2", "T2", "10:04");
        append(
            &transcript,
            &[tool_call("T2", Some("R"), "10:03"), again.clone(), again],
        );
        assert_eq!(fx.import(ROW).await, 2);
        assert_eq!(fx.imported(ROW).await, ["A", "T", "R", "T2", "R2"]);
        assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 2, 0)));
    }

    #[tokio::test]
    async fn rebuild_after_rewind_replaces_imported_rows_without_duplicates() {
        let fx = Fixture::new().await;
        let lines = [
            user("A", None, "10:00"),
            assistant("B", Some("A"), "10:01"),
            user("C", Some("B"), "10:02"),
        ];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;
        assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);
        let kept = fx.message_id(ROW, "A").await;
        let mut events = fx.sm.subscribe_session(ROW);

        // The user goes back to A and asks something else.
        append(&transcript, &[user("D", Some("A"), "10:03")]);
        assert_eq!(fx.import(ROW).await, 1);

        assert_eq!(fx.imported(ROW).await, ["A", "D"]);
        // A is the message it was, not one written again.
        assert_eq!(fx.message_id(ROW, "A").await, kept);
        assert_eq!(
            fx.cursor(ROW).await,
            (Some(len(&transcript)), Some("D".to_string()))
        );
        assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 1, 2)));

        assert_eq!(fx.import(ROW).await, 0);
        assert_eq!(fx.imported(ROW).await, ["A", "D"]);
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn rebuild_keeps_terminal_history_from_before_fleetify_messages() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;

        // Fleetify runs a turn. It stores the prompt and the reply itself,
        // and its CLI writes them to the transcript as E and F.
        fx.own_message("prompt", ROW, "2026-11-27T10:05:00+00:00")
            .await;
        fx.own_message("reply", ROW, "2026-11-27T10:06:30+00:00")
            .await;
        append(
            &transcript,
            &[
                user("E", Some("B"), "10:05"),
                assistant("F", Some("E"), "10:06"),
            ],
        );
        advance_to_end(&fx.pool, ROW)
            .await
            .expect("the cursor moves");

        // Back in the terminal: a turn, and then the user goes back on it.
        append(
            &transcript,
            &[
                user("G", Some("F"), "10:10"),
                assistant("H", Some("G"), "10:11"),
            ],
        );
        fx.import(ROW).await;
        assert_eq!(fx.imported(ROW).await, ["A", "B", "G", "H"]);
        let mut events = fx.sm.subscribe_session(ROW);

        append(&transcript, &[user("I", Some("F"), "10:12")]);
        assert_eq!(fx.import(ROW).await, 1);

        // G and H are gone. A and B, from before Fleetify's turn, stay, and
        // that turn does not come in from the transcript.
        assert_eq!(fx.imported(ROW).await, ["A", "B", "I"]);
        assert_eq!(fx.own(ROW).await, ["prompt", "reply"]);
        assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 1, 2)));
    }

    #[tokio::test]
    async fn a_rebuild_that_only_removes_is_announced() {
        let fx = Fixture::new().await;
        let lines = [
            user("A", None, "10:00"),
            assistant("B", Some("A"), "10:01"),
            user("C", Some("B"), "10:02"),
        ];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;
        let mut events = fx.sm.subscribe_session(ROW);

        // The user goes back to A with a local command. Its output is part
        // of the conversation, but no message the chat shows.
        let output = json!("<local-command-stdout>done</local-command-stdout>");
        append(
            &transcript,
            &[entry("X", Some("A"), "user", "10:03", output)],
        );
        assert_eq!(fx.import(ROW).await, 0);

        assert_eq!(fx.imported(ROW).await, ["A"]);
        assert_eq!(
            fx.cursor(ROW).await,
            (Some(len(&transcript)), Some("X".to_string()))
        );
        assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 0, 2)));
    }

    #[tokio::test]
    async fn a_rebuild_keeps_what_fleetify_wrote() {
        let fx = Fixture::new().await;
        let lines = [
            user("A", None, "10:00"),
            assistant("B", Some("A"), "10:01"),
            user("C", Some("B"), "10:02"),
        ];
        let transcript = fx.linked(ROW, &lines).await;
        fx.own_message("mine", ROW, "2026-11-27T09:00:00+00:00")
            .await;
        fx.import(ROW).await;
        assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);

        append(&transcript, &[user("D", Some("A"), "10:03")]);
        fx.import(ROW).await;

        assert_eq!(fx.imported(ROW).await, ["A", "D"]);
        assert_eq!(fx.own(ROW).await, ["mine"]);
    }

    #[tokio::test]
    async fn a_transcript_replaced_under_the_cursor_is_mirrored_afresh() {
        let fx = Fixture::new().await;
        let lines = [
            user("A", None, "10:00"),
            assistant("B", Some("A"), "10:01"),
            user("C", Some("B"), "10:02"),
        ];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;

        // Shorter than what was read: not the file the cursor was taken from.
        std::fs::write(&transcript, user("X", None, "11:00")).expect("replace the transcript");
        fx.import(ROW).await;

        assert_eq!(fx.imported(ROW).await, ["X"]);
        assert_eq!(
            fx.cursor(ROW).await,
            (Some(len(&transcript)), Some("X".to_string()))
        );
    }

    #[tokio::test]
    async fn fleetify_turn_is_not_imported_after_advance_to_end() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;

        // Fleetify runs a turn. It stores the prompt and the reply itself,
        // and its CLI writes them to the transcript as E and F.
        fx.own_message("prompt", ROW, "2026-11-27T10:05:00+00:00")
            .await;
        fx.own_message("reply", ROW, "2026-11-27T10:06:30+00:00")
            .await;
        append(
            &transcript,
            &[
                user("E", Some("B"), "10:05"),
                assistant("F", Some("E"), "10:06"),
            ],
        );
        advance_to_end(&fx.pool, ROW)
            .await
            .expect("the cursor moves");
        assert_eq!(
            fx.cursor(ROW).await,
            (Some(len(&transcript)), Some("F".to_string()))
        );

        // Then the terminal has the session again.
        append(&transcript, &[user("G", Some("F"), "10:10")]);
        assert_eq!(fx.import(ROW).await, 1);

        assert_eq!(fx.imported(ROW).await, ["A", "B", "G"]);
        assert_eq!(fx.own(ROW).await, ["prompt", "reply"]);
    }

    /// Fleetify runs a turn on the row, so what its transcript gains
    /// meanwhile is that turn, which Fleetify stores itself. Whoever asks
    /// for the import, the tick or the guard before another turn, it takes
    /// none of it, and the cursor stays for `advance_to_end` to move.
    #[tokio::test]
    async fn a_row_fleetify_runs_a_turn_on_is_not_imported() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;
        let cursor = fx.cursor(ROW).await;
        fx.set(ROW, "status = 'running'").await;
        append(
            &transcript,
            &[
                user("E", Some("B"), "10:05"),
                assistant("F", Some("E"), "10:06"),
            ],
        );
        let mut events = fx.sm.subscribe_session(ROW);

        assert_eq!(fx.import(ROW).await, 0);

        assert_eq!(fx.imported(ROW).await, ["A", "B"]);
        assert_eq!(fx.cursor(ROW).await, cursor);
        assert!(events.try_recv().is_err());

        // The same for a row that was never imported.
        fx.linked("row-2", &lines).await;
        fx.set("row-2", "status = 'running'").await;
        assert_eq!(fx.import("row-2").await, 0);
        assert!(fx.imported("row-2").await.is_empty());
        assert_eq!(fx.cursor("row-2").await, (None, None));
    }

    /// A turn of Fleetify's can start and end while an import of the row is
    /// under way, and the turn's end moves the cursor past the turn
    /// (`advance_to_end`). The import doesn't move it back to where its own
    /// read ended: the next import would take the turn for the terminal's.
    #[tokio::test]
    async fn an_import_leaves_a_cursor_that_moved_while_it_ran() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;
        // The terminal writes C. While the import stores it, a turn of
        // Fleetify's writes E and F and ends, which moves the cursor past F.
        append(&transcript, &[user("C", Some("B"), "10:02")]);
        let turn = [
            user("E", Some("C"), "10:05"),
            assistant("F", Some("E"), "10:06"),
        ];
        let end = len(&transcript) + turn.concat().len() as i64;
        sqlx::query(&format!(
            "CREATE TRIGGER turn_ends AFTER INSERT ON messages WHEN NEW.upstream_uuid = 'C' \
             BEGIN UPDATE sessions SET transcript_offset = {end}, transcript_leaf = 'F' \
             WHERE id = NEW.session_id; END"
        ))
        .execute(&fx.pool)
        .await
        .expect("create the trigger");

        assert_eq!(fx.import(ROW).await, 1);
        append(&transcript, &turn);

        assert_eq!(fx.cursor(ROW).await, (Some(end), Some("F".to_string())));
        assert_eq!(fx.import(ROW).await, 0);
        assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);
    }

    /// R53: the 24 h rule archives a surfaced row nobody touched, and takes
    /// its copy of the transcript with it: the imported messages and the
    /// cursor. A tick that listed the row before must not bring the copy
    /// back. A turn's catch-up still reads such a row: the turn's end moves
    /// the cursor past everything the transcript holds by then.
    #[tokio::test]
    async fn a_row_the_24h_rule_archived_after_the_tick_listed_it_stays_empty() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        fx.linked(ROW, &lines).await;
        fx.set(
            ROW,
            "origin = 'cli', external_closed_at = '2026-11-26T09:00:00+00:00'",
        )
        .await;
        assert_eq!(import_listed(&fx.pool, &fx.sm, ROW).await.unwrap(), 2);
        let report =
            crate::services::cli_sessions::reconcile::close_all_and_archive(&fx.pool, now())
                .await
                .expect("the 24 h rule runs");
        assert_eq!(report.archived, 1);

        let imported = import_listed(&fx.pool, &fx.sm, ROW)
            .await
            .expect("the tick reaches the row");

        assert_eq!(imported, 0);
        assert_eq!(fx.imported(ROW).await, Vec::<String>::new());
        assert_eq!(fx.cursor(ROW).await, (None, None));
        // A send to the row all the same: its catch-up reads it whole.
        assert_eq!(fx.import(ROW).await, 2);
        assert_eq!(fx.imported(ROW).await, ["A", "B"]);
    }

    /// The archive can also come while the tick reads the row: here, as if
    /// the user's Delete committed right after the first batch of a long
    /// first import. The batches after it write nothing, and the cursor
    /// stays as the Delete left it.
    #[tokio::test]
    async fn a_row_archived_while_the_tick_imports_it_stays_as_the_archive_left_it() {
        let fx = Fixture::new().await;
        fx.linked(ROW, &chain(BATCH + 200)).await;
        let last_of_the_first_batch = format!("u{}", BATCH - 1);
        sqlx::query(&format!(
            "CREATE TRIGGER deleted_meanwhile AFTER INSERT ON messages \
             WHEN NEW.upstream_uuid = '{last_of_the_first_batch}' BEGIN \
             UPDATE sessions SET archived_at = '2026-11-27T12:00:00+00:00', archived_by = 'user', \
             transcript_offset = NULL, transcript_leaf = NULL WHERE id = NEW.session_id; \
             DELETE FROM messages WHERE session_id = NEW.session_id; END"
        ))
        .execute(&fx.pool)
        .await
        .expect("create the trigger");

        let imported = import_listed(&fx.pool, &fx.sm, ROW)
            .await
            .expect("the tick reads the row");

        assert_eq!(imported, 0);
        assert_eq!(fx.imported(ROW).await, Vec::<String>::new());
        assert_eq!(fx.cursor(ROW).await, (None, None));
    }

    /// T-1: a turn of Fleetify's can start while the tick imports the row,
    /// whose status was read before. A long first import reads for seconds,
    /// and what the turn's CLI writes meanwhile is the turn's, which
    /// Fleetify stores itself. Here the turn starts right after the first
    /// batch: the batches after it write nothing, and the cursor stays for
    /// the turn's end to move (`advance_to_end`).
    #[tokio::test]
    async fn a_turn_that_starts_while_the_tick_imports_the_row_stops_the_import() {
        let fx = Fixture::new().await;
        fx.linked(ROW, &chain(BATCH + 200)).await;
        let last_of_the_first_batch = format!("u{}", BATCH - 1);
        sqlx::query(&format!(
            "CREATE TRIGGER turn_starts AFTER INSERT ON messages \
             WHEN NEW.upstream_uuid = '{last_of_the_first_batch}' BEGIN \
             UPDATE sessions SET status = 'running' WHERE id = NEW.session_id; END"
        ))
        .execute(&fx.pool)
        .await
        .expect("create the trigger");

        import_listed(&fx.pool, &fx.sm, ROW)
            .await
            .expect("the tick reads the row");

        assert_eq!(fx.imported(ROW).await.len(), BATCH);
        assert_eq!(fx.cursor(ROW).await, (None, None));
    }

    /// The archive can come after the tick's last write, before it moves the
    /// cursor. A first import starts from no cursor, which is also what the
    /// archive leaves, so only the archive itself can keep the cursor away.
    #[tokio::test]
    async fn a_row_archived_after_the_ticks_last_write_gets_no_cursor() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        fx.linked(ROW, &lines).await;
        sqlx::query(
            "CREATE TRIGGER deleted_meanwhile AFTER INSERT ON messages \
             WHEN NEW.upstream_uuid = 'B' BEGIN \
             UPDATE sessions SET archived_at = '2026-11-27T12:00:00+00:00', archived_by = 'user', \
             transcript_offset = NULL, transcript_leaf = NULL WHERE id = NEW.session_id; \
             DELETE FROM messages WHERE session_id = NEW.session_id; END",
        )
        .execute(&fx.pool)
        .await
        .expect("create the trigger");

        import_listed(&fx.pool, &fx.sm, ROW)
            .await
            .expect("the tick reads the row");

        assert_eq!(fx.imported(ROW).await, Vec::<String>::new());
        assert_eq!(fx.cursor(ROW).await, (None, None));
    }

    #[tokio::test]
    async fn row_without_cursor_imports_only_entries_newer_than_its_newest_message() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "09:00"), assistant("B", Some("A"), "10:30")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.own_message("earlier", ROW, "2026-11-27T08:00:00.250+00:00")
            .await;
        fx.own_message("newest", ROW, "2026-11-27T10:00:00.250+00:00")
            .await;

        assert_eq!(fx.import(ROW).await, 1);

        assert_eq!(fx.imported(ROW).await, ["B"]);
        assert_eq!(
            fx.cursor(ROW).await,
            (Some(len(&transcript)), Some("B".to_string()))
        );
    }

    /// A dispatched task, or a prompt from the composer, is stored before
    /// its turn starts. Nothing in the transcript is its yet, so it says
    /// nothing about which entries are Fleetify's.
    #[tokio::test]
    async fn a_prompt_stored_ahead_of_its_turn_does_not_hide_the_terminals_entries() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.own_message("task", ROW, "2026-11-27T10:05:00+00:00")
            .await;

        assert_eq!(fx.import(ROW).await, 2);

        assert_eq!(fx.imported(ROW).await, ["A", "B"]);
        assert_eq!(fx.own(ROW).await, ["task"]);
        assert_eq!(
            fx.cursor(ROW).await,
            (Some(len(&transcript)), Some("B".to_string()))
        );
    }

    #[tokio::test]
    async fn a_prompt_stored_ahead_of_its_turn_does_not_hide_what_a_rewind_added() {
        let fx = Fixture::new().await;
        let lines = [
            user("A", None, "10:00"),
            assistant("B", Some("A"), "10:01"),
            user("C", Some("B"), "10:02"),
        ];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;

        // The user goes back to A in the terminal. Before the mirror reads
        // that, a task for the row is stored.
        append(&transcript, &[user("D", Some("A"), "10:03")]);
        fx.own_message("task", ROW, "2026-11-27T10:05:00+00:00")
            .await;
        assert_eq!(fx.import(ROW).await, 1);

        assert_eq!(fx.imported(ROW).await, ["A", "D"]);
        assert_eq!(fx.own(ROW).await, ["task"]);
    }

    /// Fleetify stamps a reply when its stream ends, which is after the CLI
    /// wrote it down. So a reply that is newer than everything in the
    /// transcript is still the mark of a turn the transcript holds: here the
    /// last one, E and F.
    #[tokio::test]
    async fn a_reply_stored_after_the_transcripts_last_entry_still_marks_fleetifys_turn() {
        let fx = Fixture::new().await;
        let lines = [
            user("A", None, "10:00"),
            assistant("B", Some("A"), "10:01"),
            user("E", Some("B"), "10:05"),
            assistant("F", Some("E"), "10:06"),
        ];
        fx.linked(ROW, &lines).await;
        fx.own_message("prompt", ROW, "2026-11-27T10:04:59.900+00:00")
            .await;
        fx.own_reply("reply", ROW, "2026-11-27T10:06:30+00:00")
            .await;

        assert_eq!(fx.import(ROW).await, 0);

        assert!(fx.imported(ROW).await.is_empty());
        assert_eq!(fx.own(ROW).await, ["prompt", "reply"]);
    }

    #[tokio::test]
    async fn newer_is_a_matter_of_the_instant_not_of_its_spelling() {
        let fx = Fixture::new().await;
        // The CLI writes `Z` and milliseconds, Fleetify `+00:00`. As text,
        // A's timestamp sorts after the stored one. It is the same instant.
        let lines = [
            stamped(&user("A", None, "10:00"), "2026-11-27T10:00:00.000Z"),
            stamped(
                &assistant("B", Some("A"), "10:00"),
                "2026-11-27T10:00:00.001Z",
            ),
        ];
        fx.linked(ROW, &lines).await;
        fx.own_message("mine", ROW, "2026-11-27T10:00:00+00:00")
            .await;

        assert_eq!(fx.import(ROW).await, 1);

        assert_eq!(fx.imported(ROW).await, ["B"]);
    }

    #[tokio::test]
    async fn an_import_cut_short_keeps_its_full_batches_and_resumes() {
        let fx = Fixture::new().await;
        // One entry more than a batch, and the database refuses that one.
        fx.linked(ROW, &chain(BATCH + 1)).await;
        let last = format!("u{BATCH}");
        sqlx::query(&format!(
            "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.upstream_uuid = '{last}' \
             BEGIN SELECT RAISE(ABORT, 'refused'); END"
        ))
        .execute(&fx.pool)
        .await
        .expect("create the trigger");

        assert!(import_session(&fx.pool, &fx.sm, ROW).await.is_err());

        // The full batch before it was committed on its own, and the row
        // still has no cursor.
        assert_eq!(fx.imported(ROW).await.len(), BATCH);
        assert_eq!(fx.cursor(ROW).await, (None, None));

        // The next import adds what is missing, though every entry is of the
        // same millisecond as the newest one stored.
        sqlx::query("DROP TRIGGER refuse")
            .execute(&fx.pool)
            .await
            .expect("drop the trigger");
        assert_eq!(fx.import(ROW).await, 1);
        let imported = fx.imported(ROW).await;
        assert_eq!(imported.len(), BATCH + 1);
        assert_eq!(imported.last(), Some(&last));
    }

    /// Bf2: the transaction of a batch can be given up on while it begins,
    /// its future dropped, and leaves none open behind it. One left open
    /// would hold the database's write lock on a connection the pool hands
    /// out again, and every write after it would wait for it in vain. Given
    /// up on after each of its first polls in turn, on a pool of one
    /// connection.
    #[tokio::test]
    async fn a_batch_given_up_on_while_it_begins_leaves_no_transaction_open() {
        use std::future::Future;
        let pool = crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db");
        for polls in 1..=8 {
            let mut begin = Box::pin(begin_immediate(&pool));
            for _ in 0..polls {
                let polled =
                    std::future::poll_fn(|cx| std::task::Poll::Ready(begin.as_mut().poll(cx)))
                        .await;
                if polled.is_ready() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            drop(begin);

            let again = pool.begin_with("BEGIN IMMEDIATE").await;

            assert!(again.is_ok(), "given up on after {polls} polls: {again:?}");
        }
    }

    #[tokio::test]
    async fn missing_transcript_imports_nothing_and_keeps_row() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;
        assert_eq!(fx.imported(ROW).await, ["A", "B"]);
        let before = fx.row(ROW).await;
        let mut events = fx.sm.subscribe_session(ROW);

        std::fs::remove_file(&transcript).expect("delete the transcript");

        assert_eq!(fx.import(ROW).await, 0);
        assert_eq!(fx.imported(ROW).await, ["A", "B"]);
        assert_eq!(fx.row(ROW).await, before);
        assert!(events.try_recv().is_err());

        // The same for a row that was never imported.
        let never = fx.linked("row-2", &lines).await;
        std::fs::remove_file(&never).expect("delete the transcript");
        assert_eq!(fx.import("row-2").await, 0);
        assert_eq!(fx.cursor("row-2").await, (None, None));
    }

    #[tokio::test]
    async fn advance_to_end_skips_a_row_whose_transcript_is_missing() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;
        let before = fx.row(ROW).await;

        std::fs::remove_file(&transcript).expect("delete the transcript");
        advance_to_end(&fx.pool, ROW)
            .await
            .expect("nothing to do is no error");

        assert_eq!(fx.row(ROW).await, before);
    }

    /// A folder where the transcript should be: it is there, and can't be
    /// read.
    fn unreadable(transcript: &Path) {
        std::fs::remove_file(transcript).expect("delete the transcript");
        std::fs::create_dir(transcript).expect("make a folder in its place");
    }

    /// A transcript that is there and can't be read is not a missing one.
    /// Reading it fails, so whoever asked logs why, and the row is left as
    /// it is.
    #[tokio::test]
    async fn a_transcript_that_cant_be_read_is_an_error() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        fx.import(ROW).await;
        let before = fx.row(ROW).await;
        unreadable(&transcript);

        assert!(import_session(&fx.pool, &fx.sm, ROW).await.is_err());
        assert!(advance_to_end(&fx.pool, ROW).await.is_err());

        assert_eq!(fx.imported(ROW).await, ["A", "B"]);
        assert_eq!(fx.row(ROW).await, before);

        // The same for a row that was never imported.
        let never = fx.linked("row-2", &lines).await;
        unreadable(&never);
        assert!(import_session(&fx.pool, &fx.sm, "row-2").await.is_err());
        assert_eq!(fx.cursor("row-2").await, (None, None));
    }

    #[tokio::test]
    async fn a_row_linked_to_no_transcript_is_left_alone() {
        let fx = Fixture::new().await;
        fx.unlinked(ROW).await;
        let before = fx.row(ROW).await;

        assert_eq!(fx.import(ROW).await, 0);
        advance_to_end(&fx.pool, ROW)
            .await
            .expect("nothing to do is no error");

        assert_eq!(fx.row(ROW).await, before);

        // Nor is a row that doesn't exist an error.
        assert_eq!(fx.import("no-such-row").await, 0);
        advance_to_end(&fx.pool, "no-such-row")
            .await
            .expect("nothing to do is no error");
    }

    #[tokio::test]
    async fn first_import_of_large_transcript_completes_in_batches() {
        const LINES: usize = 20_000;
        let fx = Fixture::new().await;
        fx.linked(ROW, &chain(LINES)).await;

        let started = std::time::Instant::now();
        let imported = fx.import(ROW).await;
        let took = started.elapsed();

        assert_eq!(imported, LINES);
        let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE session_id = ?")
            .bind(ROW)
            .fetch_one(&fx.pool)
            .await
            .expect("count the messages");
        assert_eq!(stored, LINES as i64);
        assert!(took < std::time::Duration::from_secs(60), "took {took:?}");
    }

    #[tokio::test]
    async fn closed_session_gets_a_final_import() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        let transcript = fx.linked(ROW, &lines).await;
        let closed = now() - Duration::seconds(10);
        fx.set(
            ROW,
            &format!("external_closed_at = '{}'", closed.to_rfc3339()),
        )
        .await;

        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 2);
        assert_eq!(fx.imported(ROW).await, ["A", "B"]);

        // Half a minute after it closed is still within the final pass.
        append(&transcript, &[user("C", Some("B"), "10:02")]);
        let last = closed + Duration::seconds(30);
        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, last).await, 1);
        assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);

        // After that nothing reads it any more.
        append(&transcript, &[assistant("D", Some("C"), "10:03")]);
        let late = closed + Duration::seconds(60);
        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, late).await, 0);
        assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);
    }

    #[tokio::test]
    async fn a_tick_reads_the_rows_open_elsewhere_and_no_others() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        for id in ["terminal", "background", "archived", "closed", "never-open"] {
            fx.linked(id, &lines).await;
        }
        fx.unlinked("unlinked").await;
        fx.set("terminal", "external_where = 'terminal'").await;
        fx.set("background", "external_where = 'background'").await;
        fx.set(
            "archived",
            "external_where = 'terminal', archived_at = '2026-11-27T11:00:00+00:00'",
        )
        .await;
        fx.set("closed", "external_closed_at = '2026-11-27T11:00:00+00:00'")
            .await;
        fx.set("unlinked", "external_where = 'terminal'").await;

        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 4);

        assert_eq!(fx.imported("terminal").await, ["A", "B"]);
        assert_eq!(fx.imported("background").await, ["A", "B"]);
        for id in ["archived", "closed", "never-open", "unlinked"] {
            assert!(fx.imported(id).await.is_empty(), "{id} was read");
        }
    }

    #[tokio::test]
    async fn a_tick_leaves_a_row_alone_while_fleetify_runs_a_turn_on_it() {
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        // One row whose session closed ten seconds ago, one still open.
        let closed = (now() - Duration::seconds(10)).to_rfc3339();
        let rows = [
            ("closed", format!("external_closed_at = '{closed}'")),
            ("open", "external_where = 'terminal'".to_string()),
        ];
        let mut transcripts = Vec::new();
        for (id, held) in &rows {
            transcripts.push(fx.linked(id, &lines).await);
            fx.set(id, held).await;
        }
        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 4);

        // Fleetify runs a turn on both. Its own CLI writes the new lines,
        // and Fleetify stores that turn itself.
        for ((id, _), transcript) in rows.iter().zip(&transcripts) {
            fx.set(id, "status = 'running'").await;
            append(transcript, &[user("C", Some("B"), "10:02")]);
        }
        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 0);
        for (id, _) in &rows {
            assert_eq!(fx.imported(id).await, ["A", "B"], "{id} was read");
        }

        // The same rows once no turn runs on them.
        for (id, _) in &rows {
            fx.set(id, "status = 'idle'").await;
        }
        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 2);
        for (id, _) in &rows {
            assert_eq!(fx.imported(id).await, ["A", "B", "C"], "{id} was not read");
        }
    }

    #[tokio::test]
    async fn a_row_that_fails_does_not_stop_the_tick() {
        // Another test reads what the tick logs about a failing row.
        let _logs = crate::test_support::LogCapture::start();
        let fx = Fixture::new().await;
        let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
        for id in ["refused", "fine"] {
            fx.linked(id, &lines).await;
            fx.set(id, "external_where = 'terminal'").await;
        }
        sqlx::query(
            "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.session_id = 'refused' \
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
        )
        .execute(&fx.pool)
        .await
        .expect("create the trigger");
        assert!(import_session(&fx.pool, &fx.sm, "refused").await.is_err());

        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 2);

        assert_eq!(fx.imported("fine").await, ["A", "B"]);
        assert!(fx.imported("refused").await.is_empty());
    }

    /// A row that fails the same way on every pass is warned about once,
    /// and at debug level on the passes after that. It is warned about
    /// again when it fails another way, and when it fails after it
    /// imported: in a pass of the tick, or in the catch-up before a turn
    /// (A-r3).
    #[tokio::test]
    async fn a_row_that_keeps_failing_the_same_way_is_warned_about_once() {
        let logs = crate::test_support::LogCapture::start();
        let fx = Fixture::new().await;
        let transcript = fx.linked(ROW, &[user("A", None, "10:00")]).await;
        fx.set(ROW, "external_where = 'terminal'").await;
        // How many lines the tick logged about the row's failures so far:
        // warnings, and the lines at debug level.
        let logged = || {
            let text = logs.text();
            let count = |level: &str| {
                text.lines()
                    .filter(|line| line.contains(level) && line.contains(ROW))
                    .filter(|line| line.contains("could not mirror a transcript"))
                    .count()
            };
            (count(" WARN "), count("DEBUG "))
        };
        let refuse_its_messages = || async {
            sqlx::query(&format!(
                "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.session_id = '{ROW}' \
                 BEGIN SELECT RAISE(ABORT, 'refused'); END"
            ))
            .execute(&fx.pool)
            .await
            .expect("create the trigger");
        };
        let accept_its_messages = || async {
            sqlx::query("DROP TRIGGER refuse")
                .execute(&fx.pool)
                .await
                .expect("drop the trigger");
        };

        unreadable(&transcript);
        for _ in 0..3 {
            import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await;
        }
        assert_eq!(logged(), (1, 2), "the same failure three times");

        // The file is back, and the database refuses its messages.
        std::fs::remove_dir(&transcript).expect("remove the folder");
        std::fs::write(&transcript, user("A", None, "10:00")).expect("write the transcript");
        refuse_its_messages().await;
        for _ in 0..2 {
            import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await;
        }
        assert_eq!(logged(), (2, 3), "another failure, twice");

        // It imports, and then fails the same way again.
        accept_its_messages().await;
        assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 1);
        append(&transcript, &[assistant("B", Some("A"), "10:01")]);
        refuse_its_messages().await;
        import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await;
        assert_eq!(logged(), (3, 3), "the same failure after an import");

        // The catch-up before a turn imports it, and then it fails the same
        // way again.
        accept_its_messages().await;
        assert_eq!(fx.import(ROW).await, 1);
        append(&transcript, &[user("C", Some("B"), "10:02")]);
        refuse_its_messages().await;
        import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await;
        assert_eq!(logged(), (4, 3), "the same failure after a catch-up");
    }
}
