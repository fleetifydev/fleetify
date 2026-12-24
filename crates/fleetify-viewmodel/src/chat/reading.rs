//! A chat's messages as they are read.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;

use super::message::{Block, Message, Role};
use crate::js;

/// The messages the chat shows: without what introduced an agent to its work,
/// and each tool call together with its result, when that came in a later
/// message.
///
/// A turn the app runs stores a call and its result in one message. A CLI's
/// own transcript keeps the result in the message after it, and so is a
/// mirrored conversation stored.
pub fn shown(messages: &[Arc<Message>]) -> Vec<Arc<Message>> {
    let mut shown: Vec<_> = messages
        .iter()
        .filter(|message| !is_intro(message))
        .cloned()
        .collect();
    // The calls that have no result yet, and the message each is in.
    let mut waiting: HashMap<&str, usize> = HashMap::new();
    let mut found: BTreeMap<usize, Vec<Block>> = BTreeMap::new();
    for (at, message) in messages.iter().filter(|m| !is_intro(m)).enumerate() {
        match message.role {
            Role::Assistant => {
                let own: HashSet<_> = message.content.iter().filter_map(result_of).collect();
                for block in &message.content {
                    let Block::ToolUse { tool_id, .. } = block else {
                        continue;
                    };
                    if tool_id.is_empty() {
                        continue;
                    }
                    if own.contains(tool_id.as_str()) {
                        waiting.remove(tool_id.as_str());
                    } else {
                        waiting.insert(tool_id, at);
                    }
                }
            }
            Role::User => {
                for block in &message.content {
                    let call = result_of(block).and_then(|id| waiting.remove(id));
                    if let Some(call) = call {
                        found.entry(call).or_default().push(block.clone());
                    }
                }
            }
            Role::System => {}
        }
    }
    for (at, results) in found {
        Arc::make_mut(&mut shown[at]).content.extend(results);
    }
    shown
}

fn is_intro(message: &Message) -> bool {
    message.role == Role::User && message.first_text().starts_with("[fleet:auto-intro]")
}

fn result_of(block: &Block) -> Option<&str> {
    match block {
        Block::ToolResult { tool_id, .. } if !tool_id.is_empty() => Some(tool_id),
        _ => None,
    }
}

/// Whether a tool call starts an agent of the agent's own.
pub fn starts_agent(tool: &str) -> bool {
    matches!(tool, "Task" | "task" | "Agent" | "agent")
}

/// What such an agent is to do, in a line.
pub fn agent_task(input: &Value) -> String {
    let told = [&input["description"], &input["prompt"]];
    let told = told.into_iter().find(|told| !told.is_null());
    let task = told.map(js::text).unwrap_or_default();
    let line = js::trim(&task).split('\n').next().unwrap_or_default();
    match line {
        "" => "Agent".to_owned(),
        line if js::len(line) > 80 => format!("{}…", js::head(line, 80)),
        line => line.to_owned(),
    }
}
