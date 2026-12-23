//! Work a session gives to others, and what comes back from it.

use std::sync::Arc;

use fleetify_client::protocol::{
    Artifact, DispatchPhase, DispatchResult, DispatchStream, DispatchStreamKind,
};

use super::context::{Cx, Effect};
use super::message::{Block, Decision, ReportLevel, Role};
use super::notes;
use super::state::{Bill, Chat};
use super::transcript::{Dispatch, Subagent, SubagentStatus};
use crate::{clock, js};

/// How the ID of the card of work that runs starts. The session's follows.
pub(super) const PENDING: &str = "pending-";
/// How long a session given work has to come back with something.
const PATIENCE_MS: i64 = 10 * 60_000;
const LOST: &str = "Lost track of this dispatch — no result returned within 10 minutes. The agent may still be working in the background, or the connection dropped. Open the agent to check.";

/// When to give up on a session given work.
#[derive(Debug, Clone)]
pub(super) struct Deadline {
    pub at: i64,
    name: String,
    task: String,
}

/// What a dispatched session is called, if nobody says.
fn name_of(cx: &Cx, id: &str) -> String {
    match cx.world.sessions.get(id) {
        Some(session) => session.title.clone(),
        None => js::head(id, 8).to_owned(),
    }
}

/// The time since `since`, as a subagent counts it.
fn ran(cx: &Cx, since: i64) -> u64 {
    u64::try_from(cx.now - since).unwrap_or(0)
}

impl Chat {
    fn change_dispatch(&mut self, target: &str, now: i64, change: impl FnOnce(&mut Dispatch)) {
        let dispatches = Arc::make_mut(&mut self.shown.dispatches);
        let dispatch = dispatches
            .entry(target.to_owned())
            .or_insert_with(|| Dispatch {
                text: String::new(),
                thinking: String::new(),
                last_tool: None,
                started_at: now,
                updated_at: now,
                errored: false,
                phase: None,
                auto_woken: false,
            });
        dispatch.updated_at = now;
        change(dispatch);
    }

    fn end_dispatch(&mut self, target: &str) {
        if self.shown.dispatches.contains_key(target) {
            Arc::make_mut(&mut self.shown.dispatches).shift_remove(target);
        }
        self.remove_message(&format!("{PENDING}{target}"));
        self.deadlines.remove(target);
    }

    /// Work was given to `target`. Given twice before it is done, it shows
    /// once.
    pub fn on_dispatch(&mut self, cx: &mut Cx, target: &str, task: String, tool_card: bool) {
        if target.is_empty() {
            return;
        }
        let name = name_of(cx, target);
        let pending = format!("{PENDING}{target}");
        // A tool call that shows it already needs no card, but is work given
        // out like any other.
        if !tool_card && !self.has_message(&pending) {
            let card = Block::DispatchPending {
                agent_id: target.to_owned(),
                agent_name: name.clone(),
                task: task.clone(),
            };
            self.add_card(pending, card, cx.now);
            if self.shown.dispatches.contains_key(target) {
                Arc::make_mut(&mut self.shown.dispatches).shift_remove(target);
            }
            self.change_dispatch(target, cx.now, |_| {});
        }
        if self.subagent(target).is_none() {
            let first = task.split('\n').next().filter(|line| !line.is_empty());
            let line = first.unwrap_or(&name);
            let description = match js::len(line) > 80 {
                true => format!("{}…", js::head(line, 80)),
                false => line.to_owned(),
            };
            self.start_subagent(Subagent {
                task_type: Some(name.clone()),
                ..Subagent::new(target.to_owned(), description, cx.now)
            });
        }
        // Its own chat is followed too, so it is up to date when it is opened.
        cx.follow.push(target.to_owned());
        let deadline = Deadline {
            at: cx.now + PATIENCE_MS,
            name,
            task,
        };
        self.deadlines.insert(target.to_owned(), deadline);
    }

