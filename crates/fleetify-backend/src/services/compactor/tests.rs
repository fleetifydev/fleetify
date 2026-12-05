use serde_json::Value;

use super::events::summarize_pct;
use super::history::{is_compact_summary_message, render_history, transcript_metrics};
use super::*;
#[cfg(unix)]
use sqlx::SqlitePool;

#[test]
fn is_compact_summary_message_detects_marker_in_text_block() {
    let yes = serde_json::json!([
        { "type": "text", "text": format!("{COMPACT_SUMMARY_MARKER}\n\n## Goal\n...") }
    ])
    .to_string();
    assert!(is_compact_summary_message("assistant", &yes));

    // User-role rows are never compact summaries.
    assert!(!is_compact_summary_message("user", &yes));

    // Marker buried in the middle of text doesn't count — it must
    // be at the leading edge (matching Python's lstrip + startswith).
    let no = serde_json::json!([
        { "type": "text", "text": format!("hello {COMPACT_SUMMARY_MARKER} world") }
    ])
    .to_string();
    assert!(!is_compact_summary_message("assistant", &no));
}

#[test]
fn render_history_collapses_tools_and_keeps_text() {
    let rows = vec![
        (
            "m1".into(),
            "user".into(),
            serde_json::json!([{ "type": "text", "text": "Please fix bug." }]).to_string(),
        ),
        (
            "m2".into(),
            "assistant".into(),
            serde_json::json!([
                { "type": "thinking", "text": "let me think" },
                { "type": "tool_use", "tool_name": "Edit" },
                { "type": "tool_result", "output": "OK" },
                { "type": "text", "text": "Done." }
            ])
            .to_string(),
        ),
    ];
    let h = render_history(&rows);
    assert!(h.contains("### USER\nPlease fix bug."));
    assert!(h.contains("### ASSISTANT"));
    assert!(h.contains("[Thinking] let me think"));
    assert!(h.contains("[Tool: Edit]"));
    assert!(h.contains("[Result] OK"));
    assert!(h.contains("Done."));
}

#[test]
fn render_history_truncates_when_over_max() {
    // Build a synthetic row whose rendered text > MAX_HISTORY_CHARS.
    let big = "x".repeat(MAX_HISTORY_CHARS + 1000);
    let rows = vec![(
        "m".into(),
        "user".into(),
        serde_json::json!([{ "type": "text", "text": big }]).to_string(),
    )];
    let h = render_history(&rows);
    assert!(h.contains("transcript truncated for compaction"));
}

#[test]
fn transcript_metrics_sums_chars_and_counts_rows() {
    let rows = vec![
        ("m1".to_string(), "user".to_string(), "hello".to_string()), // 5 chars
        (
            "m2".to_string(),
            "assistant".to_string(),
            "worldd".to_string(),
        ), // 6 chars
    ];
    let (chars, count) = transcript_metrics(&rows);
    assert_eq!(chars, 11);
    assert_eq!(count, 2);
}

#[test]
fn compaction_status_event_matches_frontend_contract() {
    let v = compaction_status_event("s1", "claude-code", "/compact");
    assert_eq!(v["type"], "compaction_status");
    assert_eq!(v["state"], "starting");
    assert_eq!(v["session_id"], "s1");
    assert_eq!(v["provider"], "claude-code");
    assert_eq!(v["command"], "/compact");
}

#[test]
fn compaction_done_event_has_all_frontend_fields() {
    let r = CompactionResult {
        summary: "S".to_string(),
        compacted_message_count: 7,
        pre_chars: 4200,
        post_chars: 1,
        pre_message_count: 8,
        compact_at: "2026-06-14T00:00:00Z".to_string(),
        summary_message_id: "row-1".to_string(),
    };
    let v = compaction_done_event("s1", "codex-cli", Some("gpt-5.2"), "manual", &r);
    assert_eq!(v["type"], "compaction_done");
    assert_eq!(v["session_id"], "s1");
    assert_eq!(v["provider"], "codex-cli");
    assert_eq!(v["pre_chars"], 4200);
    assert_eq!(v["post_chars"], 1);
    assert_eq!(v["pre_message_count"], 8);
    assert_eq!(v["compact_at"], "2026-06-14T00:00:00Z");
    assert_eq!(v["model"], "gpt-5.2");
    assert_eq!(v["trigger"], "manual");
    assert_eq!(v["summary"], "S");
    assert_eq!(v["summary_message_id"], "row-1");
    assert_eq!(v["error"], Value::Null);
}

#[test]
fn compaction_failed_event_carries_error_and_nulls() {
    let v = compaction_failed_event("s1", "claude-code", "boom");
    assert_eq!(v["type"], "compaction_done");
    assert_eq!(v["session_id"], "s1");
    assert_eq!(v["error"], "boom");
    assert_eq!(v["summary"], Value::Null);
    assert_eq!(v["compact_at"], Value::Null);
    assert_eq!(v["pre_chars"], Value::Null);
}

#[test]
fn parse_compaction_command_extracts_provider_command() {
    assert_eq!(
        parse_compaction_command("[fleet:compaction]/compact"),
        "/compact"
    );
    assert_eq!(
        parse_compaction_command("[fleet:compaction]/compress"),
        "/compress"
    );
    assert_eq!(parse_compaction_command("[fleet:compaction]"), "/compact");
}

