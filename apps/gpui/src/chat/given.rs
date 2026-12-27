//! Work given to other sessions, and what they report
//! (`message/dispatch-cards.tsx`, `message/dispatch-result-card.tsx`,
//! `message/agent-avatar.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::given::{level_name, short_task, Doing, Progress};
use fleetify_viewmodel::chat::{Block, ReportLevel, Transcript};
use fleetify_viewmodel::sessions::list::folder_name;
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, Animation,
    AnimationExt as _, App, BoxShadow, Div, FontWeight, Hsla, SharedString, Window,
};

use crate::assets::Icon;
use crate::chat::ink::{whole, Ink};
use crate::chat::markdown::markdown;
use crate::chat::spawn::Spawning;
use crate::theme::{cast, curve, hsla};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::light::sheen;
use crate::ui::logo::logo;
use crate::ui::motion::Hover;
use crate::ui::rich::Look;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// The agent's mark stands in a tile, left of what is told of it.
const TILE: f32 = 22.0;
const MARK: f32 = 14.0;
const GAP: f32 = 10.0;
const PULSES: Duration = Duration::from_millis(1600);
/// The most that shows of what a session does right now.
const HIGHEST: f32 = 110.0;

/// The card of a block about another session, in the message with this ID, with the
/// room around it.
pub fn card(
    message: &str,
    block: &Block,
    transcript: &Transcript,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Option<Div> {
    match block {
        Block::DispatchPending {
            agent_id,
            agent_name,
            task,
        } => {
            let now = transcript.dispatches.get(agent_id).map(Progress::of);
            let who = Who::of(agent_id, agent_name, ink, cx);
            let shown = pending(&who, task, now.unwrap_or_default(), ink, window, cx);
            Some(shown.mt(px(2.0)).mb(px(16.0)))
        }
        Block::DispatchResult {
            agent_id,
            agent_name,
            success,
            summary,
            project_path,
            ..
        } => {
            let who = Who::of(agent_id, agent_name, ink, cx);
            let folder = project_path.clone().or_else(|| who.path.clone());
            let folder = folder.filter(|folder| !folder.is_empty());
            let shown = result(&who, folder, *success, summary, ink, window, cx);
            Some(shown.mt(px(4.0)).mb(px(20.0)))
        }
        Block::AgentReport {
            agent_id,
            agent_name,
            message,
            level,
        } => {
            let who = Who::of(agent_id, agent_name, ink, cx);
            let shown = report(&who, message, *level, ink, cx);
            Some(shown.mt(px(4.0)).mb(px(14.0)))
        }
        Block::SpawnForm(form) => {
            let card =
                window.use_keyed_state(SharedString::from(message.to_owned()), cx, |_, cx| {
                    Spawning::new(ink.state.clone(), message, form, cx)
                });
            card.update(cx, |card, _| card.set_width(told_in(ink).width));
            let (tool, works) = card.read(cx).agent(cx)?;
            let shown = told_of(tool.as_deref(), works, div().child(card), ink, cx);
            Some(shown.mb(px(12.0)))
        }
        _ => None,
    }
}

/// The session that a card is about.
struct Who {
    id: SharedString,
    name: SharedString,
    /// Its agent, and its folder. None once it is gone.
    tool: Option<String>,
    path: Option<String>,
}

impl Who {
    fn of(id: &str, name: &str, ink: &Ink, cx: &App) -> Self {
        let session = ink.state.read(cx).session(id);
        Self {
            id: id.to_owned().into(),
            name: name.to_owned().into(),
            tool: session.map(|session| session.tool.clone()),
            path: session.map(|session| session.project_path.clone()),
        }
    }

    fn is_there(&self) -> bool {
        self.tool.is_some()
    }

    /// Opens its own chat.
    fn open(&self, ink: &Ink) -> impl Fn(&mut App) + 'static {
        let (state, id) = (ink.state.clone(), self.id.clone());
        move |cx| state.update(cx, |state, cx| state.open_session(&id, cx))
    }
}

/// `told`, beside the mark of the agent `tool`. That breathes while it `works`.
pub fn told_of(tool: Option<&str>, works: bool, told: Div, ink: &Ink, cx: &App) -> Div {
    let palette = ink.palette;
    let mark = match tool.filter(|tool| !tool.is_empty()) {
        Some(tool) => logo(tool.to_owned(), MARK).into_any_element(),
        None => icon(Icon::Bot, MARK).into_any_element(),
    };
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(TILE))
        .rounded(px(7.0))
        .border_1()
        .border_color(ink.line())
        .bg(palette.srf())
        .text_color(palette.dim())
        .child(mark);
    let tile = if works && !cx.reduce_motion() {
        let pulse = Animation::new(PULSES).repeat().with_max_fps(20.0);
        let along = curve(easing::EASE_IN_OUT);
        tile.with_animation("pulse", pulse, move |tile, time| {
            let out = along(1.0 - (2.0 * time - 1.0).abs());
            let color = palette.fg(0.1 - 0.04 * out);
            tile.shadow(vec![halo(color, 3.0 * out)])
        })
        .into_any_element()
    } else {
        tile.into_any_element()
    };
    div()
        .w_full()
        .flex()
        .items_start()
        .gap(px(GAP))
        .child(tile)
        .child(told.flex_1().min_w_0().pt(px(2.0)))
}

