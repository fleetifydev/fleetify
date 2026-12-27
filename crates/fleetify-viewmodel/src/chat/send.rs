//! What the user tells a session, and what becomes of it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use fleetify_client::protocol::{
    is_display_only, Command, CommandFrame, FleetTurn, Send, SentImage,
};

use super::context::{Cx, Effect, EnhanceError};
use super::message::{Block, Image, Role};
use super::state::Chat;
use super::transcript::Compaction;
use crate::clock;

/// In front of a message that asks for a shorter conversation.
pub(super) const COMPACTION_MARKER: &str = "[fleet:compaction]";
/// In front of a message that is sent again.
pub(super) const RESUME_MARKER: &str = "[fleet:resume]";
/// In front of a draft to be written better.
const ENHANCE_MARKER: &str = "[fleet:enhance-prompt]";

/// How long a better draft may take.
const ENHANCE_MS: i64 = 30_000;
/// How long after a turn the next message goes out. The turn's last words may
/// still come, and would end the next one's.
const BREATH_MS: i64 = 100;
/// How long a message waits for a turn to end at the most. The backend then
/// has it wait.
const WAIT_MS: i64 = 5 * 60_000;

/// A message from the user.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outgoing {
    pub text: String,
    pub images: Vec<Image>,
    /// What goes with a message to Fleet.
    pub fleet_turn: Option<FleetTurn>,
    /// Whether the chat doesn't show it: the app sent it by itself.
    pub quiet: bool,
}

/// Where a message that goes out comes from.
pub(super) enum Origin {
    /// The user, and the chat shows it in this bubble.
    Bubble(String),
    /// The app, or the user in a place that shows it itself.
    Quiet,
    /// It went out before, and a sign-in stopped it.
    Again,
}

/// What kind of command was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sent {
    Message,
    Interrupt,
    Answer,
    Other,
}

/// What a chat has sent, or is about to.
#[derive(Default)]
pub(super) struct Sending {
    /// The commands the backend hasn't said anything about.
    commands: HashMap<String, Sent>,
    /// The messages that wait for the turn to end.
    waiting: VecDeque<Waiting>,
    /// How many changes of how the agent runs are on their way. What is sent
    /// waits for them: it was written for the agent as changed.
    pub setting_up: usize,
    /// When the last turn ended.
    pub free_since: Option<i64>,
    /// The last message sent, until it is known what came of it.
    pub unconfirmed: Option<String>,
    /// The message whose turn is on screen.
    pub awaited: Option<String>,
    /// The messages that wait in the backend for another turn to end, as one
    /// sent right after a stop does, in the order their own turns come. Until
    /// then, what comes is another's.
    pub behind: VecDeque<String>,
    /// The command each bubble's message went out with, by the bubble.
    sent_as: HashMap<String, String>,
    /// The newest message that has a bubble, should it come back.
    pub last: Option<Last>,
    /// The newest message, should a sign-in stop it.
    pub stopped_by_login: Option<Outgoing>,
    /// Whether it was sent again after a sign-in already.
    pub login_retried: bool,
    enhance: Option<Enhance>,
    /// Whether the turn that runs is another agent's, while a draft waits to
    /// be written better.
    pub foreign_turn: bool,
}

struct Waiting {
    message: Outgoing,
    origin: Origin,
    until: i64,
}

pub(super) struct Last {
    pub bubble: String,
    pub message: Outgoing,
}

struct Enhance {
    command_id: String,
    text: String,
    until: i64,
}

impl Sending {
    /// The backend said what became of a command. Returns what it was, if it
    /// was given here.
    pub fn settle(&mut self, command_id: &str) -> Option<Sent> {
        self.unconfirmed.take_if(|id| id == command_id);
        self.commands.remove(command_id)
    }

    pub fn disconnected(&mut self) {
        self.commands.clear();
        self.unconfirmed = None;
        self.awaited = None;
        self.behind.clear();
        self.sent_as.clear();
        self.last = None;
    }

    pub fn enhancing(&self) -> bool {
        self.enhance.is_some()
    }

    /// Whether the turn that writes the draft better has begun, as far as is
    /// known: it may wait for another to end.
    pub fn enhance_runs(&self) -> bool {
        let enhance = self.enhance.as_ref();
        enhance.is_some_and(|enhance| !self.behind.contains(&enhance.command_id))
    }

