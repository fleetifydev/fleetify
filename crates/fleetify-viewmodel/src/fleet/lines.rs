//! The lines of Metro's map (`fleet-roots.tsx`): from the hub one line runs to
//! a station on each side, and from there one to every stack, whose cards hang
//! off a trunk.
//!
//! They are worked out from where the nodes are at the moment, so they follow
//! while those move. Only the station stays: it is where the placement has it.

use std::collections::HashSet;

use super::layout::{Placed, Placement, Side, TreeColumn, SIDES};
use super::map::Node;

/// A corner's radius.
const BEND: f64 = 12.0;
/// Where the middle of the hub's lockup is, from its top, and how far its
/// sides reach.
pub const HUB_MIDDLE: f64 = 20.0;
const HUB_HALF: f64 = 76.0;

pub type Point = (f64, f64);

/// One line of the map.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Line {
    /// From the hub to a side's station.
    Spine(Side),
    /// From the station to a stack, by its key.
    Root(String),
    /// Down a stack.
    Trunk(String),
    /// From the trunk to a session's card.
    Branch(String),
    /// From the trunk to the row of finished sessions.
    Fold(String),
}

/// A line's course.
#[derive(Debug, Clone, PartialEq)]
pub struct Course {
    pub from: Point,
    pub pieces: Vec<Piece>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece {
    Straight(Point),
    /// A quadratic curve that heads for `by`.
    Bend {
        by: Point,
        to: Point,
    },
}

impl Piece {
    fn end(self) -> Point {
        match self {
            Self::Straight(to) | Self::Bend { to, .. } => to,
        }
    }

    fn length(self, from: Point) -> f64 {
        match self {
            Self::Straight(to) => distance(from, to),
            // A corner is near enough to what eight chords measure.
            Self::Bend { by, to } => {
                let at = |k: u32| on_bend(from, by, to, f64::from(k) / 8.0);
                (0..8).map(|k| distance(at(k), at(k + 1))).sum()
            }
        }
    }
}

fn distance(a: Point, b: Point) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

fn between(a: Point, b: Point, u: f64) -> Point {
    (a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u)
}

fn on_bend(from: Point, by: Point, to: Point, u: f64) -> Point {
    between(between(from, by, u), between(by, to, u), u)
}

impl Course {
    fn straight(from: Point, to: Point) -> Self {
        Self {
            from,
            pieces: vec![Piece::Straight(to)],
        }
    }

    /// Through `points` with rounded corners.
    fn through(points: &[Point]) -> Self {
        let mut kept: Vec<Point> = Vec::with_capacity(points.len());
        for (at, point) in points.iter().enumerate() {
            if at == 0 || distance(points[at - 1], *point) > 0.5 {
                kept.push(*point);
            }
        }
        let mut pieces = Vec::with_capacity(kept.len() * 2);
        for corner in kept.windows(3) {
            let (before, here, after) = (corner[0], corner[1], corner[2]);
            let (into, out) = (distance(before, here), distance(here, after));
            let radius = BEND.min(into / 2.0).min(out / 2.0);
            if radius < 0.5 {
                pieces.push(Piece::Straight(here));
                continue;
            }
            pieces.push(Piece::Straight(between(here, before, radius / into)));
            pieces.push(Piece::Bend {
                by: here,
                to: between(here, after, radius / out),
            });
        }
        if let [_, .., last] = kept[..] {
            pieces.push(Piece::Straight(last));
        }
        Self {
            from: kept[0],
            pieces,
        }
    }

    /// The first `share` of it, by its length.
    #[must_use]
    pub fn cut(&self, share: f64) -> Self {
        if share >= 1.0 {
            return self.clone();
        }
        let mut at = self.from;
        let lengths: Vec<f64> = self
            .pieces
            .iter()
            .map(|piece| {
                let length = piece.length(at);
                at = piece.end();
                length
            })
            .collect();
        let mut left = lengths.iter().sum::<f64>() * share.max(0.0);
        let mut cut = Self {
            from: self.from,
            pieces: Vec::new(),
        };
        let mut at = self.from;
        for (piece, length) in self.pieces.iter().zip(lengths) {
            if left <= 0.0 {
                break;
            }
            let u = if length > 0.0 {
                (left / length).min(1.0)
            } else {
                1.0
            };
            cut.pieces.push(match *piece {
                Piece::Straight(to) => Piece::Straight(between(at, to, u)),
                Piece::Bend { by, to } => Piece::Bend {
                    by: between(at, by, u),
                    to: on_bend(at, by, to, u),
                },
            });
            left -= length;
            at = piece.end();
        }
        cut
    }
}

/// All the lines, and the stations.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lines {
    pub lines: Vec<(Line, Course)>,
    pub stations: Vec<(Side, Point)>,
}

/// Where a line meets a card.
fn attach(at: &Placed) -> f64 {
    at.y + (at.h / 2.0).min(17.0)
}

