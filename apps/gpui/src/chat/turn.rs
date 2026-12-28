//! An agent's turn with its work folded into one line under its answer
//! (`message/turn-fold.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::{size as sizes, weight};
use fleetify_viewmodel::chat::turns::{Style, Turn};
use fleetify_viewmodel::chat::Transcript;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, FontWeight, SharedString,
    Window,
};
use gpui_base::motion::transition;

use crate::assets::Icon;
use crate::chat::ink::{whole, Ink, Measure};
use crate::chat::message::{agents, alone, answer, slim, Fold};
use crate::theme::{curve, hsla, mixed};
use crate::ui::button::{faded, pressable};
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// How many kinds of steps show their icon.
const KINDS: usize = 4;

pub fn turn(
    turn: &Turn,
    transcript: &Transcript,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let is_open = ink.kept.is_open(&turn.id);
    let fold = Fold {
        chip: chip(turn, is_open, ink, window, cx),
        panel: ink.at_times(|ink| is_open.then(|| panel(turn, transcript, ink, window, cx))),
        thoughts: &turn.thoughts,
    };
    let shown = match &turn.answer {
        Some(part) => answer(part, Some(fold), transcript, ink, window, cx),
        None => alone(turn.shown_as(), fold, ink, window, cx),
    };
    let after = turn.after.iter().map(|message| {
        let id = SharedString::from(message.id.clone());
        window.with_id(id, |window| agents(message, transcript, ink, window, cx))
    });
    let after: Vec<_> = after.collect();
    let watched = ink.kept.watch(&SharedString::from(&*turn.id));
    div()
        .relative()
        .w_full()
        .children(watched)
        .child(shown)
        .children(after)
        .into_any_element()
}

/// "Worked for 42s · 3 steps", which opens them.
fn chip(turn: &Turn, is_open: bool, ink: &Ink, window: &mut Window, cx: &mut App) -> AnyElement {
    const TILE: f32 = 22.0;
    const QUICK: Duration = Duration::from_millis(180);
    let palette = ink.palette;
    let color = &palette.theme.color;
    let is_card = ink.reads.style == Style::Focused;
    let hover = Hover::of("turn", window, cx);
    let lit = is_open || hover.is_on(cx);
    let part = transition(
        "lit",
        if lit { 1.0 } else { 0.0 },
        over(QUICK, easing::EASE),
        window,
        cx,
    );
    let fans = transition(
        "fans",
        if lit { 1.0 } else { 0.0 },
        over(Duration::from_millis(220), easing::GLIDE),
        window,
        cx,
    );
    let turned = transition(
        "turned",
        if is_open { 180.0 } else { 0.0 },
        over(Duration::from_millis(250), easing::GLIDE),
        window,
        cx,
    );
    let (card, high) = (color.surface.card, color.text.primary);
    let tile = || {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(TILE))
            .ml(px(-6.0 + 4.0 * fans))
            .rounded_full()
            .border_2()
            .border_color(mixed(card, high, 0.05 * part))
            .bg(mixed(card, high, 0.13 + 0.04 * part))
            .text_color(if lit { palette.high() } else { palette.med() })
    };
    let kinds = turn.icons.iter().take(KINDS);
    let kinds: Vec<_> = kinds
        .map(|name| tile().child(icon(Icon::of_step(name), 12.0)))
        .collect();
    let more = turn.icons.len().saturating_sub(KINDS);
    let more = (more > 0).then(|| {
        tile()
            .text_size(px(sizes::S9_5))
            .font_weight(FontWeight(f32::from(weight::SEMIBOLD)))
            .text_color(palette.low())
            .child(label(format!("+{more}")).tabular())
    });
    let (says, spent) = turn.worked();
    let worked = div()
        .flex()
        .flex_none()
        .gap(px(3.5))
        .text_color(if lit { palette.med() } else { palette.low() })
        .child(label(says).spacing(-0.005))
        .children(spent.clone().map(|spent| {
            div()
                .font_weight(FontWeight(f32::from(weight::SEMIBOLD)))
                .text_color(palette.high())
                .child(label(spent).tabular())
        }));
    let steps = div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(px(8.0))
        .text_color(palette.dim())
        .child(
            div()
                .flex_none()
                .size(px(3.0))
                .rounded_full()
                .bg(palette.dim().opacity(0.7)),
        )
        .child(label(turn.counted()).tabular().cut());
    let error = ink.error();
    let failed = (turn.failed > 0).then(|| {
        div()
            .flex_none()
            .px(px(7.0))
            .py(px(1.0))
            .rounded_full()
            .bg(error.opacity(error.a * 0.12))
            .text_size(px(sizes::S11))
            .font_weight(FontWeight::MEDIUM)
            .text_color(error)
            .child(label(format!("{} failed", turn.failed)))
    });
    let (fill, edge) = if is_card {
        let edge = if lit {
            color.border.strong
        } else {
            color.border.subtle
        };
        (0.02 + 0.03 * part, hsla(edge))
    } else {
        (0.05 * part, gpui::transparent_black())
    };
    let edge = faded("edge", edge, QUICK, window, cx);
    let hovered = hover.is_on(cx);
    let name = match spent {
        Some(spent) => format!("{says} {spent}, {}", turn.counted()),
        None => format!("{says}, {}", turn.counted()),
    };
    let (kept, view) = (ink.kept.clone(), window.current_view());
    let key = SharedString::from(&*turn.id);
    let chip = Ink::held(pressable("chip", name))
        .h(px(32.0))
        .min_w_0()
        .gap(px(8.0))
        .pl(px(3.0))
        .pr(px(10.0))
        .ml(px(if is_card { 0.0 } else { -4.0 }))
        .rounded_full()
        .border_1()
        .border_color(edge)
        .bg(palette.fg(fill))
        .text_size(px(sizes::S12_5))
        .line_height(gpui::relative(1.5))
        .on_hover(hover.listen())
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .pl(px(6.0))
                .children(kinds)
                .children(more),
        )
        .child(worked)
        .child(steps)
        .children(failed)
        .child(
            div()
                .flex_none()
                .text_color(if hovered {
                    palette.high()
                } else {
                    palette.dim()
                })
                .child(icon(Icon::ChevronDown, 13.0).turned(turned)),
        )
        .on_click(move |_, _, cx| {
            kept.reveal(key.clone());
            cx.notify(view);
        });
    titled(chip, turn.summary.clone()).into_any_element()
}

/// What was folded away.
fn panel(
    turn: &Turn,
    transcript: &Transcript,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    const IN: f32 = 16.0;
    const COMES: Duration = Duration::from_millis(200);
    let is_card = ink.reads.style == Style::Focused;
    let [above, below, beside] = if is_card {
        [10.0, 6.0, 12.0]
    } else {
        [8.0, 4.0, 1.0]
    };
    let inside = ink.narrower(beside + 1.0 + IN).measured(Measure::SLIM);
    let work: Vec<_> = turn
        .work
        .iter()
        .map(|part| {
            let id = SharedString::from(format!("work {}", part.message.id));
            let flows = window.with_id(id, |window| slim(part, transcript, &inside, window, cx));
            whole(flows, 2.0, ink.palette.scale)
        })
        .collect();
    div()
        .relative()
        .mt(px(above))
        .mb(px(below))
        .ml(px(beside))
        .py(px(2.0))
        .pl(px(IN))
        .border_l_1()
        .border_color(ink.line())
        .children(work)
        .with_animation(
            "comes",
            Animation::new(COMES).with_easing(curve(easing::ARRIVE)),
            |panel, time| panel.opacity(time).top(px(-4.0 * (1.0 - time))),
        )
        .into_any_element()
}