    /// Whether the message on screen waits in the backend for another turn.
    pub fn is_behind(&self) -> bool {
        let awaited = self.awaited.as_ref();
        awaited.is_some_and(|awaited| self.behind.contains(awaited))
    }

    /// Whether something the user sent isn't on its way for sure, or can't be
    /// yet.
    pub fn is_busy(&self) -> bool {
        !self.commands.is_empty() || !self.waiting.is_empty() || self.unconfirmed.is_some()
    }

    /// The command `bubble`'s message went out with, if it did.
    pub fn sent_as(&self, bubble: &str) -> Option<&String> {
        self.sent_as.get(bubble)
    }

    /// The bubbles whose message the backend may not have stored: it stores
    /// one as its turn starts.
    pub fn not_stored(&self) -> HashSet<String> {
        let on_its_way = |command: &String| {
            self.unconfirmed.as_ref() == Some(command) || self.behind.contains(command)
        };
        let sent = self.sent_as.iter();
        sent.filter(|(_, command)| on_its_way(command))
            .map(|(bubble, _)| bubble.clone())
            .collect()
    }
}

impl Chat {
    /// Gives the session a command. Returns its ID.
    pub fn command(&mut self, cx: &mut Cx, command: Command) -> String {
        let ttl = command.ttl_ms();
        self.command_until(cx, command, cx.now.saturating_add_unsigned(ttl))
    }

    fn command_until(&mut self, cx: &mut Cx, command: Command, until: i64) -> String {
        self.follow(cx);
        let command_id = cx.id();
        let sent = match &command {
            Command::Send(_) => Sent::Message,
            Command::Interrupt => Sent::Interrupt,
            command if command.is_answer() => Sent::Answer,
            _ => Sent::Other,
        };
        self.sending.commands.insert(command_id.clone(), sent);
        cx.tell(Effect::Write(CommandFrame {
            command,
            session_id: self.id.clone(),
            command_id: command_id.clone(),
            expires_at: u64::try_from(until).unwrap_or(0),
        }));
        command_id
    }

    /// The bubble of a `/compact`. One is enough: no other is sent before it
    /// is done.
    pub fn compaction_bubble(&self) -> String {
        format!("optimistic-compact-{}", self.id)
    }

    /// Sends a message, once the turn that runs is done. It shows at once.
    pub fn send(&mut self, cx: &mut Cx, message: Outgoing) {
        // Another backend's session has no sign-in here.
        if !is_display_only(&self.id) {
            self.sending.stopped_by_login = Some(message.clone());
            self.sending.login_retried = false;
        }
        if message.quiet {
            self.queue(cx, message, Origin::Quiet);
            return;
        }
        // What the last compaction did was there to read long enough.
        self.shown.compaction.take_if(|c| !c.is_running());
        let bubble = if message.text.starts_with(COMPACTION_MARKER) {
            let bubble = self.compaction_bubble();
            self.remove_message(&bubble);
            bubble
        } else {
            cx.id()
        };
        let images = message.images.iter().cloned().map(Block::Image);
        let text = Some(&message.text).filter(|text| !text.is_empty());
        let content = images.chain(text.map(Block::of_text)).collect();
        let at = clock::text(cx.now);
        self.add(bubble.clone(), Role::User, content, at);
        self.queue(cx, message, Origin::Bubble(bubble));
    }

    pub fn queue(&mut self, cx: &mut Cx, message: Outgoing, origin: Origin) {
        let sending = &self.sending;
        if self.running() || sending.setting_up > 0 || !sending.waiting.is_empty() {
            self.sending.waiting.push_back(Waiting {
                message,
                origin,
                until: cx.now + WAIT_MS,
            });
        } else {
            self.send_now(cx, message, origin);
        }
    }

    fn send_now(&mut self, cx: &mut Cx, message: Outgoing, origin: Origin) {
        self.shown.answer = Arc::default();
        self.begin_turn(cx.now);
        let image = |image: &Image| SentImage {
            media_type: image.media_type.clone(),
            data: image.data.clone(),
        };
        let send = Send {
            message: message.text.clone(),
            images: message.images.iter().map(image).collect(),
            resumed: matches!(origin, Origin::Again) && message.fleet_turn.is_some(),
            fleet_turn: message.fleet_turn.clone(),
        };
        let bubble = match &origin {
            Origin::Bubble(bubble) => Some(bubble.clone()),
            Origin::Quiet | Origin::Again => None,
        };
        // A refusal answers the newest message: an older one's bubble stays.
        self.sending.last = match origin {
            Origin::Bubble(bubble) => Some(Last { bubble, message }),
            Origin::Quiet | Origin::Again => None,
        };
        // Known as on its way before the session is followed for it.
        let command_id = self.command(cx, Command::Send(send));
        if let Some(bubble) = bubble {
            self.sending.sent_as.insert(bubble, command_id.clone());
        }
        self.sending.unconfirmed = Some(command_id.clone());
        self.sending.awaited = Some(command_id);
    }

