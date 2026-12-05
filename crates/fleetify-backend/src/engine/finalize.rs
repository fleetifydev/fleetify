//! What a turn writes as its stream runs and once it ends: the assistant
//! row (a placeholder first, the partial answer as it streams, the final
//! answer), and what the turn cost.

use super::*;

/// Insert the empty assistant row a turn of `session_id` streams into, and
/// return its id. A window that opens the session mid-turn loads the answer
/// so far from it, instead of nothing until the stream ends.
pub(super) async fn insert_placeholder(pool: &sqlx::SqlitePool, session_id: &str) -> String {
    let assistant_msg_id = uuid::Uuid::new_v4().to_string();
    let _ = sqlx::query(
        "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
         VALUES (?,?,?,?,0.0,?)",
    )
    .bind(&assistant_msg_id)
    .bind(session_id)
    .bind("assistant")
    .bind(json!([]).to_string())
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await;
    assistant_msg_id
}

/// Drop the placeholder of a turn that produced nothing, so the transcript
/// carries no empty row.
pub(super) async fn delete_placeholder(pool: &sqlx::SqlitePool, assistant_msg_id: &str) {
    let _ = sqlx::query("DELETE FROM messages WHERE id = ?")
        .bind(assistant_msg_id)
        .execute(pool)
        .await;
}

/// Writes the answer so far into the placeholder at most every 800 ms, so a
/// window that opens the session mid-stream shows the progress.
pub(super) struct PartialPersist {
    last_persist_at: std::time::Instant,
    persist_throttle: std::time::Duration,
}

impl PartialPersist {
    pub(super) fn start() -> Self {
        Self {
            last_persist_at: std::time::Instant::now(),
            persist_throttle: std::time::Duration::from_millis(800),
        }
    }

    /// Write `content` into the row when there is some and the last write is
    /// old enough.
    pub(super) async fn maybe_persist(
        &mut self,
        pool: &sqlx::SqlitePool,
        assistant_msg_id: &str,
        content: &[Value],
        model_name: &Option<String>,
    ) {
        if !content.is_empty() && self.last_persist_at.elapsed() >= self.persist_throttle {
            let _ = sqlx::query("UPDATE messages SET content = ?, model = ? WHERE id = ?")
                .bind(Value::Array(content.to_vec()).to_string())
                .bind(model_name)
                .bind(assistant_msg_id)
                .execute(pool)
                .await;
            self.last_persist_at = std::time::Instant::now();
        }
    }
}

/// Write a turn's final answer into its placeholder, with its model, usage
/// and cost. `flow` names the turn in the log (`chat`, `dispatch`).
///
/// The whole content blob is re-serialized and rewritten on every final
/// persist; its byte size and the UPDATE latency are logged, one line per
/// assistant turn, so the append-only-vs-full-blob decision is data-driven.
pub(super) async fn persist_final(
    pool: &sqlx::SqlitePool,
    assistant_msg_id: &str,
    content: Vec<Value>,
    model_name: &Option<String>,
    usage: &Value,
    cost_usd: f64,
    flow: &str,
) {
    let block_count = content.len();
    let blob = Value::Array(content).to_string();
    let turn_blob_bytes = blob.len();
    let persist_t = std::time::Instant::now();
    let persisted = sqlx::query(
        "UPDATE messages SET content = ?, model = ?, usage_json = ?, \
         cost_usd = ?, timestamp = ? WHERE id = ?",
    )
    .bind(&blob)
    .bind(model_name)
    .bind(if usage.is_null() {
        None
    } else {
        Some(usage.to_string())
    })
    .bind(cost_usd)
    .bind(chrono::Utc::now().to_rfc3339())
    .bind(assistant_msg_id)
    .execute(pool)
    .await;
    // Logged as persisted only when it was: on a pool timeout or a busy
    // database the answer was lost while the log said it was saved.
    match persisted {
        Ok(_) => tracing::info!(
            target: "persist",
            turn_blob_bytes,
            block_count,
            persist_ms = persist_t.elapsed().as_millis() as u64,
            "assistant turn persisted ({flow})"
        ),
        Err(e) => tracing::error!(
            target: "persist",
            message_id = %assistant_msg_id,
            turn_blob_bytes,
            error = %e,
            "assistant turn NOT persisted ({flow})"
        ),
    }
}

/// A turn's token counts, read from its usage object (0 when absent).
#[derive(Clone, Copy)]
pub(super) struct TokenCounts {
    pub(super) input: i64,
    pub(super) output: i64,
    pub(super) cache_read: i64,
    pub(super) cache_write: i64,
}

impl TokenCounts {
    pub(super) fn of(usage: &Value) -> Self {
        let n = |k: &str| usage.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
        Self {
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_read: n("cache_read_tokens"),
            cache_write: n("cache_write_tokens"),
        }
    }
}

/// Record a turn's cost in the session's cost events.
pub(super) async fn insert_cost_event(
    pool: &sqlx::SqlitePool,
    session_id: &str,
    cost_model: &str,
    tokens: TokenCounts,
    cost_usd: f64,
    at: chrono::DateTime<chrono::Utc>,
) {
    let _ = sqlx::query(
        "INSERT INTO cost_events \
         (id,session_id,model,input_tokens,output_tokens,cache_read,cache_write,cost_usd,timestamp) \
         VALUES (?,?,?,?,?,?,?,?,?)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(session_id)
    .bind(cost_model)
    .bind(tokens.input)
    .bind(tokens.output)
    .bind(tokens.cache_read)
    .bind(tokens.cache_write)
    .bind(cost_usd)
    .bind(at.to_rfc3339())
    .execute(pool)
    .await;
}

/// Add a turn's cost to what the session has used of its budget.
pub(super) async fn add_to_budget(pool: &sqlx::SqlitePool, session_id: &str, cost_usd: f64) {
    let _ =
        sqlx::query("UPDATE sessions SET budget_used = COALESCE(budget_used,0.0) + ? WHERE id = ?")
            .bind(cost_usd)
            .bind(session_id)
            .execute(pool)
            .await;
}

/// Send a turn's cost to the cloud telemetry outbox, fire-and-forget (the
/// WS client drains it when it lands). `decision_id` joins the cost to the
/// routing decision that picked the agent and model, when there was one.
pub(super) fn emit_cost_telemetry(
    session_id: &str,
    cost_model: String,
    tokens: TokenCounts,
    cost_usd: f64,
    at: chrono::DateTime<chrono::Utc>,
    decision_id: Option<String>,
) {
    let session_id = session_id.to_string();
    tokio::spawn(async move {
        let _ = crate::services::telemetry::emit_cost(
            &session_id,
            &cost_model,
            tokens.input,
            tokens.output,
            tokens.cache_read,
            tokens.cache_write,
            cost_usd,
            at,
            decision_id.as_deref(),
        )
        .await;
    });
}

#[cfg(test)]
mod tests;
