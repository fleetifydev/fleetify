//! [`LogWriter`]: the one writer of a session's log.

use serde_json::Value;
use sqlx::{Sqlite, Transaction};

use super::store::{sql_int, write_meta};
use super::types::{chain_hash, LogPos, Record, RecordKind, SessionMeta, StoreError};
use super::LogStore;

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
