//! How what lies under the cards looks from moment to moment: the lines, the
//! stations where they part, and the hub. A line breathes while its agent
//! works, and all else goes from one look to the next.

use std::collections::HashMap;

use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;

use super::layout::{NodeState, Side, TreeColumn};
use super::lines::{Course, Line, Point};
use super::map::Node;
use super::stage::{Spot, Stage};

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

/// A station's ring: its radius and its line, px of the map.
pub const RING: (f64, f64) = (4.0, 1.5);
/// Its colour at rest, and how much larger it is under the pointer.
const STATION: f32 = 0.38;
const STATION_MS: f64 = 250.0;
const STATION_HOVERED: f32 = 1.3;

/// How large the hub's mark is, px of the map. It is drawn on a grid of
/// [`GRID`].
pub const MARK: f64 = 30.0;
pub const GRID: f64 = 24.0;
/// How high a line of it is, and where it starts, on that grid.
pub const BAR: (f64, f64) = (3.0, 3.0);
/// The name beside it, its size and its letters' spacing, and the space
/// between the two.
pub const WORD: &str = "Fleetify";
pub const WORD_SIZE: f64 = 21.0;
pub const WORD_SPACING: f32 = -0.025;
pub const GAP: f64 = 9.0;
/// The light around it while it is selected: how far it goes, and how much of
/// the name's box its letters fill.
pub const GLOW_BLUR: f64 = 10.0;
pub const LETTERS: f32 = 0.45;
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
const WORD_AT: f64 = 300.0;
const WORD_MS: f64 = 800.0;
const PRESSED: f32 = 0.97;
const GLOW: f32 = 0.22;
const GLOW_MS: f64 = 300.0;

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

/// A line of the hub's mark: how wide it is and how high it stands, how strong,
/// when it starts to draw itself and to wave, and how much wider it is under
/// the pointer.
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
        self.from + (self.to - self.from) * along.at(u)
    }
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
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub course: Course,
    pub width: f64,
    /// How much of the text's colour it has, over the page's.
    pub share: f32,
    pub opacity: f32,
}

/// A station as it is drawn: a ring, filled with the page's colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Station {
    pub at: Point,
    pub scale: f64,
    /// As a [`Stroke`]'s.
    pub share: f32,
    pub opacity: f32,
}

/// The hub's mark and name as they are drawn, around the middle of its node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HubLook {
    /// How much larger than the map it is.
    pub scale: f64,
    /// How strong all of it is.
    pub opacity: f32,
    /// The lines of its mark: how wide each one is and how high it stands on
    /// the mark's grid, and how strong.
    pub bars: [(f64, f64, f32); 3],
    /// How far its name has come.
    pub word: f32,
    /// How strong the light around it is.
    pub glow: f32,
}

/// All of it at a moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Wiring {
    /// In the order to draw them.
    pub strokes: Vec<Stroke>,
    pub stations: Vec<Station>,
    pub hub: HubLook,
}

/// The looks that change, by what they are of.
#[derive(Default)]
pub struct Wires {
    lines: HashMap<Line, Change>,
    stations: HashMap<Side, Change>,
    bars: [Option<Change>; 3],
    press: Option<Change>,
    glow: Option<Change>,
    filtered: Option<Change>,
    is_moving: bool,
}

impl Wires {
    /// How it all looks at `now`. While [`is_moving`](Self::is_moving) says so
    /// it has to be asked again for the next frame, and else, while an agent
    /// works, about thirty times a second.
    pub fn at<R: Fn(&str, bool) -> f64>(&mut self, stage: &Stage<R>, now: f64) -> Wiring {
        self.is_moving = false;
        Wiring {
            strokes: self.strokes(stage, now),
            stations: self.stations(stage, now),
            hub: self.hub(stage, now),
        }
    }

    /// Whether something was still on its way when it was asked last.
    pub fn is_moving(&self) -> bool {
        self.is_moving
    }

