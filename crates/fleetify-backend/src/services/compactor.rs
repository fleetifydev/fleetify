//! App-owned conversation compaction. Faithful port of
//! `services/compactor.py`.
//!
//! Snapshots the session's current messages, calls Haiku with a strict
//! summarisation prompt, persists `sessions.compact_summary` + meta,
//! and hard-deletes the snapshotted rows. Subsequent turns inject the
//! summary into the system prompt so the agent keeps continuity
//! without the raw transcript.

use std::time::Duration;

/// Marker the persisted compact-summary message starts with so the
/// next /compact run skips it and the renderer can render it with a
/// distinct card. Mirrors `COMPACT_SUMMARY_MARKER` in Python.
pub const COMPACT_SUMMARY_MARKER: &str = "[fleet:compact-summary]";

pub const MIN_MESSAGE_COUNT: i64 = 6;
pub const MIN_CHAR_COUNT: i64 = 4000;
const MAX_HISTORY_CHARS: usize = 120_000;
const COMPACT_TIMEOUT: Duration = Duration::from_secs(120);

/// Model used to summarise — Opus 5.5 per the product decision (higher-
/// quality summaries; the live progress bar covers the extra latency).
const SUMMARIZER_MODEL: &str = "claude-opus-5-5";
/// Curve constant for the summarise-phase progress bar (see `summarize_pct`).
/// Smaller = the bar rises faster early. Tuned so a typical summary's streamed
/// activity (thinking + text) approaches ~90 % by the time the model finishes.
const SUMMARIZE_CURVE_K: usize = 2500;

/// Auto-compaction fires when a session's context fill reaches this fraction
/// of the model's window. 0.90 leaves headroom so the triggering turn does not
/// overflow (waiting for a literal 1.0 would already be too late).
pub const AUTO_COMPACT_THRESHOLD: f32 = 0.90;

mod events;
mod gate;
mod history;
mod run;
mod text;
mod types;

pub use events::{
    compaction_done_event, compaction_failed_event, compaction_progress_event,
    compaction_status_event, parse_compaction_command,
};
pub use gate::{context_fill, is_compactable};
pub use run::{compact_session, compact_session_streaming};
pub use types::{CompactionError, CompactionResult};

#[cfg(test)]
mod tests;
