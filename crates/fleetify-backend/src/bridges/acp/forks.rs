//! Helpers the hand-forked ACP bridges (OpenCode, Hermes, Grok Build, and
//! partly Kimi) carried as byte-identical copies: the
//! `session/update` translation, the model list, the permission option, and
//! the turn's tokens and cost. The profile bridge (`acp_agent`) has its own
//! versions, which differ.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};

use crate::bridges::BridgeEvent;

/// Forward one `session/update` notification to the turn as a
/// [`BridgeEvent`]: message and thought chunks, tool calls and their
/// updates, slash commands; `usage_update` records the agent's cumulative
/// cost in `cost_acc`. Nothing once the turn is aborted.
pub(crate) async fn translate_session_update(
    params: Value,
    tx: &mpsc::Sender<BridgeEvent>,
    cost_acc: &Arc<Mutex<Option<f64>>>,
    aborted: &Arc<AtomicBool>,
) {
    if aborted.load(Ordering::SeqCst) {
        return;
    }
    let update = params.get("update").cloned().unwrap_or(Value::Null);
    let kind = update
        .get("sessionUpdate")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    match kind {
        "agent_message_chunk" => {
            let content = update.get("content").cloned().unwrap_or(Value::Null);
            let text = content.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let is_thought = content
                .get("annotations")
                .and_then(|a| a.get("thought"))
                .and_then(|t| t.as_bool())
                .unwrap_or(false);
            if !text.is_empty() {
                let event = if is_thought {
                    BridgeEvent::Thinking { text: text.into() }
                } else {
                    BridgeEvent::MessageDelta { text: text.into() }
                };
                let _ = tx.send(event).await;
            }
        }
        "agent_thought_chunk" => {
            let text = update
                .get("content")
                .and_then(|c| c.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !text.is_empty() {
                let _ = tx.send(BridgeEvent::Thinking { text: text.into() }).await;
            }
        }
        "tool_call" => {
            let (name, input) = translate_acp_tool_call(&update);
            let tool_id = update
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let _ = tx
                .send(BridgeEvent::ToolStart {
                    tool_id,
                    name,
                    input,
                })
                .await;
        }
        "tool_call_update" => {
            let status = update
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let tool_id = update
                .get("toolCallId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let mut input_patch = serde_json::Map::new();
            if update.get("rawInput").is_some() || update.get("locations").is_some() {
                let (_, translated) = translate_acp_tool_call(&update);
                if let Some(obj) = translated.as_object() {
                    for (k, v) in obj {
                        input_patch.insert(k.clone(), v.clone());
                    }
                }
            }
            if let Some(content) = update.get("content").and_then(|v| v.as_array()) {
                for block in content {
                    if block.get("type").and_then(|v| v.as_str()) == Some("diff") {
                        if let Some(old) = block.get("oldText").and_then(|v| v.as_str()) {
                            input_patch.insert("old_string".into(), Value::String(old.into()));
                        }
                        if let Some(new) = block.get("newText").and_then(|v| v.as_str()) {
                            input_patch.insert("new_string".into(), Value::String(new.into()));
                        }
                        if !input_patch.contains_key("file_path") {
                            if let Some(p) = block.get("path").and_then(|v| v.as_str()) {
                                input_patch.insert("file_path".into(), Value::String(p.into()));
                            }
                        }
                    }
                }
            }
            if !input_patch.is_empty() {
                let _ = tx
                    .send(BridgeEvent::ToolUpdate {
                        tool_id: tool_id.clone(),
                        input: Value::Object(input_patch),
                    })
                    .await;
            }
            if status == "completed" || status == "failed" {
                let output = extract_tool_output(update.get("content").unwrap_or(&Value::Null));
                let _ = tx
                    .send(BridgeEvent::ToolEnd {
                        tool_id,
                        output,
                        is_error: status == "failed",
                    })
                    .await;
            }
        }
        "usage_update" => {
            if let Some(c) = cost_from_usage_update(&update) {
                *cost_acc.lock().await = Some(c);
            }
        }
        "available_commands_update" => {
            let commands = update
                .get("availableCommands")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()));
            let _ = tx.send(BridgeEvent::SlashCommands { commands }).await;
        }
        _ => {}
    }
}

