//! What a tool was given and what it answered (`message/tool-detail.tsx`,
//! `tool-views.tsx`).

use std::ops::Range;

use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::steps::{self, short_path, shorten_paths, without_wrapper};
use gpui::{
    div, img, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba, AnyElement,
    App, FontWeight, SharedString, Window,
};
use serde_json::{Map, Value};

use crate::chat::code::{coloured, language_of, lines_of};
use crate::chat::ink::{Ink, Pictured};
use crate::chat::markdown::wide;
use crate::chat::steps::Call;
use crate::state::not_here_yet;
use crate::ui::rich::{Look, Wrap};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// What the parts of a card leave free on both sides.
const BESIDE: f32 = 24.0;

/// What the card of a call says.
pub fn detail(call: &Call<'_>, ink: &Ink, window: &mut Window, cx: &mut App) -> AnyElement {
    let input = call.input;
    let given = |key: &str| input.get(key).map(steps::text_of);
    let output = call.result.map_or("", |(output, _)| output);
    let failed = call.result.is_some_and(|(_, failed)| failed);
    if let ("Bash", Some(command)) = (call.tool, given("command")) {
        let live = input["_output"].as_str().unwrap_or_default().trim();
        let output = match output.trim() {
            "" => live,
            output => output,
        };
        let command = shorten_paths(without_wrapper(&command));
        return terminal(
            call.id,
            command,
            shorten_paths(output),
            failed,
            ink,
            window,
            cx,
        );
    }
    if let ("Edit" | "Write" | "MultiEdit", Some(path)) = (call.tool, given("file_path")) {
        let old = given("old_string").unwrap_or_default();
        let new = given("new_string")
            .or_else(|| given("content"))
            .unwrap_or_default();
        return change(&path, &old, &new, ink, window, cx);
    }
    // An answer comes whole, but after its call.
    let key = (call.id, output.len());
    let picture = ink
        .kept
        .picture_of(key, || picture_of(output).map(Into::into));
    let output = match picture {
        Pictured::Not => shorten_paths(output.trim()),
        Pictured::Unreadable | Pictured::As(_) => String::new(),
    };
    let head = |content: AnyElement| div().w_full().px(px(12.0)).py(px(10.0)).child(content);
    if let Some(path) = given("file_path") {
        let whole = div()
            .w_full()
            .child(head(file_name(&path, ink).into_any_element()));
        if let Pictured::As(picture) = picture {
            return whole
                .child(
                    div()
                        .border_t_1()
                        .border_color(ink.card_line())
                        .px(px(12.0))
                        .py(px(8.0))
                        .child(img(picture).max_w_full().max_h(px(320.0)).rounded(px(6.0))),
                )
                .into_any_element();
        }
        if output.is_empty() {
            return whole.into_any_element();
        }
        let below = match call.tool {
            "Read" | "View" | "NotebookRead" => read(&output, &path, ink, window, cx),
            _ => answer(&output, ink, window, cx),
        };
        return whole.child(below).into_any_element();
    }
    let head = if let Some(pattern) = given("pattern") {
        let look = |color| Look {
            color: Some(color),
            ..Look::default()
        };
        let mut parts = vec![(pattern.into(), look(rgba(0xfb_92_3c_cc).into()))];
        if let Some(path) = input.get("path").filter(|path| !path.is_null()) {
            let path = shorten_paths(&steps::text_of(path));
            parts.push((format!(" in {path}").into(), look(ink.palette.dim())));
        }
        head(
            div()
                .font_family(ink.mono.clone())
                .text_size(px(sizes::S11_5))
                .child(ink.text(parts, true).within(px(ink.width - BESIDE)))
                .into_any_element(),
        )
    } else if let Some(task) = given("description").or_else(|| given("prompt")) {
        let task: String = task.chars().take(240).collect();
        head(
            div()
                .text_size(px(sizes::S12))
                .line_height(relative(1.5))
                .child(
                    ink.plain(task, ink.palette.med())
                        .within(px(ink.width - BESIDE)),
                )
                .into_any_element(),
        )
    } else {
        let left = worth_showing(input);
        if left.is_empty() {
            let look = Look {
                color: Some(ink.palette.dim()),
                italic: true,
                ..Look::default()
            };
            let none = ink.text(vec![("no further details".into(), look)], true);
            head(
                div()
                    .text_size(px(sizes::S11_5))
                    .child(none)
                    .into_any_element(),
            )
        } else {
            let json = serde_json::to_string_pretty(&left).unwrap_or_default();
            let text = ink.plain(json, ink.palette.dim()).wrap(Wrap::Never);
            let text = div()
                .font_family(ink.mono.clone())
                .text_size(px(sizes::S11))
                .child(wide(ink, text));
            head(ink.scrolled(140.0, text, window, cx))
        }
    };
    let below = (!output.is_empty()).then(|| answer(&output, ink, window, cx));
    div()
        .w_full()
        .child(head)
        .children(below)
        .into_any_element()
}

