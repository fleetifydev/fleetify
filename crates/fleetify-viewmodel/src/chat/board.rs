//! Every chat there is, without I/O: events, answers and the user's commands
//! go in with the time they came, and what is to be done comes out as
//! [`Effect`]s.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use fleetify_client::protocol::{is_display_only, Event};

use super::cards::refusal;
use super::connection::{GRACE_MS, IDLE_MS};
use super::context::{Cx, Effect, EnhanceError, Ids, Known, World};
use super::history::Messages;
use super::message::{Attachment, Block, Decision, Page, PageKind};
use super::orders::Context;
use super::prompts::Asker;
use super::state::{Bill, Chat};
use super::transcript::Transcript;

/// How often the chats nobody looks at are gone through.
const SWEEP_MS: i64 = 60_000;

pub(super) struct Board {
    chats: BTreeMap<String, Chat>,
    world: World,
    ids: Ids,
    asks: u64,
    out: Vec<Effect>,
    /// The chats something happened in since they were last looked at.
    changed: BTreeSet<String>,
    /// When the turns on screen are let go, while there is no connection.
    grace: Option<i64>,
    sweep: Option<i64>,
}

impl Board {
    pub fn new(ids: Ids) -> Self {
        Self {
            chats: BTreeMap::new(),
            world: World::default(),
            ids,
            asks: 0,
            out: Vec::new(),
            changed: BTreeSet::new(),
            grace: None,
            sweep: None,
        }
    }

