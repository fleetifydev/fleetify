//! What a card says of its session (`fleet/card-face.tsx`). Its text keeps its
//! size on screen while the camera moves, and on a closed card as much is shown
//! as then fits. On an open one, everything else is under it.

use fleetify_viewmodel::fleet::face::{
    short, Face, FaceServer, Graphic, Lines, Note, Room, Row, RowTone, Segment, Tick, TickKind,
    TurnBar, TurnEnd,
};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::settings::providers::Tone;
use gpui::{
    div, font, prelude::*, px, relative, rgb, AnyElement, App, Div, FontWeight, Hsla, Pixels,
    Window,
};

use super::{colored, AMBER, GREEN, RED};
use crate::assets::{system_ui, Icon};
use crate::theme::{hsla, Palette};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::text::{closed_up, label, paragraph};
use crate::ui::tooltip::titled;

/// Of the height that the card has for its face, what its text may count on.
const ROOM: f64 = 86.0;
/// The space around the face, px of the map.
const PADDING: [f32; 2] = [13.0, 12.0];
/// The letter spacing, in parts of the face's text size, for all of it but
/// the title.
const SPACING: f32 = -0.006;
const TITLE_SPACING: f32 = -0.01;
/// The sizes of its texts, in parts of the face's.
const SMALL: f32 = 0.78;
const DOING: f32 = 0.86;
const DETAIL: f32 = 0.8;
const ICON: f32 = 1.15;
/// Between the icon and the text.
const GAP: f32 = 0.6;

/// How large things are drawn: a unit of the map, and the text.
#[derive(Clone, Copy)]
pub struct Scale {
    pub map: f32,
    pub text: f32,
}

/// A text as large as `size` parts of the face's.
fn sized(size: f32, text: f32) -> Div {
    div().text_size(px(size * text))
}

/// The size of the text on the face of an open card, px of the map.
pub const OPEN_TEXT: f64 = 14.0;

/// How high the face of an open card is, px of the map: its title, a line of
/// what it does, and its foot.
pub fn open_height(face: &Face, text: f64) -> f64 {
    let doing = face.doing.as_ref().map_or(0.0, |_| 0.12 + 1.118);
    2.0 * f64::from(PADDING[1]) + (1.3 + doing + 0.3 + 1.053) * text
}

/// The face of a card that is `width` px wide on screen. `text` is the size of
/// its text, px of the map.
#[expect(clippy::too_many_arguments, reason = "all of it is about one card")]
pub fn face(
    face: &Face,
    is_open: bool,
    width: f32,
    text: f64,
    scale: Scale,
    palette: Palette,
    window: &Window,
    cx: &App,
) -> Div {
    let e = scale.text;
    let room = if is_open {
        Room::default()
    } else {
        Room::of(text, ROOM)
    };
    let fitted = face.fitted(room);
    let side = PADDING[0] * scale.map + 0.2 * e;
    let body = width - 2.0 * side - (ICON + GAP) * e;
    let family = system_ui(cx);

    let title = if face.state == NodeState::Done {
        palette.med()
    } else {
        palette.high()
    };
    let time = div()
        .flex_none()
        // The title and the time stand on one line.
        .mt(px(below_title(&font(family.clone()), window) * e))
        .text_size(px(SMALL * e))
        .line_height(relative(1.35))
        .text_color(palette.ghost())
        .child(label(face.time.clone()).spacing(SPACING / SMALL).tabular());
    let top = div()
        .flex()
        .items_start()
        .gap(px(0.7 * e))
        .h(px(1.3 * e))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(title)
                .child(label(face.title.clone()).spacing(TITLE_SPACING).cut()),
        )
        .child(time);
    let doing = face
        .doing
        .as_ref()
        .filter(|_| fitted.lines > 0)
        .map(|doing| {
            let line = sized(DOING, e)
                .id("doing")
                .mt(px(0.12 * e))
                .text_color(palette.med())
                .child(
                    paragraph(closed_up(doing))
                        .spacing(SPACING / DOING)
                        .within(px(body))
                        .most(fitted.lines),
                );
            // There may be more of it than the card has room for.
            titled(line, doing.clone())
        });
    let has_details = !fitted.rows.is_empty() || fitted.beside.is_some();
    let details = has_details.then(|| {
        let beside = fitted.beside.as_ref().map(|(left, right)| {
            div()
                .flex()
                .child(column(left, e, palette).flex_1().min_w_0())
                .child(
                    column(right, e, palette)
                        .flex_1()
                        .min_w_0()
                        .ml(px(1.1 * DETAIL * e))
                        .pl(px(1.1 * DETAIL * e))
                        .border_l_1()
                        .border_color(hsla(palette.theme.color.border.strong)),
                )
        });
        column(&fitted.rows, e, palette)
            .mt_auto()
            .pt(px(0.25 * e))
            .children(beside)
    });

    div()
        .absolute()
        .inset_0()
        .flex()
        .gap(px(GAP * e))
        .px(px(side))
        .py(px(PADDING[1] * scale.map))
        .font_family(family)
        .text_size(px(e))
        .line_height(relative(1.3))
        .child(
            div()
                .flex_none()
                .mt(px(0.075 * e))
                .child(state_icon(face.state, e, palette)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(top)
                .children(doing)
                .children(details)
                .child(foot(face, fitted.facts, e, palette)),
        )
}

