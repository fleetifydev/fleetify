//! [`LogStore`]: the log database, which reads, compacts and deletes, and
//! the row helpers its queries and the writer's flush share.

use std::path::Path;
use std::str::FromStr;
#[cfg(any(test, feature = "test-util"))]
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::time::Duration;

use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteRow, SqliteSynchronous,
};
use sqlx::{Row, Sqlite, SqliteConnection, SqlitePool, Transaction};

use super::types::hash_parts;
use super::types::{ChainStatus, LogPos, Record, RecordKind, SessionMeta, StoreError, Tail};
use crate::state::SessionState;
use crate::supervisor::HistoryLimits;

/// The log database, shared by every session. Cloning it shares the pool.
#[derive(Debug, Clone)]
pub struct LogStore {
    pool: SqlitePool,
    /// One connection to the same file whose busy timeout is zero, opened on
    /// first use, for a write that fails at once on a file another connection
    /// holds instead of waiting
    /// ([`LogWriter::bump_epoch_unless_busy`](super::LogWriter::bump_epoch_unless_busy)).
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

    /// Every record kept, of every epoch, oldest first: the session's history
    /// when the runtime keeps one ([`RuntimeConfig::history`]). A new epoch's
    /// seqs go on from the last record stored, so they rise across epochs
    /// too.
    ///
    /// [`RuntimeConfig::history`]: crate::RuntimeConfig::history
    pub async fn history(&self, session_id: &str) -> Result<Vec<Record>, StoreError> {
        self.begin_read()?;
        let rows = sqlx::query(
            "SELECT epoch, seq, kind, payload, at_ms, hash FROM records \
             WHERE session_id = ? ORDER BY epoch, seq",
        )
        .bind(session_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(record_from_row).collect()
    }

    /// Deletes the oldest records, of any epoch, past `limits`, but none from
    /// the seq `last_turn` on, and returns how many it deleted. The floor
    /// moves up as [`compact`](Self::compact) moves it.
    pub async fn trim_history(
        &self,
        session_id: &str,
        last_turn: u64,
        limits: HistoryLimits,
    ) -> Result<u64, StoreError> {
        let mut tx = self.write_tx().await?;
        let Some(meta) = read_meta(&mut tx, session_id).await? else {
            return Ok(0);
        };
        let sizes: Vec<(i64, i64, String)> = sqlx::query_as(
            "SELECT seq, octet_length(payload), hash FROM records \
             WHERE session_id = ? ORDER BY epoch DESC, seq DESC",
        )
        .bind(session_id)
        .fetch_all(&mut *tx)
        .await?;
        let last_turn = sql_int(last_turn);
        let (mut records, mut bytes) = (0_u64, 0_u64);
        // The newest record past the limits: it and all before it go.
        let cut = sizes.into_iter().find(|(seq, size, _)| {
            records += 1;
            bytes = bytes.saturating_add(u64::try_from(*size).unwrap_or(0));
            *seq < last_turn && (records > limits.max_records || bytes > limits.max_bytes)
        });
        let Some((cut, _, floor_hash)) = cut else {
            return Ok(0);
        };
        let deleted = sqlx::query("DELETE FROM records WHERE session_id = ? AND seq <= ?")
            .bind(session_id)
            .bind(cut)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        let floor_seq = sql_int(meta.floor_seq).max(cut.saturating_add(1));
        sqlx::query("UPDATE session_meta SET floor_seq = ?, floor_hash = ? WHERE session_id = ?")
            .bind(floor_seq)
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
    pub(super) async fn write_tx(&self) -> Result<Transaction<'static, Sqlite>, StoreError> {
        self.begin_write()?;
        Ok(self.pool.begin_with("BEGIN IMMEDIATE").await?)
    }

    /// Begins a write as [`write_tx`](Self::write_tx) does, except that when
    /// another connection holds the file's write lock it fails at once
    /// instead of waiting out the busy timeout.
    pub(super) async fn write_tx_unless_busy(
        &self,
    ) -> Result<Transaction<'static, Sqlite>, StoreError> {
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
pub(super) fn sql_int(n: u64) -> i64 {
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
pub(super) async fn write_meta(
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
