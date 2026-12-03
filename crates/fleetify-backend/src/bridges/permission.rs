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

/// Whether a name alone rules out "Always allow": the browser's `eval`
/// however it is spelled ([`label_names_browser_eval`]), an ACP tool kind
/// (the bridges' stand-in for a missing title), or one of Codex's generic
/// approval methods. Such a name is never recorded as always-allowed.
pub fn never_always_allowed(tool_name: &str) -> bool {
    label_names_browser_eval(tool_name) || is_acp_kind(tool_name) || is_codex_method(tool_name)
}

/// Whether the user may "Always allow" this call. Decided from the call
/// itself, since only Claude names its tools precisely: the ACP bridges pass
/// the free-form `toolCall.title`, or its kind when there is none, and Codex
/// passes the JSON-RPC method. So it is false:
///
/// - for the browser's `eval`, which runs any script in whatever page the
///   browser is on, so one approval can't stand for the next. It is
///   recognised by its name, an ACP call's title and raw input, or a Codex
///   call's `server` and `tool` ([`is_browser_eval_call`]);
/// - for a name that says nothing about the tool: an empty one, an ACP call
///   without a title, an ACP kind, or a Codex approval method.
///
/// `tool_permission_request` carries the answer (`can_always_allow`), so the
/// card offers "Always allow" only when it is true.
pub fn can_always_allow(tool_name: &str, tool_input: &Value) -> bool {
    !(tool_name.trim().is_empty()
        || never_always_allowed(tool_name)
        || is_browser_eval_call(tool_name, tool_input)
        || is_acp_call_without_title(tool_input))
}