/// How far below the title's top the time's line starts, for both to stand on
/// one line, in parts of the face's text size.
fn below_title(font: &gpui::Font, window: &Window) -> f32 {
    let system = window.text_system();
    let id = system.resolve_font(font);
    let size = px(100.0);
    let above: f32 = system.ascent(id, size).into();
    let below: f32 = system.descent(id, size).into();
    let middle = (above - below.abs()) / 200.0;
    (0.65 + middle) - SMALL * (0.675 + middle)
}

fn state_icon(state: NodeState, e: f32, palette: Palette) -> AnyElement {
    let across = ICON * e;
    let (which, color) = match state {
        NodeState::Working => return loader(across, palette.low()).into_any_element(),
        NodeState::Needs => (Icon::Help, colored(AMBER)),
        NodeState::Failed => (Icon::CircleX, colored(RED)),
        NodeState::Done => (Icon::CircleCheckBig, palette.dim()),
    };
    div()
        .text_color(color)
        .child(icon(which, across))
        .into_any_element()
}

fn foot(face: &Face, facts: String, e: f32, palette: Palette) -> Div {
    let line = || {
        sized(SMALL, e)
            .line_height(relative(1.35))
            .flex()
            .items_center()
    };
    let servers = face.servers.iter().enumerate();
    let servers =
        servers.map(|(nth, server)| line().min_w_0().child(attached(nth, server, e, palette)));
    let changed = face.changed.as_ref();
    let changed = changed.map(|(files, lines)| {
        let s = if *files == 1 { "" } else { "s" };
        let lines =
            line()
                .id("changed")
                .flex_none()
                .child(diff(*lines, SMALL * e, SPACING / SMALL));
        titled(lines, format!("{files} file{s} changed"))
    });
    div()
        .mt_auto()
        .pt(px(0.3 * e))
        .flex()
        .items_center()
        .gap(px(0.7 * e))
        .children(servers)
        .child(
            line()
                .flex_1()
                .min_w_0()
                .text_color(palette.ghost())
                .child(label(facts).spacing(SPACING / SMALL).cut()),
        )
        .children(changed)
}

/// A server that the agent works on.
fn attached(nth: usize, server: &FaceServer, e: f32, palette: Palette) -> impl IntoElement {
    let size = SMALL * e;
    let dot = match server.tone {
        Tone::Good => rgb(0x0040_b478).into(),
        Tone::Pending => rgb(0x00ea_b308).into(),
        Tone::Bad => colored(RED),
        Tone::Idle => palette.ghost(),
    };
    let whole = div()
        .id(("server", nth))
        .flex()
        .items_center()
        .min_w_0()
        .max_w(px(10.0 * size))
        .gap(px(0.3 * size))
        .text_color(palette.dim())
        .child(
            div()
                .flex_none()
                .size(px(0.5 * size))
                .rounded_full()
                .bg(dot),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .child(label(server.name.clone()).spacing(SPACING / SMALL).cut()),
        );
    titled(whole, server.about.clone())
}

/// The lines that were written and removed, in a text of this `size`.
fn diff(lines: Lines, size: f32, spacing: f32) -> Div {
    let count = |sign: &str, count: u64, color: u32| {
        div().text_color(colored(color)).child(
            label(format!("{sign}{}", short(count)))
                .spacing(spacing)
                .tabular(),
        )
    };
    div()
        .flex()
        .flex_none()
        .gap(px(0.45 * size))
        .font_weight(FontWeight::MEDIUM)
        .child(count("+", lines.added, GREEN))
        .child(count("−", lines.removed, RED))
}

// ── The details ──

fn column(rows: &[Row], e: f32, palette: Palette) -> Div {
    let size = DETAIL * e;
    div()
        .flex()
        .flex_col()
        .text_size(px(size))
        .line_height(relative(1.4))
        .children(rows.iter().map(|row| detail(row, size, palette)))
}