/// Translate an ACP `tool_call` / `tool_call_update` into a Claude-style
/// `(name, input)` pair the renderer's Process Viewer already classifies.
/// Protocol-level (kind→name).
pub(crate) fn translate_acp_tool_call(update: &Value) -> (String, Value) {
    let raw_kind = update
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("other");
    let raw_input = update
        .get("rawInput")
        .cloned()
        .unwrap_or(Value::Object(Default::default()));
    let locations: Vec<Value> = update
        .get("locations")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let tool_name = match raw_kind {
        "read" => "Read",
        "edit" => "Edit",
        "delete" => "Delete",
        "move" => "Move",
        "search" => "Grep",
        "execute" => "Bash",
        "think" => "Think",
        "fetch" => "WebFetch",
        _ => "Tool",
    };
    let tool_name = match tool_name {
        "Tool" => server_tool_name(update).unwrap_or_else(|| "Tool".to_string()),
        named => named.to_string(),
    };

    let mut input = if raw_input.is_object() {
        raw_input
    } else {
        json!({})
    };
    if input.get("file_path").is_none() {
        if let Some(p) = locations
            .first()
            .and_then(|l| l.get("path"))
            .and_then(|p| p.as_str())
        {
            input["file_path"] = Value::String(p.to_string());
        }
    }
    (tool_name, input)
}

/// The name an attached server's tool goes by
/// (`mcp__server_<slug>__<tool>`), read from the call's title: ACP has no
/// kind for it, and OpenCode's title joins the server's name and the
/// tool's with one `_`, where others use two. None for any other tool.
fn server_tool_name(update: &Value) -> Option<String> {
    let rest = update.get("title")?.as_str()?.strip_prefix("server_")?;
    crate::services::remote::server_tools::TOOLS
        .iter()
        .find_map(|tool| {
            let slug = rest.strip_suffix(tool)?;
            let slug = slug.strip_suffix("__").or_else(|| slug.strip_suffix('_'))?;
            (!slug.is_empty()).then(|| format!("mcp__server_{slug}__{tool}"))
        })
}

/// Flatten an ACP tool `content` block array into display text for `ToolEnd`.
pub(crate) fn extract_tool_output(content: &Value) -> String {
    let Some(arr) = content.as_array() else {
        return String::new();
    };
    let mut buf = String::new();
    for block in arr {
        let kind = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "content" => {
                if let Some(text) = block
                    .get("content")
                    .and_then(|inner| inner.get("text"))
                    .and_then(|v| v.as_str())
                {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(text);
                }
            }
            "text" => {
                if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(text);
                }
            }
            "diff" => {
                if let Some(p) = block.get("path").and_then(|v| v.as_str()) {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(&format!("[diff: {p}]"));
                }
            }
            _ => {}
        }
    }
    buf
}

