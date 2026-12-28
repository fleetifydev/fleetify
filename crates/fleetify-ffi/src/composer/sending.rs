//! What happens to what was typed: it goes out, waits for the turn to end, is
//! written better, or comes back.

use std::time::{Duration, Instant};

use fleetify_client::protocol::{SavedPrompt, SessionChange};
use fleetify_client::ClientError;
use fleetify_viewmodel::chat::composer::{
    apart, context_used, enhanced_text, joined, name_after, put, too_short_to_compact, File,
};
use fleetify_viewmodel::chat::orders::{self, Order};
use fleetify_viewmodel::chat::saved_prompts;
use fleetify_viewmodel::chat::{Block, Draft, EnhanceError, Outgoing, Role};
use fleetify_viewmodel::draft;
use fleetify_viewmodel::help::Help;

use super::files::{keep_most, outgoing, Added, What};
use super::state::{ComposerEffect, ComposerEnhanced, QueuedMessage};
use super::{units, Came, Now};

/// How long what became of an enhanced draft shows.
const SAYS_ENHANCED: Duration = Duration::from_secs(6);

/// A message that didn't go out yet.
pub(crate) struct Unsent {
    text: String,
    files: Vec<Added>,
}

impl Unsent {
    pub(super) fn new(text: String, files: Vec<Added>) -> Self {
        Self { text, files }
    }

    /// The message that the backend didn't take.
    pub(super) fn refused(draft: &Draft) -> Self {
        let files = draft.images.iter().map(|image| Added {
            number: 0,
            what: What::File(File {
                name: image.name.clone().unwrap_or_else(|| "image".to_owned()),
                content: image.clone(),
            }),
        });
        Self {
            text: draft.text.clone(),
            files: files.collect(),
        }
    }

    pub(super) fn shown(&self) -> QueuedMessage {
        let words = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let words = if words.is_empty() {
            let count = self.files.iter().filter_map(Added::file).count();
            let element = self.files.iter().find_map(Added::element);
            match element.filter(|_| count == 0) {
                Some(element) => element.name(),
                None => format!("{count} file{}", if count == 1 { "" } else { "s" }),
            }
        } else {
            words
        };
        QueuedMessage {
            text: self.text.clone(),
            words,
        }
    }
}

/// What became of the last draft that was to be written better.
#[derive(Default)]
pub(super) enum Enhanced {
    #[default]
    No,
    Underway,
    /// What to say about it, or about a prompt that wasn't sent, and until when.
    Says(String, Instant),
    /// It took the place of this one, which can come back until then.
    Instead(String, Instant),
}

impl Enhanced {
    pub fn shown(&self) -> ComposerEnhanced {
        match self {
            Self::No => ComposerEnhanced::No,
            Self::Underway => ComposerEnhanced::Underway,
            Self::Says(says, _) => ComposerEnhanced::Says { says: says.clone() },
            Self::Instead(..) => ComposerEnhanced::Done,
        }
    }

    pub fn forget(&mut self, now: Instant) {
        if let Self::Says(_, until) | Self::Instead(_, until) = self {
            if *until <= now {
                *self = Self::No;
            }
        }
    }
}

impl Now {
    /// Puts `text` in the field, with the caret at its end.
    pub(super) fn set_text(&mut self, text: &str) {
        self.set_text_at(text, text.len());
    }

    /// Puts `text` in the field, with the caret at `caret`.
    pub(super) fn set_text_at(&mut self, text: &str, caret: usize) {
        text.clone_into(&mut self.text);
        self.caret = caret;
        self.is_written = true;
        // The list belongs to the text that was there.
        self.picking = None;
        self.dismissed = None;
    }

    /// The user changed the text, or moved the caret.
    pub(super) fn typed(&mut self, text: String, caret: usize) {
        let caret = units::byte(&text, caret);
        if self.text != text || self.caret != caret {
            self.text = text;
            self.caret = caret;
            self.look_for_picking();
        }
    }

    pub(super) fn take_in(&mut self, more: &str) {
        let text = if self.text.is_empty() {
            more.to_owned()
        } else {
            format!("{}\n{more}", self.text)
        };
        self.set_text(&text);
    }

    pub(super) fn mention(&mut self) {
        let new = apart(&self.text, self.caret, "@");
        let (text, caret) = put(&self.text, self.caret..self.caret, &new);
        self.set_text_at(&text, caret);
        self.look_for_picking();
    }

    pub(super) fn command(&mut self) {
        let text = if self.has_text() {
            self.text.clone()
        } else {
            "/".to_owned()
        };
        self.set_text(&text);
        self.look_for_picking();
    }

