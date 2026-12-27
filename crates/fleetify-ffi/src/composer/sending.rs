//! What happens to what was typed: it goes out, waits for the turn to end, is
//! written better, or comes back.

use std::time::{Duration, Instant};

use fleetify_client::protocol::SessionChange;
use fleetify_viewmodel::chat::composer::{
    apart, context_used, enhanced_text, joined, name_after, put, too_short_to_compact, File,
    MOST_FILES,
};
use fleetify_viewmodel::chat::orders::{self, Order};
use fleetify_viewmodel::chat::{Block, EnhanceError, Outgoing, Role};

use super::files::Added;
use super::state::{ComposerEffect, ComposerEnhanced, QueuedMessage};
use super::{units, Came, Now};

/// How long what became of an enhanced draft shows.
const SAYS_ENHANCED: Duration = Duration::from_secs(6);

/// A message that didn't go out yet.
pub(super) struct Unsent {
    text: String,
    files: Vec<Added>,
}

impl Unsent {
    pub fn shown(&self) -> QueuedMessage {
        let words = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let words = if words.is_empty() {
            let count = self.files.len();
            format!("{count} file{}", if count == 1 { "" } else { "s" })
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
    /// What to say about it, and until when.
    Says(&'static str, Instant),
    /// It took the place of this one, which can come back until then.
    Instead(String, Instant),
}

impl Enhanced {
    pub fn shown(&self) -> ComposerEnhanced {
        match self {
            Self::No => ComposerEnhanced::No,
            Self::Underway => ComposerEnhanced::Underway,
            Self::Says(says, _) => ComposerEnhanced::Says {
                says: (*says).to_owned(),
            },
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
            None => self.queued = Some(Unsent { text, files }),
        }
        self.set_text("");
    }

    /// Sends the message that waited for the turn to end.
    pub(super) fn send_queued(&mut self) {
        let Some(Unsent { text, files }) = self.queued.take() else {
            return;
        };
        if !self.send(&text, &files, true) {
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
        if let Some(order) = orders::order(text) {
            self.carry_out(text, &order);
            self.sent_it(keeps);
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
        self.change(SessionChange {
            model_name: gone,
            effort: is_ultra.then(|| "ultra_code".to_owned()),
            ..SessionChange::default()
        });
        if !compacts {
            self.name_after(text);
        }
        let content = |added: &Added| {
            let File { content, .. } = &added.file;
            content.clone()
        };
        self.links.chat.send(Outgoing {
            text: if compacts {
                format!("[fleet:compaction]{text}")
            } else {
                text.to_owned()
            },
            images: files.iter().map(content).collect(),
            ..Outgoing::default()
        });
        self.sent_it(keeps);
        self.effects.push(ComposerEffect::Sent);
        true
    }

    fn sent_it(&mut self, keeps: bool) {
        self.enhanced = Enhanced::No;
        if !keeps {
            self.files.clear();
            self.set_text("");
        }
    }

    /// The model to use in place of the session's, if that one is gone. An
    /// error says why nothing can be sent.
    fn model_now(&self) -> Result<Option<String>, String> {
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
        let what = match order {
            Order::Models => return self.effects.push(ComposerEffect::OpenRunPanel),
            Order::Help => "Help",
            Order::Prompts(_) => "The saved prompts",
            Order::List(_) => "This list",
            _ => {
                if let Some(session) = self.session() {
                    let (lineup, context) = (self.choices.lineup(), self.context());
                    let chat = &self.links.chat;
                    chat.answer_order(text, order, session, lineup, context);
                }
                return;
            }
        };
        let what = what.to_owned();
        self.effects.push(ComposerEffect::NotHere { what });
    }

    /// How full the chat's context is.
    pub(super) fn context(&self) -> orders::Context {
        self.seen.context.unwrap_or_else(|| orders::Context {
            used: context_used(&self.seen.messages),
            most: self.choices.context_window,
        })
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
                None => Enhanced::Says("Looks good as is", until),
            },
            Err(EnhanceError::TimedOut) => Enhanced::Says("Enhance timed out", until),
            Err(_) => Enhanced::Says("Enhance unavailable, try again", until),
        };
        self.door.knock_after(SAYS_ENHANCED, &self.links.runtime);
    }

    pub(super) fn undo_enhance(&mut self) {
        if let Enhanced::Instead(draft, _) = std::mem::take(&mut self.enhanced) {
            self.set_text(&draft);
        }
    }

    /// Adds what goes with a message before what is there already.
    pub(super) fn put_files_first(&mut self, files: Vec<File>) {
        let files: Vec<_> = files.into_iter().map(|file| self.added(file)).collect();
        self.files.splice(0..0, files);
        self.files.truncate(MOST_FILES);
    }
}
