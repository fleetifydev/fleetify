//! What is selected on the map, and the ways to it other than a click: back,
//! the next one that waits for the user, by its number, and up from it.

use std::collections::HashSet;

use super::layout::{NodeState, Side, TreeColumn};
use super::map::Node;

/// How far back one can go.
const REMEMBERED: usize = 40;
/// How many cards have a number: as many as there are digits.
const NUMBERED: usize = 9;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    current: Option<Node>,
    before: Vec<Node>,
    /// Which of those that wait was stepped to last.
    waiting_at: Option<usize>,
}

impl Selection {
    pub fn current(&self) -> Option<&Node> {
        self.current.as_ref()
    }

    /// The session whose card is selected.
    pub fn session(&self) -> Option<&str> {
        match &self.current {
            Some(Node::Card(id)) => Some(id),
            _ => None,
        }
    }

    /// Selects what was clicked, or nothing. There is no way back from it.
    pub fn select(&mut self, node: Option<Node>) {
        self.current = node;
    }

    /// Selects what a key leads to, which [`back`](Self::back) returns from.
    pub fn go_to(&mut self, node: Node) {
        if self.current.as_ref() == Some(&node) {
            return;
        }
        if let Some(before) = self.current.replace(node) {
            self.before.push(before);
        }
        if self.before.len() > REMEMBERED {
            self.before.remove(0);
        }
    }

    /// Goes back to where a key led away from, as far as that is still among
    /// `known`. `None` when there is nothing to go back to.
    pub fn back(&mut self, known: impl Fn(&Node) -> bool) -> Option<Node> {
        while let Some(before) = self.before.pop() {
            if known(&before) {
                self.current = Some(before.clone());
                return Some(before);
            }
        }
        None
    }

    /// Lets go of a node that is gone.
    pub fn keep(&mut self, known: impl Fn(&Node) -> bool) {
        if self.current.as_ref().is_some_and(|node| !known(node)) {
            self.current = None;
        }
    }

    /// The next of the sessions that wait for the user, or the one before.
    pub fn step_waiting(&mut self, waiting: &[&str], forward: bool) -> Option<Node> {
        let count = waiting.len();
        let selected = self.session();
        let here = waiting.iter().position(|id| Some(*id) == selected);
        let at = match (here, self.waiting_at, forward) {
            _ if count == 0 => return None,
            (Some(at), _, true) => at + 1,
            (Some(at), _, false) => at + count - 1,
            (None, last, true) => last.map_or(0, |last| last + 1),
            // The one that was stepped to last isn't selected any more, so it
            // comes first.
            (None, last, false) => last.unwrap_or(count - 1),
        };
        let at = at % count;
        self.waiting_at = Some(at);
        Some(Node::Card(waiting[at].to_owned()))
    }
}

/// The sessions with a number, from 1: those that wait for the user first.
pub fn numbered(columns: &[TreeColumn]) -> Vec<&str> {
    let rows = columns.iter().flat_map(|column| &column.rows);
    let waits = |state| matches!(state, NodeState::Needs | NodeState::Failed);
    let (mut waiting, others): (Vec<_>, Vec<_>) = rows.partition(|row| waits(row.state));
    waiting.extend(others);
    let ids = waiting.into_iter().map(|row| row.id.as_str());
    ids.take(NUMBERED).collect()
}

/// Where up leads from a node: from a card to the one it hangs from or to its
/// project, and from a project to the hub.
pub fn up_from(node: &Node, columns: &[TreeColumn], merged: &HashSet<String>) -> Option<Node> {
    match node {
        Node::Hub | Node::Fold(_) => None,
        Node::Head(_) => Some(Node::Hub),
        Node::Card(id) => {
            let row_of = |column: &&TreeColumn| column.rows.iter().any(|row| row.id == *id);
            let column = columns.iter().find(row_of)?;
            let row = column.rows.iter().find(|row| row.id == *id)?;
            if let Some(parent) = &row.parent {
                return Some(Node::Card(parent.clone()));
            }
            if merged.contains(&column.key) {
                return Some(Node::Hub);
            }
            Some(Node::Head(column.key.clone()))
        }
    }
}

/// What a side of the map holds, for the note on its station.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SideSummary {
    /// Its projects, with how each stands and how many agents it has.
    pub projects: Vec<(String, NodeState, usize)>,
    pub agents: usize,
    pub needs: usize,
    pub failed: usize,
    pub working: usize,
}

impl SideSummary {
    /// `sessions` has every session's project and state, the folded ones too.
    pub fn of(
        side: Side,
        columns: &[TreeColumn],
        side_of: impl Fn(&str) -> Option<Side>,
        sessions: &[(&str, NodeState)],
    ) -> Self {
        let mut all = Self::default();
        let columns = columns.iter().filter(|column| column.lead);
        for column in columns.filter(|column| side_of(&column.key) == Some(side)) {
            let of_project = |(project, _): &&(&str, NodeState)| *project == column.project;
            let states = sessions.iter().filter(of_project).map(|(_, state)| *state);
            let states: Vec<_> = states.collect();
            let count = |wanted| states.iter().filter(|state| **state == wanted).count();
            all.agents += states.len();
            all.needs += count(NodeState::Needs);
            all.failed += count(NodeState::Failed);
            all.working += count(NodeState::Working);
            let first = states.iter().min_by_key(|state| state.rank());
            let state = first.copied().unwrap_or(NodeState::Done);
            all.projects
                .push((column.project.clone(), state, states.len()));
        }
        all
    }
}
