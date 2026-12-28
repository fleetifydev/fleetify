//! The cards that the chat answers a command with (`staff-message-cards.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::{size as sizes, weight};
use fleetify_viewmodel::chat::notices::{
    ListCard, ListOf, ListRow, ListSection, MemoryText, Notice, Tone, UsageSection,
};
use gpui::{
    div, prelude::*, px, relative, rgb, AnyElement, App, Div, FontWeight, Hsla, SharedString,
    Stateful, Window,
};
use gpui_base::motion::transition;
use serde_json::Value;

use crate::assets::Icon;
use crate::chat::ink::{Flow, Ink};
use crate::chat::markdown::wide;
use crate::chat::message::error;
use crate::theme::hsla;
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::rich::{Look, Wrap};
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
        Notice::List(found) => list(found, ink),
        Notice::Diff { files, text } => diff(files, text, ink, window, cx),
        Notice::Memory(files) => memory(files, ink, window, cx),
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
    let count: usize = sections.iter().map(|section| section.rows.len()).sum();
    let sections = sections.into_iter().map(|section| {
        let row = |(name, value): (&str, String)| ListRow {
            name: name.to_owned(),
            badge: None,
            about: Some(value),
            is_off: false,
        };
        ListSection {
            title: section.title.to_owned(),
            rows: section.rows.into_iter().map(row).collect(),
            empty: String::new(),
        }
    });
    let head = head(
        Icon::ChartColumn,
        0x06_b6_d4,
        "Usage",
        count.to_string(),
        ink,
    );
    listed(head, sections.collect(), None, ink)
}

fn list(list: ListCard, ink: &Ink) -> Flow {
    let ListCard {
        of,
        title,
        count,
        sections,
        foot,
    } = list;
    let (sign, color) = match of {
        ListOf::Skills => (Icon::Lightbulb, 0xa7_8b_fa),
        ListOf::Hooks => (Icon::Webhook, 0x00f9_7316),
        ListOf::Commands => (Icon::Command, 0x22_c5_5e),
        ListOf::Servers => (Icon::Plug, 0x06_b6_d4),
    };
    let foot = foot.map(|foot| {
        let plain = |text: &str| (text.to_owned().into(), Look::default());
        let dot = |color| {
            let look = Look {
                color: Some(rgb(color).into()),
                ..Look::default()
            };
            ("●".into(), look)
        };
        let mut parts: Vec<(SharedString, Look)> = vec![plain(&foot)];
        if of == ListOf::Servers {
            parts.extend([
                plain(" "),
                dot(0x22_c5_5e),
                plain(" connected "),
                dot(0xea_b3_08),
                plain(" needs auth "),
                dot(0xef_44_44),
                plain(" failed"),
            ]);
        }
        let text = ink.text(parts, false).within(px(ink.width - 2.0 - 32.0));
        div()
            .mt(px(10.0))
            .pt(px(8.0))
            .border_t_1()
            .border_color(line(ink))
            .text_size(px(sizes::S11))
            .text_color(muted(ink))
            .child(text)
    });
    let head = head(sign, color, title, count.to_string(), ink);
    listed(head, sections, foot, ink)
}

/// The border of a card, and what parts it.
fn line(ink: &Ink) -> Hsla {
    hsla(ink.palette.theme.color.border.control)
}

/// What stands above a card: its icon and title, and `end` at the other side.
fn head(sign: Icon, color: u32, title: impl Into<SharedString>, end: String, ink: &Ink) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .flex_none()
                .text_color(rgb(color))
                .child(icon(sign, 14.0)),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .text_size(px(sizes::S13))
                .font_weight(SEMIBOLD)
                .text_color(ink.palette.high())
                .child(label(title.into()).cut()),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(sizes::S11))
                .text_color(muted(ink))
                .child(label(end)),
        )
}

