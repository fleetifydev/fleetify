//! One compaction: snapshot, summarise, persist, delete.

use sqlx::SqlitePool;

use super::events::summarize_pct;
use super::history::{is_compact_summary_message, render_history, transcript_metrics};
use super::text::SYSTEM_PROMPT;
use super::types::{CompactionError, CompactionResult};
use super::{
    COMPACT_SUMMARY_MARKER, COMPACT_TIMEOUT, MIN_CHAR_COUNT, MIN_MESSAGE_COUNT, SUMMARIZER_MODEL,
    SUMMARIZE_CURVE_K,
};
use crate::services::haiku_client::call_model_streaming_with_meta_cost;

/// Run compaction on `session_id`. Returns the new summary + the
/// number of messages that were folded in. Errors with a typed
/// `CompactionError` so the chat handler can render a clean message.
pub async fn compact_session_streaming<F>(
    pool: &SqlitePool,
    session_id: &str,
    mut on_progress: F,
) -> Result<CompactionResult, CompactionError>
where
    F: FnMut(u32, &str),
{
    on_progress(0, "prepare");
    // Load the session row's prior_summary first.
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT compact_summary FROM sessions WHERE id = ?")
            .bind(session_id)
            .fetch_optional(pool)
            .await?;
    let prior_summary = match row {
        Some((s,)) => s,
        None => return Err(CompactionError::NotFound(session_id.into())),
    };

    // Snapshot every message.
    let messages: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, role, content FROM messages WHERE session_id = ? ORDER BY timestamp ASC",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    if messages.is_empty() {
        return Err(CompactionError::NoMessages);
    }
    let (pre_chars, pre_message_count) = transcript_metrics(&messages);

    // Filter out previous compact-summary rows for the threshold gate;
    // they still get deleted (the new summary supersedes them).
    let new_messages: Vec<&(String, String, String)> = messages
        .iter()
        .filter(|(_, role, content)| !is_compact_summary_message(role, content))
        .collect();
    let msg_count = new_messages.len() as i64;
    let char_count: i64 = new_messages.iter().map(|(_, _, c)| c.len() as i64).sum();
    if msg_count < MIN_MESSAGE_COUNT {
        return Err(CompactionError::TooFewMessages {
            min: MIN_MESSAGE_COUNT,
            have: msg_count,
        });
    }
    if char_count < MIN_CHAR_COUNT {
        return Err(CompactionError::TooFewChars {
            min: MIN_CHAR_COUNT,
            have: char_count,
        });
    }

    // Render the new-messages transcript.
    let new_only_rows: Vec<(String, String, String)> = new_messages
        .iter()
        .map(|(a, b, c)| (a.clone(), b.clone(), c.clone()))
        .collect();
    let rendered = render_history(&new_only_rows);

    // Fold the prior summary so the new summary is cumulative.
    let transcript = match prior_summary.as_deref() {
        Some(p) if !p.trim().is_empty() => format!(
            "### PRIOR SUMMARY (preserved from an earlier /compact run — fold its facts into the new summary)\n{}\n\n### NEW CONVERSATION (since the prior summary)\n{rendered}",
            p.trim()
        ),
        _ => rendered,
    };

    on_progress(8, "summarize");
    let mut last_pct = 8u32;
    let summary = match call_model_streaming_with_meta_cost(
        pool,
        "compactor",
        session_id,
        SUMMARIZER_MODEL,
        &transcript,
        Some(SYSTEM_PROMPT),
        Some(COMPACT_TIMEOUT),
        // Throttle to monotonic %: stream-json fires a delta per token, so only
        // forward when the integer % actually advances (≤ ~84 events/run).
        |bytes| {
            let p = summarize_pct(bytes, SUMMARIZE_CURVE_K);
            if p > last_pct {
                last_pct = p;
                on_progress(p, "summarize");
            }
        },
    )
    .await
    {
        Ok(s) => s.trim().to_string(),
        Err(e) => return Err(CompactionError::Other(e.to_string())),
    };
    if summary.is_empty() {
        return Err(CompactionError::EmptySummary);
    }

    // Persist + delete in a single transaction.
    //
    // Only on a row that isn't terminal-linked as it is now. A linked row is
    // refused before the summary (`cli_sessions::compaction_refusal`), but
    // the summary takes up to COMPACT_TIMEOUT, and the poller can link the
    // row meanwhile, when the user opens its conversation in a terminal.
    // Such a row has to stay on that conversation, which this write would
    // take it off: nothing is written then.
    let snapshot_ids: Vec<String> = messages.iter().map(|(id, _, _)| id.clone()).collect();
    on_progress(92, "persist");
    let now = chrono::Utc::now().to_rfc3339();
    let mut tx = pool.begin().await?;
    // Safe: only a constant is formatted in; every value is bound.
    let changed = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET compact_summary = ?, compact_at = ?, compacted_message_count = COALESCE(compacted_message_count, 0) + ?, claude_session_id = NULL, compact_reseed_pending = 1 WHERE id = ? AND {}",
        crate::services::cli_sessions::NOT_TERMINAL_LINKED_SQL
    )))
    .bind(&summary)
    .bind(&now)
    .bind(msg_count)
    .bind(session_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed == 0 {
        let still_there: Option<i64> = sqlx::query_scalar("SELECT 1 FROM sessions WHERE id = ?")
            .bind(session_id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.rollback().await?;
        return Err(match still_there {
            Some(_) => CompactionError::TerminalLinked,
            None => CompactionError::NotFound(session_id.into()),
        });
    }
    for id in &snapshot_ids {
        sqlx::query("DELETE FROM messages WHERE id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    // Insert a single new assistant message that holds the summary so
    // the renderer's chat scroll has a "Conversation summary" card.
    let row_id = uuid::Uuid::new_v4().to_string();
    let summary_block = serde_json::json!([
        {
            "type": "text",
            "text": format!("{COMPACT_SUMMARY_MARKER}\n\n{summary}"),
        }
    ]);
    sqlx::query(
        "INSERT INTO messages (id, session_id, role, content, model, usage_json, cost_usd, timestamp) \
         VALUES (?, ?, 'assistant', ?, NULL, NULL, 0.0, ?)",
    )
    .bind(&row_id)
    .bind(session_id)
    .bind(summary_block.to_string())
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    on_progress(100, "persist");

    Ok(CompactionResult {
        post_chars: summary.chars().count() as i64,
        summary,
        compacted_message_count: msg_count,
        pre_chars,
        pre_message_count,
        compact_at: now,
        summary_message_id: row_id,
    })
}

/// Back-compat one-shot wrapper: run compaction discarding progress.
pub async fn compact_session(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<CompactionResult, CompactionError> {
    compact_session_streaming(pool, session_id, |_, _| {}).await
}
