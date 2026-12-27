//! Back and forward through the places the user went.

/// How many places are kept.
const KEPT: usize = 100;

/// A page of the main area.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    Fleet,
    Routines,
    Plugins,
}

/// A place in the app: a page, or a session opened from it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Location {
    pub page: Page,
    pub session: Option<String>,
}

/// The places the user went, and where among them they are. The window owns it.
#[derive(Debug, Clone)]
pub struct History {
    /// Never empty.
    places: Vec<Location>,
    at: usize,
}

impl History {
    /// Starts at `here`.
    pub fn new(here: Location) -> Self {
        Self {
            places: vec![here],
            at: 0,
        }
    }

    /// Where the user is.
    pub fn here(&self) -> &Location {
        &self.places[self.at]
    }

    pub fn can_go_back(&self) -> bool {
        self.at > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.at + 1 < self.places.len()
    }

    /// Goes to a new place. What was ahead is dropped, as a browser does.
    pub fn go_to(&mut self, place: Location) {
        if *self.here() == place {
            return;
        }
        self.places.truncate(self.at + 1);
        self.places.push(place);
        let too_many = self.places.len().saturating_sub(KEPT);
        self.places.drain(..too_many);
        self.at = self.places.len() - 1;
    }

    /// The user turned to another session at the same place.
    pub fn turn_to(&mut self, session: &str) {
        self.places[self.at].session = Some(session.to_owned());
    }

    /// Goes one place back, and gives it. `exists` says whether a session is
    /// still there: one that is gone gives the page it was opened from.
    pub fn back(&mut self, exists: impl Fn(&str) -> bool) -> Option<Location> {
        self.step(self.at.checked_sub(1)?, exists)
    }

    /// Goes one place forward, as [`back`](Self::back) does.
    pub fn forward(&mut self, exists: impl Fn(&str) -> bool) -> Option<Location> {
        self.step(self.at + 1, exists)
    }

    fn step(&mut self, to: usize, exists: impl Fn(&str) -> bool) -> Option<Location> {
        let place = self.places.get(to)?;
        self.at = to;
        Some(Location {
            page: place.page,
            session: place.session.clone().filter(|id| exists(id)),
        })
    }
}
