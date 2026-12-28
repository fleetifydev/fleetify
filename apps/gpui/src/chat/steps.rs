//! What an agent did, a line for each tool call (`message/tool-rows.tsx`).

use std::time::Duration;

use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::steps::{self, Line, Names};
use fleetify_viewmodel::tool_names::server_tool;
use gpui::{
    div, prelude::*, px, relative, rgb, AnyElement, App, Div, FontWeight, Hsla, SharedString,
    Window,
};
use gpui_base::motion::transition;
use serde_json::Value;

use crate::assets::Icon;
use crate::chat::details::detail;
use crate::chat::ink::{folded, whole, Flow, Folding, Ink, GLIDE};
use crate::state::not_here_yet;
use crate::ui::button::{is_ringed, own_focus, own_ring, pressable};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::{over, Hover};
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// How long a row takes to open.
const REVEAL: Folding = Folding {
    height: Duration::from_millis(220),
    along: GLIDE,
    fade: Some(Duration::from_millis(200)),
};
/// The space above and below a row.
const LINE: f32 = 1.0;
const ARRIVES: Duration = Duration::from_millis(320);
/// How much further down the smaller texts of a line start, to stand on the
/// line of the others.
const SMALLER: f32 = 1.0;

/// A tool call, with what came of it.
#[derive(Clone)]
pub struct Call<'a> {
    pub id: &'a str,
    pub tool: &'a str,
    pub kind: Option<&'a str>,
    pub input: &'a Value,
    /// `None` while it runs, or when nothing is known of it.
    pub result: Option<(&'a str, bool)>,
    pub running: bool,
}

impl Call<'_> {
    fn failed(&self) -> bool {
        self.result.is_some_and(|(_, failed)| failed)
    }

    fn verb(&self) -> &str {
        steps::kind(self.tool, self.kind)
    }

    fn icon(&self) -> Icon {
        Icon::of_step(steps::icon(self.tool, self.kind, self.input))
    }
}

/// How a row looks right now.
struct Row {
    /// What it is known by while it is open.
    key: SharedString,
    icon: AnyElement,
    summary: SharedString,
    /// Whether its tooltip says the summary.
    titled: bool,
    badge: Option<String>,
    failed: bool,
    running: bool,
    /// Whether there is something to open.
    opens: bool,
    open: bool,
    /// The agent whose run it opens.
    run: Option<String>,
}

