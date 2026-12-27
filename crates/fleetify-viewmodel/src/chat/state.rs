//! One chat: what it shows, and what it has to remember to go on.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Map, Value};

use super::connection::{Answered, Link};
use super::context::Cx;
use super::fleet::Deadline;
use super::history::Messages;
use super::message::{patched, Block, Message, Page, Role};
use super::prompts::Prompts;
use super::send::Sending;
use super::transcript::{
    Step, StepStatus, Subagent, SubagentStatus, SubagentUsage, ToolCall, Transcript, Turn,
};
use crate::{clock, js};

/// How many tool calls a chat remembers.
const STEPS: usize = 200;
/// The kind of a task that is a command left running, which has nothing to
/// look at.
const LEFT_RUNNING: &str = "local_bash";

#[derive(Default)]
pub(super) struct Chat {
    pub id: String,
    pub shown: Transcript,
    /// How many windows show it.
    pub open: usize,
    /// When something last happened in it.
    pub touched: i64,
    /// When the agent began to think, while it does.
    pub thinking_since: Option<i64>,
    /// Until when [`Transcript::live`] shows, if that isn't told by what comes
    /// next.
    pub live_until: Option<i64>,
    /// The pages the answer rests on, until it is done.
    pub pages: Vec<Page>,
    pub prompts: Prompts,
    pub link: Link,
    pub sending: Sending,
    /// When an error last said that the sign-in had lapsed.
    pub lapsed: Option<i64>,
    /// When to give up on the sessions given work, by their ID.
    pub deadlines: HashMap<String, Deadline>,
    /// What the messages asked for are for.
    pub asked: HashMap<u64, Answered>,
}

/// What a finished answer cost.
#[derive(Debug, Clone, Default)]
pub(super) struct Bill {
    pub model: Option<String>,
    pub cost_usd: Option<f64>,
    pub usage: Option<Value>,
}

