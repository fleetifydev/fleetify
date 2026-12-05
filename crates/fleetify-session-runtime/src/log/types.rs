//! The log's types: positions, records, the meta row, and the hash chain.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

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
    pub(super) fn unseen() -> Self {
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

/// What [`LogStore::tail`](super::LogStore::tail) found after a position.
#[derive(Debug, Clone, PartialEq)]
pub enum Tail {
    /// The records after the position, oldest first; none when the position
    /// was the newest.
    Records(Vec<Record>),
    /// The log can't go on from the position, so the subscriber has to start
    /// again from a snapshot.
    Gone,
}

/// What [`LogStore::verify_chain`](super::LogStore::verify_chain) found.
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
pub(super) fn hash_parts(prev: &str, pos: LogPos, kind: &str, payload_text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{prev}\n{}\n{}\n{kind}\n", pos.epoch, pos.seq));
    hasher.update(payload_text);
    format!("{:x}", hasher.finalize())
}
