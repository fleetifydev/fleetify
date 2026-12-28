//! What this page and its dialog are made of.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, prelude::*, px, App, Div, ElementId, FocusHandle, FontWeight, Hsla, KeyDownEvent, Role,
    SharedString, Stateful, Toggled, Window,
};

use crate::settings::parts::{button, filled, line, small_text, Tone, Tones};
use crate::settings::providers::kit::lit;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{faded, is_ringed, own_focus, own_ring, pressable};
use crate::ui::text::label;

pub const FADES: Duration = Duration::from_millis(120);

/// How a button looks (`.s-btn` in `settings-ui.css`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Outline,
    Primary,
}

/// A button of the usual size, 8 px round.
pub fn pressed_by(
    name: impl Into<SharedString>,
    kind: Kind,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    rounded(name, kind, 8.0, is_enabled, window, cx)
}

/// The same with corners of `radius`.
pub fn rounded(
    name: impl Into<SharedString>,
    kind: Kind,
    radius: f32,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let palette = palette(window, cx);
    let tones = match kind {
        Kind::Primary if is_enabled => {
            let mut tones = lit(palette, 1.0);
            tones.hovered.fill = palette.med();
            tones
        }
        Kind::Primary => lit(palette, 0.5),
        Kind::Outline | Kind::Plain => {
            let tones = match kind {
                Kind::Outline => Tones::outline(palette),
                _ => plain(palette),
            };
            if is_enabled {
                tones
            } else {
                Tones::steady(halved(tones.rest))
            }
        }
    };
    let weight = match kind {
        Kind::Primary => FontWeight::SEMIBOLD,
        _ => FontWeight::MEDIUM,
    };
    button(name, tones, radius, is_enabled, window, cx)
        .gap(px(6.0))
        .py(px(6.0))
        .px(px(12.0))
        .text_size(px(12.0))
        .font_weight(weight)
}

fn plain(palette: Palette) -> Tones {
    let edge = gpui::transparent_black();
    Tones {
        rest: Tone {
            text: palette.dim(),
            fill: filled(palette).opacity(0.0),
            edge,
        },
        hovered: Tone {
            text: palette.high(),
            fill: filled(palette),
            edge,
        },
    }
}

fn halved(tone: Tone) -> Tone {
    Tone {
        text: tone.text.opacity(0.5),
        fill: tone.fill.opacity(0.5),
        edge: tone.edge.opacity(0.5),
    }
}

/// `--c-err`
pub fn error_color(palette: Palette) -> Hsla {
    hsla(palette.theme.color.error.text)
}

/// Something that went wrong, in a box of its own.
pub fn error_box(text: impl Into<SharedString>, x: f32, palette: Palette) -> Div {
    let fill: Hsla = gpui::rgb(0xef_44_44).into();
    small_text(text, error_color(palette))
        .py(px(8.0))
        .px(px(x))
        .rounded(px(7.0))
        .bg(fill.opacity(0.1))
}

/// Words over a part of a form.
pub fn over(name: &'static str, palette: Palette) -> Div {
    div()
        .flex()
        .mb(px(5.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.med())
        .child(label(name))
}

/// One of a few values. The arrow keys go from one to the next.
pub fn choice<T: Copy + PartialEq + 'static>(
    name: &'static str,
    options: &[(T, &'static str)],
    picked: T,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Div {
    let palette = palette(window, cx);
    let row = one_of(name, options, picked, false, window, cx, pick);
    div()
        .mb(px(14.0))
        .child(over(name, palette))
        .child(div().flex().child(row))
}

/// The same in a line with other things, and without its name over it.
pub fn inline_choice<T: Copy + PartialEq + 'static>(
    name: &'static str,
    options: &[(T, &'static str)],
    picked: T,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    one_of(name, options, picked, true, window, cx, pick)
}

fn one_of<T: Copy + PartialEq + 'static>(
    name: &'static str,
    options: &[(T, &'static str)],
    picked: T,
    is_inline: bool,
    window: &mut Window,
    cx: &mut App,
    pick: impl Fn(T, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let palette = palette(window, cx);
    let pick = Rc::new(pick);
    window.with_id(name, |window| {
        let shown: Vec<_> = options
            .iter()
            .map(|(value, name)| {
                let focus = own_focus(ElementId::from(*name), window, cx);
                (*value, *name, focus.tab_stop(*value == picked))
            })
            .collect();
        let keys: Vec<(T, FocusHandle)> = shown
            .iter()
            .map(|(value, _, focus)| (*value, focus.clone()))
            .collect();
        let options: Vec<_> = shown
            .into_iter()
            .map(|(value, name, focus)| {
                let pick = pick.clone();
                option(name, value == picked, &focus, palette, window, cx)
                    .when(is_inline, |option| {
                        option.py(px(4.0)).px(px(10.0)).text_size(px(11.5))
                    })
                    .on_click(move |_, window, cx| pick(value, window, cx))
            })
            .collect();
        div()
            .id(name)
            .role(Role::RadioGroup)
            .aria_label(name)
            .flex()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(9.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let count = keys.len();
                let step = match &*event.keystroke.key {
                    "right" | "down" => 1,
                    "left" | "up" => count - 1,
                    _ => return,
                };
                cx.stop_propagation();
                let at = keys.iter().position(|(value, _)| *value == picked);
                let (value, focus) = &keys[(at.unwrap_or_default() + step) % count];
                focus.focus(window, cx);
                pick(*value, window, cx);
            })
            .children(options)
    })
}

fn option(
    name: &'static str,
    is_on: bool,
    focus: &FocusHandle,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let card = hsla(palette.theme.color.surface.card);
    let (text, fill, weight) = if is_on {
        (palette.high(), card, FontWeight::SEMIBOLD)
    } else {
        (palette.dim(), card.opacity(0.0), FontWeight::MEDIUM)
    };
    let (text, fill) = window.with_id(name, |window| {
        let text = faded("text", text, FADES, window, cx);
        (text, faded("fill", fill, FADES, window, cx))
    });
    let shadow = cast(gpui::black().opacity(0.18), [0.0, 1.0], 2.0, 0.0);
    pressable(name, name)
        .role(Role::RadioButton)
        .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
        .track_focus(focus)
        .relative()
        .flex_none()
        .py(px(5.0))
        .px(px(12.0))
        .rounded(px(7.0))
        .bg(fill)
        .text_size(px(12.0))
        .font_weight(weight)
        .text_color(text)
        .when(is_on, |option| option.shadow(vec![shadow]))
        .child(label(name))
        .children(own_ring(is_ringed(focus, window, cx), 7.0, 0.0))
}
