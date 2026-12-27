//! A chat and its session's log: following it, catching up with it, and
//! fetching the messages it stored.

use std::collections::HashSet;
use std::sync::Arc;

use fleetify_client::protocol::{is_display_only, Attach, Event, RejectReason, RuntimeState};
use serde_json::Value;

use super::context::{Cx, Effect, Rows, PAGE};
use super::history::{ids, keep_older, keep_own, Messages};
use super::message::Message;
use super::notes;
use super::prompts::Prompts;
use super::send::Sent;
use super::state::Chat;
use super::transcript::{History, Transcript};
use crate::clock;

/// How long a turn stays on screen without a connection.
pub(super) const GRACE_MS: i64 = 30_000;
/// How long a chat nobody looks at is followed after the last thing happened.
pub(super) const IDLE_MS: i64 = 5 * 60_000;

const SEND_EXPIRED: &str = "Not sent: the connection was down for too long. Send it again.";
const SEND_REFUSED: &str = "Not sent: Fleetify wasn't ready. Send it again.";
const SEND_CANCELLED: &str = "Not sent: the session was stopped first.";
const SEND_EMPTY: &str = "Not sent: the agent can't take images yet. Send it as text.";
const SEND_UNSUPPORTED: &str = "Not sent: the session doesn't take messages right now.";
const STOP_EXPIRED: &str = "Not stopped: the connection was down for too long. Stop it again.";
const STOP_REFUSED: &str = "Not stopped: Fleetify wasn't ready. Stop it again.";
const STOP_UNSUPPORTED: &str = "Not stopped: the session can't be stopped from here right now.";

/// How a chat stands with its session's log.
#[derive(Default)]
pub(super) struct Link {
    pub followed: bool,
    /// Whether what is shown continues from a place in the log.
    attached: bool,
    /// What is shown may be out of date: the messages are to be fetched
    /// again.
    pub stale: bool,
    /// The newest fetch that replaces what is shown. An older one's answer is
    /// dropped.
    reload: Option<u64>,
    /// The same, for what a terminal wrote.
    mirror: Option<u64>,
}

/// What messages were asked for, and what the chat had then.
pub(super) enum Answered {
    /// The window opened.
    Opened {
        had: HashSet<String>,
        reload: Option<u64>,
    },
    Reload(Reload),
    /// A terminal wrote to the conversation.
    Mirror,
    /// Those before the message `oldest`.
    Older {
        oldest: String,
    },
    AgentHistory,
}

pub(super) struct Reload {
    had: HashSet<String>,
    /// The bubbles of messages that weren't stored yet.
    not_stored: HashSet<String>,
    /// The messages the turn writes to, which its events show.
    in_flight: Vec<String>,
}

impl Chat {
    /// Follows the session, if it isn't.
    pub fn follow(&mut self, cx: &mut Cx) {
        self.touched = cx.now;
        if !std::mem::replace(&mut self.link.followed, true) {
            cx.tell(Effect::Follow(self.id.clone()));
        }
    }

    /// Follows the session from the start of its turn, whatever was seen.
    pub fn follow_afresh(&mut self, cx: &mut Cx) {
        if self.link.followed {
            self.link.stale |= std::mem::take(&mut self.link.attached);
            cx.tell(Effect::FollowAfresh(self.id.clone()));
        }
    }

    /// There was no connection for too long: what runs isn't shown as if it
    /// were live.
    pub fn lose_turn(&mut self, cx: &mut Cx) {
        if self.running() {
            self.end_turn(cx.now);
            self.link.stale = true;
        }
        self.follow_afresh(cx);
    }

    /// Where the events that follow start from.
    pub fn on_attached(&mut self, cx: &mut Cx, attach: &Attach) {
        self.touched = cx.now;
        self.shown.linked = true;
        self.shown.runtime = Some(attach.state.clone());
        let stale = std::mem::take(&mut self.link.stale);
        let had = std::mem::replace(&mut self.link.attached, true) || stale;
        if attach.resumed {
            // Stale all the same: the last fetch failed. The next comes when
            // no turn runs, so that it cuts into none.
            match &attach.turn {
                Some(_) => self.link.stale = stale,
                None if stale => self.reload(cx, Vec::new()),
                None => {}
            }
            return;
        }
        self.start_over(cx, attach, had);
        // The turns that began meanwhile weren't told. Until here these say
        // which bubbles have a message that isn't stored yet.
        self.sending.behind.clear();
    }