/// The input without what says nothing.
fn worth_showing(input: &Value) -> Map<String, Value> {
    let says_something = |value: &Value| match value {
        Value::Null => false,
        Value::String(text) => !text.trim().is_empty(),
        Value::Object(fields) => !(fields.len() == 1 && fields.contains_key("type")),
        _ => true,
    };
    let fields = input.as_object().into_iter().flatten();
    fields
        .filter(|(key, value)| !matches!(key.as_str(), "_kind" | "_title") && says_something(value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The image that a tool answered with, as a `data:` URL.
fn picture_of(output: &str) -> Option<String> {
    if !output.starts_with('{') || output.len() < 64 {
        return None;
    }
    let answer: Value = serde_json::from_str(output).ok()?;
    let source = &answer["source"];
    if answer["type"] != "image" || source["type"] != "base64" {
        return None;
    }
    let (kind, data) = (source["media_type"].as_str()?, source["data"].as_str()?);
    Some(format!("data:{kind};base64,{data}"))
}

/// What a tool answered, as it is.
fn answer(output: &str, ink: &Ink, window: &mut Window, cx: &mut App) -> AnyElement {
    let output: String = output.chars().take(4000).collect();
    let text = div()
        .w_full()
        .px(px(12.0))
        .py(px(8.0))
        .font_family(ink.mono.clone())
        .text_size(px(sizes::S11_5))
        .line_height(relative(1.5))
        .child(
            ink.plain(output, ink.palette.med())
                .within(px(ink.width - BESIDE)),
        );
    div()
        .w_full()
        .border_t_1()
        .border_color(ink.card_line())
        .child(ink.scrolled(280.0, text, window, cx))
        .into_any_element()
}

/// A file's folder and name, to open it by.
fn file_name(path: &str, ink: &Ink) -> impl IntoElement {
    let (folder, name) = short_path(path);
    let state = ink.state.clone();
    let row = Ink::held(div().id(ink.id("file")))
        .flex()
        .min_w_0()
        .cursor_pointer()
        .font_family(ink.mono.clone())
        .text_size(px(sizes::S12))
        .hover(gpui::Styled::underline)
        .child(
            div()
                .flex_none()
                .text_color(ink.palette.dim())
                .child(label(folder)),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .text_color(ink.palette.high())
                .font_weight(FontWeight::MEDIUM)
                .child(label(name).cut()),
        )
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            not_here_yet(&state, "The editor", window, cx);
        });
    titled(row, format!("Open {path} in the editor"))
}

/// A command and what it wrote.
fn terminal(
    id: &str,
    command: String,
    output: String,
    failed: bool,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    /// More lines than this and a few are cut.
    const SHOWN: usize = 12;
    let palette = ink.palette;
    let copied = if output.is_empty() {
        format!("$ {command}")
    } else {
        format!("$ {command}\n\n{output}")
    };
    let sign = Look {
        color: Some(palette.dim()),
        ..Look::default()
    };
    let mut parts = vec![("$".into(), sign.clone()), ("\u{a0}".into(), sign)];
    parts.extend(coloured(&command.into(), "shell", ink));
    let copy = ink.copy_button(copied, window, cx);
    let group = SharedString::from(format!("terminal {:?}", ink.key()));
    let command = div()
        .pl(px(12.0))
        .pr(px(40.0))
        .py(px(10.0))
        .text_size(px(sizes::S12))
        .line_height(relative(1.6))
        .child(ink.text(parts, true).within(px(ink.width - 12.0 - 40.0)));
    let lines = output.split('\n').count();
    let key = SharedString::from(format!("output {id}"));
    let is_long = lines > SHOWN + 3;
    let all = ink.kept.is_open(&key);
    let below = div()
        .relative()
        .w_full()
        .border_t_1()
        .border_color(ink.card_line());
    let below = if output.is_empty() {
        let none = if failed {
            "Failed with no output"
        } else {
            "No output"
        };
        below
            .px(px(12.0))
            .pt(px(7.0))
            .pb(px(8.0))
            .font_family(crate::assets::FAMILY)
            .text_size(px(sizes::S11_5))
            .text_color(palette.dim())
            .child(label(none))
    } else {
        let is_cut = is_long && !all;
        let shown = if is_cut {
            let lines: Vec<_> = output.split('\n').take(SHOWN).collect();
            lines.join("\n")
        } else {
            output
        };
        let text = div()
            .relative()
            .w_full()
            .px(px(12.0))
            .pt(px(9.0))
            .pb(px(10.0))
            .text_size(px(sizes::S11_5))
            .line_height(relative(1.6))
            .child(
                ink.plain(shown, palette.low())
                    .within(px(ink.width - BESIDE)),
            )
            .children(is_cut.then(|| {
                // The last part fades into the card.
                let card = ink.card();
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(relative(0.4))
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(card.opacity(0.0), 0.0),
                        linear_color_stop(card, 1.0),
                    ))
            }));
        let text = ink.scrolled(420.0, text, window, cx);
        let more = is_long.then(|| {
            let (kept, view) = (ink.kept.clone(), window.current_view());
            let says = if all {
                "Show less".to_owned()
            } else {
                format!("Show all {lines} lines")
            };
            Ink::held(div().id(ink.id("more")))
                .flex()
                .mt(px(-4.0))
                .mx(px(12.0))
                .mb(px(9.0))
                .cursor_pointer()
                .font_family(crate::assets::FAMILY)
                .text_size(px(sizes::S11_5))
                .text_color(palette.dim())
                .hover(|style| style.text_color(palette.high()))
                .child(label(says))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    kept.turn(key.clone());
                    cx.notify(view);
                })
        });
        below.child(text).children(more)
    };
    div()
        .relative()
        .group(group.clone())
        .w_full()
        .font_family(ink.mono.clone())
        .child(command)
        .child(below)
        .child(
            div()
                .absolute()
                .top(px(6.0))
                .right(px(6.0))
                .opacity(0.0)
                .group_hover(group, |style| style.opacity(1.0))
                .child(copy),
        )
        .into_any_element()
}

