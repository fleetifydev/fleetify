//! What a compaction returns, and the ways it fails.

#[derive(Debug, Clone)]
pub struct CompactionResult {
    pub summary: String,
    /// New (non-summary) messages folded in — added to sessions.compacted_message_count.
    pub compacted_message_count: i64,
    /// Total chars of the snapshotted (pre-compaction) transcript.
    pub pre_chars: i64,
    /// Chars of the generated summary (post-compaction transcript size).
    pub post_chars: i64,
    /// Number of message rows hard-deleted by this run (all snapshot rows).
    pub pre_message_count: i64,
    /// RFC3339 timestamp stamped on sessions.compact_at.
    pub compact_at: String,
    /// Row id of the persisted summary message.
    pub summary_message_id: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CompactionError {
    #[error("session {0} not found")]
    NotFound(String),
    #[error("Conversation too short to compact — need at least {min} messages, have {have}.")]
    TooFewMessages { min: i64, have: i64 },
    #[error(
        "Not enough context to compact — need at least {min} characters of conversation, have {have}."
    )]
    TooFewChars { min: i64, have: i64 },
    #[error("Summariser returned an empty response")]
    EmptySummary,
    #[error("nothing to compact — this session has no messages yet")]
    NoMessages,
    /// The row became terminal-linked while its summary was written. A row
    /// that is linked from the start is refused before that
    /// (`cli_sessions::compaction_refusal`), with the same words.
    #[error("{}", crate::services::cli_sessions::COMPACTION_REFUSAL)]
    TerminalLinked,
    #[error("db: {0}")]
    Db(#[from] sqlx::Error),
    #[error("compaction failed: {0}")]
    Other(String),
}