    /// Gives up on the sessions that had their time.
    pub fn give_up_dispatches(&mut self, cx: &mut Cx) {
        let late = |deadline: &Deadline| deadline.at <= cx.now;
        let mut targets: Vec<String> = self
            .deadlines
            .iter()
            .filter(|(_, deadline)| late(deadline))
            .map(|(target, _)| target.clone())
            .collect();
        targets.sort_unstable();
        for target in targets {
            let Some(Deadline { name, task, .. }) = self.deadlines.remove(&target) else {
                continue;
            };
            if !self.has_message(&format!("{PENDING}{target}")) {
                continue;
            }
            self.end_dispatch(&target);
            let card = Block::DispatchResult {
                agent_id: target.clone(),
                agent_name: name,
                task,
                success: false,
                summary: LOST.to_owned(),
                project_path: None,
            };
            self.add_card(format!("lost-{target}-{}", cx.now), card, cx.now);
        }
    }

    pub fn on_dispatch_progress(
        &mut self,
        cx: &Cx,
        target: &str,
        phase: Option<DispatchPhase>,
        auto_woken: bool,
    ) {
        if target.is_empty() {
            return;
        }
        self.change_dispatch(target, cx.now, |dispatch| {
            dispatch.phase = phase.or(dispatch.phase);
            dispatch.auto_woken |= auto_woken;
        });
    }

    /// What `target` does right now, on its card and as a subagent.
    pub fn on_dispatch_stream(&mut self, cx: &Cx, said: DispatchStream) {
        use DispatchStreamKind as Kind;

        let target = said.target_id.as_str();
        if target.is_empty() {
            return;
        }
        let some = |id: Option<String>| id.filter(|id| !id.is_empty());
        match said.kind {
            Kind::MessageDelta if !said.text.is_empty() => {
                self.change_dispatch(target, cx.now, |d| d.text.push_str(&said.text));
                self.change_subagent(target, |s| s.streaming_text.push_str(&said.text));
            }
            Kind::Thinking if !said.text.is_empty() => {
                self.change_dispatch(target, cx.now, |d| d.thinking.push_str(&said.text));
                self.change_subagent(target, |s| s.streaming_thinking.push_str(&said.text));
            }
            Kind::MessageDelta | Kind::Thinking => {}
            Kind::ToolStart => {
                let name = said.tool_name.as_str();
                self.change_dispatch(target, cx.now, |d| d.last_tool = Some(name.to_owned()));
                if let Some(tool_id) = some(said.tool_id) {
                    self.change_subagent(target, |s| {
                        s.usage.tool_uses += 1;
                        s.usage.duration_ms = ran(cx, s.started_at);
                        s.last_tool_name = Some(name.to_owned());
                        let name = if name.is_empty() { "tool" } else { name };
                        s.start_call(&tool_id, name, None, serde_json::json!({}));
                    });
                }
            }
            Kind::ToolEnd => {
                if said.is_error {
                    self.change_dispatch(target, cx.now, |d| d.errored = true);
                }
                if let Some(tool_id) = some(said.tool_id) {
                    self.change_subagent(target, |s| {
                        s.end_call(&tool_id, said.output, said.is_error);
                    });
                }
            }
            Kind::Cost => self.change_subagent(target, |s| {
                s.usage.total_tokens += said.total_tokens;
                s.usage.duration_ms = ran(cx, s.started_at);
            }),
            Kind::Error => self.change_dispatch(target, cx.now, |d| d.errored = true),
        }
    }

    /// The work is done, or failed.
    pub fn on_dispatch_result(&mut self, cx: &mut Cx, result: DispatchResult) {
        let target = result.target_id;
        self.end_dispatch(&target);
        self.change_subagent(&target, |s| {
            s.usage.duration_ms = ran(cx, s.started_at);
            if !result.summary.is_empty() {
                s.summary = Some(result.summary.clone());
            }
            let status = match result.success {
                true => SubagentStatus::Completed,
                false => SubagentStatus::Failed,
            };
            s.end(status, cx.now);
        });
        let some = |text: Option<String>| text.filter(|text| !text.is_empty());
        let session = cx.world.sessions.get(&target);
        let name = some(result.target_name).unwrap_or_else(|| name_of(cx, &target));
        let project = || session.map(|session| session.project_path.clone());
        let card = Block::DispatchResult {
            agent_id: target.clone(),
            agent_name: name.clone(),
            task: result.task,
            success: result.success,
            summary: match result.summary.as_str() {
                "" => "Task completed".to_owned(),
                _ => result.summary,
            },
            project_path: some(result.project_path).or_else(|| some(project())),
        };
        let id = cx.id();
        self.add_card(id, card, cx.now);
        for artifact in result.artifacts {
            let id = cx.id();
            let card = Block::Artifact(Artifact {
                created_by: artifact.created_by.or_else(|| Some(target.clone())),
                agent_name: artifact.agent_name.or_else(|| Some(name.clone())),
                ..artifact
            });
            self.add_card(id, card, cx.now);
        }
    }