/// What a file's change took out and wrote.
fn change(
    path: &str,
    old: &str,
    new: &str,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    const SHOWN: usize = 60;
    let palette = ink.palette;
    let lines = |text: &str| -> Vec<String> {
        if text.is_empty() {
            Vec::new()
        } else {
            text.split('\n').map(str::to_owned).collect()
        }
    };
    let (removed, added) = (lines(old), lines(new));
    let mut copied: Vec<_> = removed.iter().map(|line| format!("- {line}")).collect();
    copied.extend(added.iter().map(|line| format!("+ {line}")));
    let name = path.rsplit('/').next().filter(|name| !name.is_empty());
    let (folder, _) = short_path(path);
    let count = |sign: &str, lines: usize, color: u32| {
        let text = label(format!("{sign}{lines}"));
        (lines > 0).then(|| div().text_color(rgb(color)).child(text))
    };
    let state = ink.state.clone();
    let file = Ink::held(div().id(ink.id("changed")))
        .flex()
        .flex_1()
        .min_w_0()
        .cursor_pointer()
        .hover(gpui::Styled::underline)
        .child(
            div()
                .flex_none()
                .text_color(palette.high())
                .font_weight(FontWeight::MEDIUM)
                .child(label(name.unwrap_or(path).to_owned())),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .ml(px(10.0))
                .child(label(folder).cut()),
        )
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            not_here_yet(&state, "The editor", window, cx);
        });
    let head = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(12.0))
        .pt(px(8.0))
        .pb(px(4.0))
        .text_size(px(sizes::S11))
        .text_color(palette.dim())
        .child(titled(file, format!("Open {path} in the editor")))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.0))
                .children(count("+", added.len(), 0x40_b4_78))
                .children(count("−", removed.len(), 0xf8_71_71))
                .child(ink.copy_button(copied.join("\n"), window, cx)),
        );
    let total = removed.len() + added.len();
    let code = ink.width - 36.0 - 14.0 - 8.0;
    let language = language_of(path);
    let sides = [
        (&removed, "-", 0xf8_71_71_u32, 0.14, 0),
        (&added, "+", 0x4a_de_80, 0.13, removed.len()),
    ];
    let mut rows = div().w_full();
    if total == 0 {
        rows = rows.child(
            div()
                .px(px(16.0))
                .py(px(14.0))
                .text_size(px(sizes::S11_5))
                .text_color(palette.dim())
                .child(label("No textual diff captured for this edit.")),
        );
    }
    for (lines, sign, color, wash, before) in sides {
        let shown = lines.len().min(SHOWN.saturating_sub(before));
        let wash = gpui::Hsla::from(rgb(color)).opacity(wash);
        let coloured = lines_of(&lines.join("\n"), language, ink);
        for (nth, parts) in coloured.into_iter().take(shown).enumerate() {
            let number = (before + nth + 1).to_string();
            rows = rows.child(
                div()
                    .flex()
                    .w_full()
                    // The card doesn't cut its corners.
                    .when(before + nth + 1 == total, |row| row.rounded_b(px(9.0)))
                    .bg(wash)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .justify_end()
                            .w(px(36.0))
                            .pr(px(8.0))
                            .text_size(px(sizes::S11))
                            .text_color(palette.ghost())
                            .opacity(0.55)
                            .child(label(number)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(14.0))
                            .text_color(rgb(color))
                            .opacity(0.9)
                            .child(label(sign)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pr(px(8.0))
                            .child(ink.text(parts, true).wrap(Wrap::Letters).within(px(code))),
                    ),
            );
        }
    }
    if total > SHOWN {
        let more = total - SHOWN;
        let plural = if more == 1 { "" } else { "s" };
        rows = rows.child(
            div()
                .pl(px(50.0))
                .pr(px(8.0))
                .py(px(4.0))
                .text_size(px(sizes::S10_5))
                .text_color(palette.dim())
                .child(label(format!("… {more} more line{plural} hidden"))),
        );
    }
    div()
        .w_full()
        .font_family(ink.mono.clone())
        .text_size(px(sizes::S12))
        .line_height(relative(1.6))
        .child(head)
        .child(ink.scrolled(360.0, rows, window, cx))
        .into_any_element()
}