    /// Shows the turn that runs from its first event, if one does, and the
    /// stored messages. `had` says whether there is something shown already.
    fn start_over(&mut self, cx: &mut Cx, attach: &Attach, had: bool) {
        if let Some(turn) = &attach.turn {
            // Its events come again from the first, and build it anew.
            self.reset(cx.now);
            self.reload(cx, in_flight(&turn.meta));
            self.begin_turn(cx.now);
            return;
        }
        self.sending.foreign_turn = false;
        if self.sending.unconfirmed.is_some() {
            // The message on its way keeps its bubble and its turn.
            if had {
                self.close_prompts();
                self.reload(cx, Vec::new());
            }
        } else if had || self.running() {
            self.reset(cx.now);
            self.reload(cx, Vec::new());
        }
    }

    fn reset(&mut self, now: i64) {
        self.end_turn(now);
        self.close_prompts();
    }

    /// The events about the connection and the commands. Gives any other one
    /// back.
    pub fn on_runtime(&mut self, cx: &mut Cx, event: Event) -> Option<Event> {
        match event {
            Event::Attached(attach) => self.on_attached(cx, &attach),
            Event::CommandAccepted {
                command_id,
                queued,
                duplicate,
                ..
            } => {
                let sent = self.sending.settle(&command_id);
                // Sent while there was no connection, and taken after its turn
                // had been let go: the turn starts now.
                let awaited = self.sending.awaited.as_ref() == Some(&command_id);
                if sent == Some(Sent::Message) && awaited && !duplicate && !self.running() {
                    self.begin_turn(cx.now);
                }
                // Only this machine's runtime is known to say when the next
                // turn starts.
                let is_own = !is_display_only(&self.id);
                if sent == Some(Sent::Message) && queued && !duplicate && is_own {
                    self.sending.behind.push_back(command_id);
                }
            }
            Event::CommandRejected { command_id, reason } => {
                self.on_rejected(cx, &command_id, &reason);
            }
            Event::SendCancelled { command_id } => {
                self.on_not_sent(cx, &command_id, SEND_CANCELLED);
            }
            Event::PromptResolved { id, cancelled } => {
                if let Some(id) = id {
                    self.on_prompt_resolved(cx, &id, cancelled);
                }
            }
            Event::RuntimeState { state, .. } => {
                // Every turn starts so, and the messages that wait have theirs
                // in order. It doesn't say whose turn it is: another agent's
                // message that gets in between counts as the first of them.
                if state == RuntimeState::Preparing {
                    self.sending.behind.pop_front();
                }
                // A stop that had to end the turn by force says no more.
                if state == RuntimeState::Stopped && self.running() {
                    self.stop_turn(cx);
                }
                self.shown.runtime = Some(state);
            }
            Event::SubscriptionEnded => self.shown.linked = false,
            Event::Error { command_id, error } => {
                if let Some(id) = &command_id {
                    let sent = self.sending.settle(id);
                    self.sending.awaited.take_if(|awaited| awaited == id);
                    if sent == Some(Sent::Answer) {
                        self.follow_afresh(cx);
                    }
                }
                return Some(Event::Error { command_id, error });
            }
            event => return Some(event),
        }
        None
    }

    fn on_rejected(&mut self, cx: &mut Cx, command_id: &str, reason: &RejectReason) {
        match self.sending.settle(command_id) {
            Some(Sent::Message) => {
                let text = match reason {
                    RejectReason::Expired => SEND_EXPIRED,
                    RejectReason::Empty => SEND_EMPTY,
                    RejectReason::Unsupported => SEND_UNSUPPORTED,
                    _ => SEND_REFUSED,
                };
                self.on_not_sent(cx, command_id, text);
            }
            Some(Sent::Interrupt) => {
                let text = match reason {
                    RejectReason::Expired => STOP_EXPIRED,
                    RejectReason::Unsupported => STOP_UNSUPPORTED,
                    _ => STOP_REFUSED,
                };
                self.add_notice(cx, text);
                // Its turn was taken off the screen, and may still run.
                self.follow_afresh(cx);
            }
            // The prompt may still wait: it comes back with the turn.
            Some(Sent::Answer) if *reason != RejectReason::UnknownPrompt => {
                self.follow_afresh(cx);
            }
            _ => {}
        }
    }

    // ── The stored messages ──

    fn fetch(&mut self, cx: &mut Cx, what: Rows, answered: Answered) -> u64 {
        let ask = cx.ask();
        self.asked.insert(ask, answered);
        cx.tell(Effect::Fetch {
            session_id: self.id.clone(),
            ask,
            what,
        });
        ask
    }