    pub(super) fn submit(&mut self) {
        if self.answering.is_some() {
            return self.next_question();
        }
        if self.is_locked() {
            return;
        }
        // The app's own commands aren't for an agent.
        let typed = self.text.trim();
        let is_order = typed == "/new" || orders::order(typed).is_some();
        if is_order && self.has_target() {
            let (text, files) = (self.text.clone(), self.files.clone());
            self.send(&text, &files, false);
            return;
        }
        if self.send_to_target() {
            return;
        }
        let text = self.text.clone();
        if !self.seen.turn.running {
            let files = self.files.clone();
            self.send(&text, &files, false);
            return;
        }
        if self.is_empty() {
            return self.links.chat.stop();
        }
        let files = std::mem::take(&mut self.files);
        match &mut self.queued {
            Some(queued) => {
                queued.text = joined(&queued.text, &text);
                queued.files.extend(files);
            }
            None => {
                self.queued = Some(Unsent { text, files });
                self.queues_prompt = false;
            }
        }
        self.set_text("");
    }

    /// Sends the message that waited for the turn to end.
    pub(super) fn send_queued(&mut self) {
        let Some(Unsent { text, files }) = self.queued.take() else {
            return;
        };
        let is_sent = if self.queues_prompt {
            self.send_out(&text, &files, true)
        } else {
            self.send(&text, &files, true)
        };
        if !is_sent {
            let text = joined(&text, &self.text);
            self.files.splice(0..0, files);
            self.set_text(&text);
        }
    }

    pub(super) fn edit_queued(&mut self) {
        let Some(Unsent { text, files }) = self.queued.take() else {
            return;
        };
        let text = if self.has_text() {
            format!("{text}\n{}", self.text)
        } else {
            text
        };
        self.files.splice(0..0, files);
        self.set_text(&text);
    }

    pub(super) fn compact(&mut self) {
        self.send("/compact", &[], true);
    }

