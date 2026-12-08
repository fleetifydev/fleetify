//! Claude Code's stream-json output, read into [`BridgeEvent`]s. `parse_event`
//! is pure: one message in, the events it means out, with the turn's state
//! in a [`ParseState`].

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::{BridgeEvent, PriceFn};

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
    /// Prices the turn's tokens when the CLI reports no cost of its own.
    price: Option<PriceFn>,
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
            price: None,
        }
    }

    /// Prices the turn with `price` when the CLI's `result` reports a cost
    /// of 0. Without it that cost stays 0.
    pub fn with_price(mut self, price: PriceFn) -> Self {
        self.price = Some(price);
        self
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

/// A background task event of Claude Code's (`task_started`, `task_progress`, `task_notification`,
/// and `task_updated` when it ends a task) as the renderer's `subagent_*` frame; `None` for other
/// subtypes and for a `task_updated` that does not end its task. A command the agent left running
/// is a task too (`task_type: "local_bash"`); `-p` mode stops it when the turn ends.
fn task_frame(subtype: &str, event: &Value) -> Option<Value> {
    let id = s(event, "task_id")?;
    let usage = event.get("usage").cloned().unwrap_or(json!({}));
    let n = |k: &str| usage.get(k).and_then(|x| x.as_u64());
    match subtype {
        "task_started" => Some(json!({
            "type": "subagent_start",
            "task_id": id,
            "tool_use_id": event.get("tool_use_id"),
            "description": s(event, "description").unwrap_or_default(),
            "task_type": event.get("subagent_type"),
            "kind": event.get("task_type"),
        })),
        "task_progress" => Some(json!({
            "type": "subagent_progress",
            "task_id": id,
            "description": s(event, "description").unwrap_or_default(),
            "total_tokens": n("total_tokens").unwrap_or(0),
            "tool_uses": n("tool_uses").unwrap_or(0),
            "duration_ms": n("duration_ms").unwrap_or(0),
            "last_tool_name": event.get("last_tool_name"),
        })),
        "task_notification" => Some(json!({
            "type": "subagent_end",
            "task_id": id,
            "status": match event.get("status").and_then(|x| x.as_str()) {
                Some("failed") => "failed",
                Some("stopped") | Some("killed") => "stopped",
                _ => "completed",
            },
            "summary": s(event, "summary").filter(|x| !x.is_empty()),
            "total_tokens": n("total_tokens"),
            "tool_uses": n("tool_uses"),
            "duration_ms": n("duration_ms"),
        })),
        "task_updated" => {
            let status = match event.get("patch")?.get("status")?.as_str()? {
                "completed" => "completed",
                "failed" => "failed",
                "killed" | "stopped" => "stopped",
                _ => return None,
            };
            Some(json!({
                "type": "subagent_end",
                "task_id": id,
                "status": status,
                "summary": null,
                "total_tokens": null,
                "tool_uses": null,
                "duration_ms": null,
            }))
        }
        _ => None,
    }
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(String::from)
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
                    crate::usage::claude_billing(event.get("apiKeySource").and_then(|x| x.as_str()))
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
            } else if let Some(frame) = task_frame(subtype, event) {
                out.push(BridgeEvent::Task { frame });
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
                    windows: json!([crate::usage::claude_window(info)]),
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
            // The host's price fallback when total_cost_usd is 0 (parity with
            // the Python bridge: "use Claude's reported cost, fall back to
            // calculation"). The price table is the host's (`with_price`).
            let reported = event
                .get("total_cost_usd")
                .and_then(|x| x.as_f64())
                .unwrap_or(0.0);
            let cost_usd = if reported > 0.0 {
                reported
            } else if let (Some(m), Some(price)) = (&st.model, st.price) {
                price(m, input_tokens, output_tokens, cache_read, cache_write)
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

/// Whether [`parse_event`] reads messages of this `type`. The rest (control
/// traffic, keep-alives, types newer than this driver) yield no event; a
/// host's [`ControlHook`](super::control::ControlHook) gets them instead.
pub fn reads_type(kind: &str) -> bool {
    matches!(
        kind,
        "system" | "stream_event" | "assistant" | "user" | "rate_limit_event" | "result"
    )
}

/// Joins stream-json lines into messages. The CLI writes one message per
/// line, but a line that isn't JSON on its own is kept and joined with the
/// lines after it until they parse together.
#[derive(Debug, Default)]
pub struct StreamJsonDecoder {
    buffer: String,
}

impl StreamJsonDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// One trimmed, non-empty line of stdout: the message it completes, if
    /// any.
    pub fn push(&mut self, line: &str) -> Option<Value> {
        match serde_json::from_str(line) {
            Ok(v) => {
                self.buffer.clear();
                Some(v)
            }
            Err(_) => {
                self.buffer.push_str(line);
                match serde_json::from_str(&self.buffer) {
                    Ok(v) => {
                        self.buffer.clear();
                        Some(v)
                    }
                    Err(_) => None,
                }
            }
        }
    }
}
