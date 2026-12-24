//! A session's chat (`chat/chat-view.tsx`).

mod cards;
mod code;
mod composer;
mod details;
mod header;
mod ink;
mod markdown;
mod memory;
mod menu;
mod message;
mod notices;
mod steps;
mod transcript;

use std::cell::Cell;
use std::rc::Rc;

use chrono::{DateTime, Local};
use fleetify_host::session_removal::is_terminal_linked;
use gpui::{
    canvas, div, prelude::*, px, App, Context, Entity, Focusable as _, Pixels, StyleRefinement,
    Window,
};

use crate::state::{AppState, PAGE_GAP};
use crate::ui::strut;
use composer::Composer;
use header::{Clear, Header};
use transcript::TranscriptView;

pub fn bind_keys(cx: &mut App) {
    transcript::bind_keys(cx);
    composer::bind_keys(cx);
}

/// The chat of one session, over the whole page.
pub struct ChatPage {
    state: Entity<AppState>,
    session: String,
    transcript: Entity<TranscriptView>,
    header: Entity<Header>,
    composer: Entity<Composer>,
    /// Whether the composer is as high as it was when it was last drawn.
    is_measured: bool,
    composer_height: Rc<Cell<Pixels>>,
    width: f32,
}

impl ChatPage {
    pub fn new(
        state: Entity<AppState>,
        session: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let chat = state.update(cx, |state, cx| state.chat(session, cx));
        let transcript = cx.new(|cx| TranscriptView::new(state.clone(), session, chat.clone(), cx));
        let header = cx.new(|cx| Header::new(state.clone(), session, cx));
        cx.observe(&transcript, |this, transcript, cx| {
            let has_messages = !transcript.read(cx).transcript().messages.is_empty();
            // The backend keeps the messages of a terminal's session.
            let session = this.state.read(cx).session(&this.session);
            let can_clear = has_messages && !session.is_some_and(is_terminal_linked);
            this.header
                .update(cx, |header, cx| header.set_can_clear(can_clear, cx));
        })
        .detach();
        let composer = cx.new(|cx| {
            Composer::new(
                state.clone(),
                session,
                chat.clone(),
                transcript.clone(),
                window,
                cx,
            )
        });
        cx.observe(&composer, |this, _, cx| {
            this.is_measured = false;
            cx.notify();
        })
        .detach();
        composer.focus_handle(cx).focus(window, cx);
        cx.subscribe(&header, move |this, _, _: &Clear, cx| {
            let (chat, runtime) = (chat.clone(), this.state.read(cx).runtime.clone());
            runtime.spawn(async move {
                if let Err(error) = chat.clear().await {
                    tracing::warn!(%error, "couldn't clear a chat");
                }
            });
        })
        .detach();
        Self {
            state,
            session: session.to_owned(),
            transcript,
            header,
            composer,
            is_measured: false,
            composer_height: Rc::default(),
            width: 0.0,
        }
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    /// Escape was pressed. False when it means nothing to the chat.
    pub fn escape(&self, cx: &mut App) -> bool {
        self.composer.update(cx, |composer, cx| composer.escape(cx))
    }

    /// The composer. It is drawn anew only when something of it changed: what
    /// moves all the time lies over it.
    fn composer(&mut self, scale: f32) -> impl IntoElement {
        let height = self.composer_height.clone();
        if std::mem::replace(&mut self.is_measured, true) {
            let whole = StyleRefinement::default().size_full();
            // GPUI starts a view that it caches on a whole pixel. The composer
            // stands on its end, so it gets the rest of the first one too.
            let whole_height = (f32::from(height.get()) * scale).ceil() / scale;
            return div()
                .relative()
                .flex_none()
                .flex()
                .w_full()
                .child(strut(f32::from(height.get()), scale))
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(whole_height))
                        .child(self.composer.clone().cached(whole)),
                );
        }
        let transcript = self.transcript.clone();
        let measured = canvas(
            move |bounds, window, _| {
                if height.replace(bounds.size.height) != bounds.size.height {
                    window.on_next_frame(move |_, cx| {
                        transcript.update(cx, |transcript, cx| transcript.room_changed(cx));
                    });
                }
            },
            |_, (), _, _| (),
        );
        div()
            .relative()
            .flex_none()
            .w_full()
            .child(measured.absolute().inset_0())
            .child(self.composer.clone())
    }
}

impl Render for ChatPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = {
            let state = self.state.read(cx);
            let sidebar = if state.sidebar_open {
                state.sidebar_width
            } else {
                0.0
            };
            f32::from(window.viewport_size().width) - sidebar - PAGE_GAP
        };
        self.transcript
            .update(cx, |transcript, cx| transcript.set_width(width, cx));
        if self.width != width {
            self.width = width;
            self.is_measured = false;
            self.composer
                .update(cx, |composer, cx| composer.set_width(width, cx));
        }
        let composer = self.composer.read(cx);
        let (mark, wave) = (composer.mark(), composer.wave());
        let whole = StyleRefinement::default().size_full();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.transcript.clone().cached(whole)),
            )
            .child(self.composer(window.scale_factor()))
            .child(mark)
            .child(wave)
            .child(self.header.clone())
    }
}

/// When something was, as the chat says it: `Dec 24, 2026, 10:05 AM`.
fn when(timestamp: &str) -> Option<String> {
    let at = DateTime::parse_from_rfc3339(timestamp).ok()?;
    let here = at.with_timezone(&Local);
    Some(here.format("%b %-d, %Y, %I:%M %p").to_string())
}