/// An even edge around something, `wide` px.
fn halo(color: Hsla, wide: f32) -> BoxShadow {
    cast(color, [0.0, 0.0], 0.0, wide)
}

/// The room beside such a mark.
pub fn told_in(ink: &Ink) -> Ink {
    ink.narrower(TILE + GAP)
}

/// A session works on what it was given.
fn pending(
    who: &Who,
    task: &str,
    now: Progress,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let palette = ink.palette;
    let ink = &told_in(ink);
    let plain = |color: Hsla| Look {
        color: Some(color),
        ..Look::default()
    };
    let name = Look {
        weight: Some(FontWeight::MEDIUM),
        link: who.is_there().then_some(0),
        ..plain(palette.med())
    };
    let mut says = vec![
        ("Dispatching to ".into(), plain(palette.dim())),
        (who.name.clone(), name),
    ];
    if let Some(task) = short_task(task) {
        says.push((format!(" — {task}").into(), plain(palette.ghost())));
    }
    let open = who.open(ink);
    let says = ink.text(says, false).on_link(move |_, _, cx| open(cx));
    let stage = now.stage.map(|stage| {
        let badge = div()
            .id("stage")
            .flex_none()
            .px(px(6.0))
            .py(px(2.0))
            .rounded_full()
            .border_1()
            .border_color(ink.line())
            .bg(palette.srf())
            .text_size(px(sizes::S9_5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.low())
            .child(label(stage.to_uppercase()).spacing(0.06));
        match now.about {
            Some(about) => titled(badge, about).into_any_element(),
            None => badge.into_any_element(),
        }
    });
    let dot = || div().size(px(3.0)).rounded_full().bg(palette.ghost());
    let line = div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .text_size(px(sizes::S12))
        .child(div().min_w_0().child(says))
        .children(stage)
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(2.5))
                .children([dot(), dot(), dot()]),
        );
    let doing = now.doing.map(|doing| does(&doing, ink, cx));
    let _ = window;
    told_of(
        who.tool.as_deref(),
        true,
        div().child(line).children(doing),
        ink,
        cx,
    )
}

/// What the session does right now, under a line of its own.
fn does(doing: &Doing, ink: &Ink, cx: &App) -> Div {
    let palette = ink.palette;
    let shown = match doing {
        Doing::Writes { text } => div().child(ink.plain(text.clone(), palette.dim())),
        Doing::Uses { tool } => div()
            .font_family(ink.mono.clone())
            .child(ink.plain(format!("⚙ {tool}"), palette.low())),
        Doing::Thinks { text } => {
            let ghost = palette.ghost();
            div()
                .flex()
                .items_start()
                .child(div().flex_none().child(sheen("thinking", palette, cx)))
                .child(
                    div()
                        .min_w_0()
                        .child(ink.plain(format!("\u{a0}· {text}"), ghost)),
                )
        }
    };
    // It fades out below, however high it is.
    let page = hsla(palette.theme.color.surface.card);
    let fade = linear_gradient(
        180.0,
        linear_color_stop(page.opacity(0.0), 0.0),
        linear_color_stop(page, 1.0),
    );
    let fade = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(relative(0.4))
        .bg(fade);
    div()
        .relative()
        .mt(px(6.0))
        .pl(px(8.0))
        .border_l(px(1.5))
        .border_color(ink.line())
        .max_h(px(HIGHEST))
        .overflow_hidden()
        .text_size(px(sizes::S11_5))
        .line_height(relative(1.45))
        .child(shown)
        .child(fade)
}

