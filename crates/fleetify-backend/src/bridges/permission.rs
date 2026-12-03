//! Cross-bridge permission plumbing: the callback a bridge asks the person
//! through, and the one-line summary of a tool call the dialog shows.
//!
//! A turn's prompts live in the session runtime, not in a connection:
//! `services::session_runtime` builds each turn's [`PermissionHandler`] over
//! the turn's prompt book, so a prompt outlives the window that showed it and
//! is answered from whichever window answers it. A running turn also
//! registers its handler in `AppState::permission_registry`, for the
//! in-process permission MCP server, and removes it when the turn ends.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;

/// Bridge-facing async callback. Returns `true` when the user approves
/// the tool, `false` when they deny it OR when the turn ends before they
/// respond. The signature mirrors `bridges::codex_client::ApprovalHandler`
/// and Gemini's `on_permission_request` so each bridge can adapt with a thin
/// closure.
pub type PermissionHandler =
    Arc<dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

/// Human-readable single-line description of what the tool will do.
/// Surfaces in the renderer's permission dialog above the chat input
/// so the user knows what they're approving without digging into the
/// raw JSON payload.
///
/// Port of `_format_permission_command` from
/// `backend/app/routers/chat.py`. Same tool-name → field mapping; the
/// "fallback to a compact JSON view" tail is mirrored too so unknown
/// tools still surface something useful.
pub fn format_command(tool_name: &str, tool_input: &Value) -> String {
    let name = tool_name.to_ascii_lowercase();
    let get = |k: &str| {
        tool_input
            .get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    match name.as_str() {
        "bash" | "powershell" => {
            let cmd = get("command");
            let trimmed = cmd.trim();
            if trimmed.is_empty() {
                "(no command)".into()
            } else {
                trimmed.to_string()
            }
        }
        "write" => {
            let path = first_nonempty(&[get("file_path"), get("path")]);
            let content = get("content");
            let lines = if content.is_empty() {
                0
            } else {
                content.matches('\n').count() + 1
            };
            let unit = if lines == 1 { "line" } else { "lines" };
            format!("{path}  ·  +{lines} {unit}")
        }
        "edit" | "multiedit" | "read" | "notebookread" => {
            first_nonempty(&[get("file_path"), get("path")])
        }
        "glob" | "grep" => get("pattern"),
        "webfetch" | "websearch" => first_nonempty(&[get("url"), get("query")]),
        "askuserquestion" => first_nonempty(&[get("question"), get("prompt"), get("text")])
            .trim()
            .to_string(),
        "exitplanmode" => {
            let plan =
                first_nonempty(&[get("plan"), get("message"), get("summary"), get("content")])
                    .trim()
                    .to_string();
            plan.chars().take(600).collect()
        }
        "enterplanmode" => String::new(),
        _ => {
            // Fallback — pretty compact JSON, trimmed.
            let s = serde_json::to_string(tool_input).unwrap_or_default();
            s.chars().take(280).collect()
        }
    }
}

fn first_nonempty(candidates: &[String]) -> String {
    for c in candidates {
        if !c.is_empty() {
            return c.clone();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn format_bash_command() {
        let v = json!({"command": "ls -la"});
        assert_eq!(format_command("Bash", &v), "ls -la");
    }

    #[test]
    fn format_bash_empty() {
        let v = json!({});
        assert_eq!(format_command("bash", &v), "(no command)");
    }

    #[test]
    fn format_write_counts_lines() {
        let v = json!({"file_path": "/a/b.txt", "content": "x\ny\nz"});
        assert_eq!(format_command("Write", &v), "/a/b.txt  ·  +3 lines");
    }

    #[test]
    fn format_write_single_line_singular() {
        let v = json!({"path": "x", "content": "one"});
        assert_eq!(format_command("write", &v), "x  ·  +1 line");
    }

    #[test]
    fn format_unknown_falls_back_to_json() {
        let v = json!({"foo": "bar"});
        let out = format_command("OddTool", &v);
        assert!(out.contains("foo") && out.contains("bar"));
    }
}
