//! Faithful port of `app/services/claude_bridge.py`. The stream-json
//! `parse_event` is pure + unit-tested (fidelity-critical); `ClaudeBridge`
//! drives the `claude` subprocess around it. `--mcp-config` injection and
//! `calculate_cost` fallback are Phase 4/3 (explicit, not silent).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::Mutex;

use super::BridgeEvent;

#[derive(Default)]
struct ToolBuf {
    tool_id: String,
    json: String,
    input: Map<String, Value>,
}

/// Per-turn parse state (parity with the ClaudeBridge instance flags).
pub struct ParseState {
    pub our_session_id: String,
    pub claude_session_id: Option<String>,
    model: Option<String>,
    streamed_any_text: bool,
    streamed_any_thinking: bool,
    streamed_tool_ids: HashSet<String>,
    tool_input_buffers: HashMap<i64, ToolBuf>,
    tool_states: HashMap<String, Value>, // tool_id → last input
    /// the main conversation's last request: its input (with cache) and its output, which is
    /// what the model holds when the turn ends (sub-agents' requests are left out)
    last_request_in: Option<u64>,
    last_request_out: u64,
    /// the thinking estimate last passed on, so it is sent in steps rather than per delta
    thinking_sent: u64,
    /// Text of a `<synthetic>` assistant message (one the CLI writes itself,
    /// such as "API Error: …"), held until the `result` says whether the
    /// turn failed: an error is reported once as an error, anything else is
    /// shown as text.
    synthetic_text: Option<String>,
    /// This turn ended in a sign-in failure, already sent as `LoginRequired`.
    pub login_required: bool,
}

impl ParseState {
    pub fn new(our_session_id: impl Into<String>) -> Self {
        Self {
            our_session_id: our_session_id.into(),
            claude_session_id: None,
            model: None,
            streamed_any_text: false,
            streamed_any_thinking: false,
            streamed_tool_ids: HashSet::new(),
            tool_input_buffers: HashMap::new(),
            tool_states: HashMap::new(),
            last_request_in: None,
            last_request_out: 0,
            thinking_sent: 0,
            synthetic_text: None,
            login_required: false,
        }
    }
}

/// The joined text blocks of an `assistant` event.
fn assistant_text(event: &Value) -> String {
    event
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_array())
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
                .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// Does this Claude Code message say "sign in" (a `/login` or a fresh
/// `claude auth login` fixes it)? A bad *external* credential
/// (`ANTHROPIC_API_KEY`: "Invalid API key · Fix external API key") is the
/// same error code, but signing in doesn't fix it, so it doesn't count.
/// Neither does a rejected key ("401 invalid x-api-key").
fn asks_to_sign_in(text: &str) -> bool {
    if text.contains("Fix external") {
        return false;
    }
    let t = text.to_ascii_lowercase();
    t.contains("/login")
        || t.contains("claude auth login")
        || t.contains("sign in again")
        // A claude.ai login that expired or was revoked and couldn't be
        // refreshed: "OAuth session expired and could not be refreshed"
        // (it names no fix, but a new sign-in is the fix).
        || (t.contains("oauth") && (t.contains("expired") || t.contains("revoked")))
}

/// The text of a Claude Code sign-in failure, or `None`. Claude Code reports
/// it as a synthetic assistant message flagged
/// `"error": "authentication_failed"` (with `is_api_error_message`), e.g.
/// "Not logged in · Please run /login", "Login expired · Please run /login",
/// "OAuth token revoked · Please run /login" (verified on Claude Code 2.1),
/// "Failed to authenticate: OAuth session expired and could not be
/// refreshed" (2.1.332).
pub fn sign_in_failure(event: &Value) -> Option<String> {
    let flagged = event.get("error").and_then(|e| e.as_str()) == Some("authentication_failed")
        || event.get("is_api_error_message").and_then(|b| b.as_bool()) == Some(true);
    if !flagged {
        return None;
    }
    let text = assistant_text(event);
    asks_to_sign_in(&text).then_some(text)
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(String::from)
}

/// Self-heal an orphaned resume target in a built `claude` argv: replace the
/// `--resume <id>` pair with a single `--continue`. `--continue` resumes the
/// most-recent conversation in the working directory (preserving context),
/// where `--resume <id>` would hard-fail with "No conversation found" when
/// the transcript is gone. No-op (returned unchanged) when the argv has no
/// `--resume`.
fn swap_resume_for_continue(mut cmd: Vec<String>) -> Vec<String> {
    if let Some(i) = cmd.iter().position(|a| a == "--resume") {
        cmd.remove(i); // drop "--resume"
        if i < cmd.len() {
            cmd.remove(i); // drop its <id> value
        }
        cmd.insert(i, "--continue".to_string());
    }
    cmd
}

/// Drop the `--resume <id>` pair entirely, leaving NO resume flag — the turn
/// starts a fresh conversation. Used when the session is running under a
/// different account's `CLAUDE_CONFIG_DIR`: the conversation lives in another
/// account's config dir, so neither `--resume` nor `--continue` (which would
/// grab an unrelated recent conversation) is right; start clean in this account.
fn drop_resume(mut cmd: Vec<String>) -> Vec<String> {
    if let Some(i) = cmd.iter().position(|a| a == "--resume") {
        cmd.remove(i); // drop "--resume"
        if i < cmd.len() {
            cmd.remove(i); // drop its <id> value
        }
    }
    cmd
}

/// What the user is told when a session that has to stay on its CLI
/// conversation finds no transcript of it ([`ResumeDecision::Fail`]).
pub const MISSING_CONVERSATION: &str =
    "The Claude Code conversation for this session wasn't found on this computer.";

/// What a turn does about the conversation it is to resume
/// ([`resume_decision`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeDecision {
    /// Resume it (`--resume <id>`): its transcript is there.
    Keep,
    /// Continue the newest conversation in the folder instead (`--continue`).
    Continue,
    /// Start a new conversation: neither flag.
    Drop,
    /// Fail the turn with [`MISSING_CONVERSATION`], and start no CLI.
    Fail,
}

/// What a turn does about the conversation it is to resume.
///
/// - `present` says the conversation's transcript was found.
/// - `account_scoped` says the turn runs under an account with a config dir
///   of its own, which is where the transcript was looked for. `--continue`
///   would pick up whatever conversation that account had last in the
///   folder, so without a transcript the turn starts a new one.
/// - `keep_upstream` says the session has to stay on this conversation
///   ([`ClaudeBridge::keep_upstream`]). Both ways of going on without the
///   transcript put the session on another conversation, so such a session
///   takes neither.
pub fn resume_decision(present: bool, account_scoped: bool, keep_upstream: bool) -> ResumeDecision {
    if present {
        ResumeDecision::Keep
    } else if keep_upstream {
        ResumeDecision::Fail
    } else if account_scoped {
        ResumeDecision::Drop
    } else {
        ResumeDecision::Continue
    }
}

/// The events of a turn that ends before its CLI is started: the error, then
/// the `done` that closes every turn.
fn failed_turn(error: &str) -> tokio::sync::mpsc::Receiver<BridgeEvent> {
    let events = [
        BridgeEvent::Error {
            error: error.into(),
        },
        BridgeEvent::Status {
            status: "done".into(),
        },
    ];
    // The channel holds them all, so no send waits for the receiver.
    let (tx, rx) = tokio::sync::mpsc::channel(events.len());
    for event in events {
        let _ = tx.try_send(event);
    }
    rx
}

/// Most of claude's stderr kept for the error the turn reports.
const STDERR_KEEP: usize = 64 * 1024;