#[test]
fn summarize_pct_is_monotonic_and_clamped() {
    // Starts at 8, climbs, asymptotically approaches but never exceeds 92.
    assert_eq!(summarize_pct(0, 2500), 8);
    assert!(summarize_pct(2500, 2500) > 40 && summarize_pct(2500, 2500) < 92);
    assert!(summarize_pct(50_000, 2500) >= 90 && summarize_pct(50_000, 2500) <= 92);
    // Monotonic: more activity -> higher (until it saturates near 92).
    assert!(summarize_pct(5000, 2500) > summarize_pct(2500, 2500));
    // k = 0 is guarded (no divide-by-zero / NaN).
    assert_eq!(summarize_pct(100, 0), summarize_pct(100, 1));
}

#[test]
fn compaction_progress_event_matches_frontend_contract() {
    let v = compaction_progress_event("s1", 42, "summarize");
    assert_eq!(v["type"], "compaction_progress");
    assert_eq!(v["session_id"], "s1");
    assert_eq!(v["pct"], 42);
    assert_eq!(v["phase"], "summarize");
}

/// The summarizer: a stand-in `claude` that streams `summary` once it is
/// let go.
#[cfg(unix)]
fn summarizer(summary: &str) -> crate::test_support::StandInClaude {
    let delta = serde_json::json!({
        "type": "stream_event",
        "event": {
            "type": "content_block_delta",
            "delta": {"type": "text_delta", "text": summary},
        },
    });
    crate::test_support::StandInClaude::new(&format!("{delta}\n"))
}

/// A row of Fleetify's own on conversation `conv-1`, which holds a
/// conversation long enough to compact. Returns its messages' ids,
/// oldest first.
#[cfg(unix)]
async fn compactable_row(pool: &SqlitePool, id: &str) -> Vec<String> {
    sqlx::query(
        "INSERT INTO sessions (id,title,tool,command,created_at,claude_session_id) \
             VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z','conv-1')",
    )
    .bind(id)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    let mut ids = Vec::new();
    for n in 0..MIN_MESSAGE_COUNT {
        let message = format!("{id}-m{n}");
        let role = if n % 2 == 0 { "user" } else { "assistant" };
        let text = format!("message {n} of the conversation, ").repeat(30);
        sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,timestamp) VALUES (?,?,?,?,?)",
        )
        .bind(&message)
        .bind(id)
        .bind(role)
        .bind(serde_json::json!([{"type": "text", "text": text}]).to_string())
        .bind(format!("2026-01-01T00:00:{n:02}Z"))
        .execute(pool)
        .await
        .unwrap();
        ids.push(message);
    }
    ids
}

/// What a compaction changes on row `id`: its upstream id, whether a
/// reseed waits, its summary, and its messages' ids, oldest first.
#[cfg(unix)]
async fn compaction_state(
    pool: &SqlitePool,
    id: &str,
) -> (Option<String>, bool, Option<String>, Vec<String>) {
    let (upstream, reseed, summary) = sqlx::query_as(
        "SELECT claude_session_id, compact_reseed_pending, compact_summary \
             FROM sessions WHERE id = ?",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    let messages = sqlx::query_scalar(
        "SELECT id FROM messages WHERE session_id = ? ORDER BY timestamp, rowid",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap();
    (upstream, reseed, summary, messages)
}

/// I-10: a terminal-linked row isn't compacted, and that is decided
/// before its summary is written, a model call of up to two minutes. A
/// row the poller links meanwhile, because the user opened its
/// conversation in a terminal, keeps its conversation and its messages:
/// the compaction writes only to a row that isn't linked as it is then.
/// Another row is compacted as before.
#[cfg(unix)]
#[expect(
    clippy::await_holding_lock,
    reason = "the locks keep PATH and the breaker to this test while the summarizer runs"
)]
#[tokio::test]
async fn a_row_linked_while_its_summary_is_written_is_not_compacted() {
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _breaker = crate::services::haiku_breaker::TEST_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    crate::services::haiku_breaker::record_haiku_success();
    let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
    let linked = compactable_row(&pool, "linked").await;
    compactable_row(&pool, "own").await;
    let cli = summarizer("What was done.");
    let path = cli.on_path();

    let compaction = compact_session(&pool, "linked");
    let terminal = async {
        // While the summary is written, the poller finds the
        // conversation open in a terminal.
        cli.pid().await;
        sqlx::query(
            "UPDATE sessions SET external_seen_at = '2026-11-27T10:00:00+00:00', \
                 external_where = 'terminal' WHERE id = 'linked'",
        )
        .execute(&pool)
        .await
        .unwrap();
        cli.release();
    };
    let (refused, ()) = tokio::join!(compaction, terminal);
    let compacted = compact_session(&pool, "own").await;
    drop(path);

    assert!(
        matches!(refused, Err(CompactionError::TerminalLinked)),
        "the linked row: {refused:?}"
    );
    assert_eq!(
        CompactionError::TerminalLinked.to_string(),
        "Claude Code compacts this session itself."
    );
    assert_eq!(
        compaction_state(&pool, "linked").await,
        (Some("conv-1".to_string()), false, None, linked)
    );
    let compacted = compacted.expect("the other row is compacted");
    let (upstream, reseed, summary, messages) = compaction_state(&pool, "own").await;
    assert_eq!(
        (upstream, reseed, summary),
        (None, true, Some("What was done.".to_string()))
    );
    assert_eq!(messages, [compacted.summary_message_id]);
}
