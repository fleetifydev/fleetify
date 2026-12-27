//! What lies under the cards: the lines, the stations where they part, and
//! the hub. While agents work it is always moving, so it is a view of its own.

use std::collections::HashMap;
use std::time::Duration;

use fleetify_tokens::{Color, CubicBezier};
use fleetify_viewmodel::fleet::layout::{NodeState, Side};
use fleetify_viewmodel::fleet::lines::{Course, Line, Piece, Point, HUB_MIDDLE};
use fleetify_viewmodel::fleet::map::Node;
use gpui::{
    canvas, div, fill, font, prelude::*, px, quad, relative, Animation, AnimationExt as _, App,
    BorderStyle, Bounds, BoxShadow, Context, Entity, FontWeight, Hsla, PathBuilder, Pixels, Render,
    Window,
};

use super::length;
use super::scene::{Scene, Spot, HUB};
use crate::assets::system_ui;
use crate::launch::way_in::{Page, WayIn};
use crate::theme::{curve, hsla, mixed, palette, Palette};
use crate::ui::text::{label, width_of};

/// How much of the text's colour a line has, over the page's.
const SPINE: f32 = 0.30;
const TRUNK: f32 = 0.22;
const URGENT: f32 = 0.24;
const QUIET: f32 = 0.14;
const LIT: f32 = 0.62;
/// While an agent works its line breathes between these.
const BREATH: (f32, f32) = (0.22, 0.4);
const BREATH_MS: f64 = 3600.0;
const LINE_MS: f64 = 500.0;
/// How strong the lines are while a filter leaves cards out.
const FILTERED: f32 = 0.3;
const FILTERED_MS: f64 = 300.0;

/// A station: its ring's radius and line, its colour at rest, and how much
/// larger it is under the pointer and pressed.
const RING: (f64, f64) = (4.0, 1.5);
const STATION: f32 = 0.38;
const STATION_MS: f64 = 250.0;
const STATION_HOVERED: f32 = 1.3;

/// The hub's mark: how wide each line is and how high it is on a grid of 24,
/// how strong, and when it starts to draw itself and to wave.
const MARK: f64 = 30.0;
const BARS: [Bar; 3] = [
    Bar {
        w: 18.0,
        y: 4.0,
        opacity: 1.0,
        comes_at: 50.0,
        waves_at: 1400.0,
        hovered: 1.0,
    },
    Bar {
        w: 11.0,
        y: 10.5,
        opacity: 0.85,
        comes_at: 160.0,
        waves_at: 1800.0,
        hovered: 1.2,
    },
    Bar {
        w: 7.0,
        y: 17.0,
        opacity: 0.7,
        comes_at: 270.0,
        waves_at: 2200.0,
        hovered: 1.45,
    },
];
const BAR_MS: f64 = 1000.0;
const WAVE_MS: f64 = 4800.0;
const GROW_MS: f64 = 450.0;
/// The name beside it.
const WORD: &str = "Fleetify";
const WORD_SIZE: f64 = 21.0;
const WORD_SPACING: f32 = -0.025;
const WORD_AT: f64 = 300.0;
const WORD_MS: f64 = 800.0;
const GAP: f64 = 9.0;
const PRESSED: f32 = 0.97;
/// The light around it while it is selected: how strong, how far, and how much
/// of the name's box its letters fill.
const GLOW: f32 = 0.22;
const GLOW_BLUR: f64 = 10.0;
const GLOW_MS: f64 = 300.0;
const LETTERS: f32 = 0.45;

const EASE: CubicBezier = CubicBezier {
    x1: 0.25,
    y1: 0.1,
    x2: 0.25,
    y2: 1.0,
};
const EASE_IN_OUT: CubicBezier = CubicBezier {
    x1: 0.42,
    y1: 0.0,
    x2: 0.58,
    y2: 1.0,
};
const DRAWN: CubicBezier = CubicBezier {
    x1: 0.22,
    y1: 0.9,
    x2: 0.24,
    y2: 1.0,
};
const SPRUNG: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.8,
    x2: 0.2,
    y2: 1.0,
};

struct Bar {
    w: f64,
    y: f64,
    opacity: f32,
    comes_at: f64,
    waves_at: f64,
    hovered: f32,
}

/// A value on its way to another.
#[derive(Clone, Copy)]
struct Change {
    from: f32,
    to: f32,
    since: f64,
}

impl Change {
    fn at(&self, now: f64, takes: f64, along: CubicBezier) -> f32 {
        let u = ((now - self.since) / takes).clamp(0.0, 1.0) as f32;
        self.from + (self.to - self.from) * curve(along)(u)
    }
}