impl Chat {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            ..Self::default()
        }
    }

    pub fn running(&self) -> bool {
        self.shown.turn.running
    }

    // ── The turn ──

    /// A turn starts at `now`. What was written before it stays as it is.
    pub fn begin_turn(&mut self, now: i64) {
        self.shown.turn = Turn {
            running: true,
            agent_ready: false,
            since: Some(now),
        };
    }

    /// Another turn of the same exchange starts: its time goes on.
    pub fn continue_turn(&mut self, now: i64) {
        let since = self.shown.turn.since.or(Some(now));
        self.clear_answer();
        self.shown.turn = Turn {
            running: true,
            agent_ready: false,
            since,
        };
    }

    /// No turn runs any more. What it wrote and nobody took is gone.
    pub fn end_turn(&mut self, now: i64) {
        self.clear_answer();
        if self.running() {
            self.sending.free_since = Some(now);
        }
        self.shown.turn = Turn::default();
    }

    /// Puts `turn` back if it was ended by the end of the one before it: the
    /// message on screen waits for that one, and its own is still to come.
    pub fn keep_waiting(&mut self, turn: Turn) {
        if self.sending.is_behind() && turn.running && !self.running() {
            self.shown.turn = turn;
        }
    }

    fn clear_answer(&mut self) {
        self.shown.answer = Arc::default();
        self.shown.thinking = Arc::default();
        self.shown.calls = Arc::default();
        self.shown.live = None;
        self.live_until = None;
        self.thinking_since = None;
        self.pages.clear();
    }

    /// Makes a message of the answer, if there is one. Returns whether there
    /// was.
    pub fn finish_answer(&mut self, cx: &mut Cx, bill: Bill) -> bool {
        if self.shown.answer.is_empty() {
            return false;
        }
        let answer = Arc::unwrap_or_clone(std::mem::take(&mut self.shown.answer));
        let message = Message {
            id: cx.id(),
            role: Role::Assistant,
            content: answer.into_iter().map(Arc::unwrap_or_clone).collect(),
            model: bill.model,
            cost_usd: bill.cost_usd,
            usage: bill.usage,
            duration_ms: self.shown.turn.since.map(|since| cx.now - since),
            timestamp: clock::text(cx.now),
        };
        self.messages_mut().push(Arc::new(message));
        true
    }

    /// As [`finish_answer`](Self::finish_answer), with the thinking and the
    /// pages nothing came after.
    pub fn finish_all(&mut self, cx: &mut Cx, bill: Bill) -> bool {
        self.finish_thinking(cx.now);
        if !self.pages.is_empty() {
            let items = std::mem::take(&mut self.pages);
            self.push(Block::Citations { items });
        }
        self.finish_answer(cx, bill)
    }

    // ── The answer ──

    pub fn push(&mut self, block: Block) {
        Arc::make_mut(&mut self.shown.answer).push(Arc::new(block));
    }

    pub fn write(&mut self, more: &str) {
        let answer = Arc::make_mut(&mut self.shown.answer);
        if let Some(last) = answer.last_mut().filter(|last| last.text().is_some()) {
            if let Block::Text { text } = Arc::make_mut(last) {
                text.push_str(more);
            }
        } else {
            answer.push(Arc::new(Block::of_text(more)));
        }
    }

    pub fn think(&mut self, more: &str, now: i64) {
        self.thinking_since.get_or_insert(now);
        Arc::make_mut(&mut self.shown.thinking).push_str(more);
    }

    /// Puts what the agent thought into the answer: something follows it.
    pub fn finish_thinking(&mut self, now: i64) {
        let since = self.thinking_since.take();
        let text = js::trim(&self.shown.thinking).to_owned();
        if text.is_empty() {
            return;
        }
        self.push(Block::Thinking {
            text,
            duration_ms: since.map(|since| now - since),
        });
        self.shown.thinking = Arc::default();
    }

    // ── The messages ──

    pub fn messages_mut(&mut self) -> &mut Messages {
        Arc::make_mut(&mut self.shown.messages)
    }

    pub fn has_message(&self, id: &str) -> bool {
        self.shown.messages.iter().any(|message| message.id == id)
    }

    pub fn add(&mut self, id: String, role: Role, content: Vec<Block>, timestamp: String) {
        self.messages_mut().push(Arc::new(Message {
            id,
            role,
            content,
            model: None,
            cost_usd: None,
            usage: None,
            duration_ms: None,
            timestamp,
        }));
    }

    /// Has the message `id` say `text`, a new one if there is none.
    pub fn put(&mut self, id: String, role: Role, text: String, timestamp: String) {
        let content = vec![Block::Text { text }];
        let messages = self.messages_mut();
        match messages.iter_mut().find(|message| message.id == id) {
            Some(message) => Arc::make_mut(message).content = content,
            None => self.add(id, role, content, timestamp),
        }
    }

    /// Adds a message of the app's.
    pub fn add_card(&mut self, id: String, block: Block, now: i64) {
        self.add(id, Role::System, vec![block], clock::text(now));
    }

    /// Says `what` went wrong.
    pub fn add_error(&mut self, cx: &mut Cx, what: &str) {
        let text = if what.starts_with("Task failed:") {
            what.to_owned()
        } else {
            format!("Task failed: {what}")
        };
        let id = format!("error-{}", cx.id());
        self.add_card(id, Block::of_text(text), cx.now);
    }

    /// Says something that isn't part of the conversation.
    pub fn add_notice(&mut self, cx: &mut Cx, text: &str) {
        let id = format!("warn-{}", cx.id());
        self.add_card(id, Block::of_text(text), cx.now);
    }

    pub fn remove_message(&mut self, id: &str) {
        if self.has_message(id) {
            self.messages_mut().retain(|message| message.id != id);
        }
    }

    /// Shows `messages` in place of those shown. A message that says what it
    /// did stays the same one. The cards of work given out that still runs are
    /// kept: the backend stores none.
    pub fn set_messages(&mut self, messages: Messages) {
        let had: HashMap<&str, &Arc<Message>> = self
            .shown
            .messages
            .iter()
            .map(|message| (message.id.as_str(), message))
            .collect();
        let named: HashSet<&str> = messages.iter().map(|m| m.id.as_str()).collect();
        let waits = |message: &&Arc<Message>| {
            let target = message.id.strip_prefix(super::fleet::PENDING);
            target.is_some_and(|target| self.shown.dispatches.contains_key(target))
                && !named.contains(message.id.as_str())
        };
        let kept: Messages = self.shown.messages.iter().filter(waits).cloned().collect();
        let same = |message: &Arc<Message>| match had.get(message.id.as_str()) {
            Some(old) if old.shows_as(message) => (*old).clone(),
            _ => message.clone(),
        };
        let next: Messages = messages.iter().map(same).chain(kept).collect();
        self.shown.messages = Arc::new(next);
    }

    /// Changes the blocks `which` picks, in the newest message that has one
    /// or in every message. Returns whether any was.
    pub fn change_blocks(
        &mut self,
        newest_only: bool,
        which: impl Fn(&Block) -> bool,
        change: impl Fn(&mut Block),
    ) -> bool {
        let has = |message: &Arc<Message>| message.content.iter().any(&which);
        if !self.shown.messages.iter().any(has) {
            return false;
        }
        for message in self.messages_mut().iter_mut().rev() {
            if !has(message) {
                continue;
            }
            let content = &mut Arc::make_mut(message).content;
            content
                .iter_mut()
                .filter(|block| which(block))
                .for_each(&change);
            if newest_only {
                break;
            }
        }
        true
    }

    // ── The tools ──

    pub fn start_step(&mut self, id: String, tool_id: &str, name: &str, input: &Value, now: i64) {
        let steps = Arc::make_mut(&mut self.shown.steps);
        steps.push(Arc::new(Step {
            id,
            tool_id: tool_id.to_owned(),
            name: name.to_owned(),
            input: input.clone(),
            started_at: now,
            ended_at: None,
            status: StepStatus::Running,
            output: None,
        }));
        let old = steps.len().saturating_sub(STEPS);
        steps.drain(..old);
    }

    /// More of a tool call's input is known.
    pub fn update_step(&mut self, tool_id: &str, patch: &Map<String, Value>) {
        for step in Arc::make_mut(&mut self.shown.steps) {
            if step.tool_id == tool_id {
                patched(&mut Arc::make_mut(step).input, patch);
            }
        }
        if self.shown.calls.contains_key(tool_id) {
            if let Some(call) = Arc::make_mut(&mut self.shown.calls).get_mut(tool_id) {
                patched(&mut call.input, patch);
            }
        }
        for block in Arc::make_mut(&mut self.shown.answer) {
            let is_it = matches!(&**block, Block::ToolUse { tool_id: id, .. } if id == tool_id);
            if is_it {
                if let Block::ToolUse { input, .. } = Arc::make_mut(block) {
                    patched(input, patch);
                }
            }
        }
    }

    pub fn end_step(&mut self, tool_id: &str, output: &str, is_error: bool, now: i64) {
        for step in Arc::make_mut(&mut self.shown.steps) {
            if step.tool_id == tool_id && step.status == StepStatus::Running {
                let step = Arc::make_mut(step);
                step.status = match is_error {
                    true => StepStatus::Errored,
                    false => StepStatus::Completed,
                };
                step.ended_at = Some(now);
                step.output = Some(output.to_owned());
            }
        }
    }

    // ── The subagents ──

    pub fn subagent(&self, id: &str) -> Option<&Subagent> {
        let mut subagents = self.shown.subagents.iter();
        subagents.find(|subagent| subagent.id == id).map(|s| &**s)
    }

    /// Changes a subagent, if there is one by that ID.
    pub fn change_subagent(&mut self, id: &str, change: impl FnOnce(&mut Subagent)) {
        let at = self.shown.subagents.iter().position(|s| s.id == id);
        if let Some(at) = at {
            let subagents = Arc::make_mut(&mut self.shown.subagents);
            change(Arc::make_mut(&mut subagents[at]));
        }
    }

    /// Adds `subagent`, unless it or the tool call that started it is known.
    pub fn start_subagent(&mut self, subagent: Subagent) {
        let call = &subagent.tool_use_id;
        let known = |had: &Arc<Subagent>| {
            had.id == subagent.id || (call.is_some() && had.tool_use_id == *call)
        };
        if self.shown.subagents.iter().any(known) {
            return;
        }
        // The first one to look at is looked at.
        if self.shown.subagent.is_none() && subagent.kind.as_deref() != Some(LEFT_RUNNING) {
            self.shown.subagent = Some(subagent.id.clone());
        }
        Arc::make_mut(&mut self.shown.subagents).push(Arc::new(subagent));
    }

    /// The turn ended, and what its agent left running with it.
    pub fn settle_subagents(&mut self, now: i64) {
        let left = |s: &Subagent| s.status == SubagentStatus::Running && s.kind.is_some();
        if !self.shown.subagents.iter().any(|s| left(s)) {
            return;
        }
        for subagent in Arc::make_mut(&mut self.shown.subagents) {
            if left(subagent) {
                let subagent = Arc::make_mut(subagent);
                let ran = u64::try_from(now - subagent.started_at).unwrap_or(0);
                subagent.usage.duration_ms = subagent.usage.duration_ms.max(ran);
                subagent.end(SubagentStatus::Stopped, now);
            }
        }
    }

    /// Takes the subagents that are done off the list.
    pub fn clear_finished_subagents(&mut self) {
        let subagents = Arc::make_mut(&mut self.shown.subagents);
        subagents.retain(|subagent| subagent.status == SubagentStatus::Running);
        let selected = self.shown.subagent.take();
        self.shown.subagent = selected.filter(|id| self.subagent(id).is_some());
    }
}

