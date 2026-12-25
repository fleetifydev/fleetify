//! A dialog that is higher than the window scrolls with the keyboard. GPUI
//! doesn't do so by itself.

use gpui::{div, prelude::*, AnyElement, App, Div, FocusHandle, ScrollHandle, Window};

/// Keeps the part of a dialog in sight that has the keyboard.
#[derive(Default)]
pub struct Follower {
    scroll: ScrollHandle,
    /// One around each part, to know which has it.
    around: Vec<FocusHandle>,
    /// What had it the last time.
    last: Option<FocusHandle>,
}

impl Follower {
    /// What the parts scroll in.
    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// Scrolls to the part that the keyboard has just gone to. Not after a
    /// press: what is under the pointer stays there.
    pub fn follow(&mut self, window: &Window, cx: &App) {
        let now = window.focused(cx);
        if now == self.last {
            return;
        }
        self.last = now;
        let mut parts = self.around.iter();
        let at = parts.position(|part| part.contains_focused(window, cx));
        if let Some(at) = at.filter(|_| window.last_input_was_keyboard()) {
            self.scroll.scroll_to_item(at);
        }
    }

    /// The parts, each with what is around it.
    pub fn parts(&mut self, parts: Vec<AnyElement>, cx: &App) -> Vec<Div> {
        let more = parts.len().saturating_sub(self.around.len());
        self.around.extend((0..more).map(|_| cx.focus_handle()));
        let parts = parts.into_iter().zip(&self.around);
        let around = |(part, focus)| div().flex_none().track_focus(focus).child(part);
        parts.map(around).collect()
    }
}