/// The lines of the map while its nodes are `at` where they are. `merged` has
/// the stacks whose card stands for its project too.
pub fn lines(
    columns: &[TreeColumn],
    placement: &Placement,
    merged: &HashSet<String>,
    at: impl Fn(&Node) -> Option<Placed>,
) -> Lines {
    let mut all = Lines::default();
    let Some(hub) = at(&Node::Hub) else {
        return all;
    };
    let middle = (hub.x + hub.w / 2.0, hub.y + HUB_MIDDLE);
    for side in SIDES {
        let is_left = side == Side::Left;
        // Away from the hub.
        let out = if is_left { -1.0 } else { 1.0 };
        let inner = |at: &Placed| if is_left { at.x + at.w } else { at.x };
        let on_side = |column: &&TreeColumn| placement.sides.get(&column.key) == Some(&side);
        let columns: Vec<_> = columns.iter().filter(on_side).collect();

        let heads = columns.iter().filter_map(|c| placement.heads.get(&c.key));
        // The nearest of the stacks.
        let near = heads.map(inner).reduce(|a, b| match is_left {
            true => a.max(b),
            false => a.min(b),
        });
        let Some(near) = near else {
            continue;
        };
        let edge = middle.0 + out * HUB_HALF;
        let station = (edge + (near - edge) * 0.4, middle.1);
        all.stations.push((side, station));
        all.lines.push((
            Line::Spine(side),
            Course::straight((edge, middle.1), station),
        ));

        for column in columns {
            let key = &column.key;
            let Some(head) = at(&Node::Head(key.clone())) else {
                continue;
            };
            let single = column.rows.first().filter(|_| merged.contains(key));
            let single = single.and_then(|row| at(&Node::Card(row.id.clone())));
            let end = match &single {
                Some(card) => (inner(card), attach(card)),
                None => (inner(&head), head.y + head.h / 2.0),
            };
            let depth = placement.columns.get(key).copied().unwrap_or(0);
            let gutter = placement.gutters.get(key).filter(|_| depth > 0);
            let root = match gutter {
                // Always over the top: every line to an outer stack goes the
                // same way round, so the inner one is edged on one side only.
                Some(gutter) => Course::through(&[
                    station,
                    (station.0, placement.band),
                    (*gutter, placement.band),
                    (*gutter, end.1),
                    end,
                ]),
                None => Course::through(&[station, (station.0, end.1), end]),
            };
            all.lines.push((Line::Root(key.clone()), root));
            if single.is_some() {
                continue;
            }

            let trunk = inner(&head) + out * 10.0;
            let branch = |to: &Placed| {
                let y = attach(to);
                let course = Course {
                    from: (trunk, y - BEND),
                    pieces: vec![
                        Piece::Bend {
                            by: (trunk, y),
                            to: (trunk + out * BEND, y),
                        },
                        Piece::Straight((inner(to), y)),
                    ],
                };
                (y, course)
            };
            let mut last = None;
            for row in &column.rows {
                if let Some(card) = at(&Node::Card(row.id.clone())) {
                    let (y, course) = branch(&card);
                    last = Some(y);
                    all.lines.push((Line::Branch(row.id.clone()), course));
                }
            }
            if let Some(fold) = at(&Node::Fold(key.clone())) {
                let (y, course) = branch(&fold);
                last = Some(y);
                all.lines.push((Line::Fold(key.clone()), course));
            }
            if let Some(last) = last {
                let top = (trunk, head.y + head.h + 3.0);
                let course = Course::straight(top, (trunk, last - BEND));
                all.lines.push((Line::Trunk(key.clone()), course));
            }
        }
    }
    all
}

/// What comes forward while the pointer rests somewhere: its way to the hub,
/// or everything on a station's side.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lit {
    pub nodes: HashSet<Node>,
    pub lines: HashSet<Line>,
}

impl Lit {
    /// For the pointer on a node.
    pub fn by_node(node: &Node, columns: &[TreeColumn]) -> Self {
        let mut lit = Self::default();
        lit.nodes.insert(Node::Hub);
        for column in columns {
            if matches!(node, Node::Head(key) if *key == column.key) {
                lit.stack(column);
            }
            let row = column
                .rows
                .iter()
                .find(|row| matches!(node, Node::Card(id) if *id == row.id));
            if let Some(row) = row {
                let key = &column.key;
                lit.nodes.insert(Node::Head(key.clone()));
                lit.nodes.insert(Node::Card(row.id.clone()));
                lit.lines.extend([
                    Line::Root(key.clone()),
                    Line::Trunk(key.clone()),
                    Line::Branch(row.id.clone()),
                ]);
            }
        }
        lit
    }

    /// For the pointer on a side's station.
    pub fn by_station(side: Side, columns: &[TreeColumn], placement: &Placement) -> Self {
        let mut lit = Self::default();
        lit.nodes.insert(Node::Hub);
        for column in columns {
            if placement.sides.get(&column.key) == Some(&side) {
                lit.stack(column);
            }
        }
        lit
    }

    fn stack(&mut self, column: &TreeColumn) {
        let key = &column.key;
        self.nodes.insert(Node::Head(key.clone()));
        self.lines
            .extend([Line::Root(key.clone()), Line::Trunk(key.clone())]);
        for row in &column.rows {
            self.nodes.insert(Node::Card(row.id.clone()));
            self.lines.insert(Line::Branch(row.id.clone()));
        }
    }
}
