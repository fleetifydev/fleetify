//! What happens to what was typed: it goes out, waits for the turn to end, is
//! written better, or comes back.

use std::sync::Arc;
use std::time::Duration;

use fleetify_client::protocol::{SavedPrompt, SessionChange};
use fleetify_desktop::system::on_the_clock;
use fleetify_viewmodel::chat::composer::{
    apart, context_used, enhanced_text, joined, name_after, put, too_short_to_compact, File,
    MOST_FILES,
};
use fleetify_viewmodel::chat::limits::{limits, Limits};
use fleetify_viewmodel::chat::orders::{self, Order};
use fleetify_viewmodel::chat::saved_prompts;
use fleetify_viewmodel::chat::{Block, Draft, EnhanceError, Outgoing, Role};
use fleetify_viewmodel::help::Help;
use gpui::{App, Context, Focusable as _, Task, Window};

use super::files::Added;
use super::{help, prompts, Composer, Enhanced, Open, Unsent};

/// How long what became of an enhanced draft shows.
const SAYS_ENHANCED: Duration = Duration::from_secs(6);

impl Composer {
    /// Puts `text` in the field, with the caret at its end.
    pub(super) fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_text_at(text, text.len(), window, cx);
    }

    /// Puts `text` in the field, with the caret at `caret`.
    pub(super) fn set_text_at(
        &mut self,
        text: &str,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field.update(cx, |field, cx| {
            field.set_value(text.to_owned(), window, cx);
            field.set_selected_range(caret..caret, cx);
        });
        self.text = text.to_owned();
        self.caret = caret;
        // The list belongs to the text that was there.
        self.picking = None;
        self.dismissed = None;
        self.text_changed(cx);
    }

    /// The user changed the text.
    pub(super) fn typed(&mut self, cx: &mut Context<Self>) {
        (self.text, self.caret) = {
            let field = self.field.read(cx);
            (field.text().to_string(), field.cursor())
        };
        self.look_for_picking(cx);
        self.text_changed(cx);
    }

    fn text_changed(&mut self, cx: &mut Context<Self>) {
        if !self.text.is_empty() {
            self.mark.update(cx, |mark, cx| mark.stir(cx));
        }
        self.speak(cx);
        cx.notify();
    }

    /// The field drew itself anew: the caret may be somewhere else. While a
    /// letter is composed its text changes too, without an event.
    pub(super) fn caret_moved(&mut self, cx: &mut Context<Self>) {
        let (caret, is_new) = {
            let field = self.field.read(cx);
            (field.cursor(), *field.text() != *self.text)
        };
        if is_new {
            self.typed(cx);
        } else if caret != self.caret {
            self.caret = caret;
            self.look_for_picking(cx);
        }
    }

    /// Adds what another part of the chat has for the field.
    pub(super) fn take_in(&mut self, more: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = if self.text.is_empty() {
            more.to_owned()
        } else {
            format!("{}\n{more}", self.text)
        };
        self.set_text(&text, window, cx);
        self.focus(window, cx);
    }

    /// Puts a message back that was refused, before what was typed since.
    pub(super) fn put_back_refused(
        &mut self,
        draft: &Arc<Draft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let images = draft.images.iter().map(|image| {
            Added::new(File {
                name: image.name.clone().unwrap_or_else(|| "image".to_owned()),
                content: image.clone(),
            })
        });
        let unsent = Unsent {
            text: draft.text.clone(),
            files: images.collect(),
        };
        self.put_back(unsent, window, cx);
    }

    /// Puts what didn't go out before what is in the field.
    pub fn put_back(&mut self, unsent: Unsent, window: &mut Window, cx: &mut Context<Self>) {
        let Unsent { text, files } = unsent;
        self.files.splice(0..0, files);
        self.files.truncate(MOST_FILES);
        let text = match (&*text, &*self.text) {
            (text, "") => text.to_owned(),
            ("", typed) => typed.to_owned(),
            (text, typed) => format!("{text}\n{typed}"),
        };
        self.set_text(&text, window, cx);
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.has_text() && self.files.is_empty()
    }

    /// Enter, or the button: answers, sends, queues or stops.
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.answering.is_some() {
            return self.next_question(window, cx);
        }
        if self.is_locked() {
            return;
        }
        if self.has_target() {
            return self.submit_to_target(window, cx);
        }
        let text = self.text.clone();
        if !self.seen.turn.running {
            let files = self.files.clone();
            self.send(&text, files, false, window, cx);
            return;
        }
        if self.is_empty() {
            return self.chat.stop();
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
        self.set_text("", window, cx);
    }

    /// Sends what was typed to the agents selected on the map, unless it is one
    /// of the app's own commands.
    fn submit_to_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.trim();
        if text == "/new" || orders::order(text).is_some() {
            let (text, files) = (text.to_owned(), self.files.clone());
            self.send(&text, files, false, window, cx);
        } else {
            self.send_to_target(window, cx);
        }
    }

    /// Sends the answers to what Fleet asked in a message: to Fleet alone, and
    /// as they are. False when they didn't go out.
    pub(super) fn answer_fleet(&self, answers: &str, cx: &mut Context<Self>) -> bool {
        let model_name = match self.model_now(cx) {
            Ok(gone) => gone,
            Err(why) => {
                self.chat.note_error(&why);
                return false;
            }
        };
        let change = SessionChange {
            model_name,
            ..SessionChange::default()
        };
        self.change(change, cx);
        let message = Outgoing {
            text: answers.to_owned(),
            ..Outgoing::default()
        };
        self.chat.send(self.with_roster(message, cx));
        true
    }

    /// Sends the message that waited for the turn to end.
    pub(super) fn send_queued(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Unsent { text, files }) = self.queued.take() else {
            return;
        };
        let is_sent = if self.queues_prompt {
            self.send_out(&text, files.clone(), true, window, cx)
        } else {
            self.send(&text, files.clone(), true, window, cx)
        };
        if !is_sent {
            let text = joined(&text, &self.text);
            self.files.splice(0..0, files);
            self.set_text(&text, window, cx);
        }
    }

    /// Asks the agent to make the conversation shorter, and keeps what is
    /// being written.
    pub fn compact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send("/compact", Vec::new(), true, window, cx);
    }

    /// Sends a message. Unless `keeps`, it was in the field, which is then
    /// empty. False when it didn't go out.
    fn send(
        &mut self,
        text: &str,
        files: Vec<Added>,
        keeps: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return false;
        }
        let is_draft = self.choices.is_draft();
        if text == "/new" {
            self.sent_it(keeps, window, cx);
            self.state.update(cx, |state, cx| state.new_session(cx));
            return true;
        }
        // The others are about a session that is there.
        let is_known = |order: &Order| {
            !is_draft || matches!(order, Order::Models | Order::Help | Order::Prompts(_))
        };
        if let Some(order) = orders::order(text).filter(is_known) {
            self.carry_out(text, &order, window, cx);
            self.sent_it(keeps, window, cx);
            // It takes no files: they are still there for the next message.
            self.files.splice(0..0, files);
            self.files.truncate(MOST_FILES);
            return true;
        }
        if self.order_fleet(text, cx) {
            self.sent.add(text);
            self.sent_it(keeps, window, cx);
            return true;
        }
        self.send_out(text, files, keeps, window, cx)
    }

    /// Sends what is no command of the app's.
    fn send_out(
        &mut self,
        text: &str,
        files: Vec<Added>,
        keeps: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_draft = self.choices.is_draft();
        if self.plan(text, window, cx) {
            self.sent.add(text);
            self.sent_it(keeps, window, cx);
            // A plan is made of words alone: what was added is still there for
            // the next message.
            self.files.splice(0..0, files);
            self.files.truncate(MOST_FILES);
            return true;
        }
        let gone = match self.model_now(cx) {
            Ok(gone) => gone,
            Err(why) => {
                self.chat.note_error(&why);
                return false;
            }
        };
        self.sent.add(text);
        let compacts = matches!(text, "/compact" | "/compress");
        if compacts {
            if let Some(why) = too_short_to_compact(&self.seen.messages) {
                let text = text.to_owned();
                self.chat.note(Role::User, Block::Text { text });
                self.chat.note_error(&why);
                self.sent_it(keeps, window, cx);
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
        let message = Outgoing {
            text: if compacts {
                format!("[fleet:compaction]{text}")
            } else {
                text.to_owned()
            },
            images: files
                .iter()
                .map(|added| added.file.content.clone())
                .collect(),
            ..Outgoing::default()
        };
        let message = if compacts {
            message
        } else {
            self.with_roster(message, cx)
        };
        if self.is_new_fleet() {
            if !self.start_fleet(message, files, change, window, cx) {
                return false;
            }
        } else if is_draft {
            if !self.start(message, files, change, window, cx) {
                return false;
            }
        } else {
            self.change(change, cx);
            self.name_after(text, compacts, cx);
            if !compacts {
                self.tell_everyone(&message, cx);
            }
            self.chat.send(message);
        }
        self.sent_it(keeps, window, cx);
        self.transcript
            .update(cx, |transcript, cx| transcript.go_to_end(cx));
        true
    }

    pub(super) fn sent_it(&mut self, keeps: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.enhanced = Enhanced::No;
        if !keeps {
            self.files.clear();
            self.set_text("", window, cx);
        }
        cx.notify();
    }

    /// The model to use in place of the session's, if that one is gone. An
    /// error says why nothing can be sent.
    fn model_now(&self, cx: &Context<Self>) -> Result<Option<String>, String> {
        let state = self.state.read(cx);
        let Some(session) = self.choices.session() else {
            return Ok(None);
        };
        let model = session.model_name.as_deref();
        let instead = state.lineup().model_to_send(&session.tool, model)?;
        Ok(instead.map(str::to_owned))
    }

    /// Names a new session after its first message.
    fn name_after(&self, text: &str, compacts: bool, cx: &mut Context<Self>) {
        let session = self.choices.session().filter(|_| !compacts);
        let Some(name) = session.and_then(|session| name_after(&session.title, text)) else {
            return;
        };
        let state = self.state.read(cx);
        let renamed = state.vm.rename(&self.session, &name);
        state.runtime.spawn(async move {
            if let Err(error) = renamed.await {
                tracing::warn!(?error, "couldn't name a session");
            }
        });
    }

    /// Changes how the session's agent runs. What changes nothing isn't sent.
    pub(super) fn change(&self, change: SessionChange, cx: &mut Context<Self>) {
        let Some(session) = self.choices.session() else {
            return;
        };
        let mut changed = session.clone();
        change.apply(&mut changed);
        if changed == *session {
            return;
        }
        if self.is_new_fleet() {
            return self
                .state
                .update(cx, |state, cx| state.change_fleet(&change, cx));
        }
        if self.choices.is_draft() {
            return self
                .state
                .update(cx, |state, cx| state.change_draft(&change, cx));
        }
        let done = self.chat.set_up(change);
        self.state.read(cx).runtime.spawn(async move {
            if let Err(error) = done.await {
                tracing::warn!(%error, "couldn't change how a session runs");
            }
        });
    }

    /// Does what one of the app's own commands says.
    fn carry_out(
        &mut self,
        text: &str,
        order: &Order,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match order {
            Order::Models => self.open_run_panel(cx),
            Order::Help => {
                let tool = self.choices.session().map_or("", |session| &session.tool);
                let is_mac = cfg!(target_os = "macos");
                let help = Help::of(is_mac, tool, &self.seen.commands);
                help::open(&self.state, help, window, cx);
            }
            Order::Prompts(name) if name.is_empty() => {
                prompts::open(&self.state, cx.entity().downgrade(), window, cx);
            }
            Order::Prompts(name) => self.send_named(name.clone(), window, cx),
            _ => {
                let context = self.context(cx);
                if let Some(session) = self.choices.session() {
                    let lineup = self.state.read(cx).lineup();
                    self.chat
                        .answer_order(text, order, session, lineup, context);
                    // The answer is to be seen, like that to a message.
                    self.transcript
                        .update(cx, |transcript, cx| transcript.go_to_end(cx));
                }
                if matches!(order, Order::List("mcp")) {
                    // The next answer says how they are by then.
                    let mcp = self.state.read(cx).mcp.clone();
                    mcp.update(cx, |mcp, cx| mcp.refresh(cx));
                }
            }
        }
    }

    /// Sends the saved prompt that is called `name`.
    fn send_named(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let client = state.client.clone();
        let read = state
            .runtime
            .spawn(async move { client.saved_prompts().await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(read) = read.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                let why = match read {
                    Ok(all) => match saved_prompts::named(&all, &name) {
                        Some(prompt) => return this.send_prompt(prompt, window, cx),
                        None => saved_prompts::not_named(&name),
                    },
                    Err(why) => format!("Couldn't load prompts: {why}"),
                };
                this.say_enhanced(Enhanced::Says(why.into()), cx);
            });
        })
        .detach();
    }

    /// Sends a saved prompt as a message, and leaves what is being written. No
    /// command of the app's is read from it.
    pub(super) fn send_prompt(
        &mut self,
        prompt: &SavedPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(why) = saved_prompts::is_empty(prompt) {
            return self.say_enhanced(Enhanced::Says(why.into()), cx);
        }
        let text = prompt.body.trim();
        let unsent = || Unsent {
            text: text.to_owned(),
            files: Vec::new(),
        };
        if self.answering.is_some() || self.is_locked() {
            // The agent waits for something else.
            self.put_back(unsent(), window, cx);
        } else if self.has_target() {
            self.tell_target(text, &[], cx);
        } else if self.seen.turn.running {
            match &mut self.queued {
                Some(queued) => queued.text = joined(&queued.text, text),
                None => {
                    self.queued = Some(unsent());
                    self.queues_prompt = true;
                }
            }
            cx.notify();
        } else if !self.send_out(text, Vec::new(), true, window, cx) {
            self.put_back(unsent(), window, cx);
        }
    }

    /// What is known of the room in the chat and of the agent's plan. None for
    /// Fleet itself.
    pub(super) fn limits(&self, cx: &App) -> Option<Limits> {
        let session = self.choices.session().filter(|_| self.hub.is_none())?;
        let usage = self.state.read(cx).usage();
        let now = chrono::Utc::now().timestamp_millis();
        limits(usage, Some(session), self.context(cx), now, &on_the_clock)
    }

    /// How full the chat's context is.
    pub fn context(&self, cx: &App) -> orders::Context {
        if let Some(told) = self.seen.context {
            return told;
        }
        let most = self.choices.context_window;
        if let Some(used) = context_used(&self.seen.messages) {
            return orders::Context { used, most };
        }
        // As it was when the app was open last.
        let held = self.state.read(cx).usage().held(self.chat.session_id());
        orders::Context {
            used: held.tokens,
            most: held.most.unwrap_or(most),
        }
    }

    /// Shows the message sent before, if the caret is in the first line.
    pub(super) fn earlier(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picking.is_some() || !self.is_caret_only(cx) {
            return false;
        }
        if self.text[..self.caret].contains('\n') {
            return false;
        }
        let Some(text) = self.sent.earlier(&self.text).map(str::to_owned) else {
            return false;
        };
        self.set_text_at(&text, 0, window, cx);
        true
    }

    /// Shows the one sent after, if the user looks through them and the caret
    /// is in the last line.
    pub(super) fn later(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picking.is_some() || !self.is_caret_only(cx) {
            return false;
        }
        if self.text[self.caret..].contains('\n') {
            return false;
        }
        let Some(text) = self.sent.later().map(str::to_owned) else {
            return false;
        };
        self.set_text(&text, window, cx);
        true
    }

    fn is_caret_only(&self, cx: &Context<Self>) -> bool {
        self.field.read(cx).selected_range().is_empty()
    }

    /// Whether the draft can be written better now.
    pub(super) fn can_enhance(&self) -> bool {
        self.has_text()
            && !matches!(self.enhanced, Enhanced::Underway)
            && !self.seen.turn.running
            && !self.is_locked()
            && !self.choices.is_linked()
    }

    /// Has the agent write the draft better.
    pub(super) fn enhance(&mut self, cx: &mut Context<Self>) {
        if !self.state.read(cx).lineup().features.prompt_enhancer || !self.can_enhance() {
            return;
        }
        if self.choices.is_draft() {
            return self.say_enhanced(Enhanced::Says("No active session".into()), cx);
        }
        let draft = self.text.trim().to_owned();
        let written = self.chat.enhance(&draft);
        self.enhanced = Enhanced::Underway;
        self.forgets_enhanced = Task::ready(());
        cx.notify();
        let window = cx.active_window();
        cx.spawn(async move |this, cx| {
            let written = written.await;
            let Some(window) = window else { return };
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    this.take_enhanced(draft, written, window, cx)
                })
            });
        })
        .detach();
    }

    fn take_enhanced(
        &mut self,
        draft: String,
        written: Result<String, EnhanceError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let enhanced = match written {
            Ok(text) => match enhanced_text(&text, &draft) {
                Some(text) => {
                    self.set_text(text, window, cx);
                    Enhanced::Instead(draft)
                }
                None => Enhanced::Says("Looks good as is".into()),
            },
            Err(EnhanceError::TimedOut) => Enhanced::Says("Enhance timed out".into()),
            Err(_) => Enhanced::Says("Enhance unavailable, try again".into()),
        };
        self.say_enhanced(enhanced, cx);
    }

    /// Shows what became of a draft for a while.
    fn say_enhanced(&mut self, enhanced: Enhanced, cx: &mut Context<Self>) {
        self.enhanced = enhanced;
        self.forgets_enhanced = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAYS_ENHANCED).await;
            let _ = this.update(cx, |this, cx| {
                this.enhanced = Enhanced::No;
                cx.notify();
            });
        });
        cx.notify();
    }

    pub(super) fn undo_enhance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Enhanced::Instead(draft) = std::mem::take(&mut self.enhanced) {
            self.set_text(&draft, window, cx);
        }
    }

    /// Starts to mention a file at the caret.
    pub(super) fn mention_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let new = apart(&self.text, self.caret, "@");
        let (text, caret) = put(&self.text, self.caret..self.caret, &new);
        self.set_text_at(&text, caret, window, cx);
        self.focus(window, cx);
        self.look_for_picking(cx);
    }

    /// Starts a slash command.
    pub(super) fn start_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = if self.has_text() {
            self.text.clone()
        } else {
            "/".to_owned()
        };
        self.set_text(&text, window, cx);
        self.focus(window, cx);
        self.look_for_picking(cx);
    }

    /// Closes the run panel or the menu. False when neither is open.
    pub(super) fn close_open(&mut self, cx: &mut Context<Self>) -> bool {
        match &self.open {
            None => false,
            Some(Open::Run(_)) => {
                self.leave_run_panel(cx);
                true
            }
            Some(Open::Menu(_) | Open::Agent(_)) => {
                self.open = None;
                cx.notify();
                true
            }
        }
    }

    /// Whether the keyboard is anywhere in the composer.
    pub fn has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        self.field.read(cx).focus_handle(cx).is_focused(window)
            || self
                .own
                .as_ref()
                .is_some_and(|own| own.has_keyboard(window, cx))
    }
}