/// Extract `(currentModelId, availableModels)` from a `session/new` (or
/// `session/set_config_option`) result. Prefers the dedicated `models` field,
/// falling back to the `configOptions` entry whose `category`/`id` is
/// `"model"`.
pub(crate) fn parse_session_models(result: &Value) -> (String, Vec<ModelInfo>) {
    // Preferred: the dedicated `models` field.
    if let Some(models) = result.get("models") {
        let cur = models
            .get("currentModelId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let list: Vec<ModelInfo> = models
            .get("availableModels")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| {
                        let id = m.get("modelId").and_then(|v| v.as_str())?;
                        let name = m.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                        Some(ModelInfo {
                            id: id.to_string(),
                            name: name.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !cur.is_empty() || !list.is_empty() {
            return (cur, list);
        }
    }
    // Fallback: the `configOptions` entry categorised as `model`.
    if let Some(opts) = result.get("configOptions").and_then(|v| v.as_array()) {
        for opt in opts {
            let is_model = opt.get("id").and_then(|v| v.as_str()) == Some("model")
                || opt.get("category").and_then(|v| v.as_str()) == Some("model");
            if is_model {
                let cur = opt
                    .get("currentValue")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let list: Vec<ModelInfo> = opt
                    .get("options")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            // ACP lets a select group its options (`{group,
                            // name, options}`), by provider for instance.
                            .flat_map(|m| match m.get("options").and_then(|v| v.as_array()) {
                                Some(grouped) => grouped.iter().collect::<Vec<_>>(),
                                None => vec![m],
                            })
                            .filter_map(|m| {
                                let id = m.get("value").and_then(|v| v.as_str())?;
                                let name = m.get("name").and_then(|v| v.as_str()).unwrap_or(id);
                                Some(ModelInfo {
                                    id: id.to_string(),
                                    name: name.to_string(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                return (cur, list);
            }
        }
    }
    (String::new(), Vec::new())
}

/// Pick the `optionId` to return for a `session/request_permission`, by
/// matching the option `kind` rather than assuming a literal id. The ACP
/// permission request carries `options: [{optionId, name, kind}]` where kind
/// is `allow_once|allow_always|reject_once|reject_always`. For `approve` we
/// prefer `allow_once` (fall back to any `allow_*`); for deny we prefer
/// `reject_once` (fall back to any `reject_*`). `None` if no option matches.
pub(crate) fn pick_permission_option(options: &Value, approve: bool) -> Option<String> {
    let arr = options.as_array()?;
    let (exact, prefix) = if approve {
        ("allow_once", "allow")
    } else {
        ("reject_once", "reject")
    };
    let chosen = arr
        .iter()
        .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some(exact))
        .or_else(|| {
            arr.iter().find(|o| {
                o.get("kind")
                    .and_then(|v| v.as_str())
                    .is_some_and(|k| k.starts_with(prefix))
            })
        })?;
    chosen
        .get("optionId")
        .and_then(|v| v.as_str())
        .map(String::from)
}

/// One selectable model the agent's session offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
}

/// Serialize a model list to the `[{id, label}]` array the renderer's model
/// picker consumes (mirrors the catalog `ModelSpec` shape's id/label).
pub fn models_to_json(models: &[ModelInfo]) -> Value {
    Value::Array(
        models
            .iter()
            .map(|m| json!({ "id": m.id, "label": m.name }))
            .collect(),
    )
}

/// Decide whether to issue a `session/set_config_option` for the model.
/// Returns `Some(model)` only when a model was requested, differs from the
/// session's current model, and is actually offered by the agent.
pub(crate) fn select_model_to_apply(
    requested: Option<&str>,
    current: &str,
    available: &[ModelInfo],
) -> Option<String> {
    match requested {
        // Apply when a model is requested, differs from current, and is
        // either offered OR the list is unknown yet (the `session/load`
        // resume path returns no model list — apply best-effort).
        Some(m)
            if m != current && (available.is_empty() || available.iter().any(|x| x.id == m)) =>
        {
            Some(m.to_string())
        }
        _ => None,
    }
}

/// Map Fleet's `permission_mode` onto the agent's ACP session *mode*
/// (`session/set_config_option` configId `"mode"`). Only `plan` needs a
/// non-default mode; everything else stays on OpenCode's default `build`
/// mode, so we return `None` (don't issue a set) for those.
pub(crate) fn permission_mode_to_session_mode(mode: &str) -> Option<&'static str> {
    match mode {
        "plan" => Some("plan"),
        _ => None,
    }
}

/// Per-turn `(input_tokens, output_tokens)` from a `session/prompt` response.
/// The agents report `usage: {inputTokens, outputTokens, thoughtTokens, ...}`;
/// thinking tokens are billed as output, so they fold into the output count.
pub(crate) fn tokens_from_prompt_result(result: &Value) -> (u64, u64) {
    let u = result.get("usage").unwrap_or(result);
    let input = u.get("inputTokens").and_then(|v| v.as_u64()).unwrap_or(0);
    let output = u.get("outputTokens").and_then(|v| v.as_u64()).unwrap_or(0);
    let thought = u.get("thoughtTokens").and_then(|v| v.as_u64()).unwrap_or(0);
    (input, output + thought)
}

/// The agent's own cumulative cost in USD from a `usage_update` event
/// (`update.cost.amount`). `None` when absent.
pub(crate) fn cost_from_usage_update(update: &Value) -> Option<f64> {
    update
        .get("cost")
        .and_then(|c| c.get("amount"))
        .and_then(|v| v.as_f64())
}