    /// What is to be done since the last call, in order.
    pub fn effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.out)
    }

    pub fn has_changed(&self) -> bool {
        !self.changed.is_empty()
    }

    /// The chats that may show something new since the last call.
    pub fn changed(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.changed)
    }

    pub fn chat(&self, session_id: &str) -> Option<&Chat> {
        self.chats.get(session_id)
    }

    /// Does `act` on a session's chat, a new one if it has none.
    pub fn on<T>(
        &mut self,
        session_id: &str,
        now: i64,
        act: impl FnOnce(&mut Chat, &mut Cx) -> T,
    ) -> T {
        let mut follow = Vec::new();
        let chat = self
            .chats
            .entry(session_id.to_owned())
            .or_insert_with(|| Chat::new(session_id));
        let mut cx = Cx {
            now,
            world: &self.world,
            ids: &mut self.ids,
            asks: &mut self.asks,
            out: &mut self.out,
            follow: &mut follow,
        };
        let done = act(chat, &mut cx);
        self.changed.insert(session_id.to_owned());
        for target in follow {
            self.on(&target, now, Chat::follow);
        }
        self.sweep.get_or_insert(now + SWEEP_MS);
        done
    }

    fn on_every(&mut self, now: i64, act: impl Fn(&mut Chat, &mut Cx)) {
        let ids: Vec<String> = self.chats.keys().cloned().collect();
        for id in ids {
            self.on(&id, now, &act);
        }
    }

    // ── The world ──

    /// The sessions there are. The chat of one that is gone goes too.
    pub fn know(&mut self, sessions: BTreeMap<String, Known>, now: i64) {
        let gone: Vec<String> = self
            .world
            .sessions
            .keys()
            .filter(|id| !sessions.contains_key(*id))
            .cloned()
            .collect();
        self.world.sessions = sessions;
        for id in gone {
            if self.chats.get(&id).is_some_and(|chat| chat.open == 0) {
                self.forget(&id, now);
            }
        }
    }

    fn forget(&mut self, id: &str, now: i64) {
        self.on(id, now, Chat::disconnect);
        self.chats.remove(id);
    }

    /// The servers attached to a session.
    pub fn attach(&mut self, session_id: &str, servers: Vec<Attachment>) {
        if servers.is_empty() {
            self.world.servers.remove(session_id);
        } else {
            self.world.servers.insert(session_id.to_owned(), servers);
        }
    }

    // ── The windows ──

    pub fn open(&mut self, session_id: &str, now: i64) {
        let has_work = self.has_work(session_id);
        self.on(session_id, now, |chat, cx| chat.on_open(cx, has_work));
    }

    /// Has the chat `id` show `shown`, in place of what it did. Unlike the
    /// chat of a session it is neither fetched nor followed.
    pub fn start_draft(&mut self, id: &str, shown: Transcript) {
        let mut chat = Chat::new(id);
        chat.open = 1;
        chat.shown = shown;
        self.chats.insert(id.to_owned(), chat);
        self.changed.insert(id.to_owned());
    }

    pub fn close(&mut self, session_id: &str, now: i64) {
        self.on(session_id, now, |chat, cx| {
            chat.open = chat.open.saturating_sub(1);
            chat.touched = cx.now;
        });
    }

    /// Whether another session waits for what this one was given to do.
    fn has_work(&self, session_id: &str) -> bool {
        let mut chats = self.chats.values();
        chats.any(|chat| chat.shown.dispatches.contains_key(session_id))
    }

    // ── The connection ──

    pub fn connected(&mut self) {
        self.grace = None;
    }

    pub fn disconnected(&mut self, now: i64) {
        self.grace.get_or_insert(now + GRACE_MS);
        for (id, chat) in &mut self.chats {
            if std::mem::take(&mut chat.shown.linked) {
                self.changed.insert(id.clone());
            }
        }
    }

    pub fn fetched(
        &mut self,
        session_id: &str,
        ask: u64,
        rows: Result<Messages, Arc<str>>,
        now: i64,
    ) {
        // The chat may have been forgotten while they were on their way.
        if self.chats.contains_key(session_id) {
            self.on(session_id, now, |chat, cx| chat.on_fetched(cx, ask, rows));
        }
    }

    pub fn event(&mut self, session_id: &str, event: Event, now: i64) {
        self.on(session_id, now, |chat, cx| on_event(chat, cx, event));
    }

    // ── The time ──

    /// When [`tick`](Self::tick) has something to do.
    pub fn next_due(&self) -> Option<i64> {
        let chats = self.chats.values().flat_map(|chat| {
            let deadline = chat.deadlines.values().map(|deadline| deadline.at).min();
            let live = chat.live_until;
            [chat.next_send(), chat.enhance_until(), deadline, live]
        });
        chats.chain([self.grace, self.sweep]).flatten().min()
    }

    pub fn tick(&mut self, now: i64) {
        let due: Vec<String> = self
            .chats
            .iter()
            .filter(|(_, chat)| {
                let deadline = chat.deadlines.values().map(|deadline| deadline.at).min();
                let live = chat.live_until;
                let next = [chat.next_send(), chat.enhance_until(), deadline, live];
                next.into_iter().flatten().any(|at| at <= now)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            self.on(&id, now, |chat, cx| {
                chat.give_up_enhance(cx);
                chat.give_up_dispatches(cx);
                chat.outlive(cx.now);
                chat.send_waiting(cx);
            });
        }
        if self.grace.take_if(|at| *at <= now).is_some() {
            self.on_every(now, Chat::lose_turn);
        }
        if self.sweep.take_if(|at| *at <= now).is_some() {
            self.sweep(now);
        }
    }

    /// Lets go of the chats nobody looks at and nothing happens in.
    fn sweep(&mut self, now: i64) {
        let idle: Vec<String> = self
            .chats
            .iter()
            .filter(|(id, chat)| {
                chat.link.followed
                    && chat.open == 0
                    && !chat.running()
                    && !chat.sending.enhancing()
                    // Unfollowed, it would lose what the user sent.
                    && !chat.sending.is_busy()
                    && now - chat.touched >= IDLE_MS
                    && !self.has_work(id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in idle {
            self.on(&id, now, |chat, cx| {
                chat.disconnect(cx);
                chat.evict();
            });
        }
        let followed = self.chats.values().any(|chat| chat.link.followed);
        self.sweep = followed.then_some(now + SWEEP_MS);
    }

    // ── The user ──

    pub fn enhance(&mut self, session_id: &str, draft: &str, now: i64) -> Result<(), EnhanceError> {
        self.on(session_id, now, |chat, cx| {
            if chat.sending.enhancing() {
                return Err(EnhanceError::InFlight);
            }
            chat.enhance(cx, draft);
            Ok(())
        })
    }

    pub fn signed_in(&mut self, provider: &str, account_id: Option<&str>, now: i64) {
        self.on_every(now, |chat, cx| chat.on_signed_in(cx, provider, account_id));
    }
}

fn on_event(chat: &mut Chat, cx: &mut Cx, event: Event) {
    let turn = chat.shown.turn;
    sort(chat, cx, event);
    chat.keep_waiting(turn);
}

fn sort(chat: &mut Chat, cx: &mut Cx, event: Event) {
    let Some(event) = chat.on_runtime(cx, event) else {
        return;
    };
    let Some(event) = for_the_draft(chat, cx, event) else {
        return;
    };
    // Another backend's session is only shown: nothing of it reaches the
    // other sessions, Fleet or the sign-ins of this machine.
    if is_display_only(&chat.id) && is_of_this_machine(&event) {
        return;
    }
    show(chat, cx, event);
}

/// Takes the events of a turn that writes a draft better, which no chat
/// shows. Gives any other one back.
fn for_the_draft(chat: &mut Chat, cx: &mut Cx, event: Event) -> Option<Event> {
    // Another agent's message may start a turn while the draft waits.
    let foreign = chat.sending.foreign_turn;
    if foreign {
        let ends = match &event {
            Event::Error { .. } | Event::ExternalOpen(_) => true,
            Event::Status { status, continues } => status == "done" && !continues,
            _ => false,
        };
        chat.sending.foreign_turn = !ends;
        return Some(event);
    }
    if !chat.sending.enhance_runs() {
        return Some(event);
    }
    match event {
        Event::AgentMessageInjected { .. } => {
            chat.sending.foreign_turn = true;
            return Some(event);
        }
        Event::MessageDelta { delta, .. } => chat.write_draft(&delta.text),
        Event::EnhanceDone { text } => chat.end_enhance(cx, Ok(text)),
        Event::Status { status, .. } if status == "done" => chat.end_enhance(cx, Ok(None)),
        Event::Error { error, .. } => chat.end_enhance(cx, Err(error)),
        Event::ExternalOpen(open) => chat.end_enhance(cx, Err(refusal(&open).to_owned())),
        Event::RemoteRefusal(refusal) => chat.end_enhance(cx, Err(refusal.message)),
        _ => {}
    }
    None
}

fn is_of_this_machine(event: &Event) -> bool {
    matches!(
        event,
        Event::DispatchAck { .. }
            | Event::DispatchProgress { .. }
            | Event::DispatchStream(_)
            | Event::DispatchResult(_)
            | Event::DispatchIncoming { .. }
            | Event::DispatchPermissionRequest { .. }
            | Event::DispatchPermissionResolved { .. }
            | Event::SpawnForm(_)
            | Event::AgentContextInjected { .. }
            | Event::AgentResultsInjected { .. }
            | Event::AgentReport { .. }
            | Event::AuthRequired { .. }
            | Event::LoginRequired { .. }
            | Event::ExternalOpen(_)
            | Event::TranscriptImported
    )
}

fn show(chat: &mut Chat, cx: &mut Cx, event: Event) {
    match event {
        Event::AgentStarted { .. } => {
            chat.touched = cx.now;
            chat.shown.turn.agent_ready = true;
        }
        Event::MessageDelta {
            delta,
            parent_task_id,
        } => chat.on_text(cx, &delta.text, by(&parent_task_id)),
        Event::Thinking {
            text,
            parent_task_id,
        } => chat.on_thinking(cx, &text, by(&parent_task_id)),
        Event::ToolStart {
            tool_id,
            name,
            tool_kind,
            input,
            parent_task_id,
        } => {
            let kind = tool_kind.as_deref();
            chat.on_tool_start(cx, &tool_id, &name, kind, input, by(&parent_task_id));
        }
        Event::ToolUpdate {
            tool_id,
            input,
            parent_task_id,
        } => chat.on_tool_update(&tool_id, &input, by(&parent_task_id)),
        Event::ToolEnd {
            tool_id,
            output,
            is_error,
            parent_task_id,
        } => chat.on_tool_end(cx, &tool_id, output, is_error, by(&parent_task_id)),
        event @ (Event::SubagentStart { .. }
        | Event::SubagentProgress { .. }
        | Event::SubagentEnd { .. }) => chat.on_subagent(cx, event),
        Event::Citation {
            url,
            title,
            snippet,
        } => chat.on_page(Page {
            url,
            title,
            snippet,
            date: None,
            kind: PageKind::Citation,
        }),
        Event::SearchResult {
            url,
            title,
            snippet,
            date,
        } => chat.on_page(Page {
            url,
            title: Some(title),
            snippet,
            date,
            kind: PageKind::SearchResult,
        }),
        Event::Status { status, continues } if status == "done" => chat.on_done(cx, continues),
        Event::Cost {
            usage,
            cost_usd,
            model,
            continues,
        } => {
            let bill = Bill {
                model: Some(model),
                cost_usd: Some(cost_usd),
                usage: Some(usage).filter(|usage| !usage.is_null()),
            };
            chat.on_cost(cx, bill, continues);
        }
        Event::Context { used, window } => {
            chat.shown.context = (window > 0).then_some(Context { used, most: window });
        }
        Event::Live { kind, detail } => chat.on_live(cx.now, &kind, &detail),
        Event::AvailableModelsUpdate {
            models,
            current_model,
        } => {
            chat.shown.models = Some(Arc::new(super::transcript::AgentModels {
                models,
                current: current_model,
            }));
        }
        Event::SlashCommandsUpdate { commands } => chat.shown.commands = Arc::new(commands),

        Event::ContainerSetup { step, detail, pct } => chat.on_container(cx.now, step, detail, pct),
        // Why it failed comes as an error of its own.
        Event::ContainerSetupDone { .. } => chat.shown.container = None,
        Event::CompactionStatus { provider, command } => {
            chat.on_compaction(cx.now, provider, command);
        }
        Event::CompactionProgress { pct, phase } => chat.on_compaction_progress(pct, phase),
        Event::CompactionDone(done) => chat.on_compacted(cx, *done),

        Event::AuthRequired {
            provider,
            url,
            opened_in_browser,
        } => chat.on_auth_required(cx, provider, url, opened_in_browser),
        Event::LoginRequired {
            provider,
            detail,
            account_id,
            login_kind,
        } => chat.on_login_required(cx, provider, detail, account_id, login_kind),
        Event::RemoteRefusal(refusal) => chat.on_remote_refusal(cx, refusal),
        Event::ExternalOpen(open) => chat.on_external_open(cx, &open),
        Event::TranscriptImported => chat.on_imported(cx),
        Event::Error { error, .. } => chat.on_error(cx, &error),

        Event::ToolPermissionRequest(prompt) => chat.on_permission(cx, prompt, Asker::Cli),
        Event::PermissionRequest(prompt) => chat.on_permission(cx, prompt, Asker::Own),
        Event::AskUserQuestion(prompt) => chat.on_questions(cx, prompt),

        Event::DispatchAck {
            target_id,
            task,
            tool_card,
        } => chat.on_dispatch(cx, &target_id, task, tool_card),
        Event::DispatchProgress {
            target_id,
            phase,
            auto_woken,
        } => chat.on_dispatch_progress(cx, &target_id, phase, auto_woken),
        Event::DispatchStream(said) => chat.on_dispatch_stream(cx, said),
        Event::DispatchResult(result) => chat.on_dispatch_result(cx, result),
        Event::DispatchIncoming { text, timestamp } => chat.on_dispatched_here(cx, text, timestamp),
        Event::DispatchPermissionRequest {
            request_id,
            agent_id,
            agent_name,
            tool_name,
            command,
        } => {
            let card = Block::DispatchPermission {
                request_id,
                agent_id,
                agent_name,
                tool_name,
                command,
                status: Decision::Pending,
            };
            chat.on_dispatch_permission(cx, card);
        }
        Event::DispatchPermissionResolved {
            request_id,
            approved,
        } => chat.on_dispatch_permission_resolved(cx, &request_id, approved),
        Event::SpawnForm(form) => {
            let id = format!("spawn-{}", form.request_id);
            chat.add_card(id, Block::SpawnForm(form), cx.now);
        }
        Event::AgentContextInjected {
            session_ids,
            continues,
        } => chat.on_histories(cx, &session_ids, continues),
        Event::AgentResultsInjected { count, request } => {
            chat.on_results(cx, count, request.as_deref());
        }
        Event::AgentMessageInjected { message_id, text } => {
            chat.on_agent_message(cx, message_id, text);
        }
        Event::AgentReport {
            agent_id,
            agent_name,
            message,
            level,
        } => chat.on_agent_report(cx, agent_id, agent_name, message, level.as_deref()),
        // The rest is about the account and the machine, or was taken already.
        _ => {}
    }
}

/// The subagent an event comes from, if it isn't the session's own agent.
fn by(parent_task_id: &Option<String>) -> Option<&str> {
    parent_task_id.as_deref().filter(|id| !id.is_empty())
}
