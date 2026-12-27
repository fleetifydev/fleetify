//! What a turn says as it runs: its answer, its thinking, its tools, the
//! agents it starts, and its end.

use fleetify_client::protocol::Event;
use serde_json::{Map, Value};

use super::context::Cx;
use super::message::{Block, Page, PageKind};
use super::state::{Bill, Chat};
use super::transcript::{Subagent, SubagentStatus, SubagentUsage, ToolCall};
use std::sync::Arc;

impl Chat {
    /// Text of the answer, or of a subagent's.
    pub fn on_text(&mut self, cx: &Cx, text: &str, subagent: Option<&str>) {
        self.touched = cx.now;
        self.answers(false);
        if text.is_empty() {
            return;
        }
        match subagent {
            Some(id) => self.change_subagent(id, |s| s.streaming_text.push_str(text)),
            None => {
                self.write(text);
                self.confirm_sign_in();
            }
        }
    }

    pub fn on_thinking(&mut self, cx: &Cx, text: &str, subagent: Option<&str>) {
        if text.is_empty() {
            return;
        }
        self.answers(true);
        match subagent {
            Some(id) => self.change_subagent(id, |s| s.streaming_thinking.push_str(text)),
            None => self.think(text, cx.now),
        }
    }

    pub fn on_page(&mut self, page: Page) {
        let complete = match page.kind {
            PageKind::Citation => !page.url.is_empty(),
            PageKind::SearchResult => {
                !page.url.is_empty() && page.title.as_ref().is_some_and(|title| !title.is_empty())
            }
        };
        if complete {
            self.pages.push(page);
        }
    }

    pub fn on_tool_start(
        &mut self,
        cx: &mut Cx,
        tool_id: &str,
        name: &str,
        kind: Option<&str>,
        input: Value,
        subagent: Option<&str>,
    ) {
        self.answers(false);
        let input = if input.is_null() {
            Value::Object(Map::new())
        } else {
            input
        };
        if let Some(id) = subagent {
            self.change_subagent(id, |s| s.start_call(tool_id, name, kind, input));
            return;
        }
        // What the agent thought led to it, so it stands above it.
        self.finish_thinking(cx.now);
        let call = ToolCall {
            name: name.to_owned(),
            input: input.clone(),
        };
        Arc::make_mut(&mut self.shown.calls).insert(tool_id.to_owned(), call);
        let id = cx.id();
        self.start_step(id, tool_id, name, &input, cx.now);
        self.push(Block::ToolUse {
            tool_id: tool_id.to_owned(),
            tool_name: name.to_owned(),
            tool_kind: kind.map(str::to_owned),
            input,
        });
    }

    pub fn on_tool_update(&mut self, tool_id: &str, input: &Value, subagent: Option<&str>) {
        let Value::Object(patch) = input else {
            return;
        };
        if tool_id.is_empty() {
            return;
        }
        match subagent {
            Some(id) => self.change_subagent(id, |s| {
                let call = s.calls.entry(tool_id.to_owned());
                let call = call.or_insert_with(|| ToolCall {
                    name: "unknown".to_owned(),
                    input: Value::Null,
                });
                super::message::patched(&mut call.input, patch);
            }),
            None => self.update_step(tool_id, patch),
        }
    }

    pub fn on_tool_end(
        &mut self,
        cx: &Cx,
        tool_id: &str,
        output: String,
        is_error: bool,
        subagent: Option<&str>,
    ) {
        if let Some(id) = subagent {
            self.change_subagent(id, |s| s.end_call(tool_id, output, is_error));
            return;
        }
        if self.shown.calls.contains_key(tool_id) {
            Arc::make_mut(&mut self.shown.calls).shift_remove(tool_id);
        }
        self.end_step(tool_id, &output, is_error, cx.now);
        self.push(Block::ToolResult {
            tool_id: tool_id.to_owned(),
            output,
            is_error,
        });
    }

    /// One of the `subagent_*` events.
    pub fn on_subagent(&mut self, cx: &Cx, event: Event) {
        let some = |text: Option<String>| text.filter(|text| !text.is_empty());
        match event {
            Event::SubagentStart {
                task_id,
                tool_use_id,
                description,
                task_type,
                kind,
            } if !task_id.is_empty() => {
                let description = description.unwrap_or_else(|| "Agent".to_owned());
                self.start_subagent(Subagent {
                    tool_use_id: some(tool_use_id),
                    task_type: some(task_type),
                    kind: some(kind),
                    ..Subagent::new(task_id, description, cx.now)
                });
            }
            Event::SubagentProgress {
                task_id,
                total_tokens,
                tool_uses,
                duration_ms,
                last_tool_name,
            } => self.change_subagent(&task_id, |s| {
                s.usage = SubagentUsage {
                    total_tokens,
                    tool_uses,
                    duration_ms,
                };
                s.last_tool_name = some(last_tool_name);
            }),
            Event::SubagentEnd {
                task_id,
                status,
                summary,
                total_tokens,
                tool_uses,
                duration_ms,
            } => self.change_subagent(&task_id, |s| {
                if total_tokens.or(tool_uses).or(duration_ms).is_some() {
                    s.usage = SubagentUsage {
                        total_tokens: total_tokens.unwrap_or(0),
                        tool_uses: tool_uses.unwrap_or(0),
                        duration_ms: duration_ms.unwrap_or(0),
                    };
                }
                s.summary = some(summary).or(s.summary.take());
                let status = match status.as_deref() {
                    Some("failed") => SubagentStatus::Failed,
                    Some("stopped") => SubagentStatus::Stopped,
                    _ => SubagentStatus::Completed,
                };
                s.end(status, cx.now);
            }),
            _ => {}
        }
    }

    /// The turn is done. With `continues`, another one of the same exchange
    /// follows at once.
    pub fn on_done(&mut self, cx: &mut Cx, continues: bool) {
        self.finish_all(cx, Bill::default());
        if continues {
            self.continue_turn(cx.now);
            return;
        }
        self.end_turn(cx.now);
        self.settle_subagents(cx.now);
        // What couldn't be fetched while it ran is fetched now, but for a turn
        // that goes on for the message behind this one: with that one's end.
        if !self.sending.is_behind() && std::mem::take(&mut self.link.stale) {
            self.reload(cx, Vec::new());
        }
    }

    /// What the turn cost. It may say so before it is done, or after.
    pub fn on_cost(&mut self, cx: &mut Cx, bill: Bill, continues: bool) {
        if self.finish_all(cx, bill.clone()) {
            if continues {
                self.continue_turn(cx.now);
            } else {
                self.end_turn(cx.now);
            }
            return;
        }
        let answer = |message: &Arc<super::message::Message>| {
            message.role == super::message::Role::Assistant
        };
        let Some(at) = self.shown.messages.iter().rposition(answer) else {
            return;
        };
        let known = self.shown.messages[at]
            .cost_usd
            .is_some_and(|usd| usd > 0.0);
        if known && bill.cost_usd.is_none_or(|usd| usd == 0.0) {
            return;
        }
        let message = Arc::make_mut(&mut self.messages_mut()[at]);
        message.cost_usd = bill.cost_usd.or(message.cost_usd);
        message.usage = bill.usage.or(message.usage.take());
        message.model = bill.model.or(message.model.take());
    }

    /// Ends the turn on screen as a stop does: what it wrote so far stays.
    pub fn stop_turn(&mut self, cx: &mut Cx) {
        self.finish_answer(cx, Bill::default());
        self.end_turn(cx.now);
    }
}
