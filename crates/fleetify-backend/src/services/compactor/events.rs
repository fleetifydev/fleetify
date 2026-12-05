//! The envelopes the renderer is sent while a compaction runs, and the
//! command a compaction submit names.

use serde_json::Value;

use super::types::CompactionResult;

/// Map streamed activity bytes (thinking + text) onto the summarise-phase band
/// (8→92) with an asymptotic curve, so the bar advances smoothly and approaches
/// — but never reaches — 92 regardless of summary length (persist owns the
/// tail). Monotonic. Pure for unit testing.
pub(super) fn summarize_pct(bytes: usize, k: usize) -> u32 {
    let k = if k == 0 { 1 } else { k };
    let frac = 1.0 - (-(bytes as f64) / k as f64).exp();
    8 + (84.0 * frac) as u32
}

/// `compaction_progress` envelope — interim % while the summariser runs.
/// Field names MUST match `WSCompactionProgress` in `ui/src/types/chat.ts`.
pub fn compaction_progress_event(session_id: &str, pct: u32, phase: &str) -> Value {
    serde_json::json!({
        "type": "compaction_progress",
        "session_id": session_id,
        "pct": pct,
        "phase": phase,
    })
}

/// `compaction_status` envelope — emitted the instant the marker is seen,
/// BEFORE the (potentially slow) summariser runs, so the pill spins up
/// immediately. Field names MUST match `WSCompactionStatus` in
/// `ui/src/types/chat.ts`.
pub fn compaction_status_event(session_id: &str, provider: &str, command: &str) -> Value {
    serde_json::json!({
        "type": "compaction_status",
        "state": "starting",
        "session_id": session_id,
        "provider": provider,
        "command": command,
    })
}

/// `compaction_done` success envelope. Field names MUST match
/// `WSCompactionDone` in `ui/src/types/chat.ts`.
pub fn compaction_done_event(
    session_id: &str,
    provider: &str,
    model: Option<&str>,
    trigger: &str,
    r: &CompactionResult,
) -> Value {
    serde_json::json!({
        "type": "compaction_done",
        "session_id": session_id,
        "provider": provider,
        "pre_chars": r.pre_chars,
        "post_chars": r.post_chars,
        "pre_message_count": r.pre_message_count,
        "compact_at": r.compact_at.as_str(),
        "model": model,
        "trigger": trigger,
        "summary": r.summary.as_str(),
        "summary_message_id": r.summary_message_id.as_str(),
        "error": Value::Null,
    })
}

/// `compaction_done` failure envelope — same type, non-null `error`, all
/// size fields null. No message deletion happened; the pill flips to
/// "Compact failed" and the local hard-delete is skipped.
pub fn compaction_failed_event(session_id: &str, provider: &str, error: &str) -> Value {
    serde_json::json!({
        "type": "compaction_done",
        "session_id": session_id,
        "provider": provider,
        "pre_chars": Value::Null,
        "post_chars": Value::Null,
        "pre_message_count": Value::Null,
        "compact_at": Value::Null,
        "model": Value::Null,
        "trigger": "manual",
        "summary": Value::Null,
        "summary_message_id": Value::Null,
        "error": error,
    })
}

/// Extract the visible command ("/compact" or "/compress") from a
/// "[fleet:compaction]…" submit. Defaults to "/compact".
pub fn parse_compaction_command(text: &str) -> String {
    let rest = text.trim_start_matches("[fleet:compaction]").trim();
    if rest.is_empty() {
        "/compact".to_string()
    } else {
        rest.to_string()
    }
}