fn detail(row: &Row, size: f32, palette: Palette) -> Div {
    let em = |of: f32| px(of * size);
    let spacing = SPACING / DETAIL;
    let (name, value) = match row.tone {
        RowTone::Plain => (palette.dim(), palette.low()),
        RowTone::Warning => (colored(AMBER), colored(AMBER)),
        RowTone::Failed => (colored(RED), palette.low()),
    };
    let text = |text: &str, color: Hsla| {
        div()
            .flex()
            .min_w_0()
            .text_color(color)
            .child(label(text.to_owned()).spacing(spacing).cut())
    };
    let note = match &row.note {
        Note::Plain(note) | Note::Bad(note) if note.is_empty() => None,
        Note::Plain(note) => Some((note, palette.dim())),
        Note::Bad(note) => Some((note, colored(RED))),
        Note::Lines(_) => None,
    };
    let note = note.map(|(note, color)| {
        div()
            .flex_none()
            .ml_auto()
            .text_color(color)
            .child(label(note.clone()).spacing(spacing).tabular())
    });
    let lines = match row.note {
        Note::Lines(lines) => Some(div().ml_auto().child(diff(lines, size, spacing))),
        _ => None,
    };
    let label_of = |label: &String| text(label, name).flex_none().w(em(5.4));
    div()
        .flex()
        .items_center()
        .gap(em(0.8))
        .h(em(1.4))
        .min_w_0()
        .children(row.label.as_ref().map(label_of))
        .children(row.graphic.as_ref().map(|of| graphic(of, size, palette)))
        .children((!row.value.is_empty()).then(|| text(&row.value, value).flex_auto()))
        .children(note)
        .children(lines)
}

fn graphic(graphic: &Graphic, size: f32, palette: Palette) -> Div {
    let em = |of: f32| px(of * size);
    let track = hsla(palette.theme.color.border.strong);
    let bar = |width: Pixels, color: Hsla| {
        div()
            .flex_none()
            .w(width)
            .h(em(0.34))
            .rounded(px(1.0))
            .bg(color)
    };
    match graphic {
        Graphic::Plan(steps) => {
            let step = |step: &Segment| {
                let color = match step {
                    Segment::Open => track,
                    Segment::Now => palette.dim(),
                    Segment::Done => palette.low(),
                };
                bar(em(0.85), color)
            };
            div()
                .flex()
                .flex_none()
                .gap(em(0.2))
                .children(steps.iter().map(step))
        }
        Graphic::Share(share) => {
            let done = bar(em(8.0 * share.clamp(0.0, 1.0) as f32), palette.low());
            bar(em(8.0), track).child(done)
        }
        Graphic::Pace { at, usual, is_over } => {
            let color = if *is_over {
                colored(AMBER)
            } else {
                palette.low()
            };
            let share = |of: f64| relative(of.clamp(0.0, 1.0) as f32);
            div()
                .relative()
                .flex_shrink(1.0)
                .w(em(8.0))
                .min_w(em(2.5))
                .h(em(0.34))
                .rounded(px(1.0))
                .bg(track)
                .child(div().h_full().w(share(*at)).rounded(px(1.0)).bg(color))
                .child(
                    div()
                        .absolute()
                        .left(share(*usual))
                        .top(em(-0.18))
                        .bottom(em(-0.18))
                        .w(px(1.0))
                        .bg(palette.med()),
                )
        }
        Graphic::Ticks(ticks) => strip(0.8, size)
            .flex_auto()
            .min_w_0()
            .overflow_hidden()
            .children(ticks.iter().map(|of| tick(of, size, palette))),
        Graphic::Turns(turns) => {
            let last = turns.len().saturating_sub(1);
            let turns = turns.iter().enumerate();
            strip(0.9, size)
                .flex_none()
                .children(turns.map(|(nth, turn)| turn_bar(turn, nth == last, size, palette)))
        }
    }
}

/// Bars beside each other that stand on one line, up to `height` of the text's
/// size high.
fn strip(height: f32, size: f32) -> Div {
    div()
        .flex()
        .items_end()
        .gap(px(0.17 * size))
        .h(px(height * size))
}

fn tick(tick: &Tick, size: f32, palette: Palette) -> Div {
    let (height, color) = match tick.kind {
        TickKind::Edit => (1.0, colored(GREEN)),
        TickKind::Run => (0.75, palette.ghost()),
        TickKind::Read => (0.5, palette.ghost()),
    };
    let (height, color) = match tick {
        Tick { is_live: true, .. } => (height, palette.high()),
        Tick { is_error: true, .. } => (1.0, colored(RED)),
        _ => (height, color),
    };
    div()
        .flex_none()
        .w(px(0.22 * size))
        .h(px(height * 0.8 * size))
        .rounded(px(0.11 * size))
        .bg(color)
}

fn turn_bar(turn: &TurnBar, is_last: bool, size: f32, palette: Palette) -> Div {
    let color = match turn.end {
        TurnEnd::Failed => colored(RED),
        TurnEnd::Stopped => hsla(palette.theme.color.border.strong),
        TurnEnd::Well if is_last => palette.low(),
        TurnEnd::Well => palette.dim(),
    };
    div()
        .flex_none()
        .w(px(0.3 * size))
        .h(px(turn.height as f32 * 0.9 * size))
        .rounded(px(0.08 * size))
        .bg(color)
}