    /// Fetches the newest messages again, but for `in_flight`, those the
    /// running turn writes to.
    pub fn reload(&mut self, cx: &mut Cx, in_flight: Vec<String>) {
        let reload = Reload {
            had: ids(&self.shown.messages),
            not_stored: self.sending.not_stored(),
            in_flight,
        };
        let ask = self.fetch(cx, Rows::Newest, Answered::Reload(reload));
        self.link.reload = Some(ask);
    }

    /// A window shows the chat from now on.
    pub fn on_open(&mut self, cx: &mut Cx, has_work: bool) {
        self.open += 1;
        // The turn's own events show it. A page would overwrite them.
        if self.running() {
            self.shown.history.loaded = true;
        } else {
            let answered = Answered::Opened {
                had: ids(&self.shown.messages),
                reload: self.link.reload,
            };
            self.fetch(cx, Rows::Newest, answered);
        }
        self.follow(cx);
        // Work it was given before it was followed.
        if has_work && !self.running() {
            self.begin_turn(cx.now);
        }
    }

    /// A terminal wrote to the conversation.
    pub fn on_imported(&mut self, cx: &mut Cx) {
        if self.running() || (self.open == 0 && self.shown.messages.is_empty()) {
            return;
        }
        let ask = self.fetch(cx, Rows::Newest, Answered::Mirror);
        self.link.mirror = Some(ask);
    }

    /// Fetches the messages before the oldest one shown.
    pub fn load_older(&mut self, cx: &mut Cx) {
        let history = &self.shown.history;
        if !history.loaded || !history.older || history.loading_older {
            return;
        }
        let Some(oldest) = self.shown.messages.first().cloned() else {
            return;
        };
        self.shown.history.loading_older = true;
        let answered = Answered::Older {
            oldest: oldest.id.clone(),
        };
        self.fetch(cx, Rows::Before(oldest.timestamp.clone()), answered);
    }

    /// The messages asked for with `ask` came, or couldn't.
    pub fn on_fetched(&mut self, cx: &mut Cx, ask: u64, rows: Result<Messages, Arc<str>>) {
        match self.asked.remove(&ask) {
            Some(Answered::Opened { had, reload }) => self.on_opened(cx, &had, reload, rows),
            Some(Answered::Reload(reload)) if self.link.reload == Some(ask) => {
                self.on_reloaded(reload, rows);
            }
            Some(Answered::Mirror) if self.link.mirror == Some(ask) && !self.running() => {
                if let Ok(page) = rows {
                    self.show_page(page);
                }
            }
            Some(Answered::Older { oldest }) => self.on_older(&oldest, rows),
            Some(Answered::AgentHistory) => {
                // Only while there is nothing else to show.
                let rows = rows.unwrap_or_default();
                if !self.running() && self.shown.messages.iter().all(|m| m.is_own()) {
                    self.set_messages(keep_own(&self.shown.messages, rows));
                }
                self.shown.history.loaded = true;
            }
            _ => {}
        }
    }

    /// Shows `page`, the newest messages, with what the chat has beyond it.
    fn show_page(&mut self, page: Messages) {
        self.note_page(&page);
        let shown = &self.shown.messages;
        self.set_messages(keep_own(shown, keep_older(shown, page)));
    }

    /// Whether there may be older messages than those above and on `page`.
    fn note_page(&mut self, page: &Messages) {
        let first = page.first().map(|message| &message.id);
        let above = self
            .shown
            .messages
            .iter()
            .position(|m| Some(&m.id) == first);
        if above.unwrap_or(0) == 0 {
            self.shown.history.older = page.len() >= PAGE as usize;
        }
        self.shown.history.loaded = true;
        self.shown.history.trouble = None;
    }

