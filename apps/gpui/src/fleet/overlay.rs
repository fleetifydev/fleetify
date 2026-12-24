//! What lies over Fleet's map: the chips that point at what waits out of
//! sight, what happened meanwhile, the way up, and what a station says.

use std::time::Duration;

use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::fleet::edges::{Edge, EdgeChip};
use fleetify_viewmodel::fleet::layout::{NodeState, Side};
use fleetify_viewmodel::fleet::lines::Point;
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::selection::SideSummary;
use gpui::{
    div, fill, font, prelude::*, px, relative, Animation, AnimationExt as _, App, Bounds, Context,
    Div, ElementId, Entity, FontWeight, Hsla, Render, SharedString, Stateful, Window,
};

use super::scene::{Meanwhile, Scene, Spot};
use super::{colored, length, AMBER, RED};
use crate::assets::{system_ui, Icon, FAMILY};
use crate::settings::parts::filled;
use crate::theme::{cast, curve, hsla, mixed, palette, Palette};
use crate::ui::button::{faded, pressable};
use crate::ui::icon::icon;
use crate::ui::text::{label, natural_height, width_of};
use crate::ui::tooltip::titled;

const EDGES: [(Edge, &str, f32); 4] = [
    (Edge::Top, "waits above", 0.0),
    (Edge::Right, "waits right", 90.0),
    (Edge::Bottom, "waits below", 180.0),
    (Edge::Left, "waits left", 270.0),
];
const CHIP_H: f32 = 26.0;
const CHIP_MOST: f32 = 200.0;
/// The text of the chips and of the way up.
const TEXT: f32 = 13.0;
const CHIP_GAP: f32 = 6.0;
const CHIP_ARROW: f32 = 11.0;
const CHIP_FADES: Duration = Duration::from_millis(250);

/// How far a pill comes down as it comes in.
const DROP: f32 = 4.0;
const COMES: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.7,
    x2: 0.2,
    y2: 1.0,
};

/// The way up, px of the map.
const UP_H: f32 = 22.0;
const UP_MOST: f32 = 220.0;
const UP_FADES: Duration = Duration::from_millis(200);

/// What a station says: how wide, where from the station, and how many of its
/// projects it names.
const SAYS_W: f32 = 210.0;
const SAYS_AT: (f64, f64) = (16.0, 44.0);
const SAYS_MOST: usize = 9;
const SAYS_FADES: Duration = Duration::from_millis(170);

pub struct Overlay {
    scene: Entity<Scene>,
    /// The chips as they were last, for while they go out.
    chips: Vec<EdgeChip>,
    up: Option<Up>,
    station: Option<(Side, Point)>,
}

/// The way up from what is selected.
struct Up {
    name: SharedString,
    is_hub: bool,
    /// Where it stands on the map, and whether that is its right end.
    at: Point,
    ends_there: bool,
}

