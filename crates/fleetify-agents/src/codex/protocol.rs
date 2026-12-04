//! The Codex app-server protocol, as the driver speaks it: the command line's
//! core, the V2 handshake up to a thread, and what its notifications and
//! items mean as [`BridgeEvent`]s.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use super::client::CodexClient;
use crate::BridgeEvent;

/// How long the handshake's steps may take.
pub const INIT_TIMEOUT_SECS: u64 = 30;

/// Effort picker → Codex model_reasoning_effort. `""` ⇒ don't pass the
/// `-c` override (use ~/.codex/config.toml's default).
pub fn effort_to_codex(effort: &str) -> &'static str {
    match effort {
        "low" => "low",
        "medium" => "medium",
        "high" | "extra_high" | "max" | "ultra_code" => "high",
        _ => "",
    }
}

/// V2 item kind → Claude-style tool name (faithful subset).
pub fn kind_to_tool_name(kind: &str) -> &'static str {
    match kind {
        "read" | "fileRead" | "file_read" => "Read",
        "edit" | "fileChange" | "file_change" => "Edit",
        "write" => "Write",
        "delete" => "Delete",
        "move" | "rename" => "Move",
        "exec" | "execute" | "commandExecution" | "command_execution" => "Bash",
        "search" | "fileSearch" | "file_search" => "Grep",
        "fetch" | "webFetch" | "web_fetch" => "WebFetch",
        "webSearch" | "web_search" => "WebSearch",
        "think" | "reasoning" => "Thinking",
        _ => "Tool",
    }
}

pub fn is_tool_kind(kind: &str) -> bool {
    matches!(
        kind,
        "read"
            | "fileRead"
            | "file_read"
            | "edit"
            | "fileChange"
            | "file_change"
            | "write"
            | "delete"
            | "move"
            | "rename"
            | "exec"
            | "execute"
            | "commandExecution"
            | "command_execution"
            | "search"
            | "fileSearch"
            | "file_search"
            | "fetch"
            | "webFetch"
            | "web_fetch"
            | "webSearch"
            | "web_search"
            | "mcpToolCall"
            | "dynamicToolCall"
    )
}

/// A V2 item's tool input, from the fields the app-server schema gives that
/// kind (a `commandExecution` carries `command` and `cwd`, not `input`).
pub fn v2_tool_input(kind: &str, item: &Value) -> Option<Value> {
    let keys: &[&str] = match kind {
        "commandExecution" => &["command", "cwd"],
        "fileChange" => &["changes"],
        "webSearch" => &["query"],
        _ => return None,
    };
    let fields: serde_json::Map<String, Value> = keys
        .iter()
        .filter_map(|k| item.get(*k).map(|v| ((*k).to_string(), v.clone())))
        .collect();
    (!fields.is_empty()).then_some(Value::Object(fields))
}

/// Pull a human-readable message out of a codex `error` notification or the
/// `turn.error` carried on a failed `turn/completed`. Both nest the API error
/// under `error.message`, which is itself usually a JSON-encoded error blob —
/// so unwrap the innermost `error.message` / `message` when present, else
/// return the raw string. `None` when there's no error (e.g. a successful turn,
/// where `turn.error` is absent or null). Without surfacing this, a failed turn
/// (e.g. an unsupported model) produced a silent empty reply.
pub fn extract_codex_error(obj: &Value) -> Option<String> {
    let raw = obj.get("error")?.get("message").and_then(|v| v.as_str())?;
    if let Ok(inner) = serde_json::from_str::<Value>(raw) {
        if let Some(m) = inner
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|v| v.as_str())
        {
            return Some(m.to_string());
        }
        if let Some(m) = inner.get("message").and_then(|v| v.as_str()) {
            return Some(m.to_string());
        }
    }
    Some(raw.to_string())
}

