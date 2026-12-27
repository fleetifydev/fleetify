//! How the map comes in and moves from one placement to the next
//! (`fleet-roots.tsx`): the nodes spring, the lines draw themselves.
//!
//! On the first show the hub arrives alone, then the lines grow out of it, the
//! first project's first. A project's name lands as its line gets there, and
//! each card as its own line reaches it. Times are milliseconds of a clock that
//! only goes forward.

use std::collections::{HashMap, HashSet};

use super::layout::{Placed, Placement, Side, SIDES};
use super::lines::Line;
use super::map::{placed, FleetMapVm, Node};

/// The opening: how long the hub takes, when the first line starts and each
/// one after it, how long a line takes, and the same for the cards of a stack.
const HUB: f64 = 620.0;
const ROOT_AT: f64 = 400.0;
const NEXT_ROOT: f64 = 110.0;
const ROOT: f64 = 780.0;
const NEXT_ROW: f64 = 90.0;
const BRANCH: f64 = 440.0;
/// How long a card or a name takes to come in.
const APPEAR: f64 = 480.0;
/// How far a card slides out from the hub's side as the map opens, px.
const SLIDE: f64 = 18.0;
/// How long a card's ring in its new colour takes.
pub const RING: f64 = 1100.0;

const STIFFNESS: f64 = 220.0;

/// How far from its place and how fast a node may be to count as there.
const NEAR: f64 = 0.2;
const SLOW: f64 = 2.0;

struct Moving {
    at: (f64, f64),
    speed: (f64, f64),
    to: (f64, f64),
    shows_at: f64,
    is_shown: bool,
    slide: f64,
}

struct Drawing {
    at: f64,
    takes: f64,
    is_done: bool,
}

/// How a node looks while it comes in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub opacity: f64,
    pub scale: f64,
    /// How far right of its place, px of the map.
    pub slide: f64,
}

impl Look {
    const THERE: Self = Self {
        opacity: 1.0,
        scale: 1.0,
        slide: 0.0,
    };
}

/// Where the map's nodes and lines are on their way to a [`Placement`].
pub struct Motion {
    /// For a user who asked for less motion: everything is in place at once.
    reduced: bool,
    nodes: HashMap<Node, Moving>,
    lines: HashMap<Line, Drawing>,
    /// When the opening is over. `None` before the first placement.
    opened: Option<f64>,
}

impl Motion {
    pub fn new(reduced: bool) -> Self {
        Self {
            reduced,
            nodes: HashMap::new(),
            lines: HashMap::new(),
            opened: None,
        }
    }

    /// Whether the user asks for less motion. What is on its way then is in
    /// place at once.
    pub(super) fn set_reduced(&mut self, reduced: bool) {
        self.reduced = reduced;
        if !reduced {
            return;
        }
        for moving in self.nodes.values_mut() {
            moving.at = moving.to;
            moving.speed = (0.0, 0.0);
            moving.is_shown = true;
        }
        for drawing in self.lines.values_mut() {
            drawing.is_done = true;
        }
    }

