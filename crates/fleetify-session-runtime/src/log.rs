//! Each session's durable event log, in SQLite.
//!
//! A session's log is a run of [`Record`]s, each at a [`LogPos`], plus one
//! [`SessionMeta`] row: where the log stands and the session's state. Each
//! record's hash covers the record before it ([`chain_hash`]), so
//! [`LogStore::verify_chain`] can tell when a kept record was changed or
//! removed.
//!
//! A [`LogWriter`] is the only writer of its session's records and meta row
//! (while the runtime runs a session, its actor holds it). It
//! numbers and hashes records as they are pushed, and a flush writes them with
//! the meta row in one transaction. Records never flushed are lost with the
//! process, so the next one starts a new epoch ([`LogWriter::bump_epoch`]) and
//! a position from the old epoch is [`Tail::Gone`]. [`LogStore`] reads,
//! compacts and deletes.

use std::path::Path;
use std::str::FromStr;
#[cfg(any(test, feature = "test-util"))]
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow, SqliteSynchronous,
};
use sqlx::{Row, Sqlite, SqliteConnection, SqlitePool, Transaction};

use crate::state::SessionState;

/// A record's place in its session's log. `seq` counts up from 1 over the
/// session's life. `epoch` goes up whenever records a subscriber may have seen
/// are dropped, such as records that were never written; their seqs are then
/// reused, so a position from an older epoch can't be continued from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LogPos {
    pub epoch: u64,
    pub seq: u64,
}

/// What a record holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordKind {
    /// A piece of streamed output, such as message text or thinking.
    Chunk,
    /// Any other frame of the session, such as a tool call or a status.
    Frame,
    /// An accepted command.
    Command,
    /// A permission prompt put to the person.
    Prompt,
    /// The answer given to a prompt.
    Decision,
    /// A change of the session's state.
    State,
}

const ALL_KINDS: [RecordKind; 6] = [
    RecordKind::Chunk,
    RecordKind::Frame,
    RecordKind::Command,
    RecordKind::Prompt,
    RecordKind::Decision,
    RecordKind::State,
];

impl RecordKind {
    /// The kind's name as the log stores it: `"chunk"` for
    /// [`RecordKind::Chunk`].
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chunk => "chunk",
            Self::Frame => "frame",
            Self::Command => "command",
            Self::Prompt => "prompt",
            Self::Decision => "decision",
            Self::State => "state",
        }
    }

    /// The kind whose [`as_str`](Self::as_str) is `s`, or `None` for any other
    /// text.
    pub fn parse(s: &str) -> Option<Self> {
        ALL_KINDS.into_iter().find(|kind| kind.as_str() == s)
    }
}

/// One entry of a session's log.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub pos: LogPos,
    pub kind: RecordKind,
    pub payload: Value,
    /// When the record was made, in Unix milliseconds.
    pub at_ms: i64,
    /// [`chain_hash`] of the record before it and this record.
    pub hash: String,
}

/// A decision given to a prompt, kept by the digest of the request it answered
/// so that the same request is answered with it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Remembered {
    pub digest: String,
    pub answer: Value,
}

/// A session's meta row: where its log stands, and the session's state.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionMeta {
    /// The current epoch.
    pub epoch: u64,
    /// The seq the next record gets.
    pub next_seq: u64,
    /// Compaction deleted every record below this seq.
    pub floor_seq: u64,
    /// The hash of the last record compaction deleted, which the oldest kept
    /// record chains from; empty until compaction deletes one.
    pub floor_hash: String,
    /// The hash of the newest record; empty before the first.
    pub head_hash: String,
    /// The owner's epoch. A command naming an older one is refused.
    pub owner_epoch: u64,
    pub state: SessionState,
    /// The seq of the record that started the turn in flight, if one is.
    pub turn_start_seq: Option<u64>,
    /// Decisions to apply again when the same request comes back.
    pub remembered: Vec<Remembered>,
}

impl SessionMeta {
    /// A session the log has never seen.
    fn unseen() -> Self {
        Self {
            epoch: 1,
            next_seq: 1,
            floor_seq: 1,
            floor_hash: String::new(),
            head_hash: String::new(),
            owner_epoch: 0,
            state: SessionState::Idle,
            turn_start_seq: None,
            remembered: Vec::new(),
        }
    }
}

/// What [`LogStore::tail`] found after a position.
#[derive(Debug, Clone, PartialEq)]
pub enum Tail {
    /// The records after the position, oldest first; none when the position
    /// was the newest.
    Records(Vec<Record>),
    /// The log can't go on from the position, so the subscriber has to start
    /// again from a snapshot.
    Gone,
}

/// What [`LogStore::verify_chain`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainStatus {
    /// Every kept record's hash checks out, and the chain ends at the stored
    /// head.
    Intact { records: u64 },
    /// The first record whose hash doesn't check out or, when they all do but
    /// the chain ends short of the stored head, the head's position.
    BrokenAt(LogPos),
}

/// Why the log couldn't do what was asked.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("session log database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("session log migrations: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    /// The store refused the write without trying it.
    #[error("the session log can't be written")]
    Unavailable,
}

/// The lowercase hex SHA-256 of `prev`, `pos.epoch`, `pos.seq`, `kind` and
/// `payload_text`, joined by `\n`: a record's hash, where `prev` is the hash of
/// the record before it (empty for a session's first record).
pub fn chain_hash(prev: &str, pos: LogPos, kind: RecordKind, payload_text: &str) -> String {
    hash_parts(prev, pos, kind.as_str(), payload_text)
}