/// The event for a Codex error notification or failed turn: a sign-in card
/// when Codex says the login is missing or rejected
/// (`codexErrorInfo: "unauthorized"`), else the error message.
pub fn codex_failure_event(obj: &Value) -> Option<BridgeEvent> {
    let msg = extract_codex_error(obj)?;
    let unauthorized = obj
        .get("error")
        .and_then(|e| e.get("codexErrorInfo"))
        .and_then(|v| v.as_str())
        == Some("unauthorized");
    Some(if unauthorized {
        BridgeEvent::LoginRequired {
            provider: "codex-cli".into(),
            detail: Some(msg),
        }
    } else {
        BridgeEvent::sign_in_or_error("codex-cli", &msg, msg.clone())
    })
}

/// Does `account/read` say Codex has no login? `{"account": null,
/// "requiresOpenaiAuth": true}` when signed out (verified on codex 0.137).
/// A build without `account/read` (or any other shape) is not a "no".
pub fn codex_signed_out(account_read: &Value) -> bool {
    account_read.get("account").is_some_and(Value::is_null)
        && account_read
            .get("requiresOpenaiAuth")
            .and_then(Value::as_bool)
            .unwrap_or(true)
}

/// The cold-start error for a signed-out Codex, in Codex's own words
/// (`codex login status`); `sign_in_or_error` turns it into the sign-in card.
pub const CODEX_NOT_LOGGED_IN: &str = "Not logged in";

/// Codex's TUI `/review` has no prompt-text equivalent over the app-server, but
/// it maps to the `review/start` method. Recognise a bare `/review` and return
/// its `ReviewTarget` — the uncommitted working tree, the TUI's default,
/// `{ "type": "uncommittedChanges" }` (verified against a live app-server). Any
/// other message returns None so normal prompts pass through to `turn/start`.
pub fn codex_review_target(msg: &str) -> Option<Value> {
    if msg.trim() == "/review" {
        Some(json!({ "type": "uncommittedChanges" }))
    } else {
        None
    }
}

/// Prepend a system prompt (staff dispatch protocol, or a template's system
/// prompt) to the user message. Codex's app-server has no system-prompt slot —
/// the input-item text is the only channel — so when set we lead with it,
/// mirroring the agy/antigravity bridge. Empty/None leaves the message as-is.
pub fn compose_input_text(system_prompt: Option<&str>, message: &str) -> String {
    match system_prompt {
        Some(sp) if !sp.is_empty() => format!("{sp}\n\n---\n\n{message}"),
        _ => message.to_string(),
    }
}

/// What a new thread is opened with.
pub struct ThreadOpen<'a> {
    /// The session's own id, for the log.
    pub session_id: &'a str,
    /// The folder, as the app-server sees it.
    pub cwd: &'a str,
    /// The CLI's sandbox tier.
    pub sandbox: &'a str,
    /// The approval policy, fixed by the caller for the thread's life: the
    /// driver never changes it. [`ASK_APPROVAL_POLICY`] asks before every
    /// command.
    pub approval: &'a str,
    pub model: Option<&'a str>,
    /// The launch's `thread/start` config: the MCP servers. The host builds
    /// it, whole, and can put any entries of its own in it.
    pub config: Option<Value>,
}

/// The approval policy of a host that runs Codex in Ask mode only: Codex
/// asks before every command, a plain `touch` included. Under `on-request`
/// it runs the commands it considers safe without asking.
pub const ASK_APPROVAL_POLICY: &str = "untrusted";

/// The `codex app-server` arguments for `effort` (the effort picker's id):
/// stdio JSON-RPC, and the reasoning effort when one is chosen
/// ([`effort_to_codex`]). Everything else, the MCP servers included, rides
/// `thread/start`.
pub fn app_server_args(effort: &str) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "app-server".to_string(),
        "--listen".to_string(),
        "stdio://".to_string(),
    ];
    let codex_effort = effort_to_codex(effort);
    if !codex_effort.is_empty() {
        args.push("-c".to_string());
        args.push(format!("model_reasoning_effort={codex_effort}"));
    }
    args
}

