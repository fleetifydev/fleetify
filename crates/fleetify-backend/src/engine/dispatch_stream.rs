//! What the caller of a dispatched task sees of it: the live preview its
//! pending card shows while the task runs, and the summary its result card
//! ends with.

use super::*;

/// The `dispatch_stream` frame the caller `staff_sid` is sent for an event
/// of the task running on `target_id`, so its pending card shows a live
/// preview of what the agent is doing; `None` for an event it doesn't show.
pub(super) fn dispatch_stream_frame(
    staff_sid: &str,
    target_id: &str,
    ev: &BridgeEvent,
) -> Option<Value> {
    match ev {
        BridgeEvent::MessageDelta { text } => Some(json!({
            "type": "dispatch_stream",
            "session_id": staff_sid,
            "target_id": target_id,
            "kind": "message_delta",
            "text": text,
        })),
        BridgeEvent::Thinking { text } => Some(json!({
            "type": "dispatch_stream",
            "session_id": staff_sid,
            "target_id": target_id,
            "kind": "thinking",
            "text": text,
        })),
        BridgeEvent::ToolStart { tool_id, name, .. } => Some(json!({
            "type": "dispatch_stream",
            "session_id": staff_sid,
            "target_id": target_id,
            "kind": "tool_start",
            "tool_id": tool_id,
            "tool_name": name,
        })),
        BridgeEvent::ToolEnd {
            tool_id,
            output,
            is_error,
        } => Some(json!({
            "type": "dispatch_stream",
            "session_id": staff_sid,
            "target_id": target_id,
            "kind": "tool_end",
            "tool_id": tool_id,
            "is_error": is_error,
            // Forward the sub-agent's stdout/result so the parent's
            // dispatched tool cards show output too, not just the command.
            "output": output,
        })),
        BridgeEvent::Error { error } => Some(json!({
            "type": "dispatch_stream",
            "session_id": staff_sid,
            "target_id": target_id,
            "kind": "error",
            "text": error,
        })),
        // Forward the sub-agent's per-turn token usage so the Tasks card
        // shows a live "<N> Tokens" count (the renderer accumulates these).
        // Provider-agnostic: every bridge emits a Cost event with a usage
        // object.
        BridgeEvent::Cost { usage, .. } => {
            let g = |k: &str| usage.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
            let total = g("input_tokens")
                + g("output_tokens")
                + g("cache_read_tokens")
                + g("cache_write_tokens");
            (total > 0).then(|| {
                json!({
                    "type": "dispatch_stream",
                    "session_id": staff_sid,
                    "target_id": target_id,
                    "kind": "cost",
                    "total_tokens": total,
                })
            })
        }
        _ => None,
    }
}

/// Whether a dispatched task succeeded, and the summary its result card
/// shows, trimmed to 600 characters so it fits the inline card. A stop, a
/// timeout or a bridge error gives a failure with the real reason instead of
/// a hollow success: a start-up failure must never read as "✓ done".
pub(super) fn dispatch_outcome(
    halted: bool,
    timed_out: bool,
    bridge_error: Option<&str>,
    summary_text: &str,
) -> (bool, String) {
    let success = !halted && !timed_out && bridge_error.is_none();
    let preview = if halted {
        "The task was stopped before it finished.".to_string()
    } else if timed_out {
        format!(
            "Task timed out after {} minutes — bridge aborted.",
            DISPATCH_TIMEOUT_SECS / 60
        )
    } else if let Some(err) = bridge_error {
        let p: String = err.chars().take(600).collect();
        if err.chars().count() > 600 {
            format!("{p}…")
        } else {
            p
        }
    } else {
        let p: String = summary_text.chars().take(600).collect();
        if summary_text.chars().count() > 600 {
            format!("{p}…")
        } else {
            p
        }
    };
    (success, preview)
}

#[cfg(test)]
mod tests;