/// [`chain_hash`] over a kind's stored text, so a row whose kind was changed
/// fails verification instead of failing to decode.
fn hash_parts(prev: &str, pos: LogPos, kind: &str, payload_text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{prev}\n{}\n{}\n{kind}\n", pos.epoch, pos.seq));
    hasher.update(payload_text);
    format!("{:x}", hasher.finalize())
}

/// The log database, shared by every session. Cloning it shares the pool.
#[derive(Debug, Clone)]
pub struct LogStore {
    pool: SqlitePool,
    /// One connection to the same file whose busy timeout is zero, opened on
    /// first use, for a write that fails at once on a file another connection
    /// holds instead of waiting ([`LogWriter::bump_epoch_unless_busy`]).
    /// `None` for a log in memory, which no other connection can hold.
    no_wait: Option<SqlitePool>,
    #[cfg(any(test, feature = "test-util"))]
    writes_fail: Arc<AtomicBool>,
    #[cfg(any(test, feature = "test-util"))]
    write_attempts: Arc<AtomicU64>,
    #[cfg(any(test, feature = "test-util"))]
    reads_fail: Arc<AtomicBool>,
}

impl LogStore {
    /// Opens the log at `path`, creating the file and its folder when they
    /// don't exist, and brings its schema up to date.
    pub async fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(sqlx::Error::Io)?;
        }
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(10)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(durable(options.clone()))
            .await?;
        let no_wait = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(10))
            .connect_lazy_with(durable(options).busy_timeout(Duration::ZERO));
        Self::migrated(pool, Some(no_wait)).await
    }

    /// A log that lives in memory, for as long as the store does.
    pub async fn open_in_memory() -> Result<Self, StoreError> {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")?;
        let pool = SqlitePoolOptions::new()
            // Connections sharing an in-memory database lock each other out
            // table by table, which the busy timeout doesn't wait out.
            .max_connections(1)
            // The database goes when its last connection closes, so the pool
            // never closes this one for being idle or old.
            .idle_timeout(None)
            .max_lifetime(None)
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(durable(options))
            .await?;
        Self::migrated(pool, None).await
    }

    async fn migrated(pool: SqlitePool, no_wait: Option<SqlitePool>) -> Result<Self, StoreError> {
        if let Err(error) = sqlx::migrate!("./migrations").run(&pool).await {
            // Closed before the error returns, so the file is let go of: its
            // owner may move it aside and open a fresh one at the same path.
            pool.close().await;
            if let Some(no_wait) = no_wait {
                no_wait.close().await;
            }
            return Err(error.into());
        }
        Ok(Self {
            pool,
            no_wait,
            #[cfg(any(test, feature = "test-util"))]
            writes_fail: Arc::new(AtomicBool::new(false)),
            #[cfg(any(test, feature = "test-util"))]
            write_attempts: Arc::new(AtomicU64::new(0)),
            #[cfg(any(test, feature = "test-util"))]
            reads_fail: Arc::new(AtomicBool::new(false)),
        })
    }

    /// The session's meta row, or `None` for a session the log has never seen.
    pub async fn meta(&self, session_id: &str) -> Result<Option<SessionMeta>, StoreError> {
        self.begin_read()?;
        let mut conn = self.pool.acquire().await?;
        read_meta(&mut conn, session_id).await
    }

    /// The current epoch's records after `after`, oldest first, or
    /// [`Tail::Gone`] when the log can't go on from it: the session is unknown,
    /// `after` is from another epoch, compaction deleted records after it
    /// (`after.seq + 1 < floor_seq`), or the log never reached it
    /// (`after.seq >= next_seq`).
    pub async fn tail(&self, session_id: &str, after: LogPos) -> Result<Tail, StoreError> {
        self.begin_read()?;
        // One transaction, so the checks and the records see the same log.
        let mut tx = self.pool.begin().await?;
        let Some(meta) = read_meta(&mut tx, session_id).await? else {
            return Ok(Tail::Gone);
        };
        if after.epoch != meta.epoch
            || after.seq.saturating_add(1) < meta.floor_seq
            || after.seq >= meta.next_seq
        {
            return Ok(Tail::Gone);
        }
        let rows = sqlx::query(
            "SELECT epoch, seq, kind, payload, at_ms, hash FROM records \
             WHERE session_id = ? AND epoch = ? AND seq > ? ORDER BY seq",
        )
        .bind(session_id)
        .bind(sql_int(after.epoch))
        .bind(sql_int(after.seq))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.iter()
            .map(record_from_row)
            .collect::<Result<_, _>>()
            .map(Tail::Records)
    }

    /// The current epoch's records from `from_seq` on, oldest first.
    pub async fn range(&self, session_id: &str, from_seq: u64) -> Result<Vec<Record>, StoreError> {
        self.begin_read()?;
        let rows = sqlx::query(
            "SELECT r.epoch, r.seq, r.kind, r.payload, r.at_ms, r.hash FROM records r \
             JOIN session_meta m ON m.session_id = r.session_id AND m.epoch = r.epoch \
             WHERE r.session_id = ? AND r.seq >= ? ORDER BY r.seq",
        )
        .bind(session_id)
        .bind(sql_int(from_seq))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(record_from_row).collect()
    }

    /// Deletes every record of an older epoch and every current record below
    /// `keep_from_seq`, and returns how many it deleted. `floor_seq` rises to
    /// `keep_from_seq`, but never falls and never passes `next_seq`, and
    /// `floor_hash` becomes the hash of the last record deleted.
    pub async fn compact(&self, session_id: &str, keep_from_seq: u64) -> Result<u64, StoreError> {
        let mut tx = self.write_tx().await?;
        let Some(meta) = read_meta(&mut tx, session_id).await? else {
            return Ok(0);
        };
        let (epoch, keep) = (sql_int(meta.epoch), sql_int(keep_from_seq));
        // The chain runs in (epoch, seq) order, older epochs first.
        let last_hash: Option<String> = sqlx::query_scalar(
            "SELECT hash FROM records \
             WHERE session_id = ?1 AND (epoch < ?2 OR (epoch = ?2 AND seq < ?3)) \
             ORDER BY epoch DESC, seq DESC LIMIT 1",
        )
        .bind(session_id)
        .bind(epoch)
        .bind(keep)
        .fetch_optional(&mut *tx)
        .await?;
        let deleted = sqlx::query(
            "DELETE FROM records \
             WHERE session_id = ?1 AND (epoch < ?2 OR (epoch = ?2 AND seq < ?3))",
        )
        .bind(session_id)
        .bind(epoch)
        .bind(keep)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let floor_seq = keep_from_seq.min(meta.next_seq).max(meta.floor_seq);
        let floor_hash = last_hash.unwrap_or(meta.floor_hash);
        sqlx::query("UPDATE session_meta SET floor_seq = ?, floor_hash = ? WHERE session_id = ?")
            .bind(sql_int(floor_seq))
            .bind(floor_hash)
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(deleted)
    }

    /// Recomputes every kept record's hash, from the floor up, and checks that
    /// the chain ends at the stored head. A session the log has never seen is
    /// intact, with no records.
    pub async fn verify_chain(&self, session_id: &str) -> Result<ChainStatus, StoreError> {
        self.begin_read()?;
        let mut tx = self.pool.begin().await?;
        let Some(meta) = read_meta(&mut tx, session_id).await? else {
            return Ok(ChainStatus::Intact { records: 0 });
        };
        let rows = sqlx::query(
            "SELECT epoch, seq, kind, payload, hash FROM records \
             WHERE session_id = ? ORDER BY epoch, seq",
        )
        .bind(session_id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        let mut prev = meta.floor_hash;
        for row in &rows {
            let pos = LogPos {
                epoch: row.try_get("epoch")?,
                seq: row.try_get("seq")?,
            };
            let hash: String = row.try_get("hash")?;
            if hash_parts(&prev, pos, row.try_get("kind")?, row.try_get("payload")?) != hash {
                return Ok(ChainStatus::BrokenAt(pos));
            }
            prev = hash;
        }
        if prev != meta.head_hash {
            return Ok(ChainStatus::BrokenAt(LogPos {
                epoch: meta.epoch,
                seq: meta.next_seq.saturating_sub(1),
            }));
        }
        Ok(ChainStatus::Intact {
            records: rows.len() as u64,
        })
    }

    /// The sessions whose stored state has a turn in flight
    /// ([`SessionState::has_live_turn`]), sorted. A row it can't read, such
    /// as one with a state this version doesn't know, is left out with a
    /// warning, so it never hides the others.
    pub async fn live_sessions(&self) -> Result<Vec<String>, StoreError> {
        self.begin_read()?;
        let rows = sqlx::query("SELECT session_id, state FROM session_meta ORDER BY session_id")
            .fetch_all(&self.pool)
            .await?;
        let mut live = Vec::new();
        for row in &rows {
            let read = row.try_get::<&str, _>("state").map_err(StoreError::from);
            match read.and_then(parse_state) {
                Ok(state) if state.has_live_turn() => live.push(row.try_get("session_id")?),
                Ok(_) => {}
                Err(error) => {
                    let session_id = row.try_get::<&str, _>("session_id").unwrap_or("?");
                    tracing::warn!(
                        %session_id, %error,
                        "a session's state couldn't be read; it is left out of the reconcile"
                    );
                }
            }
        }
        Ok(live)
    }

    /// Where the session's log recorded the command `command_id`, from its
    /// dedup row, or `None` when there is no row: the command was never
    /// recorded, or its row was purged ([`purge_commands`](Self::purge_commands))
    /// or deleted with its session.
    pub async fn command_pos(
        &self,
        session_id: &str,
        command_id: &str,
    ) -> Result<Option<LogPos>, StoreError> {
        self.begin_read()?;
        let Some(row) =
            sqlx::query("SELECT epoch, seq FROM commands WHERE session_id = ? AND command_id = ?")
                .bind(session_id)
                .bind(command_id)
                .fetch_optional(&self.pool)
                .await?
        else {
            return Ok(None);
        };
        Ok(Some(LogPos {
            epoch: row.try_get("epoch")?,
            seq: row.try_get("seq")?,
        }))
    }

    /// Deletes every session's dedup rows whose command expired before
    /// `now_ms` (`expires_at_ms < now_ms`), and returns how many it deleted.
    /// Such a command can't arrive any more: a retry of it is refused as
    /// expired ([`admit`](crate::command::admit)), so it still never runs
    /// twice.
    pub async fn purge_commands(&self, now_ms: i64) -> Result<u64, StoreError> {
        let mut tx = self.write_tx().await?;
        let deleted = sqlx::query("DELETE FROM commands WHERE expires_at_ms < ?")
            .bind(now_ms)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        Ok(deleted)
    }

    /// Deletes the session's records, its command dedup rows and its meta row.
    pub async fn delete_session(&self, session_id: &str) -> Result<(), StoreError> {
        let mut tx = self.write_tx().await?;
        for sql in [
            "DELETE FROM records WHERE session_id = ?",
            "DELETE FROM commands WHERE session_id = ?",
            "DELETE FROM session_meta WHERE session_id = ?",
        ] {
            sqlx::query(sql).bind(session_id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Begins a write, taking SQLite's write lock at once (`BEGIN IMMEDIATE`):
    /// a transaction that reads before it writes would otherwise fail, busy
    /// timeout or not, when another write commits in between.
    async fn write_tx(&self) -> Result<Transaction<'static, Sqlite>, StoreError> {
        self.begin_write()?;
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }

    /// Begins a write as [`write_tx`](Self::write_tx) does, except that when
    /// another connection holds the file's write lock it fails at once
    /// instead of waiting out the busy timeout.
    async fn write_tx_unless_busy(&self) -> Result<Transaction<'static, Sqlite>, StoreError> {
        self.begin_write()?;
        let pool = self.no_wait.as_ref().unwrap_or(&self.pool);
        Ok(pool.begin_with("BEGIN IMMEDIATE").await?)
    }

    /// While reads are set to fail, fails a read before it touches the
    /// database, as an unreadable disk would.
    fn begin_read(&self) -> Result<(), StoreError> {
        #[cfg(any(test, feature = "test-util"))]
        if self.reads_fail.load(Ordering::Relaxed) {
            let error = std::io::Error::other("the session log can't be read");
            return Err(StoreError::Db(sqlx::Error::Io(error)));
        }
        Ok(())
    }

    /// Counts a write begun and, while writes are set to fail, refuses it
    /// before it touches the database.
    fn begin_write(&self) -> Result<(), StoreError> {
        #[cfg(any(test, feature = "test-util"))]
        {
            self.write_attempts.fetch_add(1, Ordering::Relaxed);
            if self.writes_fail.load(Ordering::Relaxed) {
                return Err(StoreError::Unavailable);
            }
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "test-util"))]
impl LogStore {
    /// The pool, for tests that look at the tables or change them.
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    /// While `on`, every write fails with [`StoreError::Unavailable`], as on a
    /// full or locked disk.
    pub fn fail_writes(&self, on: bool) {
        self.writes_fail.store(on, Ordering::Relaxed);
    }

    /// How many writes this store (and its clones) has begun or refused.
    pub fn write_attempts(&self) -> u64 {
        self.write_attempts.load(Ordering::Relaxed)
    }

    /// While `on`, every read ([`meta`](Self::meta), [`tail`](Self::tail),
    /// [`range`](Self::range), [`verify_chain`](Self::verify_chain),
    /// [`live_sessions`](Self::live_sessions),
    /// [`command_pos`](Self::command_pos)) fails, as on a disk that can't be
    /// read. Writes go on.
    pub fn fail_reads(&self, on: bool) {
        self.reads_fail.store(on, Ordering::Relaxed);
    }
}

/// The backend's settings (`fleetify-backend/src/db.rs`): WAL with
/// `synchronous = NORMAL` can lose the last commit on power loss but never
/// corrupts, and the busy timeout waits for another writer instead of failing.
fn durable(options: SqliteConnectOptions) -> SqliteConnectOptions {
    options
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5))
}

