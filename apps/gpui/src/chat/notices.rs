//! The cards that the chat answers a command with (`staff-message-cards.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::{size as sizes, weight};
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
    match kind {
        "info" => Some(info(data, ink)),
        "mode_notice" => Some(mode(data, ink)),
        "context" => Some(context(data, ink, window, cx)),
        "usage" => Some(usage(data, ink)),
        _ => None,
    }
}

fn text(data: &Value, key: &str) -> String {
    data[key].as_str().unwrap_or_default().to_owned()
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

fn info(data: &Value, ink: &Ink) -> Flow {
    let (title, message) = (text(data, "title"), text(data, "message"));
    let color = match data["tone"].as_str() {
        Some("error") => {
            return Flow::new(0.0, 0.0, error(&message, title.to_uppercase(), ink));
        }
        Some("warn") => 0xea_b3_08,
        _ => 0x3b_82_f6,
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

fn mode(data: &Value, ink: &Ink) -> Flow {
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
        (
            text(data, "mode").into(),
            look(palette.high(), Some(SEMIBOLD)),
        ),
        (" mode.".into(), look(med, None)),
    ];
    let note = text(data, "note");
    if !note.trim().is_empty() {
        parts.push((
            format!(" {}", note.trim_start()).into(),
            look(palette.low(), None),
        ));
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

/// A count of tokens as the card writes it.
fn thousands(count: f64) -> String {
    if count >= 10_000.0 {
        format!("{:.0}k", count / 1000.0)
    } else if count >= 1000.0 {
        format!("{:.1}k", count / 1000.0)
    } else {
        count.to_string()
    }
}

fn context(data: &Value, ink: &Ink, window: &mut Window, cx: &mut App) -> Flow {
    let count = |key: &str| data[key].as_f64().unwrap_or_default();
    let (used, most) = (count("used_tokens"), count("max_tokens"));
    let percent = count("percent").round().clamp(0.0, 100.0);
    let fill = if percent > 90.0 {
        0xef_44_44
    } else if percent > 70.0 {
        0xea_b3_08
    } else {
        0x22_c5_5e
    };
    let muted = muted(ink);
    let of = if most > 0.0 {
        format!("{} / {}", thousands(used), thousands(most))
    } else {
        thousands(used)
    };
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
                .child(label(of))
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
    let free = (most > 0.0).then(|| {
        let free = thousands((most - used).max(0.0));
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

/// A number with its thousands apart, or a dash for one that isn't known.
fn grouped(value: &Value) -> String {
    let Some(count) = value.as_i64() else {
        return "—".to_owned();
    };
    let digits = count.unsigned_abs().to_string();
    let mut all = String::new();
    for (nth, digit) in digits.chars().enumerate() {
        if nth > 0 && (digits.len() - nth).is_multiple_of(3) {
            all.push(',');
        }
        all.push(digit);
    }
    all
}

fn usage(data: &Value, ink: &Ink) -> Flow {
    let cost = |key: &str| {
        data[key]
            .as_f64()
            .map_or_else(|| "—".to_owned(), |cost| format!("${cost:.4}"))
    };
    let mut session = vec![
        ("Cost", cost("session_cost_usd")),
        ("Input tokens", grouped(&data["session_input_tokens"])),
        ("Output tokens", grouped(&data["session_output_tokens"])),
    ];
    if let Some(model) = data["model"].as_str().filter(|model| !model.is_empty()) {
        session.push(("Model", model.to_owned()));
    }
    let account = vec![
        ("Cost", cost("account_cost_usd")),
        ("Messages", grouped(&data["account_messages"])),
        ("Sessions", grouped(&data["account_sessions"])),
    ];
    let sections = [("THIS SESSION", session), ("ACCOUNT TOTAL", account)];
    let muted = muted(ink);
    let count: usize = sections.iter().map(|(_, rows)| rows.len()).sum();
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
        .map(|(nth, (title, rows))| {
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