    fn on_opened(
        &mut self,
        cx: &mut Cx,
        had: &HashSet<String>,
        reload: Option<u64>,
        rows: Result<Messages, Arc<str>>,
    ) {
        let page = match rows {
            Ok(page) => page,
            Err(trouble) => {
                self.shown.history.loaded = true;
                self.shown.history.trouble = Some(trouble);
                return;
            }
        };
        if self.link.reload != reload {
            // Fetched again since, but for what a running turn writes to:
            // that stands, unless nothing came of it.
            if !self.shown.messages.is_empty() {
                return;
            }
            if self.running() {
                self.link.stale = true;
                return;
            }
        }
        if self.running() {
            // The user sent a message meanwhile. What was said before it goes
            // above it, and the rest is fetched when the turn is done.
            let since = self.shown.turn.since;
            let before = |message: &Arc<Message>| match (clock::parse(&message.timestamp), since) {
                (Some(at), Some(since)) => at < since,
                _ => false,
            };
            self.note_page(&page);
            self.put_above(page.into_iter().filter(before).collect());
            self.link.stale = true;
            return;
        }
        let new = |message: &Arc<Message>| !had.contains(&message.id) && !message.is_own();
        if self.shown.messages.iter().any(new) {
            // A turn came and went. Its messages have other IDs here than
            // where they are stored.
            self.reload(cx, Vec::new());
            return;
        }
        if page.is_empty() {
            self.note_page(&page);
            // Stored nowhere yet, but its agent may know what was said.
            let known = cx.world.sessions.get(&self.id);
            if known.is_some_and(|known| known.has_agent_history) {
                self.shown.history.loaded = false;
                self.fetch(cx, Rows::AgentHistory, Answered::AgentHistory);
            }
            return;
        }
        self.show_page(page);
    }

    fn on_reloaded(&mut self, reload: Reload, rows: Result<Messages, Arc<str>>) {
        let Reload {
            had,
            not_stored,
            in_flight,
        } = reload;
        let Ok(mut page) = rows else {
            // What is shown stays, and is fetched again at the next chance.
            self.link.stale = true;
            self.shown.history.loaded = true;
            return;
        };
        page.retain(|message| !in_flight.contains(&message.id));
        self.note_page(&page);
        let on_page = ids(&page);
        // The bubble of a message on its way stays until the page has the
        // message, which is stored under the command's ID.
        let stands_alone = |bubble: &String| {
            let command = self.sending.sent_as(bubble);
            not_stored.contains(bubble) && command.is_none_or(|id| !on_page.contains(id))
        };
        let shown = self.shown.messages.clone();
        let kept = keep_own(&shown, keep_older(&shown, page));
        let in_kept = ids(&kept);
        let since = shown.iter().filter(|message| {
            let id = &message.id;
            // Another agent's message that started the turn is stored, and
            // left out above with what the turn writes.
            let starts_turn = || in_flight.contains(id) && notes::is_from_agent(message);
            (!had.contains(id) || stands_alone(id) || starts_turn())
                && !in_kept.contains(id)
                && !message.is_own()
        });
        self.set_messages(kept.iter().chain(since).cloned().collect());
    }

    fn on_older(&mut self, oldest: &str, rows: Result<Messages, Arc<str>>) {
        self.shown.history.loading_older = false;
        let Ok(page) = rows else { return };
        // The messages were replaced meanwhile: these belong above others.
        if self.shown.messages.first().is_none_or(|m| m.id != oldest) {
            return;
        }
        self.shown.history.older = page.len() >= PAGE as usize;
        self.put_above(page);
    }

    /// Puts the messages of `page` that aren't shown above those that are.
    fn put_above(&mut self, page: Messages) {
        let have = ids(&self.shown.messages);
        let older = page.into_iter().filter(|m| !have.contains(&m.id));
        let shown = self.shown.messages.iter().cloned();
        self.set_messages(older.chain(shown).collect());
    }

    /// The conversation is gone: nothing was said yet.
    pub fn clear(&mut self) {
        self.shown = Transcript {
            history: History {
                loaded: true,
                older: false,
                ..History::default()
            },
            models: self.shown.models.take(),
            commands: std::mem::take(&mut self.shown.commands),
            runtime: self.shown.runtime.take(),
            linked: self.shown.linked,
            ..Transcript::default()
        };
        self.asked.clear();
        self.deadlines.clear();
        self.thinking_since = None;
        self.pages.clear();
        self.prompts = Prompts::default();
    }

    /// Lets go of what can be fetched again.
    pub fn evict(&mut self) {
        self.shown.messages = Arc::default();
        self.shown.answer = Arc::default();
        self.shown.thinking = Arc::default();
        self.shown.history = History::default();
        self.asked.clear();
    }
}

/// The messages a turn writes to, as the backend notes them.
fn in_flight(meta: &Value) -> Vec<String> {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let answer = meta.get("assistant_message_id").and_then(text);
    let exchange = meta.get("exchange_message_ids").and_then(Value::as_array);
    let exchange = exchange.into_iter().flatten().filter_map(text);
    answer
        .filter(|id| !id.is_empty())
        .into_iter()
        .chain(exchange)
        .collect()
}
