//! What the session list shows of a chat.

use serde_json::Value;

use super::message::{Message, Role};
use super::transcript::{SubagentStatus, Transcript};
use crate::js;
use crate::sessions::list::{one_line, ChatGlance, Subagent, SubagentState};

impl Transcript {
    /// What the session list shows of it.
    pub fn glance(&self) -> ChatGlance {
        ChatGlance {
            streaming: self.turn.running,
            asks_permission: self.permission.is_some(),
            detail: self.detail(),
            first_ask: self.first_ask(),
            subagents: self.subagents.iter().map(|s| row(s)).collect(),
        }
    }

    /// What its agent is at, on one line: what it asks, the tool it runs, the
    /// last line it writes, or the first of its last answer. Empty when
    /// nothing is known.
    fn detail(&self) -> String {
        let asked = self.questions.as_ref().and_then(|q| q.questions.first());
        if let Some(asked) = asked.filter(|asked| !asked.question.is_empty()) {
            return one_line(&asked.question);
        }
        if let Some(asked) = &self.permission {
            let on = match &asked.input {
                Value::Null => &Value::String(asked.command.clone()),
                input => input,
            };
            return format!("Approve {}?", tool_phrase(&asked.tool_name, on));
        }
        if let Some((_, call)) = self.calls.last() {
            return tool_phrase(&call.name, &call.input);
        }
        let answer = self.answer_text();
        let mut lines = js::trim(&answer).rsplit('\n');
        if let Some(last) = lines.find(|line| !js::trim(line).is_empty()) {
            return one_line(last);
        }
        let mut messages = self.messages.iter().rev();
        messages
            .find_map(|message| says(message, Role::Assistant))
            .unwrap_or_default()
    }

    /// The first thing the user asked, on one line.
    fn first_ask(&self) -> String {
        let mut messages = self.messages.iter();
        messages
            .find_map(|message| says(message, Role::User))
            .unwrap_or_default()
    }
}

/// The first text of a message of `role`'s, on one line.
fn says(message: &Message, role: Role) -> Option<String> {
    if message.role != role {
        return None;
    }
    let mut texts = message.content.iter().filter_map(|block| block.text());
    texts.find(|text| !js::trim(text).is_empty()).map(one_line)
}

fn row(subagent: &super::transcript::Subagent) -> Subagent {
    let kind = subagent
        .task_type
        .as_deref()
        .filter(|kind| !kind.is_empty());
    Subagent {
        id: subagent.id.clone(),
        title: match subagent.description.as_str() {
            "" => kind.unwrap_or("Sub-agent").to_owned(),
            title => title.to_owned(),
        },
        state: match subagent.status {
            SubagentStatus::Running => SubagentState::Running,
            SubagentStatus::Completed => SubagentState::Done,
            SubagentStatus::Failed => SubagentState::Failed,
            SubagentStatus::Stopped => SubagentState::Stopped,
        },
    }
}

/// "Edit CheckoutForm.tsx", "Bash npm test": a tool and what it works on.
fn tool_phrase(name: &str, input: &Value) -> String {
    let mut tool = name;
    // `mcp__<server>__`, for a server with no underscore in its name.
    if let Some((server, rest)) = name.strip_prefix("mcp__").and_then(|n| n.split_once("__")) {
        if !server.is_empty() && !server.contains('_') {
            tool = rest;
        }
    }
    let keys = ["file_path", "path", "command", "pattern", "url", "query"];
    let on = match input {
        Value::String(on) => on.as_str(),
        input => {
            let mut values = keys.iter().filter_map(|key| input.get(key));
            let first = values.find(|value| !value.is_null());
            first.and_then(Value::as_str).unwrap_or_default()
        }
    };
    let mut parts = on.rsplit('/').filter(|part| !part.is_empty());
    let on = match on.contains('/') && !on.contains(' ') {
        true => parts.next().unwrap_or(on),
        false => on,
    };
    match on {
        "" => one_line(tool),
        on => one_line(&format!("{tool} {on}")),
    }
}