    fn strokes<R: Fn(&str, bool) -> f64>(&mut self, stage: &Stage<R>, now: f64) -> Vec<Stroke> {
        let map = &stage.map;
        let breath = if stage.is_reduced() {
            BREATH.0
        } else {
            let u = (now / BREATH_MS).fract() * 2.0;
            let u = if u < 1.0 { u } else { 2.0 - u };
            BREATH.0 + (BREATH.1 - BREATH.0) * easing::EASE_IN_OUT.at(u as f32)
        };
        let opacity = step(
            &mut self.filtered,
            if stage.filter.is_some() {
                FILTERED
            } else {
                1.0
            },
            (now, FILTERED_MS),
            easing::EASE,
            &mut self.is_moving,
        );
        let project = |key: &str| {
            let column = stage.column(key);
            column.map_or(NodeState::Done, |c| map.project_state(&c.project))
        };
        let session = |id: &str| {
            let row = stage.rows().find(|row| row.id == id);
            row.map_or(NodeState::Done, |row| row.state)
        };
        let lines = &stage.lines.lines;
        self.lines
            .retain(|line, _| lines.iter().any(|(kept, _)| kept == line));
        let mut strokes: Vec<(u8, bool, u8, Stroke)> = Vec::with_capacity(lines.len());
        for (line, course) in lines {
            let is_lit = stage.lit.lines.contains(line);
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
            let share = if state == Some(NodeState::Working) && !is_lit {
                self.lines.remove(line);
                breath
            } else {
                let mut kept = self.lines.get(line).copied();
                let to = if is_lit { LIT } else { rest };
                let moving = &mut self.is_moving;
                let share = step(&mut kept, to, (now, LINE_MS), easing::EASE, moving);
                self.lines.extend(kept.map(|kept| (line.clone(), kept)));
                share
            };
            let stroke = Stroke {
                course: course.cut(stage.motion.drawn(line, now)),
                width,
                share,
                opacity,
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

    fn stations<R: Fn(&str, bool) -> f64>(&mut self, stage: &Stage<R>, now: f64) -> Vec<Station> {
        let placement = stage.map.placement();
        let stations = stage.lines.stations.iter().map(|(side, at)| {
            let is_hovered = stage.hover == Some(Spot::Station(*side));
            let mut kept = self.stations.get(side).copied();
            let to = f32::from(u8::from(is_hovered));
            let moving = &mut self.is_moving;
            let hovered = step(&mut kept, to, (now, STATION_MS), SPRUNG, moving);
            self.stations.extend(kept.map(|kept| (*side, kept)));
            let is_here = |column: &&TreeColumn| {
                placement.is_some_and(|place| place.sides.get(&column.key) == Some(side))
            };
            let columns = stage.map.columns().iter().filter(is_here);
            let keys = columns.map(|column| column.key.as_str());
            Station {
                at: *at,
                scale: f64::from(1.0 + (STATION_HOVERED - 1.0) * hovered),
                share: STATION + (LIT - STATION) * hovered,
                opacity: stage.motion.station(keys, now) as f32,
            }
        });
        stations.collect()
    }

    fn hub<R: Fn(&str, bool) -> f64>(&mut self, stage: &Stage<R>, now: f64) -> HubLook {
        let look = stage.motion.look(&Node::Hub, now);
        let is_still = stage.is_reduced();
        let is_hovered = stage.hover == Some(Spot::Node(Node::Hub));
        let is_selected = stage.selection.current() == Some(&Node::Hub);
        let waves = stage.is_working() && !is_still;
        let moving = &mut self.is_moving;

        let press = if stage.is_hub_pressed() { PRESSED } else { 1.0 };
        let press = step(&mut self.press, press, (now, STATION_MS), SPRUNG, moving);
        let glow = if is_selected { GLOW } else { 0.0 };
        let glow = step(&mut self.glow, glow, (now, GLOW_MS), easing::EASE, moving);
        // How far something has come that starts to at a moment.
        let mut come = |at: f64, takes: f64| {
            let u = if is_still {
                1.0
            } else {
                ((now - at) / takes).clamp(0.0, 1.0) as f32
            };
            *moving |= u < 1.0;
            DRAWN.at(u)
        };
        let word = come(WORD_AT, WORD_MS);
        let mut bars = [(0.0, 0.0, 0.0); 3];
        for (at, bar) in BARS.iter().enumerate() {
            let come = come(bar.comes_at, BAR_MS);
            let past = now - bar.waves_at;
            let wave = if waves && past > 0.0 {
                let u = (past / WAVE_MS).fract() as f32;
                let u = if u < 0.45 {
                    easing::EASE_IN_OUT.at(u / 0.45)
                } else {
                    1.0 - easing::EASE_IN_OUT.at((u - 0.45) / 0.55)
                };
                1.0 - 0.28 * u
            } else {
                1.0
            };
            bars[at] = (bar.w * f64::from(come), bar.y, bar.opacity * come * wave);
        }
        for ((width, ..), (bar, kept)) in bars.iter_mut().zip(BARS.iter().zip(&mut self.bars)) {
            let to = if is_hovered { bar.hovered } else { 1.0 };
            *width *= f64::from(step(kept, to, (now, GROW_MS), SPRUNG, &mut self.is_moving));
        }
        HubLook {
            scale: look.scale * f64::from(press),
            opacity: look.opacity as f32,
            bars,
            word,
            glow,
        }
    }
}
