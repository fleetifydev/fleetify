//! How the map's cards open and close: how far each one is, and what the
//! camera makes of it.

use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;

use super::layout::NodeState;
use super::map::Node;
use super::stage::{Stage, CARD_H};

/// How a body opens and closes.
pub const EASE: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.7,
    x2: 0.2,
    y2: 1.0,
};
/// How long a body takes to open, to close, and to show or fade meanwhile, ms.
pub const OPENS: f64 = 340.0;
pub const CLOSES: f64 = 320.0;
pub const FADES: f64 = 240.0;
/// How long after a project's cards opened it is brought into view, ms.
const FITS_AFTER: f64 = 80.0;
/// While the camera flies, a text breaks here and there as its size goes
/// through whole pixels: how much a height has to change to count then, and at
/// rest, px of the map.
const FLYING: f64 = 3.0;
const RESTING: f64 = 0.5;

/// A card that is open, or on its way there or back.
#[derive(Debug, Clone, Copy)]
pub struct Unfold {
    pub is_open: bool,
    since: f64,
    /// How far it was and how strong it showed then.
    from: (f64, f64),
    /// How high its face and its body are, px of the map, once measured.
    measured: Option<(f64, f64)>,
}

/// How far a body is out, and how strong it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    pub height: f64,
    pub opacity: f64,
}

impl Unfold {
    fn new(now: f64) -> Self {
        Self {
            is_open: true,
            since: now,
            from: (0.0, 0.0),
            measured: None,
        }
    }

    pub fn shown(&self, now: f64) -> Shown {
        let to = if self.is_open { 1.0 } else { 0.0 };
        let takes = if self.is_open { OPENS } else { CLOSES };
        let part = |takes: f64, along: CubicBezier| {
            let part = ((now - self.since) / takes).clamp(0.0, 1.0);
            f64::from(along.at(part as f32))
        };
        Shown {
            height: self.from.0 + (to - self.from.0) * part(takes, EASE),
            opacity: self.from.1 + (to - self.from.1) * part(FADES, easing::EASE),
        }
    }

    fn turn(&mut self, is_open: bool, now: f64) {
        let shown = self.shown(now);
        self.from = (shown.height, shown.opacity);
        self.since = now;
        self.is_open = is_open;
    }

    fn is_moving(&self, now: f64) -> bool {
        now - self.since < if self.is_open { OPENS } else { CLOSES }
    }

    /// How high the card's face is.
    pub fn face(&self) -> f64 {
        match self.measured {
            Some((face, _)) if self.is_open => face,
            _ => CARD_H,
        }
    }

    /// How high its body is when all of it shows.
    pub fn body(&self) -> f64 {
        self.measured.map_or(0.0, |(_, body)| body)
    }

    fn height(&self, now: f64) -> f64 {
        self.face() + self.body() * self.shown(now).height
    }

    /// How high it is going to be.
    fn end(&self) -> f64 {
        match self.measured {
            Some((face, body)) if self.is_open => face + body,
            _ => CARD_H,
        }
    }
}

impl<R: Fn(&str, bool) -> f64> Stage<R> {
    /// Keeps every card closed.
    pub fn stay_closed(&mut self) {
        self.stays_closed = true;
    }

    pub fn is_open(&self, id: &str) -> bool {
        if self.stays_closed {
            return false;
        }
        let state = self.state_of(id);
        self.opened.is_open(id, state, self.selection.session())
    }

    pub fn has_open_card(&self) -> bool {
        self.rows().any(|row| self.is_open(&row.id))
    }

    pub fn unfold(&self, id: &str) -> Option<&Unfold> {
        self.unfolds.get(id)
    }

    /// The cards that are open, or on their way there or back.
    pub fn unfolded(&self) -> impl Iterator<Item = &str> {
        self.unfolds.keys().map(String::as_str)
    }

    /// The sessions with a card, each with how it stands.
    fn carded(&self) -> Vec<(String, NodeState)> {
        let rows = self.rows();
        rows.map(|row| (row.id.clone(), row.state)).collect()
    }

    /// Starts to open and to close cards, by what is open now.
    pub(super) fn turn_cards(&mut self) {
        let now = self.now();
        let cards: Vec<_> = self
            .carded()
            .into_iter()
            .map(|(id, _)| {
                let is_open = self.is_open(&id);
                (id, is_open)
            })
            .collect();
        self.unfolds
            .retain(|id, _| cards.iter().any(|(card, _)| card == id));
        for (id, is_open) in cards {
            match self.unfolds.get_mut(&id) {
                Some(unfold) if unfold.is_open != is_open => unfold.turn(is_open, now),
                None if is_open => {
                    self.unfolds.insert(id, Unfold::new(now));
                }
                _ => {}
            }
        }
        if self.reduced {
            for unfold in self.unfolds.values_mut() {
                unfold.since = f64::NEG_INFINITY;
            }
        }
        self.unfolds
            .retain(|_, unfold| unfold.is_open || unfold.is_moving(now));
    }

    /// Whether a card opens or closes at the moment.
    pub(super) fn is_turning(&self) -> bool {
        let now = self.now();
        // One that is closed and still here has to go.
        let mut unfolds = self.unfolds.values();
        unfolds.any(|unfold| unfold.is_moving(now) || !unfold.is_open)
    }

