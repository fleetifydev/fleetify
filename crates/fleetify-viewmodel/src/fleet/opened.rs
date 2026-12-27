//! Which of the map's cards are open (`fleet-roots.tsx`).

use std::collections::HashMap;

use super::layout::NodeState;

/// The cards that are open. One that waits for the user opens by itself when
/// it is selected, and one that was opened by hand stays open for as long as
/// it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    /// What was opened or closed whatever is selected.
    by_hand: HashMap<String, bool>,
    /// The card that was opened by hand and selected with it.
    selected: Option<String>,
}

impl Opened {
    pub fn is_open(&self, id: &str, state: NodeState, selected: Option<&str>) -> bool {
        let by_hand = self.by_hand.get(id).copied();
        by_hand.unwrap_or_else(|| self.opens_itself(id, state, selected))
    }

    fn opens_itself(&self, id: &str, state: NodeState, selected: Option<&str>) -> bool {
        let is_kept = || self.selected.as_deref() == Some(id);
        selected == Some(id) && (state == NodeState::Needs || is_kept())
    }

    /// Opens a card. The caller selects it.
    pub fn open(&mut self, id: &str) {
        self.by_hand.remove(id);
        self.selected = Some(id.to_owned());
    }

    /// Closes a card, which then stays closed whatever held it open.
    pub fn close(&mut self, id: &str) {
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
        self.by_hand.insert(id.to_owned(), false);
    }

    /// Opens or closes these.
    pub fn set<'a>(&mut self, ids: impl Iterator<Item = &'a str>, open: bool) {
        self.by_hand.extend(ids.map(|id| (id.to_owned(), open)));
    }

    /// Closes every card of `cards`, and forgets what was opened by hand: one
    /// that waits opens again when it is selected next.
    pub fn close_all<'a>(
        &mut self,
        cards: impl Iterator<Item = (&'a str, NodeState)>,
        selected: Option<&str>,
    ) {
        let held = cards.filter(|(id, state)| self.opens_itself(id, *state, selected));
        self.by_hand = held.map(|(id, _)| (id.to_owned(), false)).collect();
    }

    /// Opens these and no others.
    pub fn open_only<'a>(&mut self, ids: impl Iterator<Item = &'a str>) {
        self.by_hand = ids.map(|id| (id.to_owned(), true)).collect();
    }

    /// Forgets the sessions that are gone.
    pub fn keep(&mut self, known: impl Fn(&str) -> bool) {
        self.by_hand.retain(|id, _| known(id));
    }
}