/// The launch of a `codex app-server` with `effort`: the program the host
/// resolves, and [`app_server_args`].
pub fn app_server_launch(effort: &str) -> crate::transport::Launch {
    crate::transport::Launch::new("codex", app_server_args(effort))
}

/// The V2 handshake on a started app-server, up to its thread: initialize,
/// the `initialized` notification, a signed-out check, then `thread/start`
/// with `open.config`. Returns the thread id.
pub async fn open_thread(client: &CodexClient, open: ThreadOpen<'_>) -> Result<String> {
    let session_id = open.session_id;
    tracing::info!(target: "codex", %session_id, "codex: initialize START");
    tokio::time::timeout(
        std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        client.initialize("fleet", "0.1.0", Some("Fleet"), None),
    )
    .await
    .map_err(|_| {
        anyhow!(
            "Codex initialize timed out after {INIT_TIMEOUT_SECS}s. Try again, or run `codex app-server --listen stdio://` manually to debug."
        )
    })??;
    tracing::info!(target: "codex", %session_id, "codex: initialize OK");
    client.send_initialized().await?;
    // Ask before starting a turn: a signed-out Codex otherwise fails
    // mid-turn with a raw 401.
    if let Ok(Ok(account)) = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        client.call("account/read", json!({ "refreshToken": false })),
    )
    .await
    {
        if codex_signed_out(&account) {
            return Err(anyhow!(CODEX_NOT_LOGGED_IN));
        }
    }
    tracing::info!(target: "codex", %session_id, "codex: initialized notification sent, thread/start START");
    tokio::time::timeout(
        std::time::Duration::from_secs(INIT_TIMEOUT_SECS),
        client.thread_start(
            open.cwd,
            open.sandbox,
            open.approval,
            open.model,
            open.config,
        ),
    )
    .await
    .map_err(|_| anyhow!("Codex thread/start timed out after {INIT_TIMEOUT_SECS}s."))?
}

pub fn item_to_tool_start(params: &Value) -> Option<(String, String, Value)> {
    let item = params.get("item")?;
    let id = item
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return None;
    }
    let kind = item
        .get("kind")
        .and_then(|v| v.as_str())
        .or_else(|| item.get("type").and_then(|v| v.as_str()))
        .or_else(|| item.get("itemType").and_then(|v| v.as_str()))
        .unwrap_or("");
    if !is_tool_kind(kind) {
        return None;
    }
    let name = kind_to_tool_name(kind).to_string();
    let input = v2_tool_input(kind, item)
        .or_else(|| item.get("input").cloned())
        .or_else(|| item.get("params").cloned())
        .or_else(|| item.get("arguments").cloned())
        .unwrap_or_else(|| Value::Object(Default::default()));
    Some((id, name, input))
}

/// Split a unified-diff hunk body into `(removed, added)` line groups.
/// Faithful with `_parse_unified_diff` — strips `@@`/`---`/`+++` headers
/// and "\ No newline" lines, buckets `-`/`+` lines into the two groups,
/// drops context lines (would double-count and inflate both columns).
pub fn parse_unified_diff(patch: &str) -> (String, String) {
    if patch.is_empty() {
        return (String::new(), String::new());
    }
    let mut old_lines: Vec<&str> = Vec::new();
    let mut new_lines: Vec<&str> = Vec::new();
    for raw in patch.lines() {
        if raw.is_empty() {
            continue;
        }
        let first = raw.as_bytes()[0] as char;
        if first == '@' || first == '\\' {
            continue;
        }
        if raw.starts_with("---") || raw.starts_with("+++") {
            continue;
        }
        let body = match first {
            '-' | '+' | ' ' => &raw[1..],
            _ => raw,
        };
        match first {
            '-' => old_lines.push(body),
            '+' => new_lines.push(body),
            _ => {} // drop context
        }
    }
    (old_lines.join("\n"), new_lines.join("\n"))
}

