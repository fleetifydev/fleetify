//! What the Voice page is made of.

use std::time::Duration;

use gpui::{
    div, prelude::*, px, svg, AnyElement, App, Div, FontWeight, Hsla, Role, SharedString, Stateful,
    Toggled, Window,
};

use crate::settings::parts::{button, line, Tone, Tones};
use crate::settings::providers::kit::prose;
use crate::theme::{palette, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::strut;
use crate::ui::text::label;

const FADES: Duration = Duration::from_millis(120);
/// `rgb(239 68 68)`
pub const RED: u32 = 0xef_44_44;

/// A part of the page under its name.
pub fn section(name: &str, content: impl IntoElement, palette: Palette) -> Div {
    let name = label(name.to_uppercase()).spacing(0.7 / 11.0);
    let title = div()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.dim());
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(held(16.5, title.child(name), palette))
        .child(content)
}

/// Text on a line of a height that isn't a whole one.
pub fn held(height: f32, text: Div, palette: Palette) -> Div {
    div()
        .relative()
        .flex()
        .child(strut(height, palette.scale))
        .child(text.absolute().top_0().left_0().flex())
}

/// How one of several choices looks.
#[derive(Clone, Copy)]
pub struct Shape {
    pub y: f32,
    pub x: f32,
    pub radius: f32,
    /// Of what is in it.
    pub height: f32,
}

/// One of several to pick from. `edges` are its border's colours while it is
/// picked, and while it isn't.
pub fn choice(
    name: &'static str,
    is_picked: bool,
    shape: Shape,
    edges: [Hsla; 2],
    content: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let palette = palette(window, cx);
    window.with_id(name, |window| {
        let [picked, other] = edges;
        let edge = if is_picked { picked } else { other };
        let edge = faded("edge", edge, FADES, window, cx);
        let fill = palette.srf().opacity(if is_picked { 1.0 } else { 0.0 });
        ringed(pressable(name, name), "ring", shape.radius, window, cx)
            .role(Role::RadioButton)
            .aria_toggled(if is_picked {
                Toggled::True
            } else {
                Toggled::False
            })
            .py(px(shape.y))
            .px(px(shape.x))
            .rounded(px(shape.radius))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .child(strut(shape.height, palette.scale))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(10.0))
                    .children(content),
            )
    })
}

/// The mark before one of several, filled where it is the one.
pub fn radio(is_picked: bool, palette: Palette) -> impl IntoElement {
    let ring = svg()
        .data(br##"<svg xmlns="http://www.w3.org/2000/svg" width="14" height="14" viewBox="0 0 14 14" fill="none"><circle cx="7" cy="7" r="6.5" stroke="#000"/></svg>"##)
        .flex_none()
        .size(px(14.0));
    if is_picked {
        div()
            .flex_none()
            .size(px(14.0))
            .rounded_full()
            .bg(palette.high())
            .into_any_element()
    } else {
        ring.text_color(line(palette)).into_any_element()
    }
}

/// `rgb(…)` words of 11.5 px that say how something went.
pub fn said(text: impl Into<SharedString>, color: u32) -> Div {
    prose(text, 11.5, gpui::rgb(color).into())
}

/// What a key is shown and typed in.
pub fn key_row(palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .py(px(9.0))
        .px(px(12.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
}

fn low(button: Stateful<Div>) -> Stateful<Div> {
    button
        .h(px(24.0))
        .gap(px(4.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
}

/// A small outline.
pub fn ghost(
    name: impl Into<SharedString>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let tones = Tones::steady(Tone {
        text: palette.low(),
        fill: gpui::transparent_black(),
        edge: line(palette),
    });
    low(button(name, tones, 5.0, true, window, cx)).px(px(9.0))
}

/// Red words, for what ends something.
pub fn delete(name: impl Into<SharedString>, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let tones = Tones::steady(Tone {
        text: gpui::rgb(RED).into(),
        fill: gpui::transparent_black(),
        edge: gpui::transparent_black(),
    });
    // It has no border today.
    low(button(name, tones, 5.0, true, window, cx)).px(px(8.0))
}
