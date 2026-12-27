//! Walking the map from the keyboard, as a game moves a cursor
//! (`fleet-nav.ts`). The hub is in the middle and each side of it is a list
//! that reads from top to bottom.

use std::collections::HashSet;

use super::layout::{Placed, Placement, Side, TreeColumn};
use super::map::Node;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Along the side's list. Up from its first is the hub.
    Up,
    Down,
    /// Over the hub to the other side, level with where one was. Away from the
    /// hub there is nowhere to go.
    Left,
    Right,
}

/// The two sides as they read, each node with the height it is at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Walk {
    left: Vec<(Node, f64)>,
    right: Vec<(Node, f64)>,
}

impl Walk {
    /// `merged` has the stacks whose card stands for its project too.
    pub fn new(columns: &[TreeColumn], placement: &Placement, merged: &HashSet<String>) -> Self {
        // A tall card counts by its top.
        let level = |at: &Placed| at.y + at.h.min(120.0) / 2.0;
        let mut walk = Self::default();
        for column in columns {
            let key = &column.key;
            let side = match placement.sides.get(key) {
                Some(Side::Left) => &mut walk.left,
                _ => &mut walk.right,
            };
            let head = placement.heads.get(key);
            if let Some(at) = head.filter(|_| column.lead && !merged.contains(key)) {
                side.push((Node::Head(key.clone()), level(at)));
            }
            let rows = column.rows.iter().filter_map(|row| {
                let at = placement.rows.get(&row.id)?;
                Some((Node::Card(row.id.clone()), level(at)))
            });
            side.extend(rows);
            if let Some(at) = placement.folds.get(key) {
                side.push((Node::Fold(key.clone()), level(at)));
            }
        }
        for side in [&mut walk.left, &mut walk.right] {
            side.sort_by(|a, b| a.1.total_cmp(&b.1));
        }
        walk
    }

    /// Where a step leads. `None` where it stays.
    pub fn step(&self, from: Option<&Node>, step: Step) -> Option<Node> {
        let first = |side: &[(Node, f64)]| side.first().map(|(node, _)| node.clone());
        let here = |side: &[(Node, f64)]| side.iter().position(|(node, _)| Some(node) == from);
        let (is_left, at) = match (here(&self.left), here(&self.right)) {
            (Some(at), _) => (true, at),
            (None, Some(at)) => (false, at),
            (None, None) => {
                return match step {
                    Step::Left => first(&self.left),
                    Step::Right => first(&self.right),
                    Step::Down => first(&self.left).or_else(|| first(&self.right)),
                    // Something that isn't on the map any more.
                    Step::Up => from.filter(|node| **node != Node::Hub).map(|_| Node::Hub),
                };
            }
        };
        let (side, other) = match is_left {
            true => (&self.left, &self.right),
            false => (&self.right, &self.left),
        };
        match step {
            Step::Up if at == 0 => Some(Node::Hub),
            Step::Up => Some(side[at - 1].0.clone()),
            Step::Down => side.get(at + 1).map(|(node, _)| node.clone()),
            Step::Left if is_left => None,
            Step::Right if !is_left => None,
            Step::Left | Step::Right => {
                let y = side[at].1;
                let off = |(_, level): &&(Node, f64)| (level - y).abs();
                let nearest = other.iter().min_by(|a, b| off(a).total_cmp(&off(b)));
                Some(nearest.map_or(Node::Hub, |(node, _)| node.clone()))
            }
        }
    }
}
