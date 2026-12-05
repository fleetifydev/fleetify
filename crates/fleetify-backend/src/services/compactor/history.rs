//! The snapshot the summariser reads: which rows are earlier summaries, the
//! transcript as text, and its size.

use serde_json::Value;

use super::{COMPACT_SUMMARY_MARKER, MAX_HISTORY_CHARS};

pub(super) fn is_compact_summary_message(role: &str, content_raw: &str) -> bool {
    if role != "assistant" {
        return false;
    }
    let Ok(blocks) = serde_json::from_str::<Value>(content_raw) else {
        return false;
    };
    let Some(arr) = blocks.as_array() else {
        return false;
    };
    for b in arr {
        if b.get("type").and_then(|v| v.as_str()) == Some("text") {
            let txt = b
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim_start();
            if txt.starts_with(COMPACT_SUMMARY_MARKER) {
                return true;
            }
        }
    }
    false
}

pub(super) fn render_history(rows: &[(String, String, String)]) -> String {
    // rows = (id, role, content). Renders the transcript as `### ROLE\n
    // <text>` blocks; tool calls / results collapsed into single-line
    // surrogates so the summariser doesn't drown in raw JSON.
    let mut parts: Vec<String> = Vec::new();
    for (_id, role, content_raw) in rows {
        let blocks: Value = serde_json::from_str(content_raw).unwrap_or_else(|_| {
            // Fall back to one-text-block rendering of the raw string.
            Value::Array(vec![
                serde_json::json!({ "type": "text", "text": content_raw }),
            ])
        });
        let Some(arr) = blocks.as_array() else {
            continue;
        };
        let mut rendered: Vec<String> = Vec::new();
        for b in arr {
            let bt = b.get("type").and_then(|v| v.as_str()).unwrap_or("");
            match bt {
                "text" => {
                    let txt = b.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if !txt.is_empty() {
                        rendered.push(txt.to_string());
                    }
                }
                "thinking" => {
                    let txt = b.get("text").and_then(|v| v.as_str()).unwrap_or("").trim();
                    if !txt.is_empty() {
                        let trimmed: String = txt.chars().take(400).collect();
                        rendered.push(format!("[Thinking] {trimmed}"));
                    }
                }
                "tool_use" => {
                    let name = b
                        .get("tool_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("?")
                        .to_string();
                    rendered.push(format!("[Tool: {name}]"));
                }
                "tool_result" => {
                    let out = b.get("output").and_then(|v| v.as_str()).unwrap_or("");
                    let trimmed: String = out.chars().take(300).collect();
                    rendered.push(format!("[Result] {trimmed}"));
                }
                "image" => {
                    rendered.push("[Image attached]".to_string());
                }
                _ => {}
            }
        }
        if !rendered.is_empty() {
            let role_up = role.to_uppercase();
            parts.push(format!("### {role_up}\n{}", rendered.join("\n")));
        }
    }
    let mut text = parts.join("\n\n");
    if text.chars().count() > MAX_HISTORY_CHARS {
        // Keep head + tail — middle of long sessions is the most
        // compressible (tool churn).
        let half = MAX_HISTORY_CHARS / 2;
        let head: String = text.chars().take(half).collect();
        let total = text.chars().count();
        let tail: String = text.chars().skip(total - half).collect();
        text = format!("{head}\n\n…[transcript truncated for compaction]…\n\n{tail}");
    }
    text
}

/// Total content chars + row count over a message snapshot. Pure so the
/// pre/post size numbers the UI shows are unit-testable without a DB.
pub(super) fn transcript_metrics(rows: &[(String, String, String)]) -> (i64, i64) {
    let chars: i64 = rows.iter().map(|(_, _, c)| c.chars().count() as i64).sum();
    (chars, rows.len() as i64)
}