    /// Takes the map's new placement.
    pub fn lay_out(&mut self, map: &FleetMapVm, now: f64) {
        let Some(placement) = map.placement() else {
            return;
        };
        let is_first = self.opened.is_none();
        let mut wanted: Vec<Wanted> = vec![Wanted::hub()];
        let mut lines: Vec<(Line, f64, f64)> = Vec::new();
        let mut ends = 0.0_f64;
        for (at, column) in map.columns().iter().enumerate() {
            let key = &column.key;
            let head = Node::Head(key.clone());
            let root_at = ROOT_AT + at as f64 * NEXT_ROOT;
            let head_at = root_at + ROOT - 90.0;
            let row_at = |row: usize| head_at + 40.0 + row as f64 * NEXT_ROW;
            let slide = match placement.sides.get(key) {
                Some(Side::Left) => SLIDE,
                _ => -SLIDE,
            };
            lines.push((Line::Root(key.clone()), root_at, ROOT));
            lines.push((Line::Trunk(key.clone()), head_at, BRANCH));
            wanted.push(Wanted {
                node: head.clone(),
                shows_after: head_at,
                slide: 0.0,
                grows_from: None,
            });
            for (row, card) in column.rows.iter().enumerate() {
                lines.push((Line::Branch(card.id.clone()), row_at(row), BRANCH));
                let parent = card.parent.clone().map(Node::Card);
                wanted.push(Wanted {
                    node: Node::Card(card.id.clone()),
                    shows_after: row_at(row) + BRANCH - 70.0,
                    slide,
                    grows_from: parent.or_else(|| Some(head.clone())),
                });
            }
            let fold_at = row_at(column.rows.len());
            ends = ends.max(fold_at + BRANCH - 70.0);
            if map.folds(column) {
                lines.push((Line::Fold(key.clone()), fold_at, BRANCH));
                wanted.push(Wanted {
                    node: Node::Fold(key.clone()),
                    shows_after: fold_at + BRANCH - 70.0,
                    slide: 0.0,
                    grows_from: None,
                });
            }
        }

        let kept: HashSet<&Node> = wanted.iter().map(|wanted| &wanted.node).collect();
        self.nodes.retain(|node, _| kept.contains(node));
        for wanted in &wanted {
            let Some(to) = corner(placement, &wanted.node) else {
                continue;
            };
            if let Some(moving) = self.nodes.get_mut(&wanted.node) {
                moving.to = to;
                continue;
            }
            // On the first show a node waits at its own place for the line
            // that leads to it. Later it grows out of what it hangs from.
            let from = wanted.grows_from.as_ref().filter(|_| !is_first);
            let from = from.and_then(|node| corner(placement, node));
            let moving = Moving {
                at: from.unwrap_or(to),
                speed: (0.0, 0.0),
                to,
                shows_at: now + if is_first { wanted.shows_after } else { 0.0 },
                is_shown: self.reduced,
                slide: if is_first { wanted.slide } else { 0.0 },
            };
            self.nodes.insert(wanted.node.clone(), moving);
        }

        let spines = SIDES.map(|side| (Line::Spine(side), 0.0, 320.0));
        lines.extend(spines);
        let kept: HashSet<&Line> = lines.iter().map(|(line, ..)| line).collect();
        self.lines.retain(|line, _| kept.contains(line));
        for (line, after, takes) in lines {
            let later = match line {
                Line::Spine(_) => (0.0, 240.0),
                Line::Root(_) => (80.0, 640.0),
                _ => (80.0, 420.0),
            };
            let (after, takes) = if is_first { (after, takes) } else { later };
            self.lines.entry(line).or_insert(Drawing {
                at: now + after,
                takes,
                is_done: self.reduced,
            });
        }
        if is_first {
            self.opened = Some(now + ends + ROOT + 200.0);
        }
    }

    /// Moves on to `now`, `dt` seconds after the frame before. Says whether
    /// anything still moves, and so needs the next frame too.
    pub fn advance(&mut self, now: f64, dt: f64) -> bool {
        let dt = dt.min(1.0 / 30.0);
        let mut is_moving = false;
        for (node, moving) in &mut self.nodes {
            if self.reduced {
                moving.at = moving.to;
                continue;
            }
            if now >= moving.shows_at {
                let (x, vx) = spring(moving.at.0, moving.speed.0, moving.to.0, dt);
                let (y, vy) = spring(moving.at.1, moving.speed.1, moving.to.1, dt);
                moving.at = (x, y);
                moving.speed = (vx, vy);
            }
            let takes = if *node == Node::Hub { HUB } else { APPEAR };
            moving.is_shown |= now - moving.shows_at >= takes;
            is_moving |= !moving.is_shown || moving.at != moving.to;
        }
        for drawing in self.lines.values_mut() {
            drawing.is_done |= now - drawing.at >= drawing.takes;
            is_moving |= !drawing.is_done;
        }
        is_moving
    }

    /// The corner a node is at.
    pub fn at(&self, node: &Node) -> Option<(f64, f64)> {
        self.nodes.get(node).map(|moving| moving.at)
    }

    /// Where a node is, with the size its placement gives it.
    pub fn place(&self, node: &Node, placement: &Placement) -> Option<Placed> {
        let (x, y) = self.at(node)?;
        let size = placed(placement, node)?;
        Some(Placed { x, y, ..size })
    }

    /// Whether a node has come in.
    pub fn is_shown(&self, node: &Node) -> bool {
        self.nodes.get(node).is_some_and(|moving| moving.is_shown)
    }

