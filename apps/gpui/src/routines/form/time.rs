//! The field for a time of day, as WebKit's `<input type="time">`: hour, minute
//! and half of the day, each with the keyboard on its own.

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Hour,
    Minute,
    Half,
}

impl Part {
    const ALL: [Self; 3] = [Self::Hour, Self::Minute, Self::Half];

    fn name(self) -> &'static str {
        match self {
            Self::Hour => "Hours",
            Self::Minute => "Minutes",
            Self::Half => "AM or PM",
        }
    }
}

pub(super) struct TimeField {
    /// Of the day, from 0 to 23.
    hour: u8,
    minute: u8,
    /// The first figure of a number, while its second may follow.
    begun: Option<(Part, u8)>,
    parts: [FocusHandle; 3],
}

impl EventEmitter<Picked> for TimeField {}

impl TimeField {
    pub(super) fn new(time: &str, cx: &mut Context<Self>) -> Self {
        let number = |text: Option<&str>, below: u8| {
            let number = text.and_then(|text| text.parse::<u8>().ok());
            number.filter(|number| *number < below)
        };
        let mut texts = time.split(':');
        Self {
            hour: number(texts.next(), 24).unwrap_or(9),
            minute: number(texts.next(), 60).unwrap_or(0),
            begun: None,
            parts: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        }
    }

    /// The hour as a clock with twelve shows it.
    fn on_clock(&self) -> u8 {
        match self.hour % 12 {
            0 => 12,
            hour => hour,
        }
    }

    fn says(&self, part: Part) -> String {
        match part {
            Part::Hour => format!("{:02}", self.on_clock()),
            Part::Minute => format!("{:02}", self.minute),
            Part::Half => if self.hour < 12 { "AM" } else { "PM" }.to_owned(),
        }
    }

    fn set_on_clock(&mut self, hour: u8) {
        self.hour = self.hour / 12 * 12 + hour % 12;
    }

    /// Goes up or down by one, round and round.
    fn step(&mut self, part: Part, is_up: bool) {
        let step = |now: u8, count: u8| {
            let by = if is_up { 1 } else { count - 1 };
            (now + by) % count
        };
        match part {
            Part::Hour => self.set_on_clock(step(self.hour % 12, 12)),
            Part::Minute => self.minute = step(self.minute, 60),
            Part::Half => self.hour = (self.hour + 12) % 24,
        }
    }

    /// Writes a figure. Says whether the part is full then.
    fn write(&mut self, part: Part, figure: u8) -> bool {
        let first = self.begun.take().filter(|(of, _)| *of == part);
        let first = first.map(|(_, first)| first);
        let number = first.unwrap_or(0) * 10 + figure;
        // From which first figure on no second one fits.
        let (most, last) = match part {
            Part::Hour => (12, 2),
            Part::Minute => (59, 6),
            Part::Half => return false,
        };
        let number = if number > most { figure } else { number };
        match part {
            // Nothing is zero o'clock: it waits for the second figure.
            Part::Hour if number == 0 => {}
            Part::Hour => self.set_on_clock(number),
            _ => self.minute = number,
        }
        let is_full = first.is_some() || figure >= last;
        if !is_full {
            self.begun = Some((part, figure));
        }
        is_full
    }

    fn press(
        &mut self,
        part: Part,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pressed = &event.keystroke;
        if pressed.modifiers.control || pressed.modifiers.alt || pressed.modifiers.platform {
            return;
        }
        let nth = part as usize;
        let was = (self.hour, self.minute);
        let mut go_to = None;
        match &*pressed.key {
            "up" | "down" => {
                self.begun = None;
                self.step(part, pressed.key == "up");
            }
            "left" => go_to = nth.checked_sub(1),
            "right" => go_to = Some(nth + 1),
            "a" | "p" if part == Part::Half => {
                let half = if pressed.key == "p" { 12 } else { 0 };
                self.hour = self.hour % 12 + half;
            }
            key => {
                let Ok(figure) = key.parse::<u8>() else {
                    return;
                };
                if part != Part::Half && self.write(part, figure) {
                    go_to = Some(nth + 1);
                }
            }
        }
        cx.stop_propagation();
        if let Some(to) = go_to.and_then(|to| self.parts.get(to)) {
            self.begun = None;
            to.focus(window, cx);
        }
        if was != (self.hour, self.minute) {
            let time = format!("{:02}:{:02}", self.hour, self.minute);
            cx.emit(Picked(time));
        }
        cx.notify();
    }

    fn part(
        &self,
        part: Part,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let focus = &self.parts[part as usize];
        let is_on = focus.is_focused(window);
        let marked = hsla(palette.theme.color.selection.normal);
        let says = self.says(part);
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
        let [hour, minute, half] = Part::ALL.map(|part| self.part(part, palette, window, cx));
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