/// Walk a V2 `changes[]` array and produce `(file_path, old, new)`.
/// Concatenates parsed diffs from each change so multi-hunk fileChanges
/// still render as one block; tolerates `oldText/newText` (and
/// snake_case) alongside `diff` for pre-release builds.
pub fn extract_diff_from_changes(changes: &Value) -> (String, String, String) {
    let Some(arr) = changes.as_array() else {
        return (String::new(), String::new(), String::new());
    };
    let mut file_path = String::new();
    let mut old_parts: Vec<String> = Vec::new();
    let mut new_parts: Vec<String> = Vec::new();
    for change in arr {
        let Some(obj) = change.as_object() else {
            continue;
        };
        if file_path.is_empty() {
            if let Some(p) = obj.get("path").and_then(|v| v.as_str()) {
                file_path = p.to_string();
            }
        }
        if let Some(diff) = obj.get("diff").and_then(|v| v.as_str()) {
            if !diff.is_empty() {
                let (o, n) = parse_unified_diff(diff);
                if !o.is_empty() {
                    old_parts.push(o);
                }
                if !n.is_empty() {
                    new_parts.push(n);
                }
            }
        }
        // V2 also sometimes surfaces oldText/newText alongside diff.
        for (old_k, new_k) in [("oldText", "newText"), ("old_text", "new_text")] {
            let has_either = obj.contains_key(old_k) || obj.contains_key(new_k);
            if has_either {
                if let Some(s) = obj.get(old_k).and_then(|v| v.as_str()) {
                    if !s.is_empty() {
                        old_parts.push(s.to_string());
                    }
                }
                if let Some(s) = obj.get(new_k).and_then(|v| v.as_str()) {
                    if !s.is_empty() {
                        new_parts.push(s.to_string());
                    }
                }
                break;
            }
        }
    }
    (file_path, old_parts.join("\n"), new_parts.join("\n"))
}

/// Build a ToolUpdate `input` patch from an item/started or
/// item/completed payload when it carries fileChange `changes[]`.
/// Returns None when there's nothing diff-shaped to surface.
pub fn item_to_tool_update(params: &Value) -> Option<(String, Value)> {
    let item = params.get("item")?;
    let id = item
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return None;
    }
    let changes = item.get("changes")?;
    let (path, old, new) = extract_diff_from_changes(changes);
    if path.is_empty() && old.is_empty() && new.is_empty() {
        return None;
    }
    let mut patch = serde_json::Map::new();
    if !path.is_empty() {
        patch.insert("file_path".into(), Value::String(path));
    }
    if !old.is_empty() {
        patch.insert("old_string".into(), Value::String(old));
    }
    if !new.is_empty() {
        patch.insert("new_string".into(), Value::String(new));
    }
    Some((id, Value::Object(patch)))
}

pub fn item_to_tool_end(params: &Value) -> Option<(String, String, bool)> {
    let item = params.get("item")?;
    let id = item
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if id.is_empty() {
        return None;
    }
    let kind = item
        .get("kind")
        .and_then(|v| v.as_str())
        .or_else(|| item.get("type").and_then(|v| v.as_str()))
        .or_else(|| item.get("itemType").and_then(|v| v.as_str()))
        .unwrap_or("");
    if !is_tool_kind(kind) {
        return None;
    }
    let status = item
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("completed");
    let exit_failed = item
        .get("exitCode")
        .and_then(|v| v.as_i64())
        .is_some_and(|code| code != 0);
    let is_error = matches!(status, "failed" | "error" | "declined") || exit_failed;
    let output = item
        .get("aggregatedOutput")
        .and_then(|v| v.as_str())
        .map(String::from)
        .or_else(|| {
            item.get("output")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .or_else(|| {
            // An MCP call's `result` (or `error`) is an object, not text.
            item.get("result")
                .or_else(|| item.get("error"))
                .filter(|v| !v.is_null())
                .map(|v| match v.as_str() {
                    Some(text) => text.to_string(),
                    None => v.to_string(),
                })
        })
        .or_else(|| {
            item.get("content")
                .and_then(|v| v.as_str())
                .map(String::from)
        })
        .unwrap_or_default();
    Some((id, output, is_error))
}
