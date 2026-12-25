//! What the set-up says, and what the user answered.

use std::time::Duration;

use fleetify_content::links::ImagePolicy;
use fleetify_content::markdown::{Content, Kind};
use fleetify_tokens::CubicBezier;
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, App, Div, ElementId,
    FontWeight, SharedString,
};

use super::kit::ROOM;
use crate::assets::mono;
use crate::theme::{curve, hsla, Palette};
use crate::ui::rich::{rich, Look};
use crate::ui::text::written;

const SIZE: f32 = 13.0;
const LEADING: f32 = 1.55;
const SPACING: f32 = -0.004;

/// Has a message come in (`.msg-in`).
pub fn coming(nth: usize, message: Div) -> impl IntoElement {
    const COMES: Duration = Duration::from_millis(140);
    const CURVE: CubicBezier = CubicBezier {
        x1: 0.22,
        y1: 1.0,
        x2: 0.36,
        y2: 1.0,
    };
    const FROM: f32 = 5.0;
    let comes = Animation::new(COMES).with_easing(curve(CURVE));
    let id = ElementId::from(("message", nth));
    let message = message.relative().flex_none().w_full().mb(px(20.0));
    message.with_animation(id, comes, |message, time| {
        message.opacity(time).top(px(FROM * (1.0 - time)))
    })
}

/// What the user answered.
pub fn answered(says: &str, palette: Palette) -> Div {
    const MOST: f32 = 0.75;
    const BESIDE: f32 = 13.0;
    let says = div()
        .max_w(relative(MOST))
        .py(px(9.0))
        .px(px(BESIDE))
        .rounded(px(14.0))
        .rounded_br(px(6.0))
        .bg(hsla(palette.theme.color.surface.secondary))
        .text_size(px(SIZE))
        .line_height(relative(LEADING))
        .text_color(palette.high())
        .child(
            written(says)
                .spacing(SPACING)
                .in_room_of(ROOM * MOST - 2.0 * BESIDE),
        );
    div().flex().justify_end().child(says)
}

/// What the set-up says, as far as it is written, with the caret while it is.
pub fn said(text: &str, is_writing: bool, palette: Palette, cx: &App) -> Div {
    let caret = is_writing.then(|| {
        // It is on a line of its own.
        div()
            .flex()
            .items_center()
            .h(px(SIZE * LEADING))
            .pl(px(2.0))
            .child(caret(palette))
    });
    div()
        .text_size(px(SIZE))
        .line_height(relative(LEADING))
        .text_color(hsla(palette.theme.color.text.primary))
        .children(paragraphs(text, ROOM, cx))
        .children(caret)
}

/// Where the next letter goes: `fleet-caret-blink 1s steps(2, end)`.
fn caret(palette: Palette) -> impl IntoElement {
    const SHOWN: f32 = 0.65;
    let blinks = Animation::new(Duration::from_secs(1))
        .repeat()
        .with_max_fps(10.0);
    div()
        .w(px(6.0))
        .h(px(SIZE))
        .rounded(px(1.0))
        .bg(hsla(palette.theme.color.text.page))
        .with_animation("caret", blinks, |caret, time| {
            caret.opacity(if time < 0.5 { SHOWN } else { SHOWN / 2.0 })
        })
}

/// The paragraphs of a text and the items of its lists: a browser sets them
/// without room between, and without marks, where the page says nothing else.
pub fn paragraphs(text: &str, room: f32, cx: &App) -> Vec<AnyElement> {
    let content = Content::parse(text, ImagePolicy::default());
    let mut lines = Vec::new();
    let blocks: Vec<_> = content.blocks().map(|(at, _)| at).collect();
    for at in blocks {
        collect(&content, at, &mut lines, cx);
    }
    let lines = lines.into_iter().filter(|parts| !parts.is_empty());
    lines
        .map(|parts| {
            // A line may be a pixel over its room, which a browser doesn't let it.
            let line = rich(parts).spacing(SPACING).within(px(room - 1.0));
            div().child(line).into_any_element()
        })
        .collect()
}

type Parts = Vec<(SharedString, Look)>;

fn collect(content: &Content, at: usize, lines: &mut Vec<Parts>, cx: &App) {
    if is_inline(&content.nodes[at].kind) {
        if lines.is_empty() {
            lines.push(Parts::new());
        }
        if let Some(line) = lines.last_mut() {
            inline(content, at, &Look::default(), line, cx);
        }
        return;
    }
    lines.push(Parts::new());
    let children: Vec<_> = content.children(at).map(|(at, _)| at).collect();
    for child in children {
        collect(content, child, lines, cx);
    }
}

fn is_inline(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Text(_) | Kind::Strong | Kind::Emphasis | Kind::Code(_) | Kind::Link { .. }
    )
}

fn inline(content: &Content, at: usize, look: &Look, line: &mut Parts, cx: &App) {
    let mut look = look.clone();
    match &content.nodes[at].kind {
        Kind::Text(text) => return line.push((text.clone().into(), look)),
        Kind::Code(text) => {
            look.family = Some(mono(cx));
            return line.push((text.clone().into(), look));
        }
        Kind::Strong => look.weight = Some(FontWeight::BOLD),
        Kind::Emphasis => look.italic = true,
        _ => {}
    }
    for (child, _) in content.children(at) {
        inline(content, child, &look, line, cx);
    }
}
