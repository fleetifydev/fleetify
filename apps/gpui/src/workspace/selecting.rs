//! The texts of a view of the workspace, which can be selected and copied.

use gpui::{
    prelude::*, App, ClipboardItem, Context, Div, FocusHandle, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Window,
};

use crate::chat::transcript::CopySelection;
use crate::ui::selection::Texts;

pub struct Selecting {
    pub texts: Texts,
    /// On them while something is selected.
    focus: FocusHandle,
    is_on: bool,
}

impl Selecting {
    pub fn new(cx: &mut App) -> Self {
        Self {
            texts: Texts::default(),
            focus: cx.focus_handle(),
            is_on: false,
        }
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
        window.prevent_default();
        self.focus.focus(window, cx);
        self.texts.press(event.position, event.click_count);
        self.is_on = true;
    }

    /// Whether something else is selected now.
    fn drag(&mut self, event: &MouseMoveEvent) -> bool {
        if !self.is_on {
            return false;
        }
        // The release was somewhere it wasn't heard.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.release();
        }
        self.texts.drag(event.position);
        true
    }

    fn release(&mut self) -> bool {
        let was_on = std::mem::take(&mut self.is_on);
        if was_on {
            self.texts.release();
        }
        was_on
    }

    /// Has the texts that are in `area` be selected. `of` gets this from the
    /// view that has it.
    pub fn in_area<V: 'static>(
        &self,
        area: Div,
        of: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) -> Div {
        let release = move |view: &mut V, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<V>| {
            if of(view).release() {
                cx.notify();
            }
        };
        area.key_context("Transcript")
            .track_focus(&self.focus)
            .on_action(cx.listener(move |view, _: &CopySelection, _, cx| {
                if let Some(text) = of(view).texts.selected() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event, window, cx| {
                    // Not on a button.
                    if !window.default_prevented() {
                        of(view).press(event, window, cx);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |view, event, _, cx| {
                if of(view).drag(event) {
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
    }
}