/// Calls made in a row: one line, or one that opens onto several.
pub fn group(calls: &[Call<'_>], ink: &Ink, window: &mut Window, cx: &mut App) -> Option<Flow> {
    let first = match calls {
        [] => return None,
        [one] => return Some(call(one, ink, window, cx)),
        [first, ..] => first,
    };
    let failed = calls.iter().filter(|call| call.failed()).count();
    let is_one_kind = calls.iter().all(|call| call.verb() == first.verb());
    let shown = match first.verb() {
        _ if !is_one_kind => Icon::Layers,
        "Run" => Icon::SquareTerminal,
        _ => first.icon(),
    };
    let summary = SharedString::from(steps::summary(calls.iter().map(Call::verb)));
    let key = SharedString::from(format!("group {}", first.id));
    let row = Row {
        open: ink.reads.opens_steps() || ink.kept.is_open(&key),
        key,
        icon: icon(shown, 13.0).stroke(1.8).into_any_element(),
        summary: summary.clone(),
        titled: false,
        badge: (failed > 0).then(|| format!("{failed} failed")),
        failed: false,
        running: false,
        run: None,
        opens: true,
    };
    let text = |colors: RowColors| {
        let verb = label(summary.clone()).spacing(-0.005).cut();
        div().flex().min_w_0().text_color(colors.verb).child(verb)
    };
    Some(foldable(row, text, ink, window, cx, |ink, window, cx| {
        let inside = ink.narrower(7.0 + 1.0 + 15.0);
        let rows = calls
            .iter()
            .map(|one| call(one, &inside, window, cx))
            .collect();
        let list = div()
            .mt(px(2.0))
            .mb(px(6.0))
            .ml(px(7.0))
            .pl(px(15.0))
            .border_l_1()
            .border_color(ink.line());
        list.child(whole(rows, 0.0, ink.palette.scale))
            .into_any_element()
    }))
}

/// One call.
pub fn call(call: &Call<'_>, ink: &Ink, window: &mut Window, cx: &mut App) -> Flow {
    let (line, server) = {
        let state = ink.state.read(cx);
        let server = |slug: &str| state.server_name(&ink.session, slug);
        let agent = |id: &str| state.session(id).map(|session| session.title.clone());
        let names = Names {
            server: &server,
            agent: &agent,
        };
        (
            Line::of(call.tool, call.input, names),
            server_tool(call.tool).map(|tool| state.server_name(&ink.session, tool.slug)),
        )
    };
    let key = SharedString::from(format!("call {}", call.id));
    let row = Row {
        open: ink.reads.opens_steps() || ink.kept.is_open(&key),
        key,
        icon: if call.running {
            loader(13.0, ink.palette.med()).into_any_element()
        } else {
            icon(call.icon(), 13.0).stroke(1.8).into_any_element()
        },
        summary: line.summary().into(),
        titled: true,
        badge: call.failed().then(|| "Failed".to_owned()),
        failed: call.failed(),
        running: call.running,
        run: None,
        opens: true,
    };
    let mono = ink.mono.clone();
    let badge = server.map(|name| server_badge(name, ink));
    let text = move |colors: RowColors| words(line, badge, colors, mono);
    foldable(row, text, ink, window, cx, |ink, window, cx| {
        div()
            .mt(px(4.0))
            .mb(px(10.0))
            .ml(px(23.0))
            .rounded(px(10.0))
            .overflow_hidden()
            .border_1()
            .border_color(ink.card_line())
            .bg(ink.card())
            .child(detail(call, &ink.narrower(23.0 + 2.0), window, cx))
            .into_any_element()
    })
}

/// An agent that the chat's own started.
pub fn agent(
    call: &str,
    title: String,
    status: Option<AgentStatus>,
    run: Option<String>,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Flow {
    let running = status == Some(AgentStatus::Running);
    let badge = match status {
        Some(AgentStatus::Failed) => Some("Failed".to_owned()),
        Some(AgentStatus::Stopped) => Some("Stopped".to_owned()),
        _ => None,
    };
    let summary = if running {
        "Running agent"
    } else {
        "Ran agent"
    };
    let row = Row {
        key: SharedString::default(),
        icon: if running {
            loader(13.0, ink.palette.med()).into_any_element()
        } else {
            icon(Icon::Bot, 13.0).stroke(1.8).into_any_element()
        },
        summary: "Open this agent's run".into(),
        titled: status.is_some(),
        failed: badge.is_some(),
        badge,
        running,
        opens: run.is_some(),
        run,
        open: false,
    };
    let text = move |colors: RowColors| {
        div()
            .flex()
            .min_w_0()
            .gap(px(6.0))
            .child(
                div()
                    .flex_none()
                    .text_color(colors.verb)
                    .child(label(summary).spacing(-0.005)),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .text_color(colors.strong)
                    .font_weight(FontWeight::MEDIUM)
                    .child(label(title).spacing(-0.005).cut()),
            )
    };
    // While its message was being written, it was a call as any other.
    let key = SharedString::from(format!("call {call}"));
    let arrival = ink.part_arrival(&key, ARRIVES, window, cx);
    let bar = arriving(arrival).child(bar(row, text, ink, window, cx));
    Flow::new(LINE, LINE, bar)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Running,
    Done,
    Failed,
    Stopped,
}

/// A row's colours, which change under the pointer and while it is open.
#[derive(Clone, Copy)]
struct RowColors {
    verb: Hsla,
    target: Hsla,
    strong: Hsla,
}

/// What a call did, in words.
fn words(line: Line, badge: Option<AnyElement>, colors: RowColors, mono: SharedString) -> Div {
    let target = line.target.map(|target| {
        let target = div().flex().min_w_0().text_color(colors.target).child(
            label(target)
                .spacing(if line.mono { -0.01 } else { -0.005 })
                .cut(),
        );
        if line.mono {
            target
                .mt(px(SMALLER))
                .font_family(mono.clone())
                .text_size(px(sizes::S12))
        } else {
            target
        }
    });
    let changed = |sign: &str, lines: Option<usize>, color: u32| {
        let lines = lines.filter(|lines| *lines > 0)?;
        let text = label(format!("{sign}{lines}"));
        Some(div().text_color(rgb(color)).child(text))
    };
    let added = changed("+", line.added, 0x4a_be_7d);
    let removed = changed("−", line.removed, 0xf0_6e_6e);
    let diff = (added.is_some() || removed.is_some()).then(|| {
        div()
            .flex()
            .flex_none()
            .gap(px(5.0))
            .mt(px(SMALLER))
            .font_family(mono)
            .text_size(px(sizes::S11_5))
            .children(added)
            .children(removed)
    });
    let text = div()
        .flex()
        .items_start()
        .min_w_0()
        .gap(px(6.0))
        .child(
            div()
                .flex_none()
                .text_color(colors.verb)
                .child(label(line.verb).spacing(-0.005)),
        )
        .children(target)
        .children(diff);
    div()
        .flex()
        .items_center()
        .min_w_0()
        .gap(px(8.0))
        .children(badge)
        .child(text)
}

/// The mark of a call that ran on an attached server.
fn server_badge(name: String, ink: &Ink) -> AnyElement {
    let badge = div()
        .id(ink.id("server"))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(ink.line())
        .bg(ink.palette.srf())
        .text_color(ink.palette.dim())
        .child(icon(Icon::Server, 9.0));
    titled(badge, name).into_any_element()
}

/// What a row is in, on its way in.
fn arriving(arrival: f32) -> Div {
    div()
        .relative()
        .top(px(4.0 * (1.0 - arrival)))
        .opacity(arrival)
        .w_full()
}

/// A row, and below it what it opens onto.
fn foldable(
    row: Row,
    text: impl FnOnce(RowColors) -> Div,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
    content: impl FnOnce(&Ink, &mut Window, &mut App) -> AnyElement,
) -> Flow {
    let id = gpui::ElementId::from(row.key.clone());
    let open = row.open;
    let arrival = ink.part_arrival(&row.key, ARRIVES, window, cx);
    let below = window.with_id(id, |window| {
        folded("below", open, REVEAL, ink, window, cx, content)
    });
    let watched = ink.kept.watch(&row.key);
    let bar = bar(row, text, ink, window, cx);
    let body = arriving(arrival)
        .children(watched)
        .child(bar)
        .children(below);
    Flow::new(LINE, LINE, body)
}

fn bar(
    row: Row,
    text: impl FnOnce(RowColors) -> Div,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let palette = ink.palette;
    let id = if row.key.is_empty() {
        ink.id("step")
    } else {
        gpui::ElementId::from(row.key.clone())
    };
    window.with_id(id.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let lit = row.open || (hover.is_on(cx) && row.opens);
        let quick = Duration::from_millis(140);
        let ease = fleetify_tokens::motion::easing::EASE;
        let part = transition(
            "lit",
            if lit { 1.0 } else { 0.0 },
            over(quick, ease),
            window,
            cx,
        );
        let turn = transition(
            "turn",
            if row.open { 90.0 } else { 0.0 },
            over(REVEAL.height, GLIDE),
            window,
            cx,
        );
        let on = hover.is_on(cx) || row.open;
        let colors = RowColors {
            verb: if on { palette.high() } else { palette.med() },
            target: palette.low(),
            strong: palette.med(),
        };
        let icon_color = if row.failed {
            ink.error()
        } else if on || row.running {
            palette.med()
        } else {
            palette.dim()
        };
        let error = ink.error();
        let badge = row.badge.map(|text| {
            div()
                .flex_none()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(5.0))
                .bg(error.opacity(error.a * 0.12))
                .text_size(px(sizes::S11))
                .font_weight(FontWeight::MEDIUM)
                .text_color(error)
                .child(label(text).spacing(-0.005))
        });
        let chevron = row.opens.then(|| {
            div()
                .flex_none()
                .ml(px(2.0))
                .text_color(palette.dim())
                .opacity(part)
                .child(icon(Icon::ChevronRight, 12.0).turned(turn))
        });
        let focus = own_focus("focus", window, cx);
        let ring = own_ring(is_ringed(&focus, window, cx), 7.0, 0.0);
        let bar = if row.opens {
            Ink::held(pressable(id, row.summary.clone())).track_focus(&focus)
        } else {
            div().id(id).flex().items_center()
        };
        let bar = bar
            .relative()
            .h(px(28.0))
            .mx(px(-8.0))
            .px(px(8.0))
            .gap(px(8.0))
            .rounded(px(7.0))
            .bg(palette.fg(0.045 * part))
            .text_size(px(sizes::S13))
            .line_height(relative(1.5))
            .on_hover(hover.listen())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(15.0))
                    .text_color(icon_color)
                    .child(row.icon),
            )
            .child(text(colors))
            .children(badge)
            .children(chevron)
            .children(ring);
        let bar = if row.opens {
            let (kept, state, key) = (ink.kept.clone(), ink.state.clone(), row.key.clone());
            let (session, run) = (ink.session.clone(), row.run.clone());
            let view = window.current_view();
            let is_held = ink.reads.opens_steps();
            bar.on_click(move |_, window, cx| {
                if key.is_empty() {
                    let Some(run) = &run else { return };
                    if !state.update(cx, |state, cx| state.open_run(&session, run, cx)) {
                        not_here_yet(&state, "The agent's run", window, cx);
                    }
                } else if !is_held {
                    kept.reveal(key.clone());
                    cx.notify(view);
                }
            })
        } else {
            bar
        };
        if row.titled {
            titled(bar, row.summary).into_any_element()
        } else {
            bar.into_any_element()
        }
    })
}