    pub fn on_dispatch_permission(&mut self, cx: &mut Cx, card: Block) {
        let id = cx.id();
        self.add_card(id, card, cx.now);
    }

    pub fn on_dispatch_permission_resolved(&mut self, cx: &mut Cx, id: &str, approved: bool) {
        self.change_blocks(
            false,
            |block| matches!(block, Block::DispatchPermission { request_id, .. } if request_id == id),
            |block| {
                if let Block::DispatchPermission { status, .. } = block {
                    *status = match approved {
                        true => Decision::Approved,
                        false => Decision::Denied,
                    };
                }
            },
        );
        // The session's own card asks the same thing.
        if self.close_permission(id) && !self.show_next_prompt(cx) {
            cx.tell(Effect::Status(self.id.clone(), "running"));
        }
    }

    pub fn on_agent_report(
        &mut self,
        cx: &mut Cx,
        agent_id: String,
        agent_name: String,
        message: String,
        level: Option<&str>,
    ) {
        let id = cx.id();
        let level = match level {
            Some("warn") => ReportLevel::Warn,
            Some("error") => ReportLevel::Error,
            _ => ReportLevel::Info,
        };
        let card = Block::AgentReport {
            agent_id,
            agent_name,
            message,
            level,
        };
        self.add_card(id, card, cx.now);
    }

    // ── Turns nobody typed ──

    /// Another session gave this one work.
    pub fn on_dispatched_here(&mut self, cx: &mut Cx, text: String, at: Option<String>) {
        let id = cx.id();
        let at = at.unwrap_or_else(|| clock::text(cx.now));
        self.add(id, Role::User, vec![Block::of_text(text)], at);
        self.shown.answer = Arc::default();
        self.begin_turn(cx.now);
    }

    /// Fleet reads the histories it asked for, and goes on.
    pub fn on_histories(&mut self, cx: &mut Cx, session_ids: &[String], continues: bool) {
        self.touched = cx.now;
        if !continues {
            return;
        }
        self.finish_all(cx, Bill::default());
        self.continue_turn(cx.now);
        let id = format!("agent-history-{}", cx.id());
        self.add_input(id, notes::histories(session_ids), cx.now);
    }

    /// Every session given work is done: the turn with their results starts.
    pub fn on_results(&mut self, cx: &mut Cx, count: u64, request: Option<&str>) {
        self.touched = cx.now;
        self.finish_all(cx, Bill::default());
        let id = format!("agent-results-{}", cx.id());
        self.add_input(id, notes::results(count, request), cx.now);
        self.take_turn(cx.now);
    }

    /// Another agent wrote to this session.
    pub fn on_agent_message(&mut self, cx: &mut Cx, id: String, text: String) {
        self.touched = cx.now;
        self.finish_all(cx, Bill::default());
        // A window that came in while the turn runs may show it already.
        if id.is_empty() {
            let id = format!("agent-message-{}", cx.id());
            self.add_input(id, text, cx.now);
        } else if !self.has_message(&id) {
            self.add_input(id, text, cx.now);
        }
        self.take_turn(cx.now);
    }

    fn add_input(&mut self, id: String, text: String, now: i64) {
        self.add(id, Role::User, vec![Block::of_text(text)], clock::text(now));
    }

    /// A turn starts, right after another or not.
    fn take_turn(&mut self, now: i64) {
        if self.running() {
            self.continue_turn(now);
        } else {
            self.shown.answer = Arc::default();
            self.begin_turn(now);
        }
    }
}