/// The number that a tool put before a line, and the line.
fn numbered(line: &str) -> Option<(&str, Range<usize>)> {
    let start = line.len() - line.trim_start().len();
    let digits = line[start..].bytes().take_while(u8::is_ascii_digit).count();
    let rest = &line[start + digits..];
    let sign = rest.chars().next().filter(|c| matches!(c, '→' | '\t'))?;
    (digits > 0).then(|| {
        let from = start + digits + sign.len_utf8();
        (&line[start..start + digits], from..line.len())
    })
}

/// What an agent read of a file.
fn read(output: &str, path: &str, ink: &Ink, window: &mut Window, cx: &mut App) -> AnyElement {
    let palette = ink.palette;
    let lines: Vec<_> = output.trim_end_matches('\n').split('\n').collect();
    let count = lines.iter().filter(|line| numbered(line).is_some()).count();
    // More than one, and more than half of them.
    let has_numbers = count > 1 && count * 2 > lines.len();
    let code: Vec<_> = lines
        .iter()
        .map(|line| match numbered(line) {
            Some((_, code)) if has_numbers => &line[code],
            _ => line,
        })
        .collect();
    let numbers = has_numbers.then(|| {
        let numbers = lines
            .iter()
            .map(|line| numbered(line).map_or("", |(number, _)| number));
        div()
            .flex()
            .flex_none()
            .flex_col()
            .items_end()
            .w(px(46.0))
            .pr(px(14.0))
            .text_color(palette.ghost())
            .children(numbers.map(|number| label(number.to_owned())))
    });
    let text = ink
        .text(
            coloured(&code.join("\n").into(), language_of(path), ink),
            true,
        )
        .wrap(Wrap::Never);
    let text = div().flex().py(px(6.0)).children(numbers).child(
        div()
            .flex_1()
            .min_w_0()
            .pl(px(if has_numbers { 0.0 } else { 12.0 }))
            .pr(px(12.0))
            .child(wide(ink, text)),
    );
    div()
        .w_full()
        .border_t_1()
        .border_color(ink.card_line())
        .font_family(ink.mono.clone())
        .text_size(px(sizes::S11_5))
        .line_height(relative(1.6))
        .child(ink.scrolled(320.0, text, window, cx))
        .into_any_element()
}
