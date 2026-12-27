//! The cards that the chat answers a command with (`staff-message-cards.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::{size as sizes, weight};
use fleetify_viewmodel::chat::notices::{Notice, Tone, UsageSection};
use gpui::{div, prelude::*, px, relative, rgb, App, Div, FontWeight, Hsla, SharedString, Window};
use gpui_base::motion::transition;
use serde_json::Value;

use crate::assets::Icon;
use crate::chat::ink::{Flow, Ink};
use crate::chat::message::error;
use crate::theme::hsla;
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::rich::Look;
use crate::ui::text::label;

const SEMIBOLD: FontWeight = FontWeight(weight::SEMIBOLD as f32);

/// The card of an answer. `None` for one that this app doesn't draw yet.
pub fn notice(
    kind: &str,
    data: &Value,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Option<Flow> {
    Some(match Notice::read(kind, data)? {
        Notice::Info {
            tone,
            title,
            message,
        } => info(tone, title, message, ink),
        Notice::Mode { mode, note } => switched(mode, note, ink),
        Notice::Context {
            used,
            percent,
            free,
        } => context(used, percent, free, ink, window, cx),
        Notice::Usage(sections) => usage(sections, ink),
    })
}

fn framed(ink: &Ink) -> Div {
    let color = ink.palette.theme.color;
    div()
        .w_full()
        .rounded(px(10.0))
        .border_1()
        .border_color(hsla(color.border.control))
        .bg(hsla(color.surface.card))
}

/// `--muted-foreground`
fn muted(ink: &Ink) -> Hsla {
    hsla(ink.palette.theme.color.text.muted)
}

fn info(tone: Tone, title: String, message: String, ink: &Ink) -> Flow {
    let color = match tone {
        Tone::Error => {
            return Flow::new(0.0, 0.0, error(&message, title.to_uppercase(), ink));
        }
        Tone::Warning => 0xea_b3_08,
        Tone::Info => 0x3b_82_f6,
    };
    let head = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .mb(px(4.0))
        .child(
            div()
                .text_color(rgb(color))
                .child(icon(Icon::TriangleAlert, 12.0)),
        )
        .child(
            div()
                .font_weight(SEMIBOLD)
                .text_color(ink.palette.high())
                .child(label(title)),
        );
    let message = ink
        .plain(message, muted(ink))
        .within(px(ink.width - 2.0 - 28.0));
    let card = framed(ink)
        .px(px(14.0))
        .py(px(10.0))
        .text_size(px(sizes::S12))
        .child(head)
        .child(message);
    Flow::new(0.0, 12.0, card)
}

fn switched(mode: String, note: Option<String>, ink: &Ink) -> Flow {
    const MARK: f32 = 15.0;
    const BESIDE: f32 = 8.0;
    let palette = ink.palette;
    let look = |color, weight| Look {
        color: Some(color),
        weight,
        ..Look::default()
    };
    let med = palette.med();
    let mut parts: Vec<(SharedString, Look)> = vec![
        ("Session mode switched to ".into(), look(med, None)),
        (mode.into(), look(palette.high(), Some(SEMIBOLD))),
        (" mode.".into(), look(med, None)),
    ];
    if let Some(note) = note {
        parts.push((format!(" {note}").into(), look(palette.low(), None)));
    }
    let says = ink.text(parts, false).within(px(ink.width - MARK - BESIDE));
    let line = div()
        .flex()
        .items_start()
        .gap(px(BESIDE))
        .text_size(px(sizes::S13))
        .line_height(relative(1.55))
        .child(
            div()
                .flex_none()
                .mt(px(2.0))
                .text_color(palette.low())
                .child(icon(Icon::Check, MARK).stroke(2.25)),
        )
        .child(says);
    Flow::new(0.0, 18.0, line)
}

fn context(
    used: String,
    percent: f64,
    free: Option<String>,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Flow {
    let fill = if percent > 90.0 {
        0xef_44_44
    } else if percent > 70.0 {
        0xea_b3_08
    } else {
        0x22_c5_5e
    };
    let muted = muted(ink);
    let head = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .mb(px(9.0))
        .child(
            div()
                .text_color(rgb(0x06_b6_d4))
                .child(icon(Icon::Gauge, 14.0)),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(sizes::S13))
                .font_weight(SEMIBOLD)
                .text_color(ink.palette.high())
                .child(label("Context window")),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(6.0))
                .text_size(px(sizes::S12))
                .text_color(muted)
                .font_family(ink.mono.clone())
                .child(label(used))
                .child(label(format!("{percent}%"))),
        );
    let slides = over(Duration::from_millis(300), easing::EASE);
    let share = transition(ink.id("share"), percent as f32 / 100.0, slides, window, cx);
    let bar = div()
        .h(px(5.0))
        .w_full()
        .rounded(px(3.0))
        .overflow_hidden()
        .bg(hsla(ink.palette.theme.color.surface.accent))
        .child(
            div()
                .h_full()
                .w(relative(share))
                .rounded(px(3.0))
                .bg(rgb(fill)),
        );
    let free = free.map(|free| {
        div()
            .mt(px(8.0))
            .text_size(px(sizes::S11))
            .text_color(muted)
            .child(label(format!("{free} tokens free for the next turn.")))
    });
    let card = framed(ink)
        .px(px(14.0))
        .py(px(12.0))
        .child(head)
        .child(bar)
        .children(free);
    Flow::new(0.0, 12.0, card)
}

fn usage(sections: Vec<UsageSection>, ink: &Ink) -> Flow {
    let muted = muted(ink);
    let count: usize = sections.iter().map(|section| section.rows.len()).sum();
    let head = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .mb(px(10.0))
        .child(
            div()
                .text_color(rgb(0x06_b6_d4))
                .child(icon(Icon::ChartColumn, 14.0)),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(sizes::S13))
                .font_weight(SEMIBOLD)
                .text_color(ink.palette.high())
                .child(label("Usage")),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(sizes::S11))
                .text_color(muted)
                .child(label(count.to_string())),
        );
    let line = hsla(ink.palette.theme.color.border.control);
    let sections = sections
        .into_iter()
        .enumerate()
        .map(|(nth, UsageSection { title, rows })| {
            let last = rows.len() - 1;
            let rows = rows.into_iter().enumerate().map(|(nth, (name, value))| {
                div()
                    .py(px(6.0))
                    .when(nth < last, |row| row.border_b_1().border_color(line))
                    .child(
                        div()
                            .text_size(px(sizes::S12))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ink.palette.high())
                            .child(label(name)),
                    )
                    .child(
                        div()
                            .flex()
                            .text_size(px(sizes::S11))
                            .text_color(muted)
                            .child(label(value).cut()),
                    )
            });
            div()
                .when(nth == 0, |section| section.mb(px(10.0)))
                .child(
                    div()
                        .mb(px(4.0))
                        .text_size(px(sizes::S10))
                        .font_weight(SEMIBOLD)
                        .text_color(muted)
                        // 0.4 px at this size.
                        .child(label(title).spacing(0.04)),
                )
                .children(rows)
        });
    let card = framed(ink)
        .px(px(16.0))
        .py(px(14.0))
        .child(head)
        .children(sections);
    Flow::new(0.0, 12.0, card)
}
