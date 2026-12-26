//! A chat's messages as they are read.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;

use super::message::{Block, Message, Role};
use crate::{clock, js};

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

/// What is left of a conversation that was compacted, if `message` says it.
pub fn compact_summary(message: &Message) -> Option<&str> {
    let text = message.first_text().trim_start();
    text.strip_prefix("[fleet:compact-summary]")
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

/// Whether a message is one of the agent's commands: `/name`, on one line.
pub fn is_command(text: &str) -> bool {
    let mut rest = text.chars();
    rest.next() == Some('/')
        && rest.next().is_some_and(|c| c.is_ascii_alphabetic())
        && !text.contains('\n')
}

/// What a message is called in the project's memory: the first line that says
/// something, without its markdown.
pub fn title_of(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
    let line = line.unwrap_or("Saved message");
    let line = line.trim_start_matches('#').trim_start();
    let line = line
        .strip_prefix(['-', '*', '•'])
        .filter(|rest| !rest.starts_with('*'))
        .map_or(line, str::trim_start);
    let bold = line
        .strip_prefix("**")
        .and_then(|line| line.strip_suffix("**"));
    let title: String = bold.unwrap_or(line).chars().take(120).collect();
    if title.is_empty() {
        "Saved message".to_owned()
    } else {
        title
    }
}

/// When a message was written, in Unix milliseconds.
pub fn written_at(message: &Message) -> Option<i64> {
    clock::parse(&message.timestamp)
}

/// The host of an address, as a card names it.
pub fn host_of(url: &str) -> String {
    let after = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = after.split(['/', '?', '#']).next().unwrap_or(after);
    let host = host.rsplit('@').next().unwrap_or(host);
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

/// How large a file is, as its card says it.
pub fn size_of(bytes: u64) -> String {
    let count = bytes as f64;
    if bytes >= 1 << 20 {
        format!("{:.1} MB", count / 1_048_576.0)
    } else if bytes >= 1 << 10 {
        format!("{:.1} KB", count / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