/// The words of a label, lowercase: every run of other characters is a
/// separator, so `mcp__fleet_browser__eval`, `fleet_browser: eval` and
/// `eval (fleet_browser MCP Server)` all give `fleet`, `browser` and `eval`.
fn label_words(label: &str) -> Vec<String> {
    label
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// Whether the words hold `fleet` followed by `browser`: the server's name,
/// `fleet_browser` or `fleet-browser`.
fn names_fleet_browser(words: &[String]) -> bool {
    words
        .windows(2)
        .any(|w| w[0] == "fleet" && w[1] == "browser")
}

/// Whether a label names the browser server's `eval` tool.
fn label_names_browser_eval(label: &str) -> bool {
    let words = label_words(label);
    names_fleet_browser(&words) && words.iter().any(|w| w == "eval")
}

/// Whether the call is the browser's `eval`, however its bridge reports it:
/// - a name or ACP title naming it ([`label_names_browser_eval`]);
/// - a name or ACP title with the word `eval` and a raw input that carries
///   a `script` string, as the browser's `eval` takes (another server's
///   `eval` tool shaped like it is asked about each time too);
/// - a Codex call whose `server` is the browser's and whose `tool` is `eval`,
///   at the top of its params or in its `item`.
fn is_browser_eval_call(tool_name: &str, input: &Value) -> bool {
    let tool_call = input.get("toolCall");
    let title = tool_call
        .and_then(|tc| tc.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if label_names_browser_eval(tool_name) || label_names_browser_eval(title) {
        return true;
    }
    let says_eval = |label: &str| label_words(label).iter().any(|w| w == "eval");
    let raw_input = tool_call.and_then(|tc| tc.get("rawInput")).unwrap_or(input);
    let has_script = raw_input.get("script").is_some_and(Value::is_string);
    if has_script && (says_eval(tool_name) || says_eval(title)) {
        return true;
    }
    [Some(input), input.get("item")]
        .into_iter()
        .flatten()
        .any(|v| {
            let field = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
            names_fleet_browser(&label_words(field("server")))
                && label_words(field("tool")) == ["eval"]
        })
}

/// The ACP tool kinds, which the ACP bridges pass as the name when a call
/// has no title.
fn is_acp_kind(name: &str) -> bool {
    matches!(
        name,
        "read"
            | "edit"
            | "delete"
            | "move"
            | "search"
            | "execute"
            | "think"
            | "fetch"
            | "switch_mode"
            | "other"
    )
}

/// An ACP permission request (it has a `toolCall`) whose call has no title,
/// so the name the bridge passed is only its kind or a fallback.
fn is_acp_call_without_title(input: &Value) -> bool {
    input.get("toolCall").is_some_and(|tc| {
        tc.get("title")
            .and_then(Value::as_str)
            .is_none_or(|title| title.trim().is_empty())
    })
}

/// Codex's approval methods, which its bridge passes as the name.
fn is_codex_method(name: &str) -> bool {
    name.ends_with("/requestApproval")
        || matches!(name, "execCommandApproval" | "applyPatchApproval")
}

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
    #[test]
    fn only_the_browsers_eval_is_never_always_allowed() {
        for name in [
            "mcp__fleet_browser__eval",
            "fleet_browser.eval",
            "fleet_browser_eval",
        ] {
            assert!(never_always_allowed(name), "{name}");
        }
        for name in [
            "mcp__fleet_browser__navigate",
            "mcp__fleet_browser__evaluate_later",
            "mcp__other__eval",
            "Bash",
            "eval",
            "",
        ] {
            assert!(!never_always_allowed(name), "{name}");
        }
    }

    /// An ACP `session/request_permission` params object.
    fn acp(tool_call: Value) -> Value {
        json!({ "sessionId": "s", "toolCall": tool_call, "options": [] })
    }

    #[test]
    fn the_browsers_eval_is_never_always_allowed_however_the_agent_reports_it() {
        let eval_calls = [
            // Claude: the MCP tool name.
            ("mcp__fleet_browser__eval", json!({ "script": "1" })),
            // ACP agents: a free-form title, sometimes with the raw input.
            (
                "fleet_browser: eval",
                acp(json!({ "title": "fleet_browser: eval", "kind": "other" })),
            ),
            (
                "eval (fleet_browser MCP Server)",
                acp(json!({ "title": "eval (fleet_browser MCP Server)", "kind": "other" })),
            ),
            (
                "eval",
                acp(json!({ "title": "eval", "kind": "other", "rawInput": { "script": "1" } })),
            ),
            // Codex: the server and tool, beside a generic method.
            (
                "mcpServer/toolCall/requestApproval",
                json!({ "server": "fleet_browser", "tool": "eval", "arguments": { "script": "1" } }),
            ),
            (
                "Run tool",
                json!({ "item": { "type": "mcpToolCall", "server": "fleet-browser", "tool": "eval" } }),
            ),
        ];
        for (name, input) in eval_calls {
            assert!(!can_always_allow(name, &input), "{name}: {input}");
        }
    }

    #[test]
    fn a_name_that_is_only_a_kind_or_a_protocol_method_is_never_always_allowed() {
        let generic = [
            // An ACP call without a title: its kind stands in.
            ("other", acp(json!({ "kind": "other" }))),
            ("execute", acp(json!({ "kind": "execute", "title": "" }))),
            ("custom", acp(json!({ "kind": "custom" }))),
            // Codex's approval methods.
            (
                "item/commandExecution/requestApproval",
                json!({ "command": "ls" }),
            ),
            ("item/fileChange/requestApproval", json!({})),
            ("execCommandApproval", json!({})),
            ("", json!({})),
        ];
        for (name, input) in generic {
            assert!(!can_always_allow(name, &input), "{name:?}: {input}");
        }
        // Calls with a real name still can be.
        for (name, input) in [
            ("Bash", json!({ "command": "ls" })),
            ("Read", json!({ "file_path": "x" })),
            (
                "mcp__fleet_browser__navigate",
                json!({ "url": "https://example.com" }),
            ),
            ("mcp__other__eval", json!({ "code": "1" })),
            (
                "Run tests",
                acp(json!({ "title": "Run tests", "kind": "execute" })),
            ),
        ] {
            assert!(can_always_allow(name, &input), "{name}: {input}");
        }
    }
}