    /// Sends a message. Unless `keeps`, it was in the field, which is then
    /// empty. False when it didn't go out.
    fn send(&mut self, text: &str, files: &[Added], keeps: bool) -> bool {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return false;
        }
        if text == "/new" {
            self.effects.push(ComposerEffect::NewSession);
            self.sent_it(keeps);
            return true;
        }
        // The others are about a session that is there.
        let is_draft = self.is_draft();
        let is_known = |order: &Order| {
            !is_draft || matches!(order, Order::Models | Order::Help | Order::Prompts(_))
        };
        if let Some(order) = orders::order(text).filter(is_known) {
            self.carry_out(text, &order);
            // It takes no files: they are still there for the next message.
            let files = files.to_vec();
            self.sent_it(keeps);
            self.files.splice(0..0, files);
            keep_most(&mut self.files);
            return true;
        }
        if self.order_fleet(text) {
            self.sent.add(text);
            self.sent_it(keeps);
            return true;
        }
        self.send_out(text, files, keeps)
    }

    /// Sends what is no command of the app's.
    fn send_out(&mut self, text: &str, files: &[Added], keeps: bool) -> bool {
        let is_draft = self.is_draft();
        if self.plan(text) {
            self.sent.add(text);
            // A plan is made of words alone: what was added is still there for
            // the next message.
            let files = files.to_vec();
            self.sent_it(keeps);
            self.files.splice(0..0, files);
            keep_most(&mut self.files);
            return true;
        }
        let gone = match self.model_now() {
            Ok(gone) => gone,
            Err(why) => {
                self.links.chat.note_error(&why);
                return false;
            }
        };
        self.sent.add(text);
        let compacts = matches!(text, "/compact" | "/compress");
        if compacts {
            if let Some(why) = too_short_to_compact(&self.seen.messages) {
                let text = text.to_owned();
                self.links.chat.note(Role::User, Block::Text { text });
                self.links.chat.note_error(&why);
                self.sent_it(keeps);
                return true;
            }
        }
        // What goes out after a change waits for it.
        let is_ultra = text.to_lowercase().contains("ultracode");
        let change = SessionChange {
            model_name: gone,
            effort: is_ultra.then(|| "ultra_code".to_owned()),
            ..SessionChange::default()
        };
        let message = if compacts {
            Outgoing {
                text: format!("[fleet:compaction]{text}"),
                ..outgoing(text, files)
            }
        } else {
            self.with_roster(outgoing(text, files))
        };
        if self.is_new_fleet() {
            if !self.start_fleet(message, text, files, change) {
                return false;
            }
        } else if is_draft {
            if !self.start(message, text, files, change) {
                return false;
            }
        } else {
            self.change(change);
            if !compacts {
                let about = files.iter().find_map(Added::element);
                match about.filter(|_| text.is_empty()) {
                    Some(element) => self.name_after(&element.name()),
                    None => self.name_after(text),
                }
                self.tell_everyone(&message);
            }
            self.links.chat.send(message);
        }
        self.sent_it(keeps);
        self.effects.push(ComposerEffect::Sent);
        true
    }

    /// Starts the chat's session with `message`, set up as `change` says. False
    /// when it is being started already.
    fn start(
        &mut self,
        message: Outgoing,
        text: &str,
        files: &[Added],
        change: SessionChange,
    ) -> bool {
        let Some(draft) = self.links.draft.clone().filter(|own| !own.is_starting()) else {
            return false;
        };
        if draft.is_ready() {
            self.change(change);
            let unsent = Unsent {
                text: text.to_owned(),
                files: files.to_vec(),
            };
            draft.start(message, unsent);
        } else {
            draft.ask_for_folder(&message.text);
        }
        true
    }

    pub(super) fn take_back(&mut self) {
        let failed = self.links.draft.as_ref().and_then(|own| own.take_failed());
        if let Some((why, unsent)) = failed {
            let text = draft::not_started(&why);
            self.links.chat.note(Role::Assistant, Block::Text { text });
            self.put_back(unsent);
        }
    }

    /// Hands over what is written here.
    pub(super) fn leave(&mut self) -> Unsent {
        let unsent = Unsent {
            text: std::mem::take(&mut self.text),
            files: std::mem::take(&mut self.files),
        };
        self.set_text("");
        unsent
    }

    pub(super) fn sent_it(&mut self, keeps: bool) {
        self.enhanced = Enhanced::No;
        if !keeps {
            self.files.clear();
            self.set_text("");
        }
    }

    /// The model to use in place of the session's, if that one is gone. An
    /// error says why nothing can be sent.
    pub(super) fn model_now(&self) -> Result<Option<String>, String> {
        let Some(session) = self.session() else {
            return Ok(None);
        };
        let model = session.model_name.as_deref();
        let instead = self.choices.lineup().model_to_send(&session.tool, model)?;
        Ok(instead.map(str::to_owned))
    }

    /// Names a new session after its first message.
    fn name_after(&self, text: &str) {
        let title = self.session().map(|session| &*session.title);
        let Some(name) = title.and_then(|title| name_after(title, text)) else {
            return;
        };
        let renamed = self
            .links
            .sessions
            .rename(self.links.chat.session_id(), &name);
        self.links.runtime.spawn(async move {
            if let Err(error) = renamed.await {
                tracing::warn!(%error, "couldn't name a session");
            }
        });
    }

    /// Does what one of the app's own commands says.
    fn carry_out(&mut self, text: &str, order: &Order) {
        match order {
            Order::Models => self.effects.push(ComposerEffect::OpenRunPanel),
            Order::Help => {
                let tool = self.session().map_or("", |session| &session.tool);
                // The bridge is for the macOS app alone.
                let help = Help::of(true, tool, &self.seen.commands);
                self.effects.push(ComposerEffect::OpenHelp { help });
            }
            Order::Prompts(name) if name.is_empty() => {
                self.effects.push(ComposerEffect::OpenPrompts);
            }
            Order::Prompts(name) => {
                let (door, client, name) =
                    (self.door.clone(), self.links.client.clone(), name.clone());
                self.links.runtime.spawn(async move {
                    let read = client.saved_prompts().await;
                    door.leave(Came::Prompts { name, read });
                });
            }
            _ => {
                if let Some(session) = self.session() {
                    let (lineup, context) = (self.choices.lineup(), self.context());
                    let chat = &self.links.chat;
                    chat.answer_order(text, order, session, lineup, context);
                    // The answer is to be seen, like that to a message.
                    self.effects.push(ComposerEffect::Sent);
                }
                if matches!(order, Order::List("mcp")) {
                    // The next answer says how they are by then.
                    self.links.mcp.refresh();
                }
            }
        }
    }

    /// Sends the saved prompt that is called `name`.
    pub(super) fn send_named(&mut self, name: &str, read: Result<Vec<SavedPrompt>, ClientError>) {
        let why = match read {
            Ok(all) => match saved_prompts::named(&all, name) {
                Some(prompt) => return self.send_prompt(prompt),
                None => saved_prompts::not_named(name),
            },
            Err(why) => format!("Couldn't load prompts: {why}"),
        };
        self.say(why);
    }

    /// Says what became of something, under the field, for a while.
    fn say(&mut self, says: String) {
        self.enhanced = Enhanced::Says(says, Instant::now() + SAYS_ENHANCED);
        self.door.knock_after(SAYS_ENHANCED, &self.links.runtime);
    }

    /// Sends a saved prompt as a message, and leaves what is being written. No
    /// command of the app's is read from it.
    pub(super) fn send_prompt(&mut self, prompt: &SavedPrompt) {
        if let Some(why) = saved_prompts::is_empty(prompt) {
            return self.say(why);
        }
        let text = prompt.body.trim();
        let unsent = || Unsent::new(text.to_owned(), Vec::new());
        if self.answering.is_some() || self.is_locked() {
            // The agent waits for something else.
            self.put_back(unsent());
        } else if self.tell_target(text, &[]) {
        } else if self.seen.turn.running {
            match &mut self.queued {
                Some(queued) => queued.text = joined(&queued.text, text),
                None => {
                    self.queued = Some(unsent());
                    self.queues_prompt = true;
                }
            }
        } else if !self.send_out(text, &[], true) {
            self.put_back(unsent());
        }
    }

    /// How full the chat's context is.
    pub(super) fn context(&self) -> orders::Context {
        if let Some(told) = self.seen.context {
            return told;
        }
        let most = self.choices.context_window;
        if let Some(used) = context_used(&self.seen.messages) {
            return orders::Context { used, most };
        }
        // As it was when the app was open last.
        let usage = self.links.chats.usage().snapshot();
        let held = usage.held(self.links.chat.session_id());
        orders::Context {
            used: held.tokens,
            most: held.most.unwrap_or(most),
        }
    }

    /// Shows the message sent before, if the caret is in the first line.
    pub(super) fn earlier(&mut self) -> bool {
        if self.picking.is_some() || self.text[..self.caret].contains('\n') {
            return false;
        }
        let Some(text) = self.sent.earlier(&self.text).map(str::to_owned) else {
            return false;
        };
        self.set_text_at(&text, 0);
        true
    }

    /// Shows the one sent after, if the user looks through them and the caret
    /// is in the last line.
    pub(super) fn later(&mut self) -> bool {
        if self.picking.is_some() || self.text[self.caret..].contains('\n') {
            return false;
        }
        let Some(text) = self.sent.later().map(str::to_owned) else {
            return false;
        };
        self.set_text(&text);
        true
    }

    /// Whether the draft can be written better now.
    pub(super) fn can_enhance(&self) -> bool {
        self.has_text()
            && !matches!(self.enhanced, Enhanced::Underway)
            && !self.seen.turn.running
            && !self.is_locked()
            && !self.choices.is_linked()
    }

    pub(super) fn enhance(&mut self) {
        if !self.choices.lineup().features.prompt_enhancer || !self.can_enhance() {
            return;
        }
        if self.is_draft() {
            let until = Instant::now() + SAYS_ENHANCED;
            self.enhanced = Enhanced::Says("No active session".to_owned(), until);
            self.door.knock_after(SAYS_ENHANCED, &self.links.runtime);
            return;
        }
        let draft = self.text.trim().to_owned();
        let written = self.links.chat.enhance(&draft);
        self.enhanced = Enhanced::Underway;
        let door = self.door.clone();
        self.links.runtime.spawn(async move {
            let written = written.await;
            door.leave(Came::Enhanced { draft, written });
        });
    }

    pub(super) fn take_enhanced(&mut self, draft: String, written: Result<String, EnhanceError>) {
        let until = Instant::now() + SAYS_ENHANCED;
        self.enhanced = match written {
            Ok(text) => match enhanced_text(&text, &draft) {
                Some(text) => {
                    self.set_text(text);
                    Enhanced::Instead(draft, until)
                }
                None => Enhanced::Says("Looks good as is".to_owned(), until),
            },
            Err(EnhanceError::TimedOut) => Enhanced::Says("Enhance timed out".to_owned(), until),
            Err(_) => Enhanced::Says("Enhance unavailable, try again".to_owned(), until),
        };
        self.door.knock_after(SAYS_ENHANCED, &self.links.runtime);
    }

    pub(super) fn undo_enhance(&mut self) {
        if let Enhanced::Instead(draft, _) = std::mem::take(&mut self.enhanced) {
            self.set_text(&draft);
        }
    }

    /// Puts what didn't go out before what is in the field.
    pub(super) fn put_back(&mut self, Unsent { text, files }: Unsent) {
        // They may be another composer's: here they get numbers of their own.
        let files: Vec<_> = files.into_iter().map(|had| self.added(had.what)).collect();
        self.files.splice(0..0, files);
        keep_most(&mut self.files);
        let text = match (&*text, &*self.text) {
            (text, "") => text.to_owned(),
            ("", typed) => typed.to_owned(),
            (text, typed) => format!("{text}\n{typed}"),
        };
        self.set_text(&text);
    }
}