impl Subagent {
    pub(super) fn new(id: String, description: String, now: i64) -> Self {
        Self {
            id,
            tool_use_id: None,
            description,
            task_type: None,
            kind: None,
            status: SubagentStatus::Running,
            started_at: now,
            ended_at: None,
            usage: SubagentUsage::default(),
            last_tool_name: None,
            summary: None,
            content: Vec::new(),
            streaming_text: String::new(),
            streaming_thinking: String::new(),
            calls: Default::default(),
        }
    }

    /// It is over. Told twice, it ended the first time.
    pub(super) fn end(&mut self, status: SubagentStatus, now: i64) {
        if self.status == SubagentStatus::Running || self.ended_at.is_none() {
            self.ended_at = Some(now);
        }
        self.status = status;
        self.calls.clear();
        self.streaming_text.clear();
        self.streaming_thinking.clear();
    }

    pub(super) fn start_call(
        &mut self,
        tool_id: &str,
        name: &str,
        kind: Option<&str>,
        input: Value,
    ) {
        let call = ToolCall {
            name: name.to_owned(),
            input: input.clone(),
        };
        self.calls.insert(tool_id.to_owned(), call);
        self.content.push(Arc::new(Block::ToolUse {
            tool_id: tool_id.to_owned(),
            tool_name: name.to_owned(),
            tool_kind: kind.map(str::to_owned),
            input,
        }));
    }

    pub(super) fn end_call(&mut self, tool_id: &str, output: String, is_error: bool) {
        self.calls.shift_remove(tool_id);
        self.content.push(Arc::new(Block::ToolResult {
            tool_id: tool_id.to_owned(),
            output,
            is_error,
        }));
    }
}