/// The values that change over time, by what they are of.
#[derive(Default)]
struct Changes {
    lines: HashMap<Line, Change>,
    stations: HashMap<Side, Change>,
    bars: [Option<Change>; 3],
    press: Option<Change>,
    glow: Option<Change>,
    filtered: Option<Change>,
    is_moving: bool,
}

/// One step of a value towards `to`. It starts there.
fn step(
    kept: &mut Option<Change>,
    to: f32,
    (now, takes): (f64, f64),
    along: CubicBezier,
    is_moving: &mut bool,
) -> f32 {
    let change = kept.get_or_insert(Change {
        from: to,
        to,
        since: now - takes,
    });
    if change.to != to {
        *change = Change {
            from: change.at(now, takes, along),
            to,
            since: now,
        };
    }
    *is_moving |= now - change.since < takes;
    change.at(now, takes, along)
}

/// A line as it is drawn, on the map.
struct Stroke {
    course: Course,
    width: f64,
    color: Hsla,
}

struct Station {
    at: Point,
    scale: f64,
    color: Hsla,
    opacity: f32,
}

pub struct Wires {
    scene: Entity<Scene>,
    changes: Changes,
}

impl Wires {
    pub fn new(scene: Entity<Scene>, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |_, _, cx| cx.notify()).detach();
        Self {
            scene,
            changes: Changes::default(),
        }
    }

    fn strokes(&mut self, now: f64, palette: Palette, cx: &App) -> Vec<Stroke> {
        let scene = self.scene.read(cx);
        let map = &scene.map;
        let colors = &palette.theme.color;
        let mix = |share: f32| mixed(colors.surface.page, colors.text.primary, share);
        let breath = if cx.reduce_motion() {
            BREATH.0
        } else {
            let u = (now / BREATH_MS).fract() * 2.0;
            let u = if u < 1.0 { u } else { 2.0 - u };
            BREATH.0 + (BREATH.1 - BREATH.0) * curve(EASE_IN_OUT)(u as f32)
        };
        let strength = if scene.filter.is_some() {
            FILTERED
        } else {
            1.0
        };
        let strength = step(
            &mut self.changes.filtered,
            strength,
            (now, FILTERED_MS),
            EASE,
            &mut self.changes.is_moving,
        );
        let project = |key: &str| {
            let column = map.columns().iter().find(|column| column.key == key);
            column.map_or(NodeState::Done, |c| map.project_state(&c.project))
        };
        let session = |id: &str| {
            let mut rows = map.columns().iter().flat_map(|column| &column.rows);
            let row = rows.find(|row| row.id == id);
            row.map_or(NodeState::Done, |row| row.state)
        };
        let mut strokes: Vec<(u8, bool, u8, Stroke)> = Vec::new();
        self.changes
            .lines
            .retain(|line, _| scene.lines.lines.iter().any(|(kept, _)| kept == line));
        for (line, course) in &scene.lines.lines {
            let is_lit = scene.lit.lines.contains(line);
            let (order, state, width) = match line {
                Line::Root(key) => (0, Some(project(key)), 1.2),
                Line::Spine(_) => (1, None, 1.2),
                Line::Trunk(_) => (2, None, 1.2),
                Line::Branch(id) => (3, Some(session(id)), 1.0),
                Line::Fold(_) => (3, Some(NodeState::Done), 1.0),
            };
            let rest = match (line, state) {
                (Line::Spine(_), _) => SPINE,
                (_, None) => TRUNK,
                (_, Some(NodeState::Needs | NodeState::Failed)) => URGENT,
                (_, Some(NodeState::Working)) => breath,
                (_, Some(NodeState::Done)) => QUIET,
            };
            let is_breathing = state == Some(NodeState::Working) && !is_lit;
            let share = if is_breathing {
                self.changes.lines.remove(line);
                breath
            } else {
                let mut kept = self.changes.lines.get(line).copied();
                let to = if is_lit { LIT } else { rest };
                let moving = &mut self.changes.is_moving;
                let share = step(&mut kept, to, (now, LINE_MS), EASE, moving);
                self.changes
                    .lines
                    .extend(kept.map(|kept| (line.clone(), kept)));
                share
            };
            let stroke = Stroke {
                course: course.cut(scene.motion.drawn(line, now)),
                width,
                color: mix(share).opacity(strength),
            };
            // Among the roots, what is lit lies over the others, and the quiet
            // ones over the rest.
            let is_root = order == 0;
            let rank = state.filter(|_| is_root).map_or(0, NodeState::rank);
            strokes.push((order, is_lit && is_root, rank, stroke));
        }
        strokes.sort_by_key(|(order, is_lit, rank, _)| (*order, *is_lit, *rank));
        strokes.into_iter().map(|(.., stroke)| stroke).collect()
    }

    fn stations(&mut self, now: f64, palette: Palette, cx: &App) -> Vec<Station> {
        let scene = self.scene.read(cx);
        let colors = &palette.theme.color;
        let placement = scene.map.placement();
        let stations = scene.lines.stations.iter().map(|(side, at)| {
            let is_hovered = scene.hover == Some(Spot::Station(*side));
            let mut kept = self.changes.stations.get(side).copied();
            let to = f32::from(u8::from(is_hovered));
            let moving = &mut self.changes.is_moving;
            let hovered = step(&mut kept, to, (now, STATION_MS), SPRUNG, moving);
            self.changes.stations.extend(kept.map(|kept| (*side, kept)));
            let columns = scene.map.columns().iter();
            let keys = columns
                .filter(|c| placement.is_some_and(|p| p.sides.get(&c.key) == Some(side)))
                .map(|column| column.key.as_str());
            let share = STATION + (LIT - STATION) * hovered;
            Station {
                at: *at,
                scale: f64::from(1.0 + (STATION_HOVERED - 1.0) * hovered),
                color: mixed(colors.surface.page, colors.text.primary, share),
                opacity: scene.motion.station(keys, now) as f32,
            }
        });
        stations.collect()
    }

    /// The hub's mark and name.
    fn hub(
        &mut self,
        now: f64,
        palette: Palette,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement> {
        let scene = self.scene.read(cx);
        let look = scene.motion.look(&Node::Hub, now);
        let hub = scene.in_view(scene.place(&Node::Hub)?);
        let still = cx.reduce_motion();
        let is_hovered = scene.hover == Some(Spot::Node(Node::Hub));
        let is_pressed = scene.is_hub_pressed();
        let is_selected = scene.selection.current() == Some(&Node::Hub);
        let works = scene.is_working() && !still;
        let moving = &mut self.changes.is_moving;

        let press = if is_pressed { PRESSED } else { 1.0 };
        let press = step(
            &mut self.changes.press,
            press,
            (now, STATION_MS),
            SPRUNG,
            moving,
        );
        let glow = if is_selected { GLOW } else { 0.0 };
        let glow = step(&mut self.changes.glow, glow, (now, GLOW_MS), EASE, moving);
        let shown = look.opacity as f32;
        let k = scene.camera().2 * look.scale * f64::from(press);
        let middle = (hub.x + hub.w / 2.0, hub.y + hub.h / 2.0);

        let mut family = font(system_ui(cx));
        family.weight = FontWeight::BOLD;
        let size = (WORD_SIZE * k) as f32;
        let spacing = WORD_SPACING * size * WORD.len() as f32;
        let word = f64::from(width_of(WORD, family, size, window) + spacing);
        let left = middle.0 - ((MARK + GAP) * k + word) / 2.0;
        let top = middle.1 - (HUB.h / 2.0) * k;
        let line = top + HUB_MIDDLE * k;

        let since = |at: f64, takes: f64| {
            if still {
                1.0
            } else {
                ((now - at) / takes).clamp(0.0, 1.0) as f32
            }
        };
        let grid = MARK / 24.0 * k;
        let mut bars = Vec::with_capacity(BARS.len());
        for (bar, kept) in BARS.iter().zip(&mut self.changes.bars) {
            let to = if is_hovered { bar.hovered } else { 1.0 };
            let wider = step(kept, to, (now, GROW_MS), SPRUNG, moving);
            let come = curve(DRAWN)(since(bar.comes_at, BAR_MS));
            *moving |= come < 1.0;
            let past = now - bar.waves_at;
            let wave = if works && past > 0.0 {
                let u = (past / WAVE_MS).fract() as f32;
                let along = curve(EASE_IN_OUT);
                let u = if u < 0.45 {
                    along(u / 0.45)
                } else {
                    1.0 - along((u - 0.45) / 0.55)
                };
                1.0 - 0.28 * u
            } else {
                1.0
            };
            let h = 3.0 * grid;
            let at = Bounds {
                origin: gpui::point(
                    length(left + 3.0 * grid),
                    length(line - MARK / 2.0 * k + bar.y * grid),
                ),
                size: gpui::size(length(bar.w * grid * f64::from(come * wider)), length(h)),
            };
            let color = palette.high().opacity(bar.opacity * come * wave * shown);
            bars.push((at, length(h / 2.0), color));
        }
        let letters = Bounds {
            origin: gpui::point(
                length(left + (MARK + GAP) * k),
                length(line - WORD_SIZE * 0.36 * k),
            ),
            size: gpui::size(length(word), length(WORD_SIZE * 0.72 * k)),
        };
        let light = move |strength: f32| BoxShadow {
            color: palette.high().opacity(glow * strength * shown),
            offset: gpui::point(px(0.0), px(0.0)),
            blur_radius: length(GLOW_BLUR * k),
            spread_radius: px(0.0),
            inset: false,
        };
        let mark = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                if glow > 0.0 {
                    let mut around = |mut at: Bounds<Pixels>, strength: f32| {
                        at.origin += bounds.origin;
                        window.paint_drop_shadows(at, px(0.0).into(), &[light(strength)]);
                    };
                    around(letters, LETTERS);
                    for (at, _, color) in &bars {
                        around(*at, color.a);
                    }
                }
                for (mut at, radius, color) in bars {
                    at.origin += bounds.origin;
                    window.paint_quad(fill(at, color).corner_radii(radius));
                }
            },
        )
        .absolute()
        .inset_0();

        let come = curve(DRAWN)(since(WORD_AT, WORD_MS));
        *moving |= come < 1.0;
        let name = div()
            .absolute()
            .left(length(left + (MARK + GAP) * k) - px((1.0 - come) * 6.0 * k as f32))
            .top(length(line) - px(size / 2.0))
            .w(px(if come < 1.0 {
                word as f32 * come
            } else {
                word as f32 + 2.0
            }))
            .overflow_hidden()
            .font_family(system_ui(cx))
            .font_weight(FontWeight::BOLD)
            .text_size(px(size))
            .line_height(relative(1.3))
            .mt(px(-size * 0.15))
            .text_color(palette.high().opacity(come * shown))
            .flex()
            .child(label(WORD).spacing(WORD_SPACING));
        let way = scene.way_in(cx);
        let place = way.as_ref().map(|way| {
            div()
                .absolute()
                .left(length(left))
                .top(length(line - MARK / 2.0 * k))
                .w(length((MARK + GAP) * k + word))
                .h(length(MARK * k))
                .child(way.lands_on(Page::Map))
        });
        let has_landed = way.as_ref().is_none_or(WayIn::has_landed);
        let hub = div()
            .absolute()
            .inset_0()
            .opacity(if has_landed { 1.0 } else { 0.0 });
        Some(hub.child(mark).child(name).children(place))
    }
}