    pub fn look(&self, node: &Node, now: f64) -> Look {
        let Some(moving) = self.nodes.get(node).filter(|moving| !moving.is_shown) else {
            return Look::THERE;
        };
        let since = (now - moving.shows_at).max(0.0);
        if *node == Node::Hub {
            let u = out_back(since / HUB);
            return Look {
                opacity: (u * 1.6).clamp(0.0, 1.0),
                scale: 0.55 + 0.45 * u,
                slide: 0.0,
            };
        }
        let u = ease(since / APPEAR);
        Look {
            opacity: u,
            scale: 0.96 + 0.04 * u,
            slide: moving.slide * (1.0 - u),
        }
    }

    /// How much of a line is drawn, of 1.
    pub fn drawn(&self, line: &Line, now: f64) -> f64 {
        let Some(drawing) = self.lines.get(line).filter(|drawing| !drawing.is_done) else {
            return 1.0;
        };
        let u = (now - drawing.at) / drawing.takes;
        if self.opened.is_some_and(|over| now < over) {
            ease_out(u)
        } else {
            ease_in_out(u)
        }
    }

    /// How much a side's station shows, of 1: it comes with the first line
    /// that leaves it, of the stacks in `keys`.
    pub fn station<'a>(&self, keys: impl Iterator<Item = &'a str>, now: f64) -> f64 {
        let mut first = f64::INFINITY;
        for key in keys {
            match self.lines.get(&Line::Root(key.to_owned())) {
                Some(drawing) if drawing.is_done => return 1.0,
                Some(drawing) => first = first.min(drawing.at),
                None => {}
            }
        }
        if first.is_finite() {
            ((now - first) / 260.0).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }
}

struct Wanted {
    node: Node,
    shows_after: f64,
    slide: f64,
    grows_from: Option<Node>,
}

impl Wanted {
    fn hub() -> Self {
        Self {
            node: Node::Hub,
            shows_after: 0.0,
            slide: 0.0,
            grows_from: None,
        }
    }
}

fn corner(placement: &Placement, node: &Node) -> Option<(f64, f64)> {
    placed(placement, node).map(|at| (at.x, at.y))
}

/// One step of a critically damped spring: quick, and it never overshoots.
fn spring(at: f64, speed: f64, to: f64, dt: f64) -> (f64, f64) {
    let damping = 2.0 * STIFFNESS.sqrt();
    let speed = speed + (STIFFNESS * (to - at) - damping * speed) * dt;
    let at = at + speed * dt;
    if (to - at).abs() < NEAR && speed.abs() < SLOW {
        (to, 0.0)
    } else {
        (at, speed)
    }
}

/// The ring around the selected card. It lands in place the first time, and
/// glides from one card to the next after that.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cursor {
    at: Option<Placed>,
    is_on: bool,
}

impl Cursor {
    /// Moves on by `dt` seconds towards `card`, or goes out without one. Says
    /// whether it is still under way.
    pub fn advance(&mut self, card: Option<Placed>, dt: f64, reduced: bool) -> bool {
        self.is_on = card.is_some();
        let Some(card) = card else {
            return false;
        };
        let at = match self.at {
            Some(at) if !reduced => at,
            _ => card,
        };
        let moved = 1.0 - (-dt * 12.0).exp();
        let sized = 1.0 - (-dt * 10.0).exp();
        let next = Placed {
            x: at.x + (card.x - at.x) * moved,
            y: at.y + (card.y - at.y) * moved,
            w: at.w + (card.w - at.w) * sized,
            h: at.h + (card.h - at.h) * sized,
        };
        let off = [
            card.x - next.x,
            card.y - next.y,
            card.w - next.w,
            card.h - next.h,
        ];
        let is_there = off.iter().all(|off| off.abs() < 0.3);
        self.at = Some(if is_there { card } else { next });
        !is_there
    }

    /// Where it was last.
    pub fn at(&self) -> Option<Placed> {
        self.at
    }

    pub fn is_on(&self) -> bool {
        self.is_on
    }
}

fn ease(u: f64) -> f64 {
    1.0 - (1.0 - u.clamp(0.0, 1.0)).powi(3)
}

fn ease_out(u: f64) -> f64 {
    1.0 - (1.0 - u.clamp(0.0, 1.0)).powf(2.4)
}

fn ease_in_out(u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    if u < 0.5 {
        4.0 * u.powi(3)
    } else {
        1.0 - (2.0 - 2.0 * u).powi(3) / 2.0
    }
}

/// Past its end and back.
fn out_back(u: f64) -> f64 {
    const PAST: f64 = 1.4;
    let u = u.clamp(0.0, 1.0) - 1.0;
    1.0 + (PAST + 1.0) * u.powi(3) + PAST * u.powi(2)
}
