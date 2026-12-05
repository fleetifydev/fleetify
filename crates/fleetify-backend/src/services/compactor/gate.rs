//! The cheap questions auto-compaction asks first: would compaction pass its
//! size guards, and how full is the context window.

use sqlx::SqlitePool;

use super::history::is_compact_summary_message;
use super::{MIN_CHAR_COUNT, MIN_MESSAGE_COUNT};

/// Current context-window fill for a session as a 0.0-1.0 fraction: the latest
/// real (non-meta) turn's prompt size (input + cache-read tokens) over the
/// model's catalog context window. None when the window is unknown or the
/// session has no usage yet. Drives the auto-compaction gate.
/// Cheap pre-flight: would compaction pass its size guards? Mirrors the
/// `MIN_MESSAGE_COUNT` / `MIN_CHAR_COUNT` gate inside
/// `compact_session_streaming` without doing the expensive summarisation.
///
/// Used to skip an AUTO-triggered compaction on a too-short conversation so the
/// user never sees a "too short to compact" error they didn't ask for (an
/// explicit `/compact` still surfaces it — they requested it). Any DB error is
/// treated as "not compactable" (fail safe: don't auto-fire).
pub async fn is_compactable(pool: &SqlitePool, session_id: &str) -> bool {
    let Ok(messages) = sqlx::query_as::<_, (String, String, String)>(
        "SELECT id, role, content FROM messages WHERE session_id = ? ORDER BY timestamp ASC",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await
    else {
        return false;
    };
    let new_messages: Vec<&(String, String, String)> = messages
        .iter()
        .filter(|(_, role, content)| !is_compact_summary_message(role, content))
        .collect();
    let msg_count = new_messages.len() as i64;
    let char_count: i64 = new_messages.iter().map(|(_, _, c)| c.len() as i64).sum();
    msg_count >= MIN_MESSAGE_COUNT && char_count >= MIN_CHAR_COUNT
}

pub async fn context_fill(
    pool: &SqlitePool,
    session_id: &str,
    model_id: Option<&str>,
) -> Option<f32> {
    let window = model_id.and_then(crate::providers::catalog::context_window_tokens)? as f32;
    if window <= 0.0 {
        return None;
    }
    // Exclude meta-LLM rows (e.g. the compactor's own Opus call, keyed
    // `<model>/meta-<kind>`) so the fill reflects the real conversation turn.
    let row: Option<(i64, i64)> = sqlx::query_as(
        "SELECT input_tokens, cache_read FROM cost_events \
         WHERE session_id = ? AND model NOT LIKE '%meta-%' \
         ORDER BY timestamp DESC LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await
    .ok()?;
    let (input, cache_read) = row?;
    let used = (input.max(0) + cache_read.max(0)) as f32;
    Some((used / window).clamp(0.0, 1.0))
}