impl Overlay {
    pub fn new(scene: Entity<Scene>, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |_, _, cx| cx.notify()).detach();
        Self {
            scene,
            chips: Vec::new(),
            up: None,
            station: None,
        }
    }

    fn name_of(&self, id: &str, cx: &App) -> SharedString {
        let title = self.scene.read(cx).session(id).map(|s| s.title.clone());
        let title = title.filter(|title| !title.is_empty());
        title.unwrap_or_else(|| "Session".to_owned()).into()
    }

    // ── The chips ──

    fn chips(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let now = self.scene.read(cx).chips();
        let mut shown = Vec::new();
        for (edge, name, turned) in EDGES {
            let chip = now.iter().find(|chip| chip.edge == edge);
            let is_on = chip.is_some();
            // One that goes out stays as it was.
            let kept = self.chips.iter().find(|chip| chip.edge == edge);
            let Some(chip) = chip.or(kept).cloned() else {
                // Its first frame has to be one without it, to come in from.
                faded(name, palette.high().opacity(0.0), CHIP_FADES, window, cx);
                continue;
            };
            let to = palette.high().opacity(if is_on { 1.0 } else { 0.0 });
            let opacity = faded(name, to, CHIP_FADES, window, cx).a;
            if opacity > 0.0 || is_on {
                let chip = self.chip(name, turned, &chip, palette, window, cx);
                shown.push(chip.opacity(opacity));
            }
        }
        self.chips
            .retain(|kept| now.iter().all(|chip| chip.edge != kept.edge));
        self.chips.extend(now);
        shown
    }

    fn chip(
        &self,
        id: &'static str,
        turned: f32,
        chip: &EdgeChip,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let name = chip.sessions.first().map(|id| self.name_of(id, cx));
        let name = name.unwrap_or_default();
        let more = match chip.sessions.len() {
            0 | 1 => None,
            count => Some(format!("+{}", count - 1)),
        };
        let wide = |text: &str| width_of(text, font(FAMILY), TEXT, window).ceil();
        let count = more.as_ref().map_or(0.0, |more| CHIP_GAP + wide(more));
        // Its border and padding, the arrow and the name.
        let width = 20.0 + CHIP_ARROW + CHIP_GAP + wide(&name) + count;
        let width = width.min(CHIP_MOST);
        let size = self.scene.read(cx).chip_view();
        let middle = chip.middle(f64::from(width), size);
        let color = colored(if chip.is_failed { RED } else { AMBER });
        let sessions = chip.sessions.clone();
        let button = pressable(id, name.clone())
            .absolute()
            .occlude()
            .left(length(middle.0) - px(width / 2.0))
            .top(length(middle.1) - px(CHIP_H / 2.0))
            .w(px(width))
            .h(px(CHIP_H))
            .pl(px(8.0))
            .pr(px(10.0))
            .gap(px(CHIP_GAP))
            .rounded(px(CHIP_H / 2.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.strong))
            .bg(hsla(palette.theme.color.surface.sidebar).opacity(0.92))
            .hover(|style| style.bg(filled(palette)))
            .shadow(vec![cast(
                gpui::black().opacity(0.6),
                [0.0, 6.0],
                18.0,
                -8.0,
            )])
            .text_size(px(TEXT))
            .text_color(palette.high())
            .child(
                div()
                    .flex_none()
                    .text_color(color)
                    .child(icon(Icon::ArrowUp, CHIP_ARROW).stroke(2.6).turned(turned)),
            )
            .child(div().flex().min_w_0().child(label(name).cut()))
            .children(more.map(|more| {
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(label(more).tabular())
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.scene
                    .update(cx, |scene, cx| scene.next_of(&sessions, window, cx));
            }));
        titled(button, "Waiting on you over there: show it")
    }

    // ── The pills at the top ──

    fn meanwhile(
        &self,
        all: Meanwhile,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let part = |count: usize, what: &str, color: Hsla| {
            (count > 0).then(|| {
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(label(format!("{count} {what}")))
            })
        };
        let needs = if all.needs == 1 {
            "needs you"
        } else {
            "need you"
        };
        let pill = pill(palette, 0.92)
            .gap(px(10.0))
            .text_size(px(TEXT))
            .shadow(vec![cast(
                gpui::black().opacity(0.6),
                [0.0, 8.0],
                24.0,
                -12.0,
            )])
            .child(label("While you were away:"))
            .children(part(all.needs, needs, colored(AMBER)))
            .children(part(all.failed, "failed", colored(RED)))
            .children(part(all.finished, "finished", palette.high()));
        let pill = pill
            .id("meanwhile")
            .occlude()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.scene
                    .update(cx, |scene, cx| scene.recenter(window, cx));
            }));
        dropped("meanwhile comes", Duration::from_millis(350), pill)
    }

    fn said(&self, what: SharedString, palette: Palette) -> impl IntoElement {
        let pill = pill(palette, 0.94)
            .shadow(vec![cast(
                gpui::black().opacity(0.6),
                [0.0, 10.0],
                28.0,
                -14.0,
            )])
            .child(label(what.clone()));
        // What is said next comes in anew.
        dropped(what, Duration::from_millis(250), pill)
    }

    // ── On the map ──

    fn up(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let scene = self.scene.read(cx);
        let now = self.way_up(scene, cx);
        let is_on = now.is_some();
        self.up = now.or(self.up.take());
        let to = palette.med().opacity(if is_on { 1.0 } else { 0.0 });
        let opacity = faded("up", to, UP_FADES, window, cx).a;
        let up = self.up.as_ref().filter(|_| opacity > 0.0)?;

        let (x, y, zoom) = self.scene.read(cx).map.camera();
        let s = zoom as f32;
        let mark = up.is_hub.then(|| mark(13.0 * s, palette.med()));
        let button = pressable("up", up.name.clone())
            .occlude()
            .h(px(UP_H * s))
            .max_w(px(UP_MOST * s))
            .pl(px(7.0 * s))
            .pr(px(9.0 * s))
            .gap(px(5.0 * s))
            .rounded(px(UP_H / 2.0 * s))
            .border_1()
            .border_color(hsla(palette.theme.color.border.strong))
            .bg(hsla(palette.theme.color.surface.sidebar))
            .hover(|style| style.bg(filled(palette)).text_color(palette.high()))
            .shadow(vec![cast(
                gpui::black().opacity(0.5),
                [0.0, 4.0 * s],
                12.0 * s,
                -6.0 * s,
            )])
            .text_size(px(TEXT * s))
            .text_color(palette.med())
            .child(icon(Icon::ArrowUp, 11.0 * s).stroke(2.4))
            .children(mark)
            .child(div().flex().min_w_0().child(label(up.name.clone()).cut()))
            .on_click(cx.listener(|this, _, window, cx| {
                this.scene.update(cx, |scene, cx| scene.go_up(window, cx));
            }));
        let button = titled(button, format!("Up to {}", up.name));
        let at = (up.at.0 * zoom + x, up.at.1 * zoom + y);
        let place = div()
            .id("up-place")
            .absolute()
            .top(length(at.1))
            .flex()
            .opacity(opacity)
            .child(button);
        // On the left the button ends where the line meets the node.
        Some(if up.ends_there {
            let field = self.scene.read(cx).field();
            place.right(length(field.w - at.0))
        } else {
            place.left(length(at.0))
        })
    }

    fn way_up(&self, scene: &Scene, cx: &App) -> Option<Up> {
        let to = scene.up()?;
        let node = scene.selection.current()?;
        let at = scene.place(node)?;
        let placement = scene.map.placement()?;
        let of_node = |column: &&fleetify_viewmodel::fleet::layout::TreeColumn| match node {
            Node::Head(key) | Node::Fold(key) => column.key == *key,
            Node::Card(id) => column.rows.iter().any(|row| row.id == *id),
            Node::Hub => false,
        };
        let column = scene.map.columns().iter().find(of_node)?;
        let is_left = placement.sides.get(&column.key) == Some(&Side::Left);
        let project = |key: &str| {
            let column = scene.map.columns().iter().find(|column| column.key == key);
            column.map(|column| SharedString::from(column.project.clone()))
        };
        let name = match &to {
            Node::Hub => "Fleetify".into(),
            Node::Head(key) | Node::Fold(key) => project(key)?,
            Node::Card(id) => self.name_of(id, cx),
        };
        Some(Up {
            name,
            is_hub: to == Node::Hub,
            at: (
                if is_left {
                    at.x - 8.0
                } else {
                    at.x + at.w + 8.0
                },
                at.y + 3.0,
            ),
            ends_there: is_left,
        })
    }

    /// What a station says of its side while the pointer is on it.
    fn station(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let scene = self.scene.read(cx);
        let now = match scene.hover {
            Some(Spot::Station(side)) => {
                let mut stations = scene.lines.stations.iter();
                stations.find(|(of, _)| *of == side).copied()
            }
            _ => None,
        };
        let is_on = now.is_some();
        self.station = now.or(self.station);
        let to = palette.high().opacity(if is_on { 1.0 } else { 0.0 });
        let opacity = faded("station", to, SAYS_FADES, window, cx).a;
        let (side, at) = self.station.filter(|_| opacity > 0.0)?;
        let scene = self.scene.read(cx);
        let (x, y, zoom) = scene.map.camera();
        let s = zoom as f32;
        let summary = scene.summary(side);
        let left = match side {
            Side::Left => (at.0 + SAYS_AT.0) * zoom + x,
            Side::Right => (at.0 - SAYS_AT.0 - f64::from(SAYS_W)) * zoom + x,
        };
        let top = (at.1 + SAYS_AT.1) * zoom + y;
        // It comes down as it comes in, and goes up less as it goes out.
        let off = (1.0 - opacity) * if is_on { DROP } else { 3.0 };
        let family = system_ui(cx);
        let height = natural_height(&font(family.clone()), window);
        let card = says(&summary, s, palette)
            .line_height(relative(height))
            .absolute()
            .left(length(left))
            .top(length(top) - px(off * s))
            .font_family(family)
            .opacity(opacity);
        Some(card)
    }
}