/// SQLite's integers are `i64`. Ours are counters that never get near
/// `i64::MAX`; one that did would be clamped rather than turn negative.
fn sql_int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn undecodable(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> StoreError {
    StoreError::Db(sqlx::Error::Decode(error.into()))
}

fn parse_state(text: &str) -> Result<SessionState, StoreError> {
    SessionState::parse(text).ok_or_else(|| undecodable(format!("unknown session state {text:?}")))
}

async fn read_meta(
    conn: &mut SqliteConnection,
    session_id: &str,
) -> Result<Option<SessionMeta>, StoreError> {
    let Some(row) = sqlx::query(
        "SELECT epoch, next_seq, floor_seq, floor_hash, head_hash, owner_epoch, state, \
         turn_start_seq, remembered FROM session_meta WHERE session_id = ?",
    )
    .bind(session_id)
    .fetch_optional(conn)
    .await?
    else {
        return Ok(None);
    };
    Ok(Some(SessionMeta {
        epoch: row.try_get("epoch")?,
        next_seq: row.try_get("next_seq")?,
        floor_seq: row.try_get("floor_seq")?,
        floor_hash: row.try_get("floor_hash")?,
        head_hash: row.try_get("head_hash")?,
        owner_epoch: row.try_get("owner_epoch")?,
        state: parse_state(row.try_get("state")?)?,
        turn_start_seq: row.try_get("turn_start_seq")?,
        remembered: serde_json::from_str(row.try_get("remembered")?).map_err(undecodable)?,
    }))
}

/// Writes the meta row and returns the floor the store keeps. The floor is
/// [`LogStore::compact`]'s: a row that exists keeps its `floor_seq` and
/// `floor_hash`, so a flush never undoes a compaction.
async fn write_meta(
    conn: &mut SqliteConnection,
    session_id: &str,
    meta: &SessionMeta,
) -> Result<(u64, String), StoreError> {
    let remembered = serde_json::to_string(&meta.remembered)
        .map_err(|e| StoreError::Db(sqlx::Error::Encode(Box::new(e))))?;
    let row = sqlx::query(
        "INSERT INTO session_meta (session_id, epoch, next_seq, floor_seq, floor_hash, \
         head_hash, owner_epoch, state, turn_start_seq, remembered) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (session_id) DO UPDATE SET epoch = excluded.epoch, \
         next_seq = excluded.next_seq, head_hash = excluded.head_hash, \
         owner_epoch = excluded.owner_epoch, state = excluded.state, \
         turn_start_seq = excluded.turn_start_seq, remembered = excluded.remembered \
         RETURNING floor_seq, floor_hash",
    )
    .bind(session_id)
    .bind(sql_int(meta.epoch))
    .bind(sql_int(meta.next_seq))
    .bind(sql_int(meta.floor_seq))
    .bind(meta.floor_hash.as_str())
    .bind(meta.head_hash.as_str())
    .bind(sql_int(meta.owner_epoch))
    .bind(meta.state.as_str())
    .bind(meta.turn_start_seq.map(sql_int))
    .bind(remembered)
    .fetch_one(conn)
    .await?;
    Ok((row.try_get("floor_seq")?, row.try_get("floor_hash")?))
}

fn record_from_row(row: &SqliteRow) -> Result<Record, StoreError> {
    let kind: &str = row.try_get("kind")?;
    Ok(Record {
        pos: LogPos {
            epoch: row.try_get("epoch")?,
            seq: row.try_get("seq")?,
        },
        kind: RecordKind::parse(kind)
            .ok_or_else(|| undecodable(format!("unknown record kind {kind:?}")))?,
        payload: serde_json::from_str(row.try_get("payload")?).map_err(undecodable)?,
        at_ms: row.try_get("at_ms")?,
        hash: row.try_get("hash")?,
    })
}

/// A buffered `Command` record's dedup row.
#[derive(Debug)]
struct PendingCommand {
    command_id: String,
    expires_at_ms: i64,
    pos: LogPos,
}

/// The one writer of a session's log. It numbers and hashes each record as it
/// is pushed and buffers it; [`flush`](Self::flush) makes the buffer durable.
///
/// There is one per session, owned by that session's actor while the
/// [`Supervisor`](crate::Supervisor) runs it. A host must never load a second
/// one for a session the runtime owns: the two would number records over each
/// other and break the chain. Load one only for a session no supervisor is
/// running.
#[derive(Debug)]
pub struct LogWriter {
    store: LogStore,
    session_id: String,
    meta: SessionMeta,
    /// The records pushed since the last flush, each with its payload's text.
    records: Vec<(Record, String)>,
    commands: Vec<PendingCommand>,
    /// Whether a flush has anything to write.
    dirty: bool,
    /// Whether the meta row was changed through [`meta_mut`](Self::meta_mut)
    /// since the last flush.
    meta_dirty: bool,
    /// `next_seq` and `head_hash` as the store holds them: where the log goes
    /// on when the buffer is dropped.
    durable_next_seq: u64,
    durable_head: String,
    /// Whether the store has the session's meta row: it had one when the
    /// writer was loaded, or a write has made one since.
    stored: bool,
    /// Whether a record was numbered without being buffered
    /// ([`push_unbuffered`](Self::push_unbuffered)) since the buffer was last
    /// emptied, so the buffer has a gap and must never be written.
    gapped: bool,
}

impl LogWriter {
    /// The writer of `session_id`'s log, from where the log stands. A session
    /// never seen starts at epoch 1, seq 1 and floor 1, idle, with empty
    /// hashes.
    pub async fn load(store: LogStore, session_id: &str) -> Result<Self, StoreError> {
        let row = store.meta(session_id).await?;
        let stored = row.is_some();
        let meta = row.unwrap_or_else(SessionMeta::unseen);
        Ok(Self {
            durable_next_seq: meta.next_seq,
            durable_head: meta.head_hash.clone(),
            store,
            session_id: session_id.to_owned(),
            meta,
            records: Vec::new(),
            commands: Vec::new(),
            dirty: false,
            meta_dirty: false,
            stored,
            gapped: false,
        })
    }

    /// Gives a record the next position and its hash, and buffers it until the
    /// next flush.
    pub fn push(&mut self, kind: RecordKind, payload: Value, at_ms: i64) -> Record {
        let pos = LogPos {
            epoch: self.meta.epoch,
            seq: self.meta.next_seq,
        };
        // The hash covers the payload's text exactly as the row will store it.
        let text = payload.to_string();
        let hash = chain_hash(&self.meta.head_hash, pos, kind, &text);
        self.meta.next_seq += 1;
        self.meta.head_hash = hash.clone();
        let record = Record {
            pos,
            kind,
            payload,
            at_ms,
            hash,
        };
        self.records.push((record.clone(), text));
        self.dirty = true;
        record
    }

    /// Gives a record the next position and its hash, as [`push`](Self::push)
    /// does, without buffering it: a record that goes out live only. The
    /// buffer then has a gap, so [`flush`](Self::flush) refuses to write it
    /// until [`bump_epoch`](Self::bump_epoch) or
    /// [`discard_pending`](Self::discard_pending) drops it.
    pub(crate) fn push_unbuffered(
        &mut self,
        kind: RecordKind,
        payload: Value,
        at_ms: i64,
    ) -> Record {
        let dirty = self.dirty;
        let record = self.push(kind, payload, at_ms);
        self.records.pop();
        self.dirty = dirty;
        self.gapped = true;
        record
    }

    /// Pushes a [`RecordKind::Command`] record for `command_id`. The flush that
    /// writes it also writes the command's dedup row, so a retry finds the
    /// command recorded exactly when its record is.
    pub fn push_command(
        &mut self,
        command_id: &str,
        expires_at_ms: i64,
        payload: Value,
        at_ms: i64,
    ) -> Record {
        let record = self.push(RecordKind::Command, payload, at_ms);
        self.commands.push(PendingCommand {
            command_id: command_id.to_owned(),
            expires_at_ms,
            pos: record.pos,
        });
        record
    }

    /// Writes the buffered records, their dedup rows and the meta row in one
    /// transaction. On error nothing is written and the buffer is kept for the
    /// next flush. With nothing to write, it returns at once. A buffer with a
    /// gap, left by a record numbered without being buffered, is never
    /// written: it fails with [`StoreError::Unavailable`] until
    /// [`bump_epoch`](Self::bump_epoch) or
    /// [`discard_pending`](Self::discard_pending) drops it.
    pub async fn flush(&mut self) -> Result<(), StoreError> {
        if !self.dirty {
            return Ok(());
        }
        if self.gapped {
            return Err(StoreError::Unavailable);
        }
        let mut tx = self.store.write_tx().await?;
        for (record, text) in &self.records {
            sqlx::query(
                "INSERT INTO records (session_id, epoch, seq, kind, payload, at_ms, hash) \
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(self.session_id.as_str())
            .bind(sql_int(record.pos.epoch))
            .bind(sql_int(record.pos.seq))
            .bind(record.kind.as_str())
            .bind(text.as_str())
            .bind(record.at_ms)
            .bind(record.hash.as_str())
            .execute(&mut *tx)
            .await?;
        }
        for command in &self.commands {
            // A command recorded twice keeps its first position.
            sqlx::query(
                "INSERT INTO commands (session_id, command_id, expires_at_ms, epoch, seq) \
                 VALUES (?, ?, ?, ?, ?) ON CONFLICT (session_id, command_id) DO NOTHING",
            )
            .bind(self.session_id.as_str())
            .bind(command.command_id.as_str())
            .bind(command.expires_at_ms)
            .bind(sql_int(command.pos.epoch))
            .bind(sql_int(command.pos.seq))
            .execute(&mut *tx)
            .await?;
        }
        let floor = write_meta(&mut tx, &self.session_id, &self.meta).await?;
        tx.commit().await?;
        (self.meta.floor_seq, self.meta.floor_hash) = floor;
        self.durable_next_seq = self.meta.next_seq;
        self.durable_head = self.meta.head_hash.clone();
        self.records.clear();
        self.commands.clear();
        self.dirty = false;
        self.meta_dirty = false;
        self.stored = true;
        Ok(())
    }

    /// Drops the buffered records and their dedup rows without writing them,
    /// and rewinds `next_seq` and `head_hash` to where the store has them, so
    /// the next record takes the first dropped one's seq. It does no I/O.
    ///
    /// For a command whose record couldn't be made durable: it is refused, so
    /// nothing of it may reach the log later. A change made through
    /// [`meta_mut`](Self::meta_mut) stays, and the next flush still writes it.
    pub fn discard_pending(&mut self) {
        self.records.clear();
        self.commands.clear();
        self.meta.next_seq = self.durable_next_seq;
        self.meta.head_hash = self.durable_head.clone();
        self.dirty = self.meta_dirty;
        self.gapped = false;
    }

    /// Whether a flush has anything to write: buffered records, or a meta row
    /// changed through [`meta_mut`](Self::meta_mut).
    pub fn has_pending(&self) -> bool {
        self.dirty
    }

    /// The records pushed since the last flush, oldest first: the run that
    /// follows the newest durable record, without a gap unless a record was
    /// pushed unbuffered ([`push_unbuffered`](Self::push_unbuffered)). Empty
    /// once a flush has written them.
    pub(crate) fn pending(&self) -> impl ExactSizeIterator<Item = &Record> + '_ {
        self.records.iter().map(|(record, _)| record)
    }

    /// The session's meta as this writer has it, buffered records included.
    pub fn meta(&self) -> &SessionMeta {
        &self.meta
    }

    /// Whether the store has the session's meta row: the log had seen the
    /// session when this writer was loaded, or a write has made the row since.
    pub(crate) fn is_stored(&self) -> bool {
        self.stored
    }

    /// The session's meta, to change its state, its turn, its owner epoch or
    /// its remembered decisions; the next flush writes them. Positions and
    /// hashes are the writer's to keep, and the floor is compaction's.
    pub fn meta_mut(&mut self) -> &mut SessionMeta {
        self.dirty = true;
        self.meta_dirty = true;
        &mut self.meta
    }

    /// Starts a new epoch: drops the buffer, adds one to `epoch`, and sets
    /// `next_seq` to one past the last durable record, so the dropped records'
    /// seqs are used again in the new epoch. The meta row is written at once;
    /// on error nothing changes.
    pub async fn bump_epoch(&mut self) -> Result<(), StoreError> {
        let tx = self.store.write_tx().await?;
        self.bump_epoch_in(tx).await
    }

    /// Starts a new epoch as [`bump_epoch`](Self::bump_epoch) does, except
    /// that when another connection holds the log file's write lock it fails
    /// at once instead of waiting out the busy timeout: for a recovery, which
    /// is tried again later anyway.
    pub(crate) async fn bump_epoch_unless_busy(&mut self) -> Result<(), StoreError> {
        let tx = self.store.write_tx_unless_busy().await?;
        self.bump_epoch_in(tx).await
    }

    async fn bump_epoch_in(
        &mut self,
        mut tx: Transaction<'static, Sqlite>,
    ) -> Result<(), StoreError> {
        let mut next = self.meta.clone();
        next.epoch += 1;
        next.next_seq = self.durable_next_seq;
        next.head_hash = self.durable_head.clone();
        (next.floor_seq, next.floor_hash) = write_meta(&mut tx, &self.session_id, &next).await?;
        tx.commit().await?;
        self.meta = next;
        self.records.clear();
        self.commands.clear();
        self.dirty = false;
        self.meta_dirty = false;
        self.stored = true;
        self.gapped = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn writer(store: &LogStore, sid: &str) -> LogWriter {
        LogWriter::load(store.clone(), sid).await.unwrap()
    }
    fn at(epoch: u64, seq: u64) -> LogPos {
        LogPos { epoch, seq }
    }

    #[tokio::test]
    async fn positions_start_at_epoch_one_seq_one_and_survive_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("fleet-runtime.db");
        let store = LogStore::open(&path).await.unwrap();
        let mut w = writer(&store, "s1").await;
        let a = w.push(
            RecordKind::Frame,
            json!({"type":"status","status":"running"}),
            10,
        );
        let b = w.push(
            RecordKind::Chunk,
            json!({"type":"thinking","text":"hm"}),
            11,
        );
        assert_eq!((a.pos, b.pos), (at(1, 1), at(1, 2)));
        w.flush().await.unwrap();
        drop((w, store));

        let store = LogStore::open(&path).await.unwrap();
        let Tail::Records(tail) = store.tail("s1", at(1, 1)).await.unwrap() else {
            panic!("gone")
        };
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].payload["text"], "hm");
        assert_eq!(writer(&store, "s1").await.meta().next_seq, 3);
    }

    #[tokio::test]
    async fn records_never_flushed_are_lost_and_the_next_epoch_reuses_their_seqs() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        w.push(RecordKind::Frame, json!({"n":1}), 1);
        w.flush().await.unwrap();
        w.push(RecordKind::Chunk, json!({"n":2}), 2); // the process dies before the flush
        drop(w);

        let mut w = writer(&store, "s1").await;
        w.bump_epoch().await.unwrap();
        assert_eq!(w.push(RecordKind::Frame, json!({"n":3}), 3).pos, at(2, 2));
        w.flush().await.unwrap();
        assert!(matches!(
            store.tail("s1", at(1, 2)).await.unwrap(),
            Tail::Gone
        ));
        assert!(matches!(
            store.tail("s1", at(1, 1)).await.unwrap(),
            Tail::Gone
        ));
    }

    #[tokio::test]
    async fn a_position_the_log_cannot_continue_from_is_gone() {
        let store = LogStore::open_in_memory().await.unwrap();
        assert!(matches!(
            store.tail("never-seen", at(1, 0)).await.unwrap(),
            Tail::Gone
        ));
        let mut w = writer(&store, "s1").await;
        for n in 0..5 {
            w.push(RecordKind::Frame, json!({"n":n}), n);
        }
        w.flush().await.unwrap();
        assert!(
            matches!(store.tail("s1", at(1, 9)).await.unwrap(), Tail::Gone),
            "a seq from the future"
        );
        assert_eq!(store.compact("s1", 4).await.unwrap(), 3);
        assert!(
            matches!(store.tail("s1", at(1, 1)).await.unwrap(), Tail::Gone),
            "below the floor"
        );
        let Tail::Records(kept) = store.tail("s1", at(1, 3)).await.unwrap() else {
            panic!("gone")
        };
        assert_eq!(kept.iter().map(|r| r.pos.seq).collect::<Vec<_>>(), [4, 5]);
    }

    #[tokio::test]
    async fn the_chain_verifies_across_compaction_and_breaks_on_a_changed_payload() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        for n in 0..5 {
            w.push(RecordKind::Frame, json!({"n":n}), n);
        }
        w.flush().await.unwrap();
        assert!(matches!(
            store.verify_chain("s1").await.unwrap(),
            ChainStatus::Intact { records: 5 }
        ));
        store.compact("s1", 3).await.unwrap();
        assert!(matches!(
            store.verify_chain("s1").await.unwrap(),
            ChainStatus::Intact { records: 3 }
        ));
        sqlx::query(
            "UPDATE records SET payload = '{\"n\":99}' WHERE session_id = 's1' AND seq = 4",
        )
        .execute(store.pool())
        .await
        .unwrap();
        assert!(
            matches!(store.verify_chain("s1").await.unwrap(), ChainStatus::BrokenAt(p) if p == at(1, 4))
        );
    }

    #[tokio::test]
    async fn a_failed_flush_keeps_the_records_for_the_next_one() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        w.push(RecordKind::Frame, json!({"n":1}), 1);
        store.fail_writes(true);
        assert!(matches!(w.flush().await, Err(StoreError::Unavailable)));
        assert!(w.has_pending());
        assert_eq!(w.pending().map(|r| r.pos).collect::<Vec<_>>(), [at(1, 1)]);
        store.fail_writes(false);
        w.flush().await.unwrap();
        assert_eq!(w.pending().len(), 0);
        assert!(
            matches!(store.tail("s1", at(1, 0)).await.unwrap(), Tail::Records(r) if r.len() == 1)
        );
    }

    #[tokio::test]
    async fn deleting_a_session_removes_its_records_and_its_state() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        w.meta_mut().state = SessionState::Running;
        w.push(RecordKind::Frame, json!({"n":1}), 1);
        w.flush().await.unwrap();
        assert_eq!(store.live_sessions().await.unwrap(), ["s1"]);
        store.delete_session("s1").await.unwrap();
        assert!(store.meta("s1").await.unwrap().is_none());
        assert!(store.live_sessions().await.unwrap().is_empty());
    }

    #[test]
    fn the_hash_covers_prev_epoch_seq_kind_and_payload_joined_by_newlines() {
        // printf 'abc\n2\n7\ndecision\n{"n":1}' | sha256sum
        assert_eq!(
            chain_hash("abc", at(2, 7), RecordKind::Decision, r#"{"n":1}"#),
            "2164be6b5b302eed753dd38b64c368948c6a59dce0e7b1e3cac9a6a4a3aa5267"
        );
    }

    #[tokio::test]
    async fn a_flush_after_a_compaction_keeps_its_floor_and_the_floor_never_drops() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        let recs: Vec<Record> = (0..5)
            .map(|n| w.push(RecordKind::Frame, json!({"n":n}), n))
            .collect();
        w.flush().await.unwrap();
        store.compact("s1", 4).await.unwrap();
        w.push(RecordKind::Frame, json!({"n":5}), 5);
        w.flush().await.unwrap();
        assert_eq!(store.compact("s1", 2).await.unwrap(), 0);
        let meta = store.meta("s1").await.unwrap().unwrap();
        assert_eq!(
            (meta.floor_seq, meta.floor_hash.as_str()),
            (4, recs[2].hash.as_str())
        );
        assert_eq!(w.meta().floor_seq, 4);
        assert!(matches!(
            store.tail("s1", at(1, 2)).await.unwrap(),
            Tail::Gone
        ));
        assert!(matches!(
            store.verify_chain("s1").await.unwrap(),
            ChainStatus::Intact { records: 3 }
        ));
    }

    #[tokio::test]
    async fn a_new_epoch_is_stored_at_once_and_its_chain_goes_on_from_the_last_durable_record() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        for n in 0..3 {
            w.push(RecordKind::Frame, json!({"n":n}), n);
        }
        w.flush().await.unwrap();
        w.push(RecordKind::Chunk, json!({"n":3}), 3); // dropped by the bump
        w.bump_epoch().await.unwrap();
        assert!(!w.has_pending());
        let meta = store.meta("s1").await.unwrap().unwrap();
        assert_eq!((meta.epoch, meta.next_seq), (2, 4));
        assert_eq!(w.push(RecordKind::Frame, json!({"n":4}), 4).pos, at(2, 4));
        w.flush().await.unwrap();
        assert!(matches!(
            store.verify_chain("s1").await.unwrap(),
            ChainStatus::Intact { records: 4 }
        ));
        assert_eq!(
            store.compact("s1", 4).await.unwrap(),
            3,
            "every record of the old epoch"
        );
        assert!(matches!(
            store.verify_chain("s1").await.unwrap(),
            ChainStatus::Intact { records: 1 }
        ));
    }

    #[tokio::test]
    async fn a_missing_newest_record_breaks_the_chain() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        for n in 0..3 {
            w.push(RecordKind::Frame, json!({"n":n}), n);
        }
        w.flush().await.unwrap();
        sqlx::query("DELETE FROM records WHERE session_id = 's1' AND seq = 3")
            .execute(store.pool())
            .await
            .unwrap();
        assert!(
            matches!(store.verify_chain("s1").await.unwrap(), ChainStatus::BrokenAt(p) if p == at(1, 3))
        );
    }

    #[tokio::test]
    async fn discarding_drops_the_buffer_and_the_log_goes_on_from_the_last_durable_record() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        w.push(RecordKind::Frame, json!({"n":1}), 1);
        w.flush().await.unwrap();
        store.fail_writes(true);
        w.push_command("c1", 5_000, json!({"command_id":"c1"}), 2);
        assert!(w.flush().await.is_err());
        w.discard_pending();
        assert!(!w.has_pending(), "nothing is left for a later flush");
        assert_eq!(
            w.meta().next_seq,
            2,
            "the dropped record's seq is used again"
        );
        store.fail_writes(false);
        w.flush().await.unwrap();
        assert!(store.command_pos("s1", "c1").await.unwrap().is_none());
        let next = w.push(RecordKind::Frame, json!({"n":2}), 3);
        w.flush().await.unwrap();
        assert_eq!(next.pos, at(1, 2));
        assert!(matches!(
            store.verify_chain("s1").await.unwrap(),
            ChainStatus::Intact { records: 2 }
        ));
    }

    #[tokio::test]
    async fn a_buffer_with_a_gap_is_never_written_and_a_new_epoch_drops_it() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        w.push(RecordKind::Frame, json!({"n":1}), 1);
        w.flush().await.unwrap();
        w.push(RecordKind::Frame, json!({"n":2}), 2);
        let live_only = w.push_unbuffered(RecordKind::Frame, json!({"n":3}), 3);
        w.push(RecordKind::Frame, json!({"n":4}), 4);
        assert_eq!(live_only.pos, at(1, 3), "it takes its place in the run");
        assert_eq!(w.pending().map(|r| r.pos.seq).collect::<Vec<_>>(), [2, 4]);
        assert!(matches!(w.flush().await, Err(StoreError::Unavailable)));
        assert_eq!(store.meta("s1").await.unwrap().unwrap().next_seq, 2);
        w.bump_epoch().await.unwrap();
        assert_eq!(w.push(RecordKind::Frame, json!({"n":5}), 5).pos, at(2, 2));
        w.flush().await.unwrap();
        assert!(matches!(
            store.verify_chain("s1").await.unwrap(),
            ChainStatus::Intact { records: 2 }
        ));
    }

    #[tokio::test]
    async fn discarding_keeps_a_meta_change_for_the_next_flush() {
        let store = LogStore::open_in_memory().await.unwrap();
        let mut w = writer(&store, "s1").await;
        w.meta_mut().owner_epoch = 3;
        w.push(RecordKind::Frame, json!({"n":1}), 1);
        w.discard_pending();
        assert!(w.has_pending());
        w.flush().await.unwrap();
        let meta = store.meta("s1").await.unwrap().unwrap();
        assert_eq!((meta.owner_epoch, meta.next_seq), (3, 1));
    }
}
