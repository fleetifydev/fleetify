//! The first message of a session that isn't started yet.

use std::time::Duration;

use fleetify_client::protocol::SessionChange;
use fleetify_viewmodel::chat::{Block, Outgoing, Role};
use fleetify_viewmodel::draft::{self, Draft};
use gpui::{App, AsyncApp, Context, Entity, Window};

use super::files::Added;
use super::{Composer, Unsent};
use crate::state::AppState;
use crate::ui::dialog::Question;

/// How long a letter of the warning takes.
const LETTER: Duration = Duration::from_millis(18);

impl Composer {
    /// Starts the session with `message`, set up as `change` says. False when
    /// one is being started already.
    pub(super) fn start(
        &mut self,
        message: Outgoing,
        files: Vec<Added>,
        change: SessionChange,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (is_ready, is_starting) = {
            let state = self.state.read(cx);
            let is_ready = state.draft().is_some_and(Draft::is_ready);
            (is_ready, state.is_starting())
        };
        if is_starting {
            return false;
        }
        if !is_ready {
            self.ask_for_folder(&message.text, cx);
            return true;
        }
        self.change(change, cx);
        let (this, window) = (cx.weak_entity(), window.window_handle());
        let unsent = Unsent {
            text: message.text.clone(),
            files,
        };
        let state = self.state.clone();
        self.state.update(cx, |own, cx| {
            let number = own.draft_number();
            let left = own.draft().cloned();
            let failed = move |why: String, cx: &mut AsyncApp| {
                let _ = window.update(cx, |_, window, cx| {
                    let is_here = state.read(cx).draft_number() == number;
                    if let Some(this) = this.upgrade().filter(|_| is_here) {
                        this.update(cx, |this, cx| {
                            let text = draft::not_started(&why);
                            this.chat.note(Role::Assistant, Block::Text { text });
                            this.put_back(unsent, window, cx);
                        });
                    } else if let Some(left) = left {
                        offer_again(&state, left, unsent, &why, window, cx);
                    }
                });
            };
            own.start_draft(message, failed, cx);
        });
        true
    }

    /// Shows what the user sent, and writes under it that a folder is missing.
    fn ask_for_folder(&mut self, text: &str, cx: &mut Context<Self>) {
        if !text.is_empty() {
            let text = text.to_owned();
            self.chat.note(Role::User, Block::Text { text });
        }
        let id = format!("warn-folder-{}", chrono::Utc::now().timestamp_millis());
        let chat = self.chat.clone();
        let warns = cx.spawn(async move |_, cx| {
            for (at, letter) in draft::NO_FOLDER.char_indices() {
                let so_far = &draft::NO_FOLDER[..at + letter.len_utf8()];
                chat.put(&id, Role::Assistant, so_far);
                cx.background_executor().timer(LETTER).await;
            }
        });
        // One that is still being written is written to its end.
        std::mem::replace(&mut self._warns, warns).detach();
    }
}

/// Says why the session of `left` couldn't be started, to a user who went on to
/// something else. It opens again with its message if they want that.
fn offer_again(
    state: &Entity<AppState>,
    left: Draft,
    unsent: Unsent,
    why: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let question = Question {
        title: "Couldn't start the session".into(),
        message: Some(why.to_owned().into()),
        agree: "Open it again".into(),
        ..Question::default()
    };
    let overlays = state.read(cx).overlays.clone();
    let state = state.clone();
    let again = move |_, _: &mut Window, cx: &mut App| {
        state.update(cx, |state, cx| state.reopen_draft(left, unsent, cx));
    };
    overlays.update(cx, |overlays, cx| overlays.ask(question, again, window, cx));
}
