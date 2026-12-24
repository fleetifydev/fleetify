//! The first message of a session that isn't started yet.

use std::time::Duration;

use fleetify_client::protocol::SessionChange;
use fleetify_viewmodel::chat::{Block, Outgoing, Role};
use fleetify_viewmodel::draft;
use gpui::{AsyncApp, Context, Window};

use super::files::Added;
use super::Composer;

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
            let is_ready = state.draft().is_some_and(draft::Draft::is_ready);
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
        let text = message.text.clone();
        self.state.update(cx, |state, cx| {
            let failed = move |why: String, cx: &mut AsyncApp| {
                let _ = window.update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        this.chat.note(
                            Role::Assistant,
                            Block::Text {
                                text: draft::not_started(&why),
                            },
                        );
                        // What was typed since stays.
                        if this.is_empty() {
                            this.files = files;
                            this.set_text(&text, window, cx);
                        }
                    })
                });
            };
            state.start_draft(message, failed, cx);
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