fn pill(palette: Palette, strength: f32) -> Div {
    div()
        .h(px(30.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .rounded(px(15.0))
        .border_1()
        .border_color(hsla(palette.theme.color.border.strong))
        .bg(hsla(palette.theme.color.surface.sidebar).opacity(strength))
        .text_size(px(12.0))
        .text_color(palette.med())
}

/// Lets a pill in at the top of the map.
fn dropped(id: impl Into<ElementId>, takes: Duration, pill: impl IntoElement) -> impl IntoElement {
    let animation = Animation::new(takes).with_easing(curve(COMES));
    div()
        .absolute()
        .top(px(14.0))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(pill)
        .with_animation(id, animation, |place, come| {
            place.opacity(come).top(px(14.0 - DROP * (1.0 - come)))
        })
}

/// Fleetify's three lines.
fn mark(across: f32, color: Hsla) -> impl IntoElement {
    const LINES: [(f32, f32, f32); 3] = [(18.0, 4.0, 1.0), (11.0, 10.5, 0.85), (7.0, 17.0, 0.7)];
    let canvas = gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let grid = across / 24.0;
            for (width, top, opacity) in LINES {
                let at = Bounds {
                    origin: bounds.origin + gpui::point(px(3.0 * grid), px(top * grid)),
                    size: gpui::size(px(width * grid), px(3.0 * grid)),
                };
                let line = fill(at, color.opacity(opacity)).corner_radii(px(1.5 * grid));
                window.paint_quad(line);
            }
        },
    );
    div().flex_none().size(px(across)).child(canvas.size_full())
}