/// Draws the lines and the stations over the map's view, whose camera is
/// `(x, y, s)`.
fn paint(
    bounds: Bounds<Pixels>,
    (x, y, s): (f64, f64, f64),
    strokes: &[Stroke],
    stations: &[Station],
    page: Color,
    window: &mut Window,
) {
    let on = |at: Point| bounds.origin + gpui::point(length(at.0 * s + x), length(at.1 * s + y));
    for stroke in strokes
        .iter()
        .filter(|stroke| !stroke.course.pieces.is_empty())
    {
        let mut path = PathBuilder::stroke(length(stroke.width * s));
        path.move_to(on(stroke.course.from));
        for piece in &stroke.course.pieces {
            match *piece {
                Piece::Straight(to) => path.line_to(on(to)),
                Piece::Bend { by, to } => path.curve_to(on(to), on(by)),
            }
        }
        match path.build() {
            Ok(path) => window.paint_path(path, stroke.color),
            Err(error) => tracing::debug!(%error, "couldn't draw a line of the map"),
        }
    }
    for station in stations {
        let (radius, line) = (RING.0 * station.scale * s, RING.1 * station.scale * s);
        let radius = radius + line / 2.0;
        let across = length(radius * 2.0);
        let corner = on(station.at) - gpui::point(length(radius), length(radius));
        window.paint_quad(quad(
            Bounds::new(corner, gpui::size(across, across)),
            length(radius),
            hsla(page).opacity(station.opacity),
            length(line),
            station.color.opacity(station.opacity),
            BorderStyle::Solid,
        ));
    }
}

impl Render for Wires {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let now = self.scene.read(cx).now();
        self.changes.is_moving = false;
        let strokes = self.strokes(now, palette, cx);
        let stations = self.stations(now, palette, cx);
        let hub = self.hub(now, palette, window, cx);
        let scene = self.scene.read(cx);
        let camera = scene.camera();
        let breathes = scene.is_working() && !cx.reduce_motion();
        let page = palette.theme.color.surface.page;
        let under = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                paint(bounds, camera, &strokes, &stations, page, window);
            },
        )
        .absolute()
        .inset_0();
        if self.changes.is_moving {
            window.request_animation_frame();
        }
        let whole = div().size_full().child(under).children(hub);
        if !breathes || self.changes.is_moving {
            return whole.into_any_element();
        }
        // The lines breathe so slowly that these frames are enough.
        let animation = Animation::new(Duration::from_millis(3600))
            .repeat()
            .with_max_fps(30.0);
        whole
            .with_animation("breath", animation, |whole, _| whole)
            .into_any_element()
    }
}