/// What came of the work.
fn result(
    who: &Who,
    folder: Option<String>,
    is_done: bool,
    summary: &str,
    ink: &Ink,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    const FAILED: u32 = 0xf8_71_71;
    let palette = ink.palette;
    let ink = &told_in(ink);
    let failed = Hsla::from(rgb(FAILED)).opacity(0.85);
    let (mark, tint, says, color) = match is_done {
        true => (Icon::CircleCheck, palette.dim(), "done", palette.ghost()),
        false => (Icon::CircleAlert, failed, "failed", failed),
    };
    let dot = || {
        div()
            .flex_none()
            .text_size(px(sizes::S10))
            .text_color(palette.ghost())
            .child(label("·"))
    };
    let folder = folder.map(|folder| {
        let mark = icon(Icon::FolderOpen, 9.0);
        let folder = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(2.0))
            .text_size(px(sizes::S11))
            .text_color(palette.dim())
            .font_family(ink.mono.clone())
            .child(div().flex_none().opacity(0.6).child(mark))
            .child(label(folder).cut());
        [dot(), folder]
    });
    let hover = window.with_id("result", |window| Hover::of("hover", window, cx));
    let is_on = who.is_there() && hover.is_on(cx);
    let name = div()
        .flex_none()
        .text_size(px(sizes::S11_5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if is_on { palette.high() } else { palette.med() })
        .when(is_on, |name| name.underline())
        .child(label(who.name.clone()));
    let head = |head: Div| {
        head.child(div().flex_none().text_color(tint).child(icon(mark, 11.0)))
            .child(name)
            .children(folder.into_iter().flatten())
            .child(dot())
            .child(
                div()
                    .flex_none()
                    .text_size(px(sizes::S11))
                    .text_color(color)
                    .child(label(says)),
            )
    };
    let head = head(div().flex().min_w_0().items_center().gap(px(5.0)));
    let head = if who.is_there() {
        let title = format!("Open {}'s session", who.name);
        let open = who.open(ink);
        let button = Ink::held(pressable("result", title.clone()))
            .min_w_0()
            .on_hover(hover.listen())
            .on_click(move |_, _, cx| open(cx))
            .child(head);
        titled(button, title).into_any_element()
    } else {
        titled(
            div().id("result").child(head),
            "Session no longer available",
        )
        .into_any_element()
    };
    let summary = (!summary.is_empty()).then(|| {
        let text = markdown(&summary.to_owned().into(), ink, window, cx);
        whole(vec![text], 0.0, palette.scale)
    });
    let told = div()
        .child(div().flex().mb(px(8.0)).child(head))
        .children(summary);
    told_of(who.tool.as_deref(), false, told, ink, cx)
}

/// Something that a session has to say by itself.
fn report(who: &Who, message: &str, level: ReportLevel, ink: &Ink, cx: &App) -> Div {
    let palette = ink.palette;
    let ink = &told_in(ink);
    let (color, dot, wash, edge, badge) = match level {
        ReportLevel::Error => (0xf8_71_71, 0.9, 0.06, 0.18, 0.12),
        ReportLevel::Warn => (0xfb_92_3c, 0.9, 0.06, 0.18, 0.12),
        ReportLevel::Info => (0x60_a5_fa, 0.85, 0.05, 0.15, 0.1),
    };
    let color = Hsla::from(rgb(color));
    let (dot, wash, edge, badge) = (
        color.opacity(dot),
        color.opacity(wash),
        color.opacity(edge),
        color.opacity(badge),
    );
    let folder = who.path.as_deref().map(folder_name);
    let folder = folder.filter(|folder| !folder.is_empty()).map(|folder| {
        let into = div()
            .text_size(px(sizes::S10))
            .text_color(palette.ghost())
            .opacity(0.6)
            .child(label("in"));
        let folder = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(3.0))
            .text_size(px(sizes::S11))
            .text_color(palette.dim())
            .font_family(ink.mono.clone())
            .child(div().opacity(0.7).child(icon(Icon::FolderOpen, 10.0)))
            .child(label(folder.to_owned()).cut());
        [into, folder]
    });
    let head = div()
        .flex()
        .items_center()
        .gap(px(7.0))
        .px(px(12.0))
        .pt(px(8.0))
        .pb(px(7.0))
        .border_b_1()
        .border_color(edge)
        .child(
            div()
                .flex_none()
                .size(px(6.0))
                .rounded_full()
                .bg(dot)
                .shadow(vec![halo(badge, 3.0)]),
        )
        .child(
            div()
                .flex_none()
                .px(px(7.0))
                .py(px(1.0))
                .rounded(px(5.0))
                .bg(badge)
                .text_size(px(sizes::S12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(dot)
                .child(label(who.name.clone())),
        )
        .children(folder.into_iter().flatten())
        .child(div().flex_1())
        .child(
            div()
                .flex_none()
                .text_size(px(sizes::S9_5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(dot)
                .opacity(0.8)
                .child(label(level_name(level)).spacing(0.1)),
        );
    let width = ink.width - 2.0 - 37.0;
    let body = div()
        .pt(px(9.0))
        .pr(px(12.0))
        .pb(px(10.0))
        .pl(px(25.0))
        .text_size(px(sizes::S13))
        .line_height(relative(1.6))
        .child(
            ink.plain(message.to_owned(), palette.high())
                .within(px(width)),
        );
    let card = div()
        .rounded(px(10.0))
        .border_1()
        .border_color(edge)
        .bg(wash)
        .overflow_hidden()
        .child(head)
        .child(body);
    told_of(who.tool.as_deref(), false, div().child(card), ink, cx)
}
