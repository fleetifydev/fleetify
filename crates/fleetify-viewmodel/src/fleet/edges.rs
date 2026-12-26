//! The chips at the view's edges, which point at the sessions that wait for the
//! user out of sight.

use super::layout::{Placed, Size};
use super::lines::Point;

/// How far from the view's edges a chip stands, and from its corners where it
/// follows what it points at.
const LEFT: f64 = 24.0;
const TOP: f64 = 32.0;
const BOTTOM: f64 = 16.0;
const CORNER: f64 = 40.0;
/// Kept clear along the top.
const SAFE: f64 = 16.0;
/// A chip's border and padding, its arrow, the space between its parts, and how
/// wide it gets at most.
const AROUND: f64 = 20.0;
pub const ARROW: f32 = 11.0;
pub const GAP: f32 = 6.0;
const WIDEST: f64 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edge {
    Top,
    Right,
    Bottom,
    Left,
}

/// A session that waits, where its card is in the view.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub id: String,
    pub is_failed: bool,
    pub at: Placed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EdgeChip {
    pub edge: Edge,
    /// Where on the edge its sessions are, on average.
    at: Point,
    /// The sessions, the nearest first.
    pub sessions: Vec<String>,
    /// Every one of them broke, and none has a question.
    pub is_failed: bool,
}

impl EdgeChip {
    /// How wide a chip is whose name is `name` wide, and what says how many
    /// `more` there are.
    pub fn width(name: f64, more: Option<f64>) -> f64 {
        let more = more.map_or(0.0, |more| f64::from(GAP) + more);
        (AROUND + f64::from(ARROW + GAP) + name + more).min(WIDEST)
    }

    /// The chip's middle, for one `width` px wide in a view of this `size`,
    /// less what covers its bottom.
    pub fn middle(&self, width: f64, size: Size) -> Point {
        let along = |at: f64, from: f64, to: f64| at.min(to).max(from);
        let half = width / 2.0;
        let right = size.w - LEFT;
        let bottom = size.h - BOTTOM;
        let x = match self.edge {
            Edge::Left => LEFT + half,
            Edge::Right => right - half,
            _ => along(self.at.0, LEFT + half + CORNER, right - half - CORNER),
        };
        let y = match self.edge {
            Edge::Top => TOP,
            Edge::Bottom => bottom,
            _ => along(self.at.1, TOP + CORNER, bottom - CORNER),
        };
        (x, y)
    }
}

/// The chips for those of `waiting` that are out of sight, in a view of this
/// `size` less what covers its bottom, at this `zoom`.
pub fn chips(waiting: &[Waiting], size: Size, zoom: f64) -> Vec<EdgeChip> {
    let middle = (size.w / 2.0, SAFE + (size.h - SAFE) / 2.0);
    let (right, bottom) = (size.w - LEFT, size.h - BOTTOM);
    let mut found: Vec<(Edge, Point, f64, &Waiting)> = Vec::new();
    for one in waiting {
        let Placed { x, y, w, h } = one.at;
        let across = (x + w).min(size.w) - x.max(0.0);
        let down = (y + h).min(size.h) - y.max(SAFE);
        if across > 24.0 && down > 4.0 {
            continue;
        }
        // Towards the card, or the top of a tall one.
        let dx = x + w / 2.0 - middle.0;
        let dy = y + h.min(60.0 * zoom) / 2.0 - middle.1;
        let reach = |towards: f64, least: f64, most: f64, from: f64| match towards {
            0.0 => f64::INFINITY,
            _ if towards > 0.0 => (most - from) / towards,
            _ => (least - from) / towards,
        };
        let by_side = reach(dx, LEFT, right, middle.0);
        let by_end = reach(dy, TOP, bottom, middle.1);
        let edge = match (by_side < by_end, dx > 0.0, dy > 0.0) {
            (true, true, _) => Edge::Right,
            (true, false, _) => Edge::Left,
            (false, _, true) => Edge::Bottom,
            (false, _, false) => Edge::Top,
        };
        let k = by_side.min(by_end);
        let at = (middle.0 + dx * k, middle.1 + dy * k);
        found.push((edge, at, dx.hypot(dy), one));
    }
    found.sort_by(|a, b| a.2.total_cmp(&b.2));
    let edges = [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left];
    let chip = |edge: Edge| {
        let here: Vec<_> = found.iter().filter(|found| found.0 == edge).collect();
        let count = here.len() as f64;
        (!here.is_empty()).then(|| EdgeChip {
            edge,
            at: (
                here.iter().map(|found| found.1 .0).sum::<f64>() / count,
                here.iter().map(|found| found.1 .1).sum::<f64>() / count,
            ),
            sessions: here.iter().map(|found| found.3.id.clone()).collect(),
            is_failed: here.iter().all(|found| found.3.is_failed),
        })
    };
    edges.into_iter().filter_map(chip).collect()
}