fn listed(head: Div, sections: Vec<ListSection>, foot: Option<Div>, ink: &Ink) -> Flow {
    let last = sections.len().saturating_sub(1);
    let sections = sections.into_iter().enumerate().map(|(nth, section)| {
        let ListSection { title, rows, empty } = section;
        let is_empty = rows.is_empty();
        let end = rows.len().saturating_sub(1);
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(nth, row)| listed_row(row, nth < end, ink));
        div()
            .when(nth < last, |section| section.mb(px(10.0)))
            .child(
                div()
                    .mb(px(4.0))
                    .text_size(px(sizes::S10))
                    .font_weight(SEMIBOLD)
                    .text_color(muted(ink))
                    // 0.4 px at this size.
                    .child(label(title).spacing(0.04)),
            )
            .children(rows)
            .when(is_empty, |section| {
                section.child(
                    div()
                        .py(px(4.0))
                        .text_size(px(sizes::S12))
                        .italic()
                        .text_color(muted(ink))
                        .child(label(empty)),
                )
            })
    });
    let card = framed(ink)
        .px(px(16.0))
        .py(px(14.0))
        .child(head.mb(px(10.0)))
        .children(sections)
        .children(foot);
    Flow::new(0.0, 12.0, card)
}

fn listed_row(row: ListRow, has_line: bool, ink: &Ink) -> Div {
    let ListRow {
        name,
        badge,
        about,
        is_off,
    } = row;
    let badge = badge.map(|badge| {
        div()
            .flex_none()
            .text_size(px(sizes::S10))
            .text_color(muted(ink))
            .child(label(badge))
    });
    let about = about.map(|about| {
        div()
            .flex()
            .text_size(px(sizes::S11))
            .text_color(muted(ink))
            .child(label(about).cut())
    });
    div()
        .py(px(6.0))
        .when(has_line, |row| row.border_b_1().border_color(line(ink)))
        .when(is_off, |row| row.opacity(0.5))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .text_size(px(sizes::S12))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ink.palette.high())
                        .child(label(name).cut()),
                )
                .children(badge),
        )
        .children(about)
}

/// A card whose head stands over a text that scrolls.
fn with_text(head: Div, text: AnyElement, ink: &Ink) -> Div {
    framed(ink)
        .overflow_hidden()
        .child(
            head.px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(line(ink)),
        )
        .child(
            div()
                .font_family(ink.mono.clone())
                .text_size(px(sizes::S11_5))
                .line_height(relative(1.5))
                .text_color(ink.palette.high())
                .child(text),
        )
}

fn diff(files: String, text: String, ink: &Ink, window: &mut Window, cx: &mut App) -> Flow {
    let head = head(Icon::FilePen, 0x06_b6_d4, "Working-tree diff", files, ink);
    let text = ink
        .text(vec![(text.into(), Look::default())], true)
        .wrap(Wrap::Never);
    let room = |text: Stateful<Div>| text.px(px(14.0)).py(px(10.0));
    let text = wide(ink, text, room, window, cx);
    let text = ink.scrolled(360.0, text, window, cx);
    Flow::new(0.0, 12.0, with_text(head, text, ink))
}

fn memory(files: Vec<MemoryText>, ink: &Ink, window: &mut Window, cx: &mut App) -> Flow {
    let files = files.into_iter().map(|file| {
        let MemoryText { path, scope, text } = file;
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(0xa7_8b_fa))
                    .child(icon(Icon::FileText, 14.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .font_family(ink.mono.clone())
                    .text_size(px(sizes::S12))
                    .text_color(ink.palette.high())
                    .child(label(path).cut()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(sizes::S10))
                    .font_weight(SEMIBOLD)
                    .text_color(muted(ink))
                    .child(label(scope).spacing(0.04)),
            );
        let text = ink
            .text(vec![(text.into(), Look::default())], true)
            .within(px(ink.width - 2.0 - 28.0));
        let text = div().px(px(14.0)).py(px(10.0)).child(text);
        let text = ink.scrolled(280.0, text, window, cx);
        with_text(head, text, ink)
    });
    let files: Vec<_> = files.collect();
    let cards = div().flex().flex_col().gap(px(10.0)).children(files);
    Flow::new(0.0, 12.0, cards)
}