    pub(super) fn card_height(&self, id: &str) -> f64 {
        let unfold = self.unfolds.get(id);
        unfold.map_or(CARD_H, |unfold| unfold.height(self.now()))
    }

    /// How much a card is still going to grow by.
    pub(super) fn grows(&self, id: &str) -> f64 {
        let unfold = self.unfolds.get(id);
        unfold.map_or(0.0, |unfold| unfold.end() - unfold.height(self.now()))
    }

    /// Whether the face and the body of a card, drawn as high as this, measure
    /// something else than what the map was laid out for.
    pub fn is_new_measure(&self, id: &str, face: f64, body: f64) -> bool {
        let Some(unfold) = self.unfolds.get(id) else {
            return false;
        };
        let least = if self.map.is_flying() {
            FLYING
        } else {
            RESTING
        };
        unfold.measured.is_none_or(|(was_face, was_body)| {
            (was_face - face).abs() > least || (was_body - body).abs() > least
        })
    }

    pub fn measure(&mut self, id: &str, face: f64, body: f64) {
        let now = self.now();
        let Some(unfold) = self.unfolds.get_mut(id) else {
            return;
        };
        if unfold.measured.is_none() {
            // It opens from here on.
            unfold.since = now;
        }
        unfold.measured = Some((face, body));
        self.arrange();
        if self.brings.as_deref() == Some(id) {
            self.brings = None;
            self.focus(id);
        }
        self.wake();
        self.redraw();
    }

    /// Lets go of what the camera was to see to, once that is so. A card that
    /// opened as high as it was measured before isn't brought into view any
    /// later.
    pub(super) fn note_brought(&mut self, now: f64) {
        let unfold = self.brings.as_ref().and_then(|id| self.unfolds.get(id));
        if unfold.is_some_and(|unfold| unfold.measured.is_some() && !unfold.is_moving(now)) {
            self.brings = None;
        }
        if let Some((key, _)) = self.fits.take_if(|(_, at)| now >= *at) {
            self.fit_project(&key);
        }
    }

    /// Opens a card or closes it.
    pub fn toggle(&mut self, id: &str) {
        self.turn(id, !self.is_open(id));
    }

    /// Opens a card or closes it. One that `opens` is selected, and comes into
    /// view with all it shows.
    pub(super) fn turn(&mut self, id: &str, opens: bool) {
        if self.stays_closed {
            return;
        }
        if !opens {
            self.opened.close(id);
            self.brings = None;
            if self.selection.session() == Some(id) {
                // The camera is free again.
                self.map.pick(None);
            }
        } else {
            self.opened.open(id);
            let node = Node::Card(id.to_owned());
            self.choose(Some(node.clone()));
            // One that is drawn says how high it gets.
            let is_measured = self.unfold(id).is_some_and(|u| u.measured.is_some());
            let is_drawn = || {
                let place = self.place(&node).map(|place| self.in_view(place));
                place.is_some_and(|at| self.is_seen(at))
            };
            if is_measured || !is_drawn() {
                self.focus(id);
            }
            self.brings = Some(id.to_owned());
        }
        self.turned();
    }

    /// What is open changed.
    fn turned(&mut self) {
        self.arrange();
        self.wake();
        self.redraw();
    }

    /// Closes every card, or opens those that wait for the user.
    pub fn toggle_all(&mut self) {
        if self.stays_closed {
            return;
        }
        self.map.pick(None);
        let cards = self.carded();
        if self.has_open_card() {
            let cards = cards.iter().map(|(id, state)| (id.as_str(), *state));
            self.opened.close_all(cards, self.selection.session());
            self.map.center_hub(self.now());
            self.say("All cards closed · double-click Fleetify to open what needs you");
        } else {
            let needs = cards.iter().filter(|(_, s)| *s == NodeState::Needs);
            let needs: Vec<_> = needs.map(|(id, _)| id.as_str()).collect();
            self.opened.open_only(needs.iter().copied());
            match needs.len() {
                0 => self.say("Nothing needs you right now"),
                1 => self.say("Opened 1 that needs you"),
                count => self.say(format!("Opened {count} that need you")),
            }
        }
        self.turned();
    }

    /// Opens these cards or closes them.
    pub fn turn_all<'a>(&mut self, ids: impl Iterator<Item = &'a str>, opens: bool) {
        if self.stays_closed {
            return;
        }
        self.opened.set(ids, opens);
        self.turned();
    }

    /// Opens or closes what is selected.
    pub fn toggle_selected(&mut self) {
        match self.selection.current().cloned() {
            Some(Node::Head(key)) => self.toggle_project(&key),
            Some(Node::Fold(key)) => self.toggle_finished(&key),
            Some(Node::Card(id)) => self.toggle(&id),
            Some(Node::Hub) | None => {}
        }
    }

    /// Closes the cards of a project if any is open, or else opens them all.
    pub fn toggle_project(&mut self, key: &str) {
        let Some(column) = self.column(key).filter(|_| !self.stays_closed) else {
            return;
        };
        let columns = self.map.columns().iter();
        let stacks = columns.filter(|c| c.project == column.project);
        let rows = stacks.flat_map(|column| &column.rows);
        let ids: Vec<_> = rows.map(|row| row.id.clone()).collect();
        let opens = !ids.iter().any(|id| self.is_open(id));
        self.turn_all(ids.iter().map(String::as_str), opens);
        self.fits = opens.then(|| (key.to_owned(), self.now() + FITS_AFTER));
    }
}