fn says(summary: &SideSummary, s: f32, palette: Palette) -> Div {
    let colors = &palette.theme.color;
    let m = |of: f32| px(of * s);
    let plural = |count: usize| if count == 1 { "" } else { "s" };
    let projects = summary.projects.len();
    let head = div()
        .flex()
        .items_end()
        .gap(m(8.0))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(label(format!("{projects} project{}", plural(projects)))),
        )
        .child(
            div()
                .text_size(m(11.0))
                .text_color(palette.ghost())
                .child(label(format!(
                    "{} agent{}",
                    summary.agents,
                    plural(summary.agents)
                ))),
        );
    let sums = [
        (
            summary.needs,
            if summary.needs == 1 {
                "needs you"
            } else {
                "need you"
            },
            colored(AMBER),
        ),
        (summary.failed, "failed", colored(RED)),
        (summary.working, "working", palette.dim()),
    ];
    let sums: Vec<_> = sums.into_iter().filter(|(count, ..)| *count > 0).collect();
    let sums = (!sums.is_empty()).then(|| {
        let sum = |(count, what, color): (usize, &str, Hsla)| {
            div()
                .text_color(color)
                .child(label(format!("{count} {what}")))
        };
        div()
            .flex()
            .flex_wrap()
            .gap_x(m(10.0))
            .gap_y(m(2.0))
            .mt(m(3.0))
            .text_size(m(11.0))
            .children(sums.into_iter().map(sum))
    });
    let rows = summary.projects.iter().take(SAYS_MOST);
    let rows = rows.map(|(name, state, count)| {
        let dot = match state {
            NodeState::Needs => colored(AMBER),
            NodeState::Failed => colored(RED),
            NodeState::Working => palette.high(),
            NodeState::Done => palette.fg(0.3),
        };
        div()
            .flex()
            .items_center()
            .gap(m(8.0))
            .mt(m(7.0))
            .child(div().flex_none().size(m(6.0)).rounded_full().bg(dot))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .child(label(name.clone()).cut()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(m(11.0))
                    .text_color(palette.ghost())
                    .child(label(count.to_string()).tabular()),
            )
    });
    div()
        .w(m(SAYS_W))
        .px(m(12.0))
        .py(m(10.0))
        .rounded(m(12.0))
        .border_1()
        .border_color(palette.fg(0.1))
        .bg(mixed(colors.surface.card, colors.text.primary, 0.04))
        .shadow(vec![cast(
            gpui::black().opacity(0.75),
            [0.0, 18.0 * s],
            40.0 * s,
            -16.0 * s,
        )])
        .text_size(m(12.0))
        .text_color(palette.med())
        .child(head)
        .children(sums)
        .children(rows)
        .child(
            div()
                .mt(m(9.0))
                .pt(m(8.0))
                .border_t_1()
                .border_color(palette.fg(0.07))
                .text_size(m(10.5))
                .text_color(palette.ghost())
                .child(label("Click to bring this side into view")),
        )
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let up = self.up(palette, window, cx);
        let station = self.station(palette, window, cx);
        let chips = self.chips(palette, window, cx);
        let (meanwhile, said) = {
            let scene = self.scene.read(cx);
            (scene.meanwhile, scene.said.clone())
        };
        let meanwhile = meanwhile.map(|all| self.meanwhile(all, palette, cx));
        let said = said.map(|what| self.said(what, palette));
        div()
            .size_full()
            .children(up)
            .children(chips)
            .children(station)
            .children(meanwhile)
            .children(said)
    }
}
