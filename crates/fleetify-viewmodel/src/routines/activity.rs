//! What a run's agent did, from its session's messages
//! (`RunDetailView`, `useRunSummary`).

use std::sync::Arc;

use serde_json::Value;

use super::{Outcome, Run};
use crate::chat::{Block, Message, Role, Transcript};
use crate::{clock, js};

/// How long the short text of what an agent said is at the most.
const MOST_TEXT: usize = 220;
/// Messages can be timed to the second.
const SLACK_MS: i64 = 1000;

/// A part of what an agent did.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Markdown.
    Text(String),
    /// Tool calls with nothing said between them.
    Tools(Vec<Call>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    /// `read`, `edit`, `execute`, … where the agent says it.
    pub kind: Option<String>,
    pub input: Value,
}

/// What `message` shows of what an agent did. What it thought isn't in it.
pub fn parts(message: &Message) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for block in &message.content {
        match (block, parts.last_mut()) {
            (Block::Text { text }, Some(Part::Text(before))) => {
                before.push_str("\n\n");
                before.push_str(text);
            }
            (Block::Text { text }, _) => parts.push(Part::Text(text.clone())),
            (
                Block::ToolUse {
                    tool_name,
                    tool_kind,
                    input,
                    ..
                },
                last,
            ) => {
                let call = Call {
                    tool: tool_name.clone(),
                    kind: tool_kind.clone(),
                    input: input.clone(),
                };
                match last {
                    Some(Part::Tools(calls)) => calls.push(call),
                    _ => parts.push(Part::Tools(vec![call])),
                }
            }
            _ => {}
        }
    }
    parts
}

/// What came in `run` that isn't the user's, oldest first. Its session has the
/// messages of other runs as well.
pub fn of_run<'a>(messages: &'a [Arc<Message>], run: &Run) -> Vec<&'a Arc<Message>> {
    let until = run.finished_at.map_or(i64::MAX, |at| at + SLACK_MS);
    let mut of_run: Vec<_> = newest(messages, run.started_at)
        .filter(|message| message.role != Role::User)
        .filter(|message| came(message).is_none_or(|at| at <= until))
        .collect();
    of_run.reverse();
    of_run
}

/// Whether what `run` did can begin before `messages`, the newest of its
/// session.
fn begins_before(messages: &[Arc<Message>], run: &Run) -> bool {
    let first = messages.first().and_then(|message| came(message));
    first.is_some_and(|at| at >= run.started_at)
}

/// Whether the messages that are there leave out the run's first, and older ones
/// can be read.
pub fn lacks_start(transcript: &Transcript, run: &Run) -> bool {
    let history = &transcript.history;
    history.loaded
        && history.older
        && !history.loading_older
        && begins_before(&transcript.messages, run)
}

/// When a message came, in Unix milliseconds.
fn came(message: &Message) -> Option<i64> {
    clock::parse(&message.timestamp)
}

/// What some tool calls did: one of it, and several.
struct Did {
    verb: &'static str,
    one: String,
    several: &'static str,
}

fn did(call: &Call) -> Did {
    let tool = call.tool.to_lowercase();
    let kind = call.kind.as_deref().unwrap_or_default().to_lowercase();
    let has = |part: &str| tool.contains(part);
    let (verb, one, several) = match (&*kind, &*tool) {
        ("execute", _) | (_, "bash") => ("ran", "a command", "commands"),
        _ if has("run_command") || has("shell") => ("ran", "a command", "commands"),
        ("read", _) | (_, "read") => ("read", "a file", "files"),
        ("edit", _) | (_, "edit") => ("edited", "a file", "files"),
        _ if has("multiedit") => ("edited", "a file", "files"),
        (_, "write") => ("wrote", "a file", "files"),
        (_, "glob") => ("globbed", "a pattern", "patterns"),
        ("fetch", _) => ("fetched", "a URL", "URLs"),
        _ if has("webfetch") || has("url_fetch") => ("fetched", "a URL", "URLs"),
        _ if has("websearch") || has("web_search") => ("searched the web", "", ""),
        ("search", _) | (_, "grep") => ("searched", "for a pattern", "queries"),
        _ if has("search") => ("searched", "for a pattern", "queries"),
        _ if has("todo") => ("updated", "todos", "todos"),
        ("agent", _) | (_, "task") => ("dispatched", "an agent", "agents"),
        ("move", _) => ("moved", "a file", "files"),
        ("delete", _) => ("deleted", "a file", "files"),
        ("think", _) => ("thought", "", ""),
        _ if has("think") => ("thought", "", ""),
        (_, "") => ("used", "a tool", "tools"),
        _ => {
            return Did {
                verb: "used",
                one: call.tool.clone(),
                several: "tools",
            }
        }
    };
    Did {
        verb,
        one: one.to_owned(),
        several,
    }
}

/// "Edited a file, ran 2 commands".
pub fn summary(calls: &[Call]) -> String {
    let mut all: Vec<(Did, usize)> = Vec::new();
    for call in calls {
        let did = did(call);
        match all.iter_mut().find(|(other, _)| other.verb == did.verb) {
            Some((_, count)) => *count += 1,
            None => all.push((did, 1)),
        }
    }
    let phrases = all.iter().map(|(did, count)| match (&*did.one, count) {
        ("", _) => did.verb.to_owned(),
        (one, 1) => format!("{} {one}", did.verb),
        (_, count) => format!("{} {count} {}", did.verb, did.several),
    });
    js::capitalised(&phrases.collect::<Vec<_>>().join(", "))
}

/// The messages that came since `since`, in Unix milliseconds, the newest
/// first.
fn newest(messages: &[Arc<Message>], since: i64) -> impl Iterator<Item = &Arc<Message>> {
    messages.iter().rev().take_while(move |message| {
        // One without a readable time came as the app looked on.
        came(message).is_none_or(|at| at + SLACK_MS >= since)
    })
}

/// What an agent said last since `since`.
pub fn outcome(messages: &[Arc<Message>], since: i64) -> Option<Outcome> {
    let last = newest(messages, since).find(|message| message.role == Role::Assistant)?;
    let mut said: Vec<&str> = Vec::new();
    let mut outcome = Outcome::default();
    for block in &last.content {
        match block {
            Block::Text { text } => said.extend(text.split_whitespace()),
            Block::ToolUse { .. } => outcome.tools += 1,
            Block::Thinking { .. } => outcome.has_thought = true,
            _ => {}
        }
    }
    outcome.text = said.join(" ");
    if outcome.text.is_empty() && outcome.tools > 0 {
        let tools = if outcome.tools == 1 { "tool" } else { "tools" };
        outcome.text = format!("Ran {} {tools}", outcome.tools);
    }
    if js::len(&outcome.text) > MOST_TEXT {
        outcome.text = format!("{}…", js::head(&outcome.text, MOST_TEXT - 3));
    }
    Some(outcome)
}

/// Why the turn since `since` came to nothing, where the chat says so.
pub fn failure(messages: &[Arc<Message>], since: i64) -> Option<String> {
    // An agent that went on after it got over it.
    let last = newest(messages, since)
        .take_while(|message| message.role != Role::Assistant)
        .find(|message| message.is_own())?;
    let is = |kind: &str| last.id.starts_with(kind);
    if is("auth-required-") || is("cli-login-") {
        return Some("The agent has to be signed in first".to_owned());
    }
    if !is("error-") && !is("warn-") {
        return None;
    }
    let said = last.first_text();
    let said = said.strip_prefix("Task failed:").unwrap_or(said).trim();
    let said = if said.is_empty() {
        "Routine failed"
    } else {
        said
    };
    Some(said.to_owned())
}