/// Read the CLI's stderr to EOF so it never blocks on a full pipe, keeping
/// the last [`STDERR_KEEP`] bytes: the line that explains a failure comes
/// at the end.
async fn read_stderr_capped(mut pipe: tokio::process::ChildStderr) -> String {
    use tokio::io::AsyncReadExt;
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                kept.extend_from_slice(&chunk[..n]);
                if kept.len() > 2 * STDERR_KEEP {
                    kept.drain(..kept.len() - STDERR_KEEP);
                }
            }
        }
    }
    if kept.len() > STDERR_KEEP {
        kept.drain(..kept.len() - STDERR_KEEP);
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// Parse one stream-json event → normalized events (1:1 with `_parse_event`).
pub fn parse_event(event: &Value, st: &mut ParseState) -> Vec<BridgeEvent> {
    let mut out = Vec::new();
    let etype = event.get("type").and_then(|x| x.as_str()).unwrap_or("");

    match etype {
        "system" => {
            let subtype = event.get("subtype").and_then(|x| x.as_str()).unwrap_or("");
            if subtype == "init" {
                let sid = s(event, "session_id");
                if let Some(ref id) = sid {
                    st.claude_session_id = Some(id.clone());
                }
                let model = s(event, "model");
                if let Some(ref m) = model {
                    st.model = Some(m.clone());
                }
                let tools_count = event
                    .get("tools")
                    .and_then(|x| x.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                out.push(BridgeEvent::Init {
                    session_id: st.our_session_id.clone(),
                    claude_session_id: sid,
                    model: model.unwrap_or_else(|| "unknown".into()),
                    tools_count,
                });
                // what the session runs with: its CLI, permission mode, MCP servers and their status, and what it has
                let names = |k: &str| -> Vec<Value> {
                    event
                        .get(k)
                        .and_then(|x| x.as_array())
                        .map(|a| {
                            a.iter()
                                .map(|x| x.get("name").cloned().unwrap_or_else(|| x.clone()))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                out.push(BridgeEvent::Env {
                    detail: json!({
                        "version": event.get("claude_code_version"),
                        "permission_mode": event.get("permissionMode"),
                        "output_style": event.get("output_style"),
                        "mcp": event.get("mcp_servers").cloned().unwrap_or(json!([])),
                        "tools": names("tools"),
                        "skills": names("skills"),
                        "plugins": names("plugins"),
                        "agents": names("agents"),
                        "slash_commands": event.get("slash_commands").and_then(|x| x.as_array()).map(|a| a.len()),
                    }),
                });
                // how this account is billed: a claude.ai login (subscription) or an API key
                if let Some(billing) =
                    super::usage::claude_billing(event.get("apiKeySource").and_then(|x| x.as_str()))
                {
                    out.push(BridgeEvent::Usage {
                        provider: "claude".into(),
                        billing: Some(billing.into()),
                        plan: None,
                        windows: json!([]),
                    });
                }
            } else if subtype == "api_retry" {
                out.push(BridgeEvent::Live {
                    kind: "retry".into(),
                    detail: json!({
                        "attempt": event.get("attempt"),
                        "max": event.get("max_retries"),
                        "delay_ms": event.get("retry_delay_ms"),
                        "error": event.get("error"),
                        "status": event.get("error_status"),
                    }),
                });
            } else if subtype == "status" {
                // compacting the conversation, and how it ended; a plain request clears what was shown
                let status = event.get("status").and_then(|x| x.as_str());
                if status == Some("compacting") {
                    out.push(BridgeEvent::Live {
                        kind: "compacting".into(),
                        detail: json!({}),
                    });
                } else if let Some(r) = event.get("compact_result").and_then(|x| x.as_str()) {
                    out.push(BridgeEvent::Live {
                        kind: "compacted".into(),
                        detail: json!({ "ok": r == "success", "error": event.get("compact_error") }),
                    });
                } else {
                    out.push(BridgeEvent::Live {
                        kind: "idle".into(),
                        detail: json!({}),
                    });
                }
            } else if subtype == "model_refusal_fallback" {
                out.push(BridgeEvent::Live {
                    kind: "fallback".into(),
                    detail: json!({ "from": event.get("original_model"), "to": event.get("fallback_model") }),
                });
            } else if subtype == "thinking_tokens" {
                // passed on in steps of 500 tokens: it arrives with every thinking delta
                let n = event
                    .get("estimated_tokens")
                    .and_then(|x| x.as_u64())
                    .unwrap_or(0);
                if n >= st.thinking_sent + 500 || (n > 0 && st.thinking_sent == 0) {
                    st.thinking_sent = n;
                    out.push(BridgeEvent::Live {
                        kind: "thinking".into(),
                        detail: json!({ "tokens": n }),
                    });
                }
            } else if subtype == "compact_boundary" {
                let meta = event.get("compact_metadata").cloned().unwrap_or(json!({}));
                out.push(BridgeEvent::CompactBoundary {
                    compact_metadata: json!({
                        "pre_tokens": meta.get("pre_tokens"),
                        "trigger": meta.get("trigger"),
                    }),
                });
            }
        }
        "stream_event" => {
            let inner = event.get("event").cloned().unwrap_or(json!({}));
            let it = inner.get("type").and_then(|x| x.as_str()).unwrap_or("");
            // the context the main conversation holds: its last request's input, then that request's output
            if event.get("parent_tool_use_id").is_none_or(|p| p.is_null()) {
                let n = |u: &Value, k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
                if it == "message_start" {
                    if let Some(u) = inner.get("message").and_then(|m| m.get("usage")) {
                        st.last_request_in = Some(
                            n(u, "input_tokens")
                                + n(u, "cache_read_input_tokens")
                                + n(u, "cache_creation_input_tokens"),
                        );
                        st.last_request_out = 0;
                    }
                } else if it == "message_delta" {
                    if let Some(u) = inner.get("usage") {
                        st.last_request_out = n(u, "output_tokens");
                    }
                }
            }
            if it == "content_block_start" {
                let block = inner.get("content_block").cloned().unwrap_or(json!({}));
                if block.get("type").and_then(|x| x.as_str()) == Some("tool_use") {
                    let tool_id =
                        s(&block, "id").unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                    let name = s(&block, "name").unwrap_or_else(|| "unknown".into());
                    let initial = block.get("input").cloned().unwrap_or(json!({}));
                    let idx = inner.get("index").and_then(|x| x.as_i64()).unwrap_or(-1);
                    let input_map = initial.as_object().cloned().unwrap_or_default();
                    st.tool_input_buffers.insert(
                        idx,
                        ToolBuf {
                            tool_id: tool_id.clone(),
                            json: String::new(),
                            input: input_map,
                        },
                    );
                    st.streamed_tool_ids.insert(tool_id.clone());
                    st.tool_states.insert(tool_id.clone(), initial.clone());
                    out.push(BridgeEvent::ToolStart {
                        tool_id,
                        name,
                        input: initial,
                    });
                }
            } else if it == "content_block_delta" {
                let delta = inner.get("delta").cloned().unwrap_or(json!({}));
                match delta.get("type").and_then(|x| x.as_str()).unwrap_or("") {
                    "text_delta" => {
                        if let Some(c) = s(&delta, "text").filter(|c| !c.is_empty()) {
                            st.streamed_any_text = true;
                            out.push(BridgeEvent::MessageDelta { text: c });
                        }
                    }
                    "thinking_delta" => {
                        if let Some(c) = s(&delta, "thinking").filter(|c| !c.is_empty()) {
                            st.streamed_any_thinking = true;
                            out.push(BridgeEvent::Thinking { text: c });
                        }
                    }
                    "input_json_delta" => {
                        let idx = inner.get("index").and_then(|x| x.as_i64()).unwrap_or(-1);
                        if let Some(buf) = st.tool_input_buffers.get_mut(&idx) {
                            if let Some(pj) = s(&delta, "partial_json") {
                                buf.json.push_str(&pj);
                            }
                        }
                    }
                    _ => {}
                }
            } else if it == "content_block_stop" {
                let idx = inner.get("index").and_then(|x| x.as_i64()).unwrap_or(-1);
                if let Some(buf) = st.tool_input_buffers.remove(&idx) {
                    if !buf.json.is_empty() {
                        if let Ok(Value::Object(parsed)) = serde_json::from_str::<Value>(&buf.json)
                        {
                            let mut input = buf.input.clone();
                            input.extend(parsed);
                            let iv = Value::Object(input);
                            st.tool_states.insert(buf.tool_id.clone(), iv.clone());
                            out.push(BridgeEvent::ToolUpdate {
                                tool_id: buf.tool_id,
                                input: iv,
                            });
                        }
                    }
                }
            }
        }
        "assistant" => {
            // Signed out: hand the user a sign-in card instead of showing
            // Claude Code's "Please run /login" as if it were the reply.
            if let Some(detail) = sign_in_failure(event) {
                if !st.login_required {
                    st.login_required = true;
                    out.push(BridgeEvent::LoginRequired {
                        provider: "claude-code".into(),
                        detail: Some(detail),
                    });
                }
                return out;
            }
            let blocks = event
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default();
            let synthetic = event
                .get("message")
                .and_then(|m| m.get("model"))
                .and_then(|m| m.as_str())
                == Some("<synthetic>");
            for block in blocks {
                match block.get("type").and_then(|x| x.as_str()).unwrap_or("") {
                    "text" if synthetic => {
                        if let Some(text) = s(&block, "text").filter(|t| !t.is_empty()) {
                            st.synthetic_text = Some(text);
                        }
                    }
                    "text" => {
                        if st.streamed_any_text {
                            continue;
                        }
                        out.push(BridgeEvent::MessageDelta {
                            text: s(&block, "text").unwrap_or_default(),
                        });
                    }
                    "thinking" => {
                        if st.streamed_any_thinking {
                            continue;
                        }
                        out.push(BridgeEvent::Thinking {
                            text: s(&block, "thinking").unwrap_or_default(),
                        });
                    }
                    "tool_use" => {
                        let tool_id =
                            s(&block, "id").unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                        let name = s(&block, "name").unwrap_or_else(|| "unknown".into());
                        let input = block.get("input").cloned().unwrap_or(json!({}));
                        if st.streamed_tool_ids.contains(&tool_id) {
                            let prev = st.tool_states.get(&tool_id).cloned().unwrap_or(json!({}));
                            if input.is_object()
                                && !input.as_object().unwrap().is_empty()
                                && input != prev
                            {
                                st.tool_states.insert(tool_id.clone(), input.clone());
                                out.push(BridgeEvent::ToolUpdate { tool_id, input });
                            }
                            continue;
                        }
                        st.tool_states.insert(tool_id.clone(), input.clone());
                        out.push(BridgeEvent::ToolStart {
                            tool_id,
                            name,
                            input,
                        });
                    }
                    "tool_result" => {
                        let tool_id = s(&block, "tool_use_id").unwrap_or_default();
                        let content = block.get("content").cloned().unwrap_or(json!(""));
                        let output = if let Some(arr) = content.as_array() {
                            arr.iter()
                                .map(|c| {
                                    c.get("text")
                                        .and_then(|t| t.as_str())
                                        .map(String::from)
                                        .unwrap_or_else(|| c.to_string())
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        } else if let Some(t) = content.as_str() {
                            t.to_string()
                        } else {
                            content.to_string()
                        };
                        let is_error = block
                            .get("is_error")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false);
                        out.push(BridgeEvent::ToolEnd {
                            tool_id,
                            output,
                            is_error,
                        });
                    }
                    _ => {}
                }
            }
        }
        // Claude Code streams tool outputs back as a `user` message whose
        // content array holds `tool_result` blocks. Without this arm the
        // outputs are dropped: the assistant message persists 23 tool_use
        // blocks but 0 tool_result blocks → cards show commands, no output.
        "user" => {
            let blocks = event
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default();
            for block in blocks {
                if block.get("type").and_then(|x| x.as_str()) != Some("tool_result") {
                    continue;
                }
                let tool_id = s(&block, "tool_use_id").unwrap_or_default();
                let content = block.get("content").cloned().unwrap_or(json!(""));
                let output = if let Some(arr) = content.as_array() {
                    arr.iter()
                        .map(|c| {
                            c.get("text")
                                .and_then(|t| t.as_str())
                                .map(String::from)
                                .unwrap_or_else(|| c.to_string())
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                } else if let Some(t) = content.as_str() {
                    t.to_string()
                } else {
                    content.to_string()
                };
                let is_error = block
                    .get("is_error")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                out.push(BridgeEvent::ToolEnd {
                    tool_id,
                    output,
                    is_error,
                });
            }
        }
        // the plan's usage windows, sent when they change (subscriptions)
        "rate_limit_event" => {
            if let Some(info) = event.get("rate_limit_info").filter(|v| v.is_object()) {
                out.push(BridgeEvent::Usage {
                    provider: "claude".into(),
                    billing: None,
                    plan: None,
                    windows: json!([super::usage::claude_window(info)]),
                });
            }
        }
        "result" => {
            if st.login_required {
                return out; // nothing ran; there's no cost to report
            }
            // Builds that don't flag the assistant message still end with an
            // error result carrying the same "Please run /login" text.
            if event.get("is_error").and_then(|b| b.as_bool()) == Some(true) {
                let text = s(event, "result").unwrap_or_default();
                if asks_to_sign_in(&text) {
                    st.login_required = true;
                    out.push(BridgeEvent::LoginRequired {
                        provider: "claude-code".into(),
                        detail: Some(text),
                    });
                    return out;
                }
            }
            let usage = event.get("usage").cloned().unwrap_or(json!({}));
            let g = |k: &str| usage.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
            let input_tokens = g("input_tokens");
            let output_tokens = g("output_tokens");
            let cache_read = g("cache_read_input_tokens");
            let cache_write = g("cache_creation_input_tokens");
            // calculate_cost fallback when total_cost_usd is 0 (parity with
            // the Python bridge: "use Claude's reported cost, fall back to
            // calculation"). Pricing table lives in services::pricing.
            let reported = event
                .get("total_cost_usd")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            let cost_usd = if reported > 0.0 {
                reported
            } else if let Some(m) = &st.model {
                crate::services::pricing::calculate_cost(
                    m,
                    input_tokens,
                    output_tokens,
                    cache_read,
                    cache_write,
                )
            } else {
                0.0
            };
            // how the turn went: its times, its model calls, why it stopped, what was denied, its tokens per model
            let models: Vec<Value> = event
                .get("modelUsage")
                .and_then(|m| m.as_object())
                .map(|m| {
                    m.iter()
                        .map(|(name, u)| {
                            let n = |k: &str| u.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
                            json!({
                                "model": name,
                                "input": n("inputTokens"),
                                "output": n("outputTokens"),
                                "cache_read": n("cacheReadInputTokens"),
                                "cache_write": n("cacheCreationInputTokens"),
                                "web_searches": n("webSearchRequests"),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let denied: Vec<Value> = event
                .get("permission_denials")
                .and_then(|d| d.as_array())
                .map(|d| {
                    d.iter()
                        .filter_map(|x| x.get("tool_name").cloned())
                        .collect()
                })
                .unwrap_or_default();
            if event.get("duration_ms").is_some() {
                out.push(BridgeEvent::TurnStats {
                    detail: json!({
                        "duration_ms": event.get("duration_ms"),
                        "api_ms": event.get("duration_api_ms"),
                        "ttft_ms": event.get("ttft_ms"),
                        "turns": event.get("num_turns"),
                        "stop_reason": event.get("stop_reason"),
                        "is_error": event.get("is_error"),
                        "denied": denied,
                        "models": models,
                    }),
                });
            }
            // how full the context window is now: the model's window from `modelUsage`
            // (the main model's, else the largest), against the last request's tokens
            let model_usage = event.get("modelUsage").and_then(|m| m.as_object());
            let window = model_usage.and_then(|m| {
                st.model
                    .as_ref()
                    .and_then(|name| m.get(name))
                    .and_then(|u| u.get("contextWindow"))
                    .and_then(|x| x.as_u64())
                    .or_else(|| {
                        m.values()
                            .filter_map(|u| u.get("contextWindow").and_then(|x| x.as_u64()))
                            .max()
                    })
            });
            if let (Some(window), Some(used_in)) = (window, st.last_request_in) {
                if window > 0 {
                    out.push(BridgeEvent::Context {
                        used: used_in + st.last_request_out,
                        window,
                    });
                }
            }
            out.push(BridgeEvent::Cost {
                usage: json!({
                    "input_tokens": input_tokens,
                    "output_tokens": output_tokens,
                    "cache_read_tokens": cache_read,
                    "cache_write_tokens": cache_write,
                }),
                cost_usd,
                model: st.model.clone().unwrap_or_else(|| "unknown".into()),
            });
            let synthetic = st.synthetic_text.take();
            if event.get("is_error").and_then(|x| x.as_bool()) == Some(true) {
                // The CLI exits 1 with an empty stderr after this, so this
                // is the only place the reason shows up.
                let error = s(event, "result")
                    .filter(|r| !r.trim().is_empty())
                    .or(synthetic)
                    .unwrap_or_else(|| {
                        let subtype = s(event, "subtype").unwrap_or_else(|| "error".into());
                        format!("Claude Code ended the turn with an error ({subtype})")
                    });
                out.push(BridgeEvent::Error { error });
            } else if let Some(text) = synthetic.filter(|_| !st.streamed_any_text) {
                out.push(BridgeEvent::MessageDelta { text });
            }
        }
        _ => {}
    }
    out
}

/// Faithful port of `STAFF_SUBAGENTS` from `sdk_bridge.py:101-162`.
/// Drives the staff session's `--agents <json>` flag so the model's
/// `Agent` tool can dispatch to one of five named subagents
/// (`code-reviewer`, `bug-fixer`, `test-writer`, `researcher`,
/// `architect`). Built lazily once per process — the JSON is large
/// and not interesting to re-serialise per turn.
fn staff_subagents_json() -> &'static serde_json::Value {
    static AGENTS: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    AGENTS.get_or_init(|| {
        serde_json::json!({
            "code-reviewer": {
                "description": "Review code for quality, security, and performance",
                "prompt": "You are an expert code reviewer. Analyze code for:\n\
                           - Security vulnerabilities\n\
                           - Performance bottlenecks\n\
                           - Code quality and maintainability\n\
                           Be specific, cite file paths and line numbers, give actionable feedback.",
                "tools": ["Read", "Glob", "Grep"],
                "model": "claude-sonnet-4-6",
            },
            "bug-fixer": {
                "description": "Find root causes of bugs and propose targeted fixes",
                "prompt": "You are an expert debugger. Given a bug:\n\
                           1. Trace the code path to find the root cause\n\
                           2. Propose a minimal, targeted fix\n\
                           3. Explain why it works and what it prevents",
                "tools": ["Read", "Glob", "Grep", "Bash"],
                "model": "claude-sonnet-4-6",
            },
            "test-writer": {
                "description": "Write comprehensive tests with good edge case coverage",
                "prompt": "You are a testing expert. Write:\n\
                           - Unit tests for individual functions\n\
                           - Integration tests for APIs and components\n\
                           - Edge cases and error conditions\n\
                           Follow the project's existing test patterns and framework.",
                "tools": ["Read", "Write", "Bash", "Glob"],
                "model": "claude-sonnet-4-6",
            },
            "researcher": {
                "description": "Research topics, libraries, APIs, and best practices",
                "prompt": "You are a research assistant. Investigate by:\n\
                           - Searching the web for current information\n\
                           - Reading documentation and source code\n\
                           - Synthesizing findings into actionable summaries\n\
                           Be concise and focus on practical information relevant to the task.",
                "tools": ["WebSearch", "WebFetch", "Read"],
                "model": "claude-sonnet-4-6",
            },
            "architect": {
                "description": "Design system architecture, APIs, and data models",
                "prompt": "You are a software architect. Design:\n\
                           - System architecture with component diagrams (ASCII)\n\
                           - API contracts and data models\n\
                           - Database schemas\n\
                           - Component interactions and data flows\n\
                           Focus on scalability, maintainability, and simplicity.",
                "tools": ["Read", "Glob", "Grep"],
                "model": "claude-opus-4-7",
            },
        })
    })
}

/// Effort picker → Claude CLI `--effort` level. Returns `None` when the
/// model has no effort lever (Haiku) or no effort was chosen. Claude Code
/// auto-falls-back for levels a model doesn't support (e.g. xhigh→high on
/// Sonnet), so we only special-case Haiku + the empty/unknown input.
fn effort_to_claude(effort: &str, model: &str) -> Option<&'static str> {
    if model.contains("haiku") {
        return None;
    }
    match effort {
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        "extra_high" => Some("xhigh"),
        "max" => Some("max"),
        // ULTRA CODE is a Fleetify-only top tier; Claude has no reasoning level
        // above `max`, so it maps to max (its distinct identity is UI-only).
        "ultra_code" => Some("max"),
        _ => None,
    }
}

/// Shorten claude-code's stderr for the dev-terminal log line: at most 2048
/// bytes, backed off to a character boundary, with the dropped byte count.
fn stderr_log_preview(t: &str) -> String {
    let head = fleetify_core::text::prefix_within_bytes(t, 2048);
    if head.len() < t.len() {
        format!("{head}…[truncated {}b]", t.len() - head.len())
    } else {
        t.to_string()
    }
}

/// The `--mcp-config` file of one turn. It holds the internal secret and
/// saved auth headers, so on Unix only this user can read it (0600, from
/// before its first byte); on Windows the per-user temp directory is
/// private already. Dropping it removes the file: the turn's reader task
/// drops it once the CLI has exited, and a turn that fails before that
/// drops it on the way out.
struct McpConfigFile(PathBuf);

impl McpConfigFile {
    /// Writes `config` to a new `fleetify-mcp-<uuid>.json` in `dir`.
    fn create_in(dir: &Path, config: &Value) -> std::io::Result<Self> {
        let path = dir.join(format!("fleetify-mcp-{}.json", uuid::Uuid::new_v4()));
        let mut options = std::fs::OpenOptions::new();
        // A new file only: never one that exists, nor one a link points at.
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        // Ours from here, so a failed write removes it too.
        let created = Self(path);
        std::io::Write::write_all(&mut file, config.to_string().as_bytes())?;
        Ok(created)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for McpConfigFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0) {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(target: "claude-code", "removing the turn's MCP config failed: {e}");
            }
        }
    }
}

/// What the model is told about the `ask_user` tool that replaces
/// AskUserQuestion.
const ASK_USER_PROMPT: &str = "When you need the user to choose between options or clarify an \
     ambiguous decision, call the `ask_user` tool \
     (mcp__fleet_permission__ask_user) with a `questions` array (1-4 \
     questions, each with question/header/options[label+description]). \
     NEVER use AskUserQuestion — it is disabled here. `ask_user` renders \
     an interactive card in the app and returns the user's selection.";

/// Claude's MCP tool timeout (`MCP_TOOL_TIMEOUT`, ms) for a session with
/// attached servers: a day, so a server tool waiting on the user's answer
/// isn't cut off.
const SERVER_MCP_TOOL_TIMEOUT_MS: u64 = 86_400_000;

/// Drives the `claude` subprocess. `--mcp-config` injection is Phase 4.
pub struct ClaudeBridge {
    pub session_id: String,
    pub project_path: String,
    pub claude_session_id: Option<String>,
    /// The session has to stay on the conversation `claude_session_id`
    /// names: it mirrors a CLI session of the user's
    /// (`cli_sessions::is_terminal_linked`). A turn then resumes that
    /// conversation or fails ([`resume_decision`]), and leaves the name the
    /// user gave it alone ([`ClaudeBridge::build_command`]). Off by default.
    pub keep_upstream: bool,
    pub permission_mode: String,
    pub effort: String,
    pub model_name: Option<String>,
    pub session_title: Option<String>,
    pub system_prompt: Option<String>,
    pub session_mode: String,
    /// Staff agent (`Session.title == "Staff Agent"`) gets a constrained
    /// tool set (Agent / WebSearch / WebFetch) + the Fleet text-protocol
    /// dispatch system prompt. Non-staff agents get the full tool set
    /// plus the `fleet_dispatch` MCP so they can route subtasks via
    /// `mcp__fleet_dispatch__dispatch_to_agent`. See
    /// `services::staff_prompt::build` for the prompt itself and
    /// `build_mcp_config` for the MCP filtering.
    pub is_staff: bool,
    /// Builtin template id (e.g. `"reverse_engineering"`). When set,
    /// the template's `extra_mcp_servers` opt the session into extra
    /// stdio MCPs (`fleet_reveng` etc.) beyond the baseline
    /// memory+dispatch. Matches `Session.agent_template`.
    pub agent_template: Option<String>,
    /// When set, this bridge mounts `fleet_permission` (an in-process
    /// MCP-over-HTTP server on the backend, NOT a sidecar binary) and
    /// passes `--permission-prompt-tool mcp__fleet_permission__permission_prompt`
    /// so the CLI routes every tool prompt through Fleetify's WS dialog
    /// instead of stalling in headless mode. Storing the handler here is
    /// informational only — the actual lookup at prompt time happens via
    /// the AppState `permission_registry` keyed by `session_id`.
    pub permission_handler: Option<super::permission::PermissionHandler>,
    /// Disable the built-in AskUserQuestion (it can't render headlessly and its
    /// `--permission-prompt-tool` hook was removed in Claude Code 2.1.x) and
    /// route interactive questions to the in-process `ask_user` MCP tool
    /// (served by `fleet_permission`). Independent of `permission_handler` —
    /// staff agents ask the user too, with no per-tool approval dialog.
    pub ask_user_enabled: bool,
    /// The MCP entries of the servers attached to the session (none for
    /// staff or a container turn), mounted as `server_<slug>`. With any, a
    /// server tool under the `ask` policy waits on the user inside its MCP
    /// call, so the CLI's MCP tool timeout is raised to a day
    /// ([`SERVER_MCP_TOOL_TIMEOUT_MS`]).
    pub servers: Vec<crate::services::mcp_dispatch::ServerEntry>,
    /// What the model is told about the attached servers
    /// (`services::remote::context`), appended to the system prompt with
    /// their MCP entries; empty for none.
    pub servers_prompt: String,
    child: Arc<Mutex<Option<Child>>>,
    aborted: Arc<std::sync::atomic::AtomicBool>,
}

impl ClaudeBridge {
    pub fn new(session_id: impl Into<String>, project_path: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            project_path: project_path.into(),
            claude_session_id: None,
            keep_upstream: false,
            permission_mode: "default".into(),
            effort: String::new(),
            model_name: None,
            session_title: None,
            system_prompt: None,
            session_mode: "new".into(),
            is_staff: false,
            agent_template: None,
            permission_handler: None,
            ask_user_enabled: false,
            servers: Vec::new(),
            servers_prompt: String::new(),
            child: Arc::new(Mutex::new(None)),
            aborted: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// Attach a Fleetify permission handler. The bridge then injects
    /// the `fleet_permission` stdio MCP into `--mcp-config` and passes
    /// `--permission-prompt-tool` so the CLI routes prompts through
    /// it. Builder shape matches Gemini/Codex bridges.
    pub fn with_permission_handler(
        mut self,
        handler: super::permission::PermissionHandler,
    ) -> Self {
        self.permission_handler = Some(handler);
        self
    }

    /// Faithful `_build_command`. `mcp_config_path`, when set, becomes
    /// `--mcp-config <path>` so the agent spawns the configured MCP
    /// servers alongside its built-in tools.
    ///
    /// The prompt is not part of the argv: `send_message` writes it to the
    /// CLI's stdin. As the last argument, a message that starts with `-` (a
    /// pasted bullet list) was parsed as an unknown option and failed the
    /// turn, and a long one could pass the OS limit on argument length.
    ///
    /// Staff path (`is_staff = true`) maps to two extra flags faithful
    /// to `sdk_bridge.py:240-265`:
    ///   • `--allowedTools <names>` — constrain claude to `Agent`,
    ///     `WebSearch`, `WebFetch` + the `mcp__fleet_memory__*` names
    ///     (Python's `allowed = ["Agent","WebSearch","WebFetch"] + mcp_tool_names`).
    ///   • `--agents <json>` — register the 5 STAFF_SUBAGENTS so the
    ///     `Agent` tool can dispatch to `code-reviewer`, `bug-fixer`,
    ///     `test-writer`, `researcher`, `architect`.
    pub fn build_command(&self, mcp_config_path: Option<&str>) -> Vec<String> {
        let mut c = vec![
            "claude".into(),
            "-p".into(),
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into(),
            "--include-partial-messages".into(),
        ];
        // Container sessions can mount neither the stdio sidecars (their
        // paths resolve to host `.exe` files) nor the HTTP loopbacks
        // (`127.0.0.1` inside a container is the container, not us), so
        // no MCP config is reachable. Derived from `project_path` rather
        // than passed in, so there is exactly one source of truth.
        let in_container = matches!(
            crate::services::exec_target::parse(&self.project_path),
            crate::services::exec_target::ExecTarget::Container { .. }
        );
        let effective_mcp_path = mcp_config_path.filter(|_| !in_container);
        if let Some(id) = &self.claude_session_id {
            c.push("--resume".into());
            c.push(id.clone());
        } else if self.session_mode == "continue" || self.session_mode == "resume" {
            c.push("--continue".into());
        }
        if let Some(m) = &self.model_name {
            c.push("--model".into());
            c.push(m.clone());
        }
        // `--name` renames the CLI session to the row's title. A session
        // that mirrors one of the user's own keeps the name they gave it in
        // their terminal.
        if let Some(t) = self.session_title.as_ref().filter(|_| !self.keep_upstream) {
            c.push("--name".into());
            c.push(t.clone());
        }
        if let Some(sp) = &self.system_prompt {
            c.push("--system-prompt".into());
            c.push(sp.clone());
        }
        if self.is_staff {
            // Whitelist Agent + research tools + the mounted mcp_memory
            // tool names. The dispatch token (`[[DISPATCH:id|task]]`) is
            // text-protocol — staff does NOT mount `fleet_dispatch`, so
            // its tool name is intentionally absent from this list.
            let mut allowed: Vec<String> =
                vec!["Agent".into(), "WebSearch".into(), "WebFetch".into()];
            // Only advertise fleet tools whose server is actually mounted.
            // In a container none are: the stdio sidecars resolve to host
            // `.exe` paths that do not exist inside, so `build_mcp_config`
            // returns None and `--mcp-config` is never passed. Advertising
            // them anyway is how the model ends up calling a server that
            // never started, and the failure reads as a hallucinated tool.
            if effective_mcp_path.is_some() {
                for name in self.mcp_tool_names() {
                    allowed.push(name.to_string());
                }
            }
            c.push("--allowedTools".into());
            c.push(allowed.join(","));
            c.push("--agents".into());
            c.push(staff_subagents_json().to_string());
        }
        if let Some(path) = effective_mcp_path {
            // `=` form prevents the claude CLI from variadic-slurping
            // subsequent positional args. `--mcp-config <configs...>`
            // would otherwise consume the trailing prompt as a second
            // MCP path (`C:\<cwd>\<message>` → "MCP config file not
            // found" error). Using `=` pins exactly one value.
            c.push(format!("--mcp-config={path}"));
        }
        if in_container {
            // With no MCP config there is no permission tool, so a
            // non-bypass mode would leave the CLI waiting on a prompt
            // nothing can answer — a hang rather than an error. The
            // container is itself the isolation boundary, which is what
            // makes bypassing acceptable here.
            c.push("--dangerously-skip-permissions".into());
        } else {
            match self.permission_mode.as_str() {
                "bypassPermissions" | "dangerouslySkipPermissions" => {
                    c.push("--dangerously-skip-permissions".into())
                }
                "acceptEdits" => {
                    c.push("--permission-mode".into());
                    c.push("acceptEdits".into());
                }
                "plan" => {
                    c.push("--permission-mode".into());
                    c.push("plan".into());
                }
                // Claude's own: deny what its permission rules don't allow.
                "dontAsk" => {
                    c.push("--permission-mode".into());
                    c.push("dontAsk".into());
                }
                // Named rather than left out: without a flag, a `defaultMode`
                // in the user's or the project's Claude settings picks the
                // mode, and can pick a wider one than the session's.
                _ => {
                    c.push("--permission-mode".into());
                    c.push("default".into());
                }
            }
        }
        // Point the CLI at the fleet_permission MCP tool in EVERY mode
        // (when a handler is wired + an mcp config exists). In default
        // mode every gated tool round-trips through the renderer dialog.
        // In bypass/acceptEdits the mode flag above auto-allows ordinary
        // tools so they never hit this tool — but `AskUserQuestion` CANNOT
        // run headlessly, so the CLI falls back to the permission tool for
        // it regardless of mode. That's our hook: the fleet_permission
        // loopback intercepts AskUserQuestion and returns the user's chosen
        // answer (see internal.rs::permission_prompt). Empirically verified
        // that `--dangerously-skip-permissions` + `--permission-prompt-tool`
        // coexist and only AskUserQuestion reaches the tool under bypass.
        if self.permission_handler.is_some() && effective_mcp_path.is_some() {
            c.push("--permission-prompt-tool".into());
            c.push("mcp__fleet_permission__permission_prompt".into());
        }
        // Claude Code 2.1.x removed `--permission-prompt-tool` AND can't render
        // the built-in AskUserQuestion headlessly (it errors out). Disable it
        // and route the model to our in-process `ask_user` MCP tool, which
        // renders the interactive card in Fleetify and blocks for the answer.
        // Wired whenever fleet_permission is mounted — staff and non-staff alike.
        //
        // Everything appended to the system prompt rides one
        // `--append-system-prompt`: the ask_user instruction, then the
        // attached servers (mounted only with the MCP config).
        let mut appended: Vec<&str> = Vec::new();
        if self.ask_user_enabled && effective_mcp_path.is_some() {
            c.push("--disallowedTools".into());
            c.push("AskUserQuestion".into());
            appended.push(ASK_USER_PROMPT);
        }
        if effective_mcp_path.is_some() && !self.servers_prompt.is_empty() {
            appended.push(&self.servers_prompt);
        }
        if !appended.is_empty() {
            c.push("--append-system-prompt".into());
            c.push(appended.join("\n\n"));
        }
        if let Some(level) =
            effort_to_claude(&self.effort, self.model_name.as_deref().unwrap_or(""))
        {
            c.push("--effort".into());
            c.push(level.into());
        }
        c
    }

    /// Build a `--mcp-config` JSON blob for this spawn.
    ///
    /// Faithful with sdk_bridge.py: the user-facing
    /// `~/.fleetify/mcp_servers.json` registry stores ONLY the MCPs
    /// the user explicitly added (http/sse/stdio). The Fleet built-in
    /// stdio servers (`fleet_memory`, `fleet_dispatch`,
    /// `fleet_reveng`) are NEVER persisted there — they're spliced
    /// in-process here, per spawn, just like sdk_bridge.py wires them
    /// at session-create time. That keeps the renderer's MCP list
    /// clean (no auto-injected defaults the user can't remove) and
    /// matches the Python original byte-for-byte.
    ///
    /// Role / template gating, same as `sdk_bridge.py:294-357`:
    ///   • `fleet_memory`   — always mounted (staff + non-staff).
    ///   • `fleet_dispatch` — non-staff only.
    ///   • `fleet_reveng`   — only when `agent_template == "reverse_engineering"`.
    ///
    /// Per-server isolation around the splice: one malformed user
    /// entry can't drop the whole `mcpServers` map and turn every
    /// advertised tool name into a hallucination.
    pub fn build_mcp_config(&self) -> Option<serde_json::Value> {
        let mut map = crate::services::mcp_dispatch::build_merged_map(
            &self.session_id,
            self.is_staff,
            self.agent_template.as_deref(),
            &self.servers,
        );
        // Splice in fleet_permission whenever a handler is wired — in
        // ALL modes. Default mode uses it for every gated tool; bypass/
        // acceptEdits use it only as the fallback path for AskUserQuestion
        // (which can't run headlessly), so the interactive question card
        // works regardless of permission mode. The MCP is keyed by
        // FLEETIFY_SESSION_ID, so each spawn has its own prompt routing.
        // Also mount it for `ask_user_enabled` (staff orchestrator asks the
        // user without a per-tool permission dialog) — the same in-process
        // server advertises both `permission_prompt` and `ask_user`.
        if self.permission_handler.is_some() || self.ask_user_enabled {
            if let Some(cfg) = crate::services::mcp_dispatch::builtin_mcp_config(
                "fleet_permission",
                &self.session_id,
            ) {
                map.insert("fleet_permission".into(), cfg);
            }
        }
        tracing::info!(
            target: "claude-code",
            session_id = %self.session_id,
            is_staff = self.is_staff,
            agent_template = self.agent_template.as_deref().unwrap_or(""),
            mcp_mounted = ?map.keys().collect::<Vec<_>>(),
            "mcp_config built",
        );
        if map.is_empty() {
            return None;
        }
        let mut servers = serde_json::Map::new();
        for (k, v) in map {
            servers.insert(k, v);
        }
        Some(serde_json::json!({ "mcpServers": servers }))
    }

    /// Which `mcp__<server>__<tool>` names should this session's system
    /// prompt advertise? Drives a future `allowed_tools` whitelist (staff
    /// path) and is the canonical answer to "is the tool actually
    /// mounted?" — keeping this aligned with `build_mcp_config` is the
    /// fix for the "Searched the web for mcp__fleet_dispatch__…"
    /// fallback: if a tool name appears in the prompt but the MCP
    /// didn't mount, claude does ToolSearch.
    pub fn mcp_tool_names(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> = vec![
            "mcp__fleet_memory__remember",
            "mcp__fleet_memory__recall",
            "mcp__fleet_memory__dump_session_memory",
        ];
        if self.ask_user_enabled {
            // Must be allow-listed so the model-facing interactive-question
            // tool doesn't hit a permission gate (the staff agent has no
            // dialog, so an un-allowed MCP call hard-fails with "not granted").
            names.push("mcp__fleet_permission__ask_user");
        }
        if !self.is_staff {
            names.push("mcp__fleet_dispatch__dispatch_to_agent");
            names.extend([
                "mcp__fleet_browser__navigate",
                "mcp__fleet_browser__read_page",
                "mcp__fleet_browser__click",
                "mcp__fleet_browser__fill",
                "mcp__fleet_browser__inspect",
                "mcp__fleet_browser__back",
                "mcp__fleet_browser__forward",
                "mcp__fleet_browser__reload",
                "mcp__fleet_browser__screenshot",
                "mcp__fleet_browser__eval",
            ]);
        }
        if crate::services::templates::resolve(self.agent_template.as_deref())
            .is_some_and(|t| t.extra_mcp_servers.iter().any(|s| s == "fleet_reveng"))
        {
            names.extend([
                "mcp__fleet_reveng__fetch_url",
                "mcp__fleet_reveng__discover_assets",
                "mcp__fleet_reveng__find_endpoints",
                "mcp__fleet_reveng__save_asset",
            ]);
        }
        names
    }

    /// Spawn + stream parsed events over an mpsc receiver (faithful
    /// `send_message`: status running → events → stderr-on-error → status done).
    pub async fn send_message(
        &self,
        message: &str,
        ctx: super::BridgeContext,
    ) -> anyhow::Result<tokio::sync::mpsc::Receiver<BridgeEvent>> {
        // The MCP servers (the built-ins and the user's registry) go to
        // claude in a per-turn temp file (McpConfigFile): readable by this
        // user alone, and removed once the turn's CLI process has exited.
        // Where this turn actually runs. `Unsupported` fails the turn with
        // the reason rather than falling through to a local spawn — an
        // `ssh://` path is also a valid POSIX path, so falling through is
        // how a session silently runs in the wrong directory.
        let target = crate::services::exec_target::parse(&self.project_path);
        if let crate::services::exec_target::ExecTarget::Unsupported(reason) = &target {
            anyhow::bail!("{reason}");
        }
        let in_container = matches!(
            target,
            crate::services::exec_target::ExecTarget::Container { .. }
        );
        // Everything that must hold before a container turn is worth
        // spawning: the CLI is actually installed there (cached — the
        // picker's answer goes stale the moment the container is stopped or
        // replaced, but re-asking uncached cost a docker round trip on every
        // single message), a credential can reach it, and the flags the
        // container makes necessary are known. Refusing here names the fix;
        // the alternative is the CLI's own opaque failure mid-stream.
        let preflight = crate::services::container::spawn::preflight(
            &target,
            "claude-code",
            ctx.container_mount_credentials,
        )
        .await?;
        // Skipped entirely in a container: the stdio sidecars resolve to
        // host `.exe` paths and the HTTP loopbacks point at 127.0.0.1,
        // which inside a container is the container. Writing a temp file
        // the CLI could never read is pure waste.
        let mcp_config: Option<McpConfigFile> = if in_container {
            None
        } else {
            match self.build_mcp_config() {
                Some(value) => match McpConfigFile::create_in(&std::env::temp_dir(), &value) {
                    Ok(file) => Some(file),
                    Err(e) => {
                        tracing::warn!(target: "claude-code", "mcp_config write failed: {e}; running without MCPs");
                        None
                    }
                },
                None => None,
            }
        };
        let mcp_cfg_path = mcp_config
            .as_ref()
            .map(|file| file.path().to_string_lossy().into_owned());
        let mut cmd = self.build_command(mcp_cfg_path.as_deref());
        // Self-heal an orphaned `--resume` target. If the stored Claude
        // conversation no longer exists on disk (cwd changed, `~/.claude`
        // cleared, or the id was persisted before its transcript was durably
        // written), `claude --resume <id>` hard-fails with "No conversation
        // found with session ID" and the turn produces nothing — and because
        // the turn fails, no fresh id replaces the stale one, so the session
        // stays wedged forever. Detect the missing transcript up front and
        // swap `--resume <id>` for `--continue`, which resumes the most-recent
        // conversation in this cwd (keeping context) instead of erroring. The
        // healed turn emits a valid session id via its init event, which
        // chat.rs persists over the stale one.
        // A session that has to stay on its conversation (`keep_upstream`)
        // is the exception: nothing is healed, and its turn fails with the
        // reason instead (`resume_decision`).
        // Host-only. In a container the transcript lives inside the
        // container, so the `~/.claude/projects/` lookup below would
        // always report "missing" and wrongly self-heal a perfectly good
        // --resume into --continue. Let the CLI be the authority on
        // whether its own conversation exists.
        if let Some(id) = self.claude_session_id.as_deref().filter(|_| !in_container) {
            // Multi-account: when a `CLAUDE_CONFIG_DIR` override is active the
            // conversation must be checked under THAT account's config dir, not
            // the default `~/.claude` — otherwise a transcript that exists under
            // System looks present and `--resume` hard-fails in the other
            // account. When it's genuinely absent there, drop `--resume` (fresh
            // start in this account) rather than `--continue` (which would grab
            // an unrelated recent conversation from the other account).
            let claude_config_dir = ctx
                .account_env
                .iter()
                .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
                .map(|(_, v)| std::path::PathBuf::from(v));
            let (present, account_scoped) = match &claude_config_dir {
                Some(dir) => (
                    crate::services::claude_history::resume_conversation_exists_in(
                        dir,
                        &self.project_path,
                        id,
                    ),
                    true,
                ),
                None => (
                    crate::services::claude_history::resume_conversation_exists(
                        &self.project_path,
                        id,
                    ),
                    false,
                ),
            };
            match resume_decision(present, account_scoped, self.keep_upstream) {
                ResumeDecision::Keep => {}
                ResumeDecision::Drop => {
                    tracing::warn!(
                        target: "fleetify::bridges::claude",
                        session = %self.session_id,
                        stale_claude_session_id = %id,
                        config_dir = ?claude_config_dir,
                        "claude resume target not in this account's config dir — starting fresh in the selected account"
                    );
                    cmd = drop_resume(cmd);
                }
                ResumeDecision::Continue => {
                    tracing::warn!(
                        target: "fleetify::bridges::claude",
                        session = %self.session_id,
                        stale_claude_session_id = %id,
                        "claude resume target missing on disk — self-healing with --continue (context preserved)"
                    );
                    cmd = swap_resume_for_continue(cmd);
                }
                // The session mirrors a CLI conversation of the user's, and
                // either heal would move it to another one. The turn fails
                // with the reason and the id stays, so the session works
                // again once the transcript is back.
                ResumeDecision::Fail => {
                    tracing::warn!(
                        target: "fleetify::bridges::claude",
                        session = %self.session_id,
                        claude_session_id = %id,
                        config_dir = ?claude_config_dir,
                        "claude resume target missing on disk, and the session stays on its conversation — failing the turn"
                    );
                    return Ok(failed_turn(MISSING_CONVERSATION));
                }
            }
        }
        // Apply ctx.model_override by injecting `--model <m>` into the
        // argv. We append (rather than replace any pre-existing
        // `--model` produced by build_command) — claude CLI accepts a
        // repeated flag and uses the last value, so this gives the
        // routing override precedence over the bridge's default.
        if let Some(ref m) = ctx.model_override {
            cmd.push("--model".into());
            cmd.push(m.clone());
        }
        // Flags the container makes necessary — for claude that is
        // `--dangerously-skip-permissions`, and only when the container does
        // NOT run as root (the CLI rejects it as root). Empty for a host turn.
        cmd.extend(preflight.args.iter().cloned());
        self.aborted
            .store(false, std::sync::atomic::Ordering::SeqCst);
        let cwd_raw = if self.project_path.is_empty() {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".into())
        } else {
            self.project_path.clone()
        };
        // Strip Windows verbatim (`\\?\`) prefix defensively — several
        // CLI agents choke on it (claude-code on Windows is more tolerant
        // than most, but PATH-resolution and CLAUDE.md auto-discovery can
        // still misbehave with `\\?\`).
        let cwd = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&cwd_raw));

        // Every env pair is collected BEFORE the command is built. In
        // container mode they have to become `-e` flags inside the argv,
        // which means they must be known before the argv exists — setting
        // them on the Command afterwards would attach them to the docker
        // CLI process instead of to the process inside the container. That
        // failure is silent (the agent just runs without its proxy auth),
        // which makes it the worst one available here.
        let mut envs: Vec<(String, String)> = Vec::new();
        // Multi-account isolation: point HOME (and XDG/Windows equivalents) at
        // the selected account's private dir so `claude` reads that account's
        // `~/.claude` credentials. No-op for the System account. Skipped in a
        // container — those are host paths, and the container has its own HOME.
        if !in_container {
            envs.extend(ctx.account_env.iter().cloned());
        }
        // Credentials that crossed the boundary (Tier A of the container
        // credential strategy). Empty for a host turn, where the account env
        // above already points claude at the right `~/.claude`.
        envs.extend(preflight.envs.iter().cloned());
        if in_container {
            // Tags this turn's processes inside the container, so Stop kills
            // them and nothing else (`lifecycle::kill_in_container`). Not a
            // secret: the session id.
            envs.push(("FLEETIFY_SESSION_ID".to_string(), self.session_id.clone()));
        }
        if let Some(ref url) = ctx.base_url_override {
            envs.push(("ANTHROPIC_BASE_URL".to_string(), url.clone()));
        }
        if !in_container && !self.servers.is_empty() {
            envs.push((
                "MCP_TOOL_TIMEOUT".to_string(),
                SERVER_MCP_TOOL_TIMEOUT_MS.to_string(),
            ));
        }
        // Forward proxy auth headers to claude-code via its
        // `ANTHROPIC_CUSTOM_HEADERS` env var (newline-separated
        // `Name: Value` pairs — claude-code attaches each one to its
        // outbound HTTP requests). This is what makes proxies like Weave
        // and LiteLLM work for Claude turns: their gateways inject an
        // auth header (`X-Weave-Router-Key`, `Authorization`) into
        // `ctx.extra_headers`, and routing those to the upstream is
        // the whole point of activating a proxy. Headers whose
        // name/value can't be rendered as a clean ASCII line are
        // skipped defensively (claude-code rejects the whole env if
        // it can't parse a line).
        let mut forwarded_header_names: Vec<String> = Vec::new();
        if !ctx.extra_headers.is_empty() {
            let mut lines: Vec<String> = Vec::new();
            for (name, value) in ctx.extra_headers.iter() {
                let Ok(v) = value.to_str() else { continue };
                if v.contains('\n') || v.contains('\r') {
                    continue;
                }
                lines.push(format!("{}: {}", name.as_str(), v));
                forwarded_header_names.push(name.as_str().to_string());
            }
            if !lines.is_empty() {
                envs.push(("ANTHROPIC_CUSTOM_HEADERS".to_string(), lines.join("\n")));
            }
        }

        // Local → `[claude, …]`. Container → `docker exec -i -w <dir>
        // -e K=V … <id> claude …`. Unsupported was already rejected above.
        //
        // This used to be built inline here; it is the shared helper now, so
        // claude is on the same path as the other nine bridges rather than
        // being the one provider with its own container branch. The argv is
        // byte-identical either way — `spawn::tests::
        // claude_container_argv_matches_the_pre_refactor_shape` pins it.
        let mut command = crate::services::container::spawn::command(
            &crate::services::container::spawn::SpawnRequest {
                target: &target,
                provider_id: "claude-code",
                host_program: &cmd[0],
                args: &cmd[1..],
                envs: &envs,
                cwd: &cwd.to_string_lossy(),
                // `claude -p` with no prompt argument reads the prompt from
                // stdin, which is where it goes (see `build_command`).
                pipe_stdin: true,
            },
        )?;
        // Fleetify may itself run inside a Claude Code session (started from
        // its terminal, say). The turn is a print-mode run of Fleetify's all
        // the same, and must not take on that session's entrypoint. In a
        // container this changes nothing: only the `-e` pairs reach the CLI.
        crate::services::cli_sessions::spawned::clear_session_env(&mut command);
        // One-line dispatch log so the user can grep `claude bridge spawn`
        // in their terminal and see exactly what got fired off: which model
        // claude-code will request, whether a proxy is in front of
        // Anthropic, and which auth headers the proxy attached. Header
        // VALUES are intentionally omitted — names only (sufficient to spot
        // a misnamed-header bug like the Weave `x-weave-auth` regression).
        tracing::info!(
            target: "fleetify::bridges::claude",
            session = %self.session_id,
            project = %self.project_path,
            model_override = ?ctx.model_override,
            base_url_override = ?ctx.base_url_override,
            proxy_headers = ?forwarded_header_names,
            "claude bridge spawn"
        );
        let mut child = command.spawn()?;
        // Claude Code lists a running `claude -p` like a session in one of
        // the user's terminals. This one is Fleetify's own, and says so
        // until it has exited, so the listing of sessions open elsewhere
        // leaves it out. In a container the child is the `docker exec`
        // client, and the CLI behind it has a process id of its own.
        let own_process = crate::services::cli_sessions::spawned::SpawnedPid::register(
            child.id().filter(|_| !in_container),
        );
        // Graceful instead of .expect("piped stdout"): a missing stdout pipe
        // (e.g. Windows handle/pipe exhaustion when ~100 child processes are
        // live under a heavy fleet) fails THIS turn with a surfaced error
        // instead of panicking the bridge task and — under panic=abort —
        // taking the whole backend (and all other agents) down with it.
        let stdout = child.stdout.take().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "claude bridge: child stdout pipe missing",
            )
        })?;
        let stderr = child.stderr.take();
        // Hand over the prompt and close stdin, which tells the CLI the
        // prompt is complete. From a task: a prompt bigger than the pipe
        // buffer would otherwise block here until the CLI reads it.
        if let Some(mut stdin) = child.stdin.take() {
            let prompt = message.to_string();
            let session = self.session_id.clone();
            tokio::spawn(async move {
                use tokio::io::AsyncWriteExt;
                if let Err(e) = stdin.write_all(prompt.as_bytes()).await {
                    // The CLI exited before reading it (bad flag, no auth):
                    // its own error is what the turn reports.
                    tracing::warn!(
                        target: "fleetify::bridges::claude",
                        session = %session,
                        error = %e,
                        "could not write the prompt to claude's stdin"
                    );
                }
            });
        }
        *self.child.lock().await = Some(child);

        let (tx, rx) = tokio::sync::mpsc::channel::<BridgeEvent>(256);
        let our_id = self.session_id.clone();
        let child_h = self.child.clone();
        let aborted = self.aborted.clone();
        // Latency probe: time from this spawn to the first event the CLI emits
        // (the per-turn cold-start the Latency audit flagged as the dominant
        // actual-latency term). Logged once per turn.
        let spawn_t = std::time::Instant::now();

        tokio::spawn(async move {
            let _ = tx
                .send(BridgeEvent::Status {
                    status: "running".into(),
                })
                .await;
            // Drain stderr while the CLI runs. Read only after it exited, a
            // CLI that writes more than a pipe buffer there blocks on the
            // full pipe, never closes stdout, and the turn hangs.
            let stderr_task = stderr.map(|pipe| tokio::spawn(read_stderr_capped(pipe)));
            let mut st = ParseState::new(our_id);
            let mut lines = BufReader::new(stdout).lines();
            let mut buffer = String::new();
            let mut logged_ttf = false;
            let mut reached_eof = false;
            loop {
                let raw = match lines.next_line().await {
                    Ok(Some(raw)) => raw,
                    Ok(None) => {
                        reached_eof = true;
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(
                            target: "fleetify::bridges::claude",
                            error = %e,
                            "reading claude's stdout failed"
                        );
                        break;
                    }
                };
                if aborted.load(std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
                let line = raw.trim();
                if line.is_empty() {
                    continue;
                }
                if !logged_ttf {
                    logged_ttf = true;
                    tracing::info!(
                        target: "fleetify::latency",
                        spawn_to_first_event_ms = spawn_t.elapsed().as_millis() as u64,
                        "claude turn: first event"
                    );
                }
                let event: Value = match serde_json::from_str(line) {
                    Ok(v) => {
                        buffer.clear();
                        v
                    }
                    Err(_) => {
                        buffer.push_str(line);
                        match serde_json::from_str(&buffer) {
                            Ok(v) => {
                                buffer.clear();
                                v
                            }
                            Err(_) => continue,
                        }
                    }
                };
                for ev in parse_event(&event, &mut st) {
                    if tx.send(ev).await.is_err() {
                        break;
                    }
                }
            }
            // Take the child out rather than waiting under the lock, which
            // `abort` needs. If we stopped reading before EOF (Stop, a read
            // error), nobody drains stdout any more: kill it instead of
            // waiting on a CLI that may block on a full pipe.
            let child = child_h.lock().await.take();
            let code = match child {
                Some(mut c) => {
                    if !reached_eof {
                        let _ = c.start_kill();
                    }
                    c.wait().await.ok().and_then(|s| s.code())
                }
                None => None,
            };
            // The CLI has exited: its MCP config goes now, and its process
            // id is no longer Fleetify's.
            drop(mcp_config);
            drop(own_process);
            // A signed-out turn exits non-zero by design; the sign-in card
            // already explains it, so its stderr isn't an error to show.
            if code.unwrap_or(0) != 0 && !st.login_required {
                // A process the CLI left behind can keep stderr open; don't
                // wait on it for long.
                let buf = match stderr_task {
                    Some(task) => tokio::time::timeout(std::time::Duration::from_secs(2), task)
                        .await
                        .ok()
                        .and_then(Result::ok),
                    None => None,
                };
                if let Some(buf) = buf {
                    let t = buf.trim();
                    if !t.is_empty() {
                        // Surface the raw stderr to the dev terminal so
                        // proxy / model / auth errors from claude-code are
                        // greppable. Truncated to 2 KiB to keep the log
                        // line readable when the upstream returns a huge
                        // JSON body (the renderer still gets the full
                        // string via BridgeEvent::Error for the user).
                        let preview = stderr_log_preview(t);
                        tracing::error!(
                            target: "fleetify::bridges::claude",
                            exit_code = code.unwrap_or(-1),
                            "claude-code subprocess exited non-zero — stderr: {}",
                            preview
                        );
                        let _ = tx.send(BridgeEvent::Error { error: t.into() }).await;
                    } else {
                        tracing::warn!(
                            target: "fleetify::bridges::claude",
                            exit_code = code.unwrap_or(-1),
                            "claude-code subprocess exited non-zero with empty stderr"
                        );
                    }
                }
            }
            let _ = tx
                .send(BridgeEvent::Status {
                    status: "done".into(),
                })
                .await;
        });

        Ok(rx)
    }

    pub async fn abort(&self) {
        self.aborted
            .store(true, std::sync::atomic::Ordering::SeqCst);
        // In a container the child we hold is the host `docker exec` CLIENT.
        // Killing it does NOT stop the process on the other side — docker
        // exec does not propagate client death — so Stop used to leave the
        // agent running, and billing. Kill inside first, then the client.
        if let crate::services::exec_target::ExecTarget::Container { id, .. } =
            crate::services::exec_target::parse(&self.project_path)
        {
            crate::services::container::lifecycle::kill_in_container(&id, &self.session_id).await;
        }
        if let Some(c) = self.child.lock().await.as_mut() {
            let _ = c.start_kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two events a signed-out Claude Code 2.1 turn prints, captured
    /// from `claude -p hi --output-format stream-json --verbose` with an
    /// empty CLAUDE_CONFIG_DIR (trimmed to the fields that matter).
    fn signed_out_events() -> (Value, Value) {
        (
            json!({
                "type": "assistant",
                "message": {
                    "model": "<synthetic>",
                    "role": "assistant",
                    "content": [{"type": "text", "text": "Not logged in \u{b7} Please run /login"}],
                },
                "error": "authentication_failed",
                "is_api_error_message": true,
            }),
            json!({
                "type": "result",
                "subtype": "success",
                "is_error": true,
                "result": "Not logged in \u{b7} Please run /login",
                "total_cost_usd": 0,
                "usage": {"input_tokens": 0, "output_tokens": 0},
            }),
        )
    }

    #[test]
    fn signed_out_turn_asks_for_a_sign_in_instead_of_replying() {
        let (assistant, result) = signed_out_events();
        let mut st = ParseState::new("s1");
        let evs = parse_event(&assistant, &mut st);
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            BridgeEvent::LoginRequired { provider, detail } => {
                assert_eq!(provider, "claude-code");
                assert_eq!(
                    detail.as_deref(),
                    Some("Not logged in \u{b7} Please run /login")
                );
            }
            other => panic!("expected LoginRequired, got {:?}", other.to_json()),
        }
        assert!(st.login_required);
        // The error result that follows adds nothing: no second card, no cost.
        assert!(parse_event(&result, &mut st).is_empty());
    }

    #[test]
    fn error_result_alone_still_asks_for_a_sign_in() {
        let (_, result) = signed_out_events();
        let mut st = ParseState::new("s1");
        let evs = parse_event(&result, &mut st);
        assert!(matches!(
            evs.as_slice(),
            [BridgeEvent::LoginRequired { provider, .. }] if provider == "claude-code"
        ));
    }

    #[test]
    fn bad_external_api_key_is_not_a_sign_in_problem() {
        let ev = json!({
            "type": "assistant",
            "message": {"content": [{"type": "text", "text": "Invalid API key \u{b7} Fix external API key"}]},
            "error": "authentication_failed",
            "is_api_error_message": true,
        });
        let mut st = ParseState::new("s1");
        let evs = parse_event(&ev, &mut st);
        assert!(!st.login_required);
        assert!(matches!(evs.as_slice(), [BridgeEvent::MessageDelta { .. }]));
    }

    #[test]
    fn expired_and_revoked_logins_ask_for_a_sign_in() {
        for text in [
            "Login expired \u{b7} Please run /login",
            "OAuth token revoked \u{b7} Please run /login",
            "Authentication required \u{b7} Sign in again to continue",
            // A claude.ai login whose refresh failed (captured 2026-11-29).
            "Failed to authenticate: OAuth session expired and could not be refreshed",
        ] {
            let ev = json!({
                "type": "assistant",
                "message": {"content": [{"type": "text", "text": text}]},
                "error": "authentication_failed",
            });
            assert!(sign_in_failure(&ev).is_some(), "{text}");
        }
        // A rejected API key is not fixed by signing in, OAuth or not.
        let bad_key = json!({
            "type": "assistant",
            "message": {"content": [{"type": "text", "text": "Failed to authenticate. API Error: 401 invalid x-api-key"}]},
            "error": "authentication_failed",
        });
        assert!(sign_in_failure(&bad_key).is_none());
        // An ordinary reply that happens to mention /login is not flagged.
        let reply = json!({
            "type": "assistant",
            "message": {"content": [{"type": "text", "text": "Run /login to switch accounts."}]},
        });
        assert!(sign_in_failure(&reply).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_turns_mcp_config_is_created_readable_by_this_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let config = json!({"mcpServers": {"x": {"headers": {"Authorization": "Bearer s"}}}});
        let file = McpConfigFile::create_in(dir.path(), &config).unwrap();
        let mode = std::fs::metadata(file.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "mode {mode:o}");
        assert_eq!(
            std::fs::read_to_string(file.path()).unwrap(),
            config.to_string()
        );
    }

    #[test]
    fn a_turns_mcp_config_is_removed_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let file = McpConfigFile::create_in(dir.path(), &json!({"mcpServers": {}})).unwrap();
        let path = file.path().to_path_buf();
        assert!(path.is_file());
        drop(file);
        assert!(!path.exists(), "the MCP config outlived its turn");
    }

    /// A whole turn against a stand-in `claude` on PATH, which records the
    /// mode and path of the `--mcp-config` file it was given.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn the_cli_gets_a_private_mcp_config_that_is_gone_once_the_turn_ends() {
        use std::os::unix::fs::PermissionsExt;
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _logs = crate::test_support::LogCapture::start();
        let tmp = tempfile::tempdir().unwrap();
        let (bin, home) = (tmp.path().join("bin"), tmp.path().join("home"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let seen = tmp.path().join("seen");
        let script = format!(
            "#!/bin/sh\n\
             for arg in \"$@\"; do\n\
             case \"$arg\" in --mcp-config=*) config=\"${{arg#--mcp-config=}}\" ;; esac\n\
             done\n\
             if [ -n \"$config\" ]; then\n\
             ls -l \"$config\" | cut -c1-10 > '{seen}'\n\
             printf '%s\\n' \"$config\" >> '{seen}'\n\
             fi\n\
             printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}}'\n",
            seen = seen.display()
        );
        let claude = bin.join("claude");
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();

        let restore = crate::test_support::RestoreEnv::saving(&[
            "PATH",
            "HOME",
            "USERPROFILE",
            "FLEETIFY_HOME",
        ]);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs = vec![bin.clone()];
        dirs.extend(std::env::split_paths(&path));
        std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
        for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
            std::env::set_var(name, &home);
        }
        let bridge = ClaudeBridge::new("mcp-config-turn", tmp.path().to_string_lossy());
        let mut events = bridge
            .send_message("hi", super::super::BridgeContext::default())
            .await
            .expect("the turn starts");
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while events.recv().await.is_some() {}
        })
        .await
        .expect("the turn ends");
        drop(restore);

        let seen = std::fs::read_to_string(&seen).expect("the CLI got an --mcp-config");
        let mut lines = seen.lines();
        assert_eq!(lines.next(), Some("-rw-------"), "{seen}");
        let config = PathBuf::from(lines.next().expect("the config's path"));
        assert!(
            config
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("fleetify-mcp-")),
            "{config:?}"
        );
        assert!(!config.exists(), "{config:?} outlived the turn");
    }

    /// R43: Claude Code lists a running `claude -p` like a session in a
    /// terminal, and that is how a turn runs. The turn's process is
    /// registered as Fleetify's own from the moment it is started until it
    /// has exited, so the listing can leave it out: against a stand-in
    /// `claude` on PATH that waits to be let go.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn the_cli_of_a_turn_is_registered_as_fleetifys_own_until_it_has_exited() {
        use crate::services::cli_sessions::spawned;
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _logs = crate::test_support::LogCapture::start();
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let cli = crate::test_support::StandInClaude::new(
            "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}\n",
        );

        let restore =
            crate::test_support::RestoreEnv::saving(&["HOME", "USERPROFILE", "FLEETIFY_HOME"]);
        for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
            std::env::set_var(name, &home);
        }
        let path = cli.on_path();
        let bridge = ClaudeBridge::new("own-process-turn", tmp.path().to_string_lossy());
        let mut events = bridge
            .send_message("hi", super::super::BridgeContext::default())
            .await
            .expect("the turn starts");
        let pid = cli.pid().await;
        let while_running = spawned::is_spawned_pid(pid);
        cli.release();
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while events.recv().await.is_some() {}
        })
        .await
        .expect("the turn ends");
        drop(path);
        drop(restore);

        assert!(while_running, "the running turn's CLI was not registered");
        assert!(
            !spawned::is_spawned_pid(pid),
            "the CLI stayed registered after the turn ended"
        );
    }

    /// R47: Fleetify may itself run inside a Claude Code session, whose
    /// environment says so. The CLI of a turn inherits none of that, or it
    /// would stamp its transcript as a terminal session's (`"entrypoint":
    /// "cli"`) instead of a print-mode run's. Against a stand-in `claude`
    /// on PATH that records the names of its variables.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn the_cli_of_a_turn_inherits_nothing_of_a_claude_code_session() {
        use crate::services::cli_sessions::spawned::SESSION_ENV;
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _logs = crate::test_support::LogCapture::start();
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let cli = crate::test_support::StandInClaude::new(
            "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}\n",
        );

        let restore = crate::test_support::RestoreEnv::saving(&[
            "HOME",
            "USERPROFILE",
            "FLEETIFY_HOME",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDECODE",
        ]);
        for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
            std::env::set_var(name, &home);
        }
        // What a Claude Code session started from a terminal sets.
        std::env::set_var("CLAUDE_CODE_ENTRYPOINT", "cli");
        std::env::set_var("CLAUDECODE", "1");
        let path = cli.on_path();
        let bridge = ClaudeBridge::new("session-env-turn", tmp.path().to_string_lossy());
        let mut events = bridge
            .send_message("hi", super::super::BridgeContext::default())
            .await
            .expect("the turn starts");
        cli.pid().await;
        cli.release();
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            while events.recv().await.is_some() {}
        })
        .await
        .expect("the turn ends");
        drop(path);
        drop(restore);

        let names = cli.env_names();
        assert!(
            names.iter().any(|name| name == "HOME"),
            "the stand-in recorded its environment: {names:?}"
        );
        for var in SESSION_ENV {
            assert!(
                !names.iter().any(|name| name == var),
                "the turn's CLI inherited {var}"
            );
        }
    }

    #[test]
    fn resume_decision_never_heals_a_kept_upstream() {
        assert_eq!(resume_decision(true, false, true), ResumeDecision::Keep);
        assert_eq!(resume_decision(false, false, true), ResumeDecision::Fail);
        assert_eq!(resume_decision(false, true, false), ResumeDecision::Drop);
        assert_eq!(
            resume_decision(false, false, false),
            ResumeDecision::Continue
        );
        // Under an account of its own too: no new conversation in its place.
        assert_eq!(resume_decision(false, true, true), ResumeDecision::Fail);
        // A transcript that is there is resumed, whatever else holds.
        for (account_scoped, keep_upstream) in [(false, false), (true, false), (true, true)] {
            assert_eq!(
                resume_decision(true, account_scoped, keep_upstream),
                ResumeDecision::Keep
            );
        }
    }

    /// Turns against a stand-in `claude` on PATH that records the arguments
    /// it is started with, on a session whose conversation has no transcript
    /// until the last of them.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_kept_upstream_without_a_transcript_fails_the_turn_and_starts_no_cli() {
        use std::os::unix::fs::PermissionsExt;
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _logs = crate::test_support::LogCapture::start();
        let tmp = tempfile::tempdir().unwrap();
        let (bin, home, project) = (
            tmp.path().join("bin"),
            tmp.path().join("home"),
            tmp.path().join("project"),
        );
        for dir in [&bin, &home, &project] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let started_with = tmp.path().join("started-with");
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$@\" > '{started_with}'\n\
             printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}}'\n",
            started_with = started_with.display()
        );
        let claude = bin.join("claude");
        std::fs::write(&claude, script).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();

        let restore = crate::test_support::RestoreEnv::saving(&[
            "PATH",
            "HOME",
            "USERPROFILE",
            "FLEETIFY_HOME",
            "CLAUDE_CONFIG_DIR",
        ]);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs = vec![bin.clone()];
        dirs.extend(std::env::split_paths(&path));
        std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
        for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
            std::env::set_var(name, &home);
        }
        // A session with no account of its own resumes from the System
        // account's config dir, which is `<home>/.claude` only while
        // `CLAUDE_CONFIG_DIR` is unset.
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        // One turn on a session whose conversation is `gone`, and what came
        // of it: the turn's events, and the arguments the CLI was started
        // with, if it was started.
        let turn = |keep_upstream: bool| {
            let mut bridge = ClaudeBridge::new("resume-turn", project.to_string_lossy());
            bridge.claude_session_id = Some("gone".into());
            bridge.keep_upstream = keep_upstream;
            let started_with = started_with.clone();
            async move {
                let _ = std::fs::remove_file(&started_with);
                let mut events = bridge
                    .send_message("hi", super::super::BridgeContext::default())
                    .await
                    .expect("the turn starts");
                let mut seen = Vec::new();
                tokio::time::timeout(std::time::Duration::from_secs(30), async {
                    while let Some(event) = events.recv().await {
                        seen.push(event);
                    }
                })
                .await
                .expect("the turn ends");
                let args = std::fs::read_to_string(&started_with)
                    .ok()
                    .map(|args| args.lines().map(String::from).collect::<Vec<_>>());
                (seen, args)
            }
        };

        // A session that may move on is healed: the newest conversation in
        // its folder is continued.
        let (_, healed) = turn(false).await;
        // One that has to stay on its conversation gets the reason instead.
        let (events, kept) = turn(true).await;
        // And with the transcript there, that conversation is resumed.
        let transcripts = home.join(".claude").join("projects").join(
            crate::services::claude_history::encode_project_dir(&project.to_string_lossy()),
        );
        std::fs::create_dir_all(&transcripts).unwrap();
        std::fs::write(transcripts.join("gone.jsonl"), "{}\n").unwrap();
        let (_, resumed) = turn(true).await;
        drop(restore);

        let healed = healed.expect("the CLI is started for a session that may move on");
        assert!(healed.contains(&"--continue".to_string()), "{healed:?}");
        assert!(!healed.contains(&"--resume".to_string()), "{healed:?}");

        assert_eq!(kept, None, "the CLI was started");
        assert_eq!(
            events,
            vec![
                BridgeEvent::Error {
                    error: "The Claude Code conversation for this session wasn't found on this \
                            computer."
                        .into()
                },
                BridgeEvent::Status {
                    status: "done".into()
                },
            ]
        );

        let resumed = resumed.expect("the CLI is started when the transcript is there");
        let at = resumed.iter().position(|arg| arg == "--resume");
        assert_eq!(
            at.and_then(|at| resumed.get(at + 1)).map(String::as_str),
            Some("gone"),
            "{resumed:?}"
        );
    }

    /// A stand-in `claude` first on PATH: a `/bin/sh` script with the given
    /// body. HOME, USERPROFILE and FLEETIFY_HOME point into the same temp
    /// directory, and the script can leave files in `$FLEETIFY_HOME` for the
    /// test to read. Use it under `home_lock`; dropping it puts the
    /// environment back.
    #[cfg(unix)]
    struct StandInClaude {
        tmp: tempfile::TempDir,
        _restore: crate::test_support::RestoreEnv,
    }

    #[cfg(unix)]
    impl StandInClaude {
        fn install(body: &str) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let tmp = tempfile::tempdir().unwrap();
            let (bin, home) = (tmp.path().join("bin"), tmp.path().join("home"));
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::create_dir_all(&home).unwrap();
            let claude = bin.join("claude");
            std::fs::write(&claude, format!("#!/bin/sh\n{body}")).unwrap();
            std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();

            let restore = crate::test_support::RestoreEnv::saving(&[
                "PATH",
                "HOME",
                "USERPROFILE",
                "FLEETIFY_HOME",
            ]);
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut dirs = vec![bin];
            dirs.extend(std::env::split_paths(&path));
            std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
            for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
                std::env::set_var(name, &home);
            }
            Self {
                tmp,
                _restore: restore,
            }
        }

        /// A file the script left in `$FLEETIFY_HOME`.
        fn left(&self, name: &str) -> String {
            let path = self.tmp.path().join("home").join(name);
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"))
        }

        /// One whole turn: every event up to the end of the stream.
        async fn turn(&self, bridge: &ClaudeBridge, message: &str) -> Vec<BridgeEvent> {
            let mut rx = bridge
                .send_message(message, super::super::BridgeContext::default())
                .await
                .expect("the turn starts");
            tokio::time::timeout(std::time::Duration::from_secs(20), async {
                let mut events = Vec::new();
                while let Some(event) = rx.recv().await {
                    events.push(event);
                }
                events
            })
            .await
            .expect("the turn ends")
        }
    }

    /// Regression: the prompt was the last argument, so the CLI's option
    /// parser took a message that starts with `-` (a pasted bullet list) for
    /// an unknown option and the turn died with exit 1. It goes in on stdin.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn the_prompt_reaches_the_cli_on_stdin_and_stays_out_of_its_arguments() {
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _logs = crate::test_support::LogCapture::start();
        let cli = StandInClaude::install(
            "printf '%s\\n' \"$@\" > \"$FLEETIFY_HOME/args\"\n\
             cat > \"$FLEETIFY_HOME/stdin\"\n\
             printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}'\n",
        );
        let prompt = "- first bullet\n- second, with \"quotes\" and a ş";
        let bridge = ClaudeBridge::new("stdin-turn", cli.tmp.path().to_string_lossy());
        cli.turn(&bridge, prompt).await;

        assert_eq!(cli.left("stdin"), prompt);
        let args = cli.left("args");
        assert!(!args.contains("first bullet"), "{args}");
    }

    /// Regression: stderr was read only after the CLI exited. A CLI that
    /// writes more than a pipe buffer to stderr before it finishes blocked on
    /// the full pipe, never closed stdout, and the turn hung for good.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_cli_that_floods_stderr_still_finishes_its_turn() {
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _logs = crate::test_support::LogCapture::start();
        let cli = StandInClaude::install(
            "cat > /dev/null\n\
             head -c 200000 /dev/zero | tr '\\0' x >&2\n\
             echo 'final: upstream refused' >&2\n\
             exit 1\n",
        );
        let bridge = ClaudeBridge::new("stderr-flood", cli.tmp.path().to_string_lossy());
        let events = cli.turn(&bridge, "hi").await;

        assert!(
            events.iter().any(|e| matches!(
                e,
                BridgeEvent::Error { error } if error.ends_with("final: upstream refused")
                    && error.len() <= STDERR_KEEP
            )),
            "the failure is reported, ending with its last line"
        );
        assert!(events
            .iter()
            .any(|e| matches!(e, BridgeEvent::Status { status } if status == "done")));
    }

    /// Regression: stderr can quote Turkish text (the prompt, a path, an
    /// upstream error). A byte-2048 cut inside a letter panicked the task
    /// that reports the error, so the session never heard about it.
    #[test]
    fn stderr_preview_backs_off_to_a_character_boundary() {
        let t = format!("a{}", "ş".repeat(1500)); // 3001 bytes
        assert!(
            !t.is_char_boundary(2048),
            "fixture must put byte 2048 inside a letter"
        );

        let preview = stderr_log_preview(&t);

        // Keeps 2047 bytes and reports the 954 it dropped.
        assert_eq!(preview, format!("{}…[truncated 954b]", &t[..2047]));
        assert_eq!(stderr_log_preview("kısa hata"), "kısa hata");
    }

    #[test]
    fn send_message_accepts_bridge_context() {
        // Compile-only — just construct a default ctx and assert its shape.
        let ctx = crate::bridges::BridgeContext::default();
        assert!(ctx.base_url_override.is_none());
        assert!(ctx.extra_headers.is_empty());
        assert!(ctx.model_override.is_none());
    }

    #[test]
    fn system_init_emits_init_with_our_session_id() {
        let mut st = ParseState::new("our-sid");
        let evs = parse_event(
            &json!({"type":"system","subtype":"init","session_id":"claude-123",
                    "model":"claude-opus-4-7","tools":[1,2,3]}),
            &mut st,
        );
        // Init first; the session's environment follows it (see init_says_what_the_session_runs_with)
        assert_eq!(
            evs[0],
            BridgeEvent::Init {
                session_id: "our-sid".into(),
                claude_session_id: Some("claude-123".into()),
                model: "claude-opus-4-7".into(),
                tools_count: 3
            }
        );
        assert!(matches!(evs.get(1), Some(BridgeEvent::Env { .. })));
        assert_eq!(st.claude_session_id.as_deref(), Some("claude-123"));
    }

    #[test]
    fn user_message_tool_result_emits_tool_end() {
        // Claude Code streams tool OUTPUTS back as a `user` message. Regression
        // guard: this arm was missing, so 23 tool_use blocks persisted with 0
        // tool_result blocks (cards showed commands, never their output).
        let mut st = ParseState::new("s");
        let evs = parse_event(
            &json!({"type":"user","message":{"role":"user","content":[
                {"type":"tool_result","tool_use_id":"t1",
                 "content":[{"type":"text","text":"file contents here"}]}]}}),
            &mut st,
        );
        assert_eq!(
            evs,
            vec![BridgeEvent::ToolEnd {
                tool_id: "t1".into(),
                output: "file contents here".into(),
                is_error: false,
            }]
        );
    }

    #[test]
    fn user_message_tool_result_string_content_and_error() {
        let mut st = ParseState::new("s");
        let evs = parse_event(
            &json!({"type":"user","message":{"content":[
                {"type":"tool_result","tool_use_id":"t2",
                 "content":"boom","is_error":true}]}}),
            &mut st,
        );
        assert_eq!(
            evs,
            vec![BridgeEvent::ToolEnd {
                tool_id: "t2".into(),
                output: "boom".into(),
                is_error: true,
            }]
        );
    }

    #[test]
    fn streamed_tool_then_assistant_dedup() {
        let mut st = ParseState::new("s");
        // content_block_start (tool_use) → ToolStart, tracked.
        let e1 = parse_event(
            &json!({"type":"stream_event","event":{"type":"content_block_start",
                "index":0,"content_block":{"type":"tool_use","id":"t1","name":"Bash","input":{}}}}),
            &mut st,
        );
        assert_eq!(
            e1,
            vec![BridgeEvent::ToolStart {
                tool_id: "t1".into(),
                name: "Bash".into(),
                input: json!({})
            }]
        );
        // input_json_delta accumulates, content_block_stop → ToolUpdate.
        parse_event(
            &json!({"type":"stream_event","event":{"type":"content_block_delta",
                "index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"ls\"}"}}}),
            &mut st,
        );
        let e3 = parse_event(
            &json!({"type":"stream_event","event":{"type":"content_block_stop","index":0}}),
            &mut st,
        );
        assert_eq!(
            e3,
            vec![BridgeEvent::ToolUpdate {
                tool_id: "t1".into(),
                input: json!({"command":"ls"})
            }]
        );
        // Trailing assistant tool_use with SAME id+input → deduped (no event).
        let e4 = parse_event(
            &json!({"type":"assistant","message":{"content":[
                {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}),
            &mut st,
        );
        assert!(
            e4.is_empty(),
            "duplicate tool_use must be suppressed: {e4:?}"
        );
    }

    #[test]
    fn streamed_text_suppresses_assistant_summary_text() {
        let mut st = ParseState::new("s");
        let d = parse_event(
            &json!({"type":"stream_event","event":{"type":"content_block_delta",
                "index":0,"delta":{"type":"text_delta","text":"Hello"}}}),
            &mut st,
        );
        assert_eq!(
            d,
            vec![BridgeEvent::MessageDelta {
                text: "Hello".into()
            }]
        );
        let a = parse_event(
            &json!({"type":"assistant","message":{"content":[
                {"type":"text","text":"Hello world"}]}}),
            &mut st,
        );
        assert!(
            a.is_empty(),
            "summary text must be suppressed after streaming"
        );
    }

    #[test]
    fn result_emits_cost_with_usage_mapping() {
        let mut st = ParseState::new("s");
        parse_event(
            &json!({"type":"system","subtype":"init","session_id":"c","model":"claude-opus-4-7","tools":[]}),
            &mut st,
        );
        let evs = parse_event(
            &json!({"type":"result","total_cost_usd":0.0123,"usage":{
                "input_tokens":10,"output_tokens":20,
                "cache_read_input_tokens":5,"cache_creation_input_tokens":3}}),
            &mut st,
        );
        assert_eq!(
            evs,
            vec![BridgeEvent::Cost {
                usage: json!({"input_tokens":10,"output_tokens":20,
                          "cache_read_tokens":5,"cache_write_tokens":3}),
                cost_usd: 0.0123,
                model: "claude-opus-4-7".into()
            }]
        );
    }

    /// Regression: on an API failure the CLI ends the turn with a synthetic
    /// assistant message ("API Error: …", model `<synthetic>`, not streamed)
    /// and a `result` with `is_error: true`, exits 1 and writes nothing to
    /// stderr. After any streamed text the synthetic text was deduped away
    /// and `is_error` ignored, so the turn just stopped. The error must
    /// reach the user once, as an error.
    #[test]
    fn an_api_error_after_streamed_text_is_reported_once_as_an_error() {
        let mut st = ParseState::new("s");
        let mut events = parse_event(
            &json!({"type": "stream_event", "event": {
                "type": "content_block_delta", "index": 0,
                "delta": {"type": "text_delta", "text": "Looking at it"}
            }}),
            &mut st,
        );
        events.extend(parse_event(
            &json!({"type": "assistant", "message": {
                "model": "<synthetic>",
                "content": [{"type": "text", "text": "API Error: 529 overloaded"}]
            }}),
            &mut st,
        ));
        events.extend(parse_event(
            &json!({"type": "result", "subtype": "success", "is_error": true,
                    "result": "API Error: 529 overloaded"}),
            &mut st,
        ));

        let errors: Vec<&String> = events
            .iter()
            .filter_map(|e| match e {
                BridgeEvent::Error { error } => Some(error),
                _ => None,
            })
            .collect();
        assert_eq!(errors, ["API Error: 529 overloaded"]);
        assert!(!events.iter().any(|e| matches!(
            e,
            BridgeEvent::MessageDelta { text } if text.contains("API Error")
        )));
    }

    #[test]
    fn a_synthetic_error_message_before_any_text_is_reported_as_an_error_only() {
        let mut st = ParseState::new("s");
        let mut events = parse_event(
            &json!({"type": "assistant", "message": {
                "model": "<synthetic>",
                "content": [{"type": "text", "text": "API Error: Connection error."}]
            }}),
            &mut st,
        );
        events.extend(parse_event(
            &json!({"type": "result", "is_error": true, "result": "API Error: Connection error."}),
            &mut st,
        ));
        assert!(!events
            .iter()
            .any(|e| matches!(e, BridgeEvent::MessageDelta { .. })));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, BridgeEvent::Error { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn a_successful_result_adds_no_error() {
        let mut st = ParseState::new("s");
        let events = parse_event(
            &json!({"type": "result", "subtype": "success", "is_error": false, "result": "done"}),
            &mut st,
        );
        assert!(!events
            .iter()
            .any(|e| matches!(e, BridgeEvent::Error { .. })));
    }

    #[test]
    fn init_says_what_the_session_runs_with() {
        let mut st = ParseState::new("s");
        let evs = parse_event(
            &json!({"type":"system","subtype":"init","session_id":"c","model":"m","tools":["Read","Bash"],
            "mcp_servers":[{"name":"github","status":"connected"},{"name":"db","status":"failed"}],
            "permissionMode":"default","claude_code_version":"2.1.187","skills":["pdf"],"plugins":[{"name":"x","path":"/p"}],"agents":["reviewer"],"slash_commands":["a","b"]}),
            &mut st,
        );
        let env = evs
            .iter()
            .find_map(|e| {
                if let BridgeEvent::Env { detail } = e {
                    Some(detail.clone())
                } else {
                    None
                }
            })
            .expect("env");
        assert_eq!(env["version"], "2.1.187");
        assert_eq!(env["mcp"][1]["status"], "failed");
        assert_eq!(env["tools"], json!(["Read", "Bash"]));
        assert_eq!(env["plugins"], json!(["x"]));
        assert_eq!(env["slash_commands"], 2);
    }

    #[test]
    fn result_says_how_the_turn_went() {
        let mut st = ParseState::new("s");
        let evs = parse_event(
            &json!({"type":"result","duration_ms":134000,"duration_api_ms":100000,"ttft_ms":1200,"num_turns":12,"stop_reason":"end_turn","is_error":false,
            "permission_denials":[{"tool_name":"Bash","tool_use_id":"t","tool_input":{}}],
            "total_cost_usd":0.5,"usage":{},"modelUsage":{"claude-opus-4-7":{"inputTokens":10,"outputTokens":20,"cacheReadInputTokens":30,"cacheCreationInputTokens":40,"webSearchRequests":3,"costUSD":0.5,"contextWindow":200000}}}),
            &mut st,
        );
        let ts = evs
            .iter()
            .find_map(|e| {
                if let BridgeEvent::TurnStats { detail } = e {
                    Some(detail.clone())
                } else {
                    None
                }
            })
            .expect("turn stats");
        assert_eq!(ts["duration_ms"], 134000);
        assert_eq!(ts["turns"], 12);
        assert_eq!(ts["denied"], json!(["Bash"]));
        assert_eq!(ts["models"][0]["web_searches"], 3);
        assert_eq!(
            BridgeEvent::TurnStats { detail: ts }.to_json()["type"],
            "turn_stats"
        );
    }

    #[test]
    fn system_events_become_live_status() {
        let mut st = ParseState::new("s");
        let evs = parse_event(
            &json!({"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"retry_delay_ms":8000,"error_status":529,"error":"overloaded"}),
            &mut st,
        );
        let BridgeEvent::Live { kind, detail } = &evs[0] else {
            panic!("{evs:?}")
        };
        assert_eq!(kind, "retry");
        assert_eq!(detail["error"], "overloaded");
        assert_eq!(detail["attempt"], 2);
        let evs = parse_event(
            &json!({"type":"system","subtype":"status","status":"compacting"}),
            &mut st,
        );
        assert!(matches!(&evs[0], BridgeEvent::Live { kind, .. } if kind == "compacting"));
        let evs = parse_event(
            &json!({"type":"system","subtype":"status","status":null,"compact_result":"success"}),
            &mut st,
        );
        assert!(
            matches!(&evs[0], BridgeEvent::Live { kind, detail } if kind == "compacted" && detail["ok"] == true)
        );
        // thinking goes out in steps, not per delta
        assert_eq!(
            parse_event(
                &json!({"type":"system","subtype":"thinking_tokens","estimated_tokens":120}),
                &mut st
            )
            .len(),
            1
        );
        assert!(parse_event(
            &json!({"type":"system","subtype":"thinking_tokens","estimated_tokens":300}),
            &mut st
        )
        .is_empty());
        assert_eq!(
            parse_event(
                &json!({"type":"system","subtype":"thinking_tokens","estimated_tokens":700}),
                &mut st
            )
            .len(),
            1
        );
    }

    #[test]
    fn result_says_how_full_the_context_is() {
        let mut st = ParseState::new("s");
        parse_event(
            &json!({"type":"system","subtype":"init","session_id":"c","model":"claude-opus-4-7","tools":[]}),
            &mut st,
        );
        parse_event(
            &json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start","message":{"usage":{"input_tokens":1000,"cache_read_input_tokens":50000,"cache_creation_input_tokens":2000}}}}),
            &mut st,
        );
        // a sub-agent's request does not count
        parse_event(
            &json!({"type":"stream_event","parent_tool_use_id":"t1","event":{"type":"message_start","message":{"usage":{"input_tokens":9,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}),
            &mut st,
        );
        parse_event(
            &json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_delta","usage":{"output_tokens":3000}}}),
            &mut st,
        );
        let evs = parse_event(
            &json!({"type":"result","total_cost_usd":0.1,"usage":{},"modelUsage":{"claude-opus-4-7":{"contextWindow":200000}}}),
            &mut st,
        );
        assert!(
            evs.contains(&BridgeEvent::Context {
                used: 56000,
                window: 200000
            }),
            "{evs:?}"
        );
    }

    #[test]
    fn init_says_how_the_account_is_billed() {
        let mut st = ParseState::new("s");
        let evs = parse_event(
            &json!({"type":"system","subtype":"init","session_id":"c","model":"m","tools":[],"apiKeySource":"none"}),
            &mut st,
        );
        assert!(evs.contains(&BridgeEvent::Usage {
            provider: "claude".into(),
            billing: Some("subscription".into()),
            plan: None,
            windows: json!([]),
        }));
        // without apiKeySource nothing is claimed
        let evs = parse_event(
            &json!({"type":"system","subtype":"init","session_id":"c","model":"m","tools":[]}),
            &mut st,
        );
        assert!(!evs.iter().any(|e| matches!(e, BridgeEvent::Usage { .. })));
    }

    #[test]
    fn rate_limit_event_emits_a_usage_window() {
        let mut st = ParseState::new("s");
        let evs = parse_event(
            &json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.9,"resetsAt":1764400000},"uuid":"u","session_id":"c"}),
            &mut st,
        );
        let BridgeEvent::Usage {
            provider, windows, ..
        } = &evs[0]
        else {
            panic!("expected usage, got {evs:?}")
        };
        assert_eq!(provider, "claude");
        assert_eq!(windows[0]["id"], "five_hour");
        assert_eq!(windows[0]["status"], "warning");
        assert_eq!(windows[0]["resets_at"], 1764400000000i64);
    }

    #[test]
    fn build_command_is_faithful() {
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.model_name = Some("claude-opus-4-7".into());
        b.permission_mode = "acceptEdits".into();
        let c = b.build_command(None);
        assert_eq!(
            &c[..6],
            &[
                "claude",
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages"
            ]
        );
        assert!(c.windows(2).any(|w| w == ["--model", "claude-opus-4-7"]));
        assert!(c
            .windows(2)
            .any(|w| w == ["--permission-mode", "acceptEdits"]));
    }

    /// `--name` renames the CLI session. On a session of Fleetify's own
    /// that keeps the CLI's name in step with the row's title. A
    /// terminal-linked session is the user's: the name they gave it in
    /// their terminal stays.
    #[test]
    fn build_command_names_only_a_session_that_is_fleetifys_own() {
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.claude_session_id = Some("c0ffee".into());
        b.session_title = Some("Fix the login page".into());
        let c = b.build_command(None);
        assert!(c.windows(2).any(|w| w == ["--name", "Fix the login page"]));

        b.keep_upstream = true;
        let c = b.build_command(None);
        assert!(!c.iter().any(|a| a == "--name"), "{c:?}");
        assert!(
            !c.iter().any(|a| a == "Fix the login page"),
            "the title is passed nowhere else: {c:?}"
        );
        // It is still the same turn on the same conversation.
        assert!(c.windows(2).any(|w| w == ["--resume", "c0ffee"]));
    }

    /// No MCP config can be mounted in a container — the stdio sidecars
    /// are host `.exe` files and the in-process HTTP loopback lives on
    /// 127.0.0.1, which inside a container is the container itself. With
    /// no permission tool there is nothing to answer a prompt, so any
    /// mode other than bypass would hang the turn rather than fail it.
    #[test]
    fn container_session_forces_permission_bypass() {
        for mode in ["default", "plan", "acceptEdits"] {
            let mut b = ClaudeBridge::new("s", "docker://abc123/work");
            b.permission_mode = mode.into();
            let c = b.build_command(None);
            assert!(
                c.iter().any(|a| a == "--dangerously-skip-permissions"),
                "mode {mode} did not force bypass: {c:?}"
            );
            assert!(
                !c.iter().any(|a| a == "--permission-mode"),
                "mode {mode} still emitted --permission-mode: {c:?}"
            );
        }
    }

    #[test]
    fn local_session_keeps_its_permission_mode() {
        let mut b = ClaudeBridge::new("s", r"C:\proj");
        b.permission_mode = "plan".into();
        let c = b.build_command(None);
        assert!(c.windows(2).any(|w| w == ["--permission-mode", "plan"]));
        assert!(!c.iter().any(|a| a == "--dangerously-skip-permissions"));
    }

    #[test]
    fn container_session_mounts_no_mcp_config() {
        let b = ClaudeBridge::new("s", "docker://abc123/work");
        // Even when a path is offered, container mode must not mount it.
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(
            !c.iter().any(|a| a.starts_with("--mcp-config")),
            "container session mounted an MCP config: {c:?}"
        );
        assert!(!c.iter().any(|a| a == "--permission-prompt-tool"), "{c:?}");
    }

    /// Disabling AskUserQuestion while pointing the model at an `ask_user`
    /// tool that was never mounted is worse than doing neither: the model
    /// is told to call something that does not exist AND has its builtin
    /// taken away. Both halves must stay off together in a container.
    #[test]
    fn container_session_does_not_disable_ask_user_question() {
        let mut b = ClaudeBridge::new("s", "docker://abc123/work");
        b.ask_user_enabled = true;
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(!c.iter().any(|a| a == "--disallowedTools"), "{c:?}");
        assert!(!c.iter().any(|a| a == "AskUserQuestion"), "{c:?}");
    }

    #[test]
    fn local_session_still_disables_ask_user_question() {
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.ask_user_enabled = true;
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(c
            .windows(2)
            .any(|w| w == ["--disallowedTools", "AskUserQuestion"]));
    }

    #[test]
    fn local_session_still_mounts_the_mcp_config() {
        let b = ClaudeBridge::new("s", "/tmp/x");
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(c.iter().any(|a| a == "--mcp-config=/tmp/mcp.json"), "{c:?}");
    }

    #[test]
    fn swap_resume_for_continue_replaces_resume_pair() {
        let cmd = vec![
            "claude".to_string(),
            "--resume".to_string(),
            "ghost-id".to_string(),
            "--model".to_string(),
            "claude-opus-4-8".to_string(),
            "hi".to_string(),
        ];
        let healed = swap_resume_for_continue(cmd);
        // --resume and its orphaned id are gone; --continue took their place.
        assert!(!healed.iter().any(|a| a == "--resume"));
        assert!(!healed.iter().any(|a| a == "ghost-id"));
        assert!(healed.iter().any(|a| a == "--continue"));
        // Surrounding args + order preserved.
        assert_eq!(healed.first().unwrap(), "claude");
        assert_eq!(healed.last().unwrap(), "hi");
        assert!(healed
            .windows(2)
            .any(|w| w == ["--model", "claude-opus-4-8"]));
    }

    #[test]
    fn swap_resume_for_continue_noop_without_resume() {
        let cmd = vec![
            "claude".to_string(),
            "--continue".to_string(),
            "hi".to_string(),
        ];
        let out = swap_resume_for_continue(cmd.clone());
        assert_eq!(out, cmd);
    }

    #[test]
    fn build_command_passes_mcp_config_path_through() {
        let b = ClaudeBridge::new("s", "/tmp/x");
        let c = b.build_command(Some("/tmp/mcp.json"));
        // `=` form prevents the claude CLI's variadic --mcp-config
        // <configs...> from slurping the trailing prompt as a second
        // MCP path. See the comment in build_command itself.
        assert!(c.iter().any(|a| a == "--mcp-config=/tmp/mcp.json"));
        assert!(
            !c.iter().any(|a| a == "--mcp-config"),
            "must NOT use space-separated form which slurps positional message"
        );
    }

    #[test]
    fn build_command_staff_emits_constrained_tools_and_subagents() {
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.is_staff = true;
        b.system_prompt = Some("you are fleet".into());
        // A real staff turn always has an MCP config — `build_mcp_config`
        // splices fleet_memory in for staff — and the tool names are only
        // advertised when one is actually mounted, so the path has to be
        // present for this assertion to mean anything.
        let c = b.build_command(Some("/tmp/fleetify-mcp-test.json"));

        // --system-prompt is set without the prior `--tools ""` pair.
        assert!(c
            .windows(2)
            .any(|w| w == ["--system-prompt", "you are fleet"]));
        assert!(!c.windows(2).any(|w| w[0] == "--tools" && w[1].is_empty()));

        // --allowedTools constrains to Agent + research + mcp_memory.
        let idx = c
            .iter()
            .position(|s| s == "--allowedTools")
            .expect("--allowedTools");
        let names = &c[idx + 1];
        assert!(names.contains("Agent"));
        assert!(names.contains("WebSearch"));
        assert!(names.contains("WebFetch"));
        assert!(names.contains("mcp__fleet_memory__recall"));
        // Staff path must NOT advertise fleet_dispatch — staff uses the
        // [[DISPATCH:]] text protocol instead. Mounting the tool name
        // here would re-introduce the "Searched the web for select:
        // mcp__fleet_dispatch__dispatch_to_agent" symptom.
        assert!(!names.contains("mcp__fleet_dispatch__"));

        // --agents JSON registers the 5 named subagents.
        let aidx = c.iter().position(|s| s == "--agents").expect("--agents");
        let agents_json: serde_json::Value = serde_json::from_str(&c[aidx + 1]).unwrap();
        for name in [
            "code-reviewer",
            "bug-fixer",
            "test-writer",
            "researcher",
            "architect",
        ] {
            assert!(agents_json.get(name).is_some(), "missing subagent: {name}");
        }
    }

    #[test]
    fn build_command_non_staff_has_no_tool_restriction() {
        let b = ClaudeBridge::new("s", "/tmp/x");
        let c = b.build_command(None);
        assert!(!c.iter().any(|s| s == "--allowedTools"));
        assert!(!c.iter().any(|s| s == "--agents"));
    }

    #[test]
    fn permission_handler_in_default_mode_emits_prompt_tool_flag() {
        // With handler attached + default mode + an mcp config path,
        // the CLI gets `--permission-prompt-tool mcp__fleet_permission__permission_prompt`
        // so claude calls the fleet MCP instead of stalling on its
        // interactive prompt.
        let handler: super::super::permission::PermissionHandler =
            std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
        let b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(c.windows(2).any(|w| w
            == [
                "--permission-prompt-tool",
                "mcp__fleet_permission__permission_prompt"
            ]));
    }

    #[test]
    fn no_handler_means_no_prompt_tool_flag() {
        // The flag must NOT appear when no handler is wired — claude
        // would otherwise fail with "MCP tool not found".
        let b = ClaudeBridge::new("s", "/tmp/x");
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(!c.iter().any(|a| a == "--permission-prompt-tool"));
    }

    #[test]
    fn ask_user_enabled_disables_builtin_and_allowlists_ask_user() {
        // With ask_user_enabled + an mcp config path, the CLI must DISABLE the
        // built-in AskUserQuestion (it can't render headlessly in 2.1.x) and
        // the allow-list must include the model-facing ask_user MCP tool so it
        // doesn't hit a permission gate.
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.ask_user_enabled = true;
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(
            c.windows(2)
                .any(|w| w == ["--disallowedTools", "AskUserQuestion"]),
            "ask_user_enabled must disable the built-in AskUserQuestion"
        );
        assert!(
            c.iter().any(|a| a == "--append-system-prompt"),
            "must inject the ask_user usage instruction"
        );
        assert!(
            b.mcp_tool_names()
                .contains(&"mcp__fleet_permission__ask_user"),
            "ask_user tool must be allow-listed"
        );
    }

    #[test]
    fn no_ask_user_leaves_builtin_ask_question_untouched() {
        let b = ClaudeBridge::new("s", "/tmp/x");
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(!c.iter().any(|a| a == "AskUserQuestion"));
        assert!(!b
            .mcp_tool_names()
            .contains(&"mcp__fleet_permission__ask_user"));
    }

    #[test]
    fn permission_handler_in_accept_edits_mode_still_emits_prompt_tool_flag() {
        // acceptEdits auto-allows edits via the CLI's `--permission-mode`
        // flag, but the fleet_permission tool is STILL mounted so the
        // AskUserQuestion fallback path works (and non-edit tools can
        // round-trip through the renderer dialog).
        let handler: super::super::permission::PermissionHandler =
            std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
        let mut b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
        b.permission_mode = "acceptEdits".into();
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(c.iter().any(|a| a == "--permission-mode"));
        assert!(c.windows(2).any(|w| w
            == [
                "--permission-prompt-tool",
                "mcp__fleet_permission__permission_prompt"
            ]));
    }

    #[test]
    fn permission_handler_in_bypass_mode_still_emits_prompt_tool_flag() {
        // Bypass auto-allows ordinary tools, but AskUserQuestion can't run
        // headlessly so the CLI falls back to fleet_permission for it.
        // Verified empirically that --dangerously-skip-permissions and
        // --permission-prompt-tool coexist; the tool is only hit for
        // AskUserQuestion under bypass.
        let handler: super::super::permission::PermissionHandler =
            std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
        let mut b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
        b.permission_mode = "bypassPermissions".into();
        let c = b.build_command(Some("/tmp/mcp.json"));
        assert!(c.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert!(c.windows(2).any(|w| w
            == [
                "--permission-prompt-tool",
                "mcp__fleet_permission__permission_prompt"
            ]));
    }

    #[test]
    fn build_mcp_config_splices_fleet_permission_in_default_mode() {
        let handler: super::super::permission::PermissionHandler =
            std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
        let b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
        let cfg = b.build_mcp_config().expect("mcp config must exist");
        let servers = cfg.get("mcpServers").and_then(|v| v.as_object()).unwrap();
        assert!(servers.contains_key("fleet_permission"));
    }

    #[test]
    fn build_mcp_config_splices_fleet_permission_in_bypass_mode_too() {
        // fleet_permission is now mounted in ALL modes so the
        // AskUserQuestion fallback works under bypass.
        let handler: super::super::permission::PermissionHandler =
            std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
        let mut b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
        b.permission_mode = "bypassPermissions".into();
        let cfg = b.build_mcp_config().expect("mcp config must exist");
        let servers = cfg.get("mcpServers").and_then(|v| v.as_object()).unwrap();
        assert!(servers.contains_key("fleet_permission"));
    }

    #[test]
    fn mcp_tool_names_align_with_role_and_template() {
        // Non-staff baseline: memory + dispatch.
        let b = ClaudeBridge::new("s", "/tmp/x");
        let names = b.mcp_tool_names();
        assert!(names.contains(&"mcp__fleet_memory__recall"));
        assert!(names.contains(&"mcp__fleet_dispatch__dispatch_to_agent"));
        assert!(!names.contains(&"mcp__fleet_reveng__fetch_url"));

        // Staff: memory only.
        let mut s = ClaudeBridge::new("s", "/tmp/x");
        s.is_staff = true;
        let names = s.mcp_tool_names();
        assert!(names.contains(&"mcp__fleet_memory__recall"));
        assert!(!names.contains(&"mcp__fleet_dispatch__dispatch_to_agent"));

        // Reverse-engineering template adds reveng tools to non-staff.
        let mut r = ClaudeBridge::new("s", "/tmp/x");
        r.agent_template = Some("reverse_engineering".into());
        let names = r.mcp_tool_names();
        assert!(names.contains(&"mcp__fleet_reveng__fetch_url"));
        assert!(names.contains(&"mcp__fleet_reveng__discover_assets"));
    }

    #[test]
    fn effort_to_claude_maps_fleet_vocab() {
        assert_eq!(effort_to_claude("low", "claude-opus-4-8"), Some("low"));
        assert_eq!(
            effort_to_claude("extra_high", "claude-opus-4-8"),
            Some("xhigh")
        );
        assert_eq!(effort_to_claude("max", "claude-opus-4-8"), Some("max"));
        // ULTRA CODE (Fleetify-only top tier) maps to Claude's max reasoning.
        assert_eq!(
            effort_to_claude("ultra_code", "claude-opus-4-8"),
            Some("max")
        );
        // Sonnet lacks xhigh but Claude Code auto-falls-back, so we still pass it.
        assert_eq!(
            effort_to_claude("extra_high", "claude-sonnet-4-6"),
            Some("xhigh")
        );
        // Haiku has no effort lever.
        assert_eq!(effort_to_claude("high", "claude-haiku-4-5"), None);
        // Empty / unknown → omit the flag.
        assert_eq!(effort_to_claude("", "claude-opus-4-8"), None);
        assert_eq!(effort_to_claude("bogus", "claude-opus-4-8"), None);
    }

    #[test]
    fn build_command_includes_effort_flag() {
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.model_name = Some("claude-opus-4-8".into());
        b.effort = "high".into();
        let c = b.build_command(None);
        assert!(c.windows(2).any(|w| w == ["--effort", "high"]));
    }

    #[test]
    fn build_command_omits_effort_when_unset() {
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.model_name = Some("claude-opus-4-8".into());
        let c = b.build_command(None);
        assert!(!c.iter().any(|a| a == "--effort"));
    }

    #[test]
    fn build_command_default_mode_names_default_mode() {
        // Without a flag, a `defaultMode` in the user's or the project's
        // Claude settings picks the mode, and can raise it. Default (and any
        // mode the bridge doesn't map) names `default` on the command line.
        for mode in ["default", "something-else"] {
            let mut b = ClaudeBridge::new("s", "/tmp/x");
            b.permission_mode = mode.into();
            let c = b.build_command(None);
            assert!(
                c.windows(2).any(|w| w == ["--permission-mode", "default"]),
                "{mode}: {c:?}"
            );
        }
    }

    #[test]
    fn build_command_dont_ask_mode_names_dont_ask() {
        // Claude's own `dontAsk`: deny any tool its permission rules don't
        // allow, rather than ask.
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.permission_mode = "dontAsk".into();
        let c = b.build_command(None);
        assert!(
            c.windows(2).any(|w| w == ["--permission-mode", "dontAsk"]),
            "{c:?}"
        );
    }

    #[test]
    fn build_command_plan_mode_sets_permission_mode_plan() {
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.permission_mode = "plan".into();
        let c = b.build_command(None);
        assert!(c.windows(2).any(|w| w == ["--permission-mode", "plan"]));
    }

    /// Advertising a tool whose server never started is how the model ends
    /// up calling something that cannot answer, and the failure reads as a
    /// hallucinated tool rather than a missing mount. In a container none of
    /// the fleet sidecars start — they resolve to host `.exe` paths — so the
    /// names must not appear in --allowedTools either.
    #[test]
    fn staff_in_a_container_advertises_no_fleet_tools() {
        let mut b = ClaudeBridge::new("s1", "docker://abc123/work");
        b.is_staff = true;
        // Even when a config path IS handed in, the container branch drops
        // it — so the names must be dropped with it.
        let c = b.build_command(Some("/tmp/fleetify-mcp-test.json"));
        let idx = c
            .iter()
            .position(|s| s == "--allowedTools")
            .expect("--allowedTools");
        let names = &c[idx + 1];
        assert!(names.contains("Agent"), "names: {names}");
        assert!(
            !names.contains("mcp__fleet_"),
            "no fleet server is mounted in a container, so none may be advertised: {names}"
        );
        assert!(
            !c.iter().any(|a| a.starts_with("--mcp-config")),
            "a host mcp-config path must never reach a container turn"
        );
    }
}