    /// When the next message that waits goes out.
    pub fn next_send(&self) -> Option<i64> {
        let next = self.sending.waiting.front()?;
        if self.running() || self.sending.setting_up > 0 {
            return Some(next.until);
        }
        let free = self.sending.free_since.map_or(0, |at| at + BREATH_MS);
        Some(free.min(next.until))
    }

    pub fn send_waiting(&mut self, cx: &mut Cx) {
        if self.next_send().is_some_and(|at| at <= cx.now) {
            if let Some(next) = self.sending.waiting.pop_front() {
                self.send_now(cx, next.message, next.origin);
            }
        }
    }

    /// A message never ran, and `text` says why.
    pub fn on_not_sent(&mut self, cx: &mut Cx, command_id: &str, text: &str) {
        self.sending.settle(command_id);
        self.sending.behind.retain(|id| id != command_id);
        let enhance = &mut self.sending.enhance;
        if enhance.take_if(|e| e.command_id == command_id).is_some() {
            let why = EnhanceError::Refused(text.to_owned());
            cx.tell(Effect::Enhanced(self.id.clone(), Err(why)));
            return;
        }
        let awaited = self.sending.awaited.take_if(|id| id == command_id);
        if awaited.is_some() && self.running() && self.shown.answer.is_empty() {
            self.end_turn(cx.now);
        }
        self.add_notice(cx, text);
    }

    /// Stops the turn. What it wrote stays, and what waited for its end isn't
    /// sent.
    pub fn stop(&mut self, cx: &mut Cx) {
        self.command(cx, Command::Interrupt);
        for waiting in std::mem::take(&mut self.sending.waiting) {
            if let Origin::Bubble(bubble) = waiting.origin {
                self.remove_message(&bubble);
            }
        }
        self.sending.awaited = None;
        self.sending.behind.clear();
        self.stop_turn(cx);
    }

    // ── A better draft ──

    /// Has the session's agent write `draft` better. No turn shows for it.
    pub fn enhance(&mut self, cx: &mut Cx, draft: &str) {
        let until = cx.now + ENHANCE_MS;
        let send = Send {
            message: format!("{ENHANCE_MARKER}\n{draft}"),
            ..Send::default()
        };
        let command_id = self.command_until(cx, Command::Send(send), until);
        self.sending.enhance = Some(Enhance {
            command_id,
            text: String::new(),
            until,
        });
    }

    pub fn write_draft(&mut self, more: &str) {
        if let Some(enhance) = &mut self.sending.enhance {
            enhance.text.push_str(more);
        }
    }

    /// The draft is done. `Ok(None)`: it is what was written so far.
    pub fn end_enhance(&mut self, cx: &mut Cx, done: Result<Option<String>, String>) {
        if let Some(enhance) = self.sending.enhance.take() {
            let done = done.map(|text| text.unwrap_or(enhance.text));
            let done = done.map_err(EnhanceError::Refused);
            cx.tell(Effect::Enhanced(self.id.clone(), done));
        }
    }

    /// Nobody will hear of the draft any more.
    pub fn drop_enhance(&mut self, cx: &mut Cx) {
        if self.sending.enhance.take().is_some() {
            cx.tell(Effect::Enhanced(self.id.clone(), Err(EnhanceError::Closed)));
        }
    }

    pub fn enhance_until(&self) -> Option<i64> {
        self.sending.enhance.as_ref().map(|enhance| enhance.until)
    }

    pub fn give_up_enhance(&mut self, cx: &mut Cx) {
        let late = |enhance: &mut Enhance| enhance.until <= cx.now;
        if let Some(enhance) = self.sending.enhance.take_if(late) {
            self.sending.commands.remove(&enhance.command_id);
            cx.tell(Effect::Forget(enhance.command_id));
            let late = Err(EnhanceError::TimedOut);
            cx.tell(Effect::Enhanced(self.id.clone(), late));
        }
    }
}

impl Compaction {
    fn is_running(&self) -> bool {
        self.state == super::transcript::CompactionState::Running
    }
}
