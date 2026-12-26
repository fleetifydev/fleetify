//! The field for a time of day, as WebKit's `<input type="time">`: hour, minute
//! and half of the day, each with the keyboard on its own.

use fleetify_viewmodel::routines::time_field::{TimePart, TimeTyping};
use gpui::{
    div, prelude::*, px, Context, Div, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, Role,
    Stateful, Window,
};

use crate::plugins::kit::{edge, surface};
use crate::theme::{hsla, palette, Palette};
use crate::ui::high;
use crate::ui::text::label;

/// The time that was picked: "09:30".
pub(super) struct Picked(pub String);

pub(super) struct TimeField {
    time: TimeTyping,
    parts: [FocusHandle; 3],
}

impl EventEmitter<Picked> for TimeField {}

impl TimeField {
    pub(super) fn new(time: &str, cx: &mut Context<Self>) -> Self {
        Self {
            time: TimeTyping::new(time),
            parts: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        }
    }

    fn press(
        &mut self,
        part: TimePart,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pressed = &event.keystroke;
        if pressed.modifiers.control || pressed.modifiers.alt || pressed.modifiers.platform {
            return;
        }
        let was = self.time.time();
        let Some(typed) = self.time.press(part, &pressed.key) else {
            return;
        };
        cx.stop_propagation();
        if let Some(to) = typed.go_to {
            self.parts[to as usize].focus(window, cx);
        }
        let now = self.time.time();
        if was != now {
            cx.emit(Picked(now));
        }
        cx.notify();
    }

    fn part(
        &self,
        part: TimePart,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focus = &self.parts[part as usize];
        let is_on = focus.is_focused(window);
        let marked = hsla(palette.theme.color.selection.normal);
        let says = self.time.says(part);
        let to_focus = focus.clone();
        div()
            .id(part.name())
            .role(Role::SpinButton)
            .aria_label(format!("{}: {says}", part.name()))
            .track_focus(focus)
            .flex()
            .px(px(1.0))
            .when(is_on, |part| part.bg(marked))
            .child(label(says).tabular())
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.prevent_default();
                to_focus.focus(window, cx);
            })
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.press(part, event, window, cx);
            }))
    }
}

impl Render for TimeField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const SIZE: f32 = 12.0;
        let palette = palette(window, cx);
        let [hour, minute, half] = TimePart::ALL.map(|part| self.part(part, palette, window, cx));
        let first = self.parts[0].clone();
        let line = div()
            .flex()
            .items_center()
            .child(hour)
            .child(label(":"))
            .child(minute)
            .child(div().w(px(3.0)))
            .child(half);
        div()
            .py(px(5.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(edge(palette))
            .bg(surface(palette))
            .text_size(px(SIZE))
            .text_color(palette.high())
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // The room around the parts is the field's too.
                if !window.default_prevented() {
                    window.prevent_default();
                    first.focus(window, cx);
                }
            })
            .child(high(1.5 * SIZE, line, palette))
    }
}
