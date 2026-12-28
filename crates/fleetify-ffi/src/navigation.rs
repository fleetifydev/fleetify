//! Where the user is in a window, and the way back.

use std::sync::{Mutex, MutexGuard, PoisonError};

use fleetify_viewmodel::navigation::{self as vm, History, Location};
use fleetify_viewmodel::panes::{Panes, Zone};
use fleetify_viewmodel::sessions::SessionListVm;

/// A page of the main area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Page {
    Fleet,
    Routines,
    Plugins,
}

impl From<vm::Page> for Page {
    fn from(page: vm::Page) -> Self {
        match page {
            vm::Page::Fleet => Self::Fleet,
            vm::Page::Routines => Self::Routines,
            vm::Page::Plugins => Self::Plugins,
        }
    }
}

impl From<Page> for vm::Page {
    fn from(page: Page) -> Self {
        match page {
            Page::Fleet => Self::Fleet,
            Page::Routines => Self::Routines,
            Page::Plugins => Self::Plugins,
        }
    }
}

/// What a window shows, and where its arrows lead.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Whereabouts {
    pub page: Page,
    /// The session whose chat shows in place of the page. One that is gone
    /// doesn't.
    pub session: Option<String>,
    /// The sessions whose chats are side by side while the user is in one of
    /// them, which is `session`. None while one has all of the page.
    pub panes: Panes,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

/// The places the user went in a window. What it does shows with the next
/// `here`.
#[derive(uniffi::Object)]
pub struct Navigation {
    places: Mutex<Places>,
    sessions: SessionListVm,
}

struct Places {
    history: History,
    panes: Panes,
}

impl Places {
    /// The user is where the focused one of the panes is.
    fn follow_panes(&mut self) {
        let Some(session) = self.panes.focused().map(str::to_owned) else {
            return;
        };
        if self.panes.is_split() && self.history.here().session.is_some() {
            self.history.turn_to(&session);
        } else {
            self.history.go_to(Location {
                page: vm::Page::Fleet,
                session: Some(session),
            });
        }
    }
}

impl Navigation {
    pub(crate) fn new(sessions: SessionListVm) -> Self {
        Self {
            places: Mutex::new(Places {
                history: History::new(Location::default()),
                panes: Panes::default(),
            }),
            sessions,
        }
    }

    fn exists(&self, id: &str) -> bool {
        let sessions = self.sessions.sessions().snapshot();
        sessions.0.iter().any(|session| session.id == id)
    }

    /// Goes somewhere, and marks the sessions that are open then.
    fn go(&self, go: impl FnOnce(&mut Places)) {
        let open = {
            let mut places = self.places();
            go(&mut places);
            let open = places.history.here().session.clone();
            if let Some(open) = &open {
                places.panes.open(open);
            }
            if !places.panes.is_split() {
                places.panes.leave();
            }
            match open {
                Some(_) if places.panes.is_split() => places.panes.sessions.clone(),
                open => open.into_iter().collect(),
            }
        };
        self.sessions.set_open(open);
    }

    fn places(&self) -> MutexGuard<'_, Places> {
        // Whole between any two calls, whoever panicked with it.
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[uniffi::export]
impl Navigation {
    /// Where the user is. Ask again when the sessions change: the one that is
    /// open may be gone.
    pub fn here(&self) -> Whereabouts {
        let is_gone = {
            let places = self.places();
            places.panes.sessions.iter().any(|id| !self.exists(id))
        };
        if is_gone {
            self.go(|places| {
                places.panes.keep(|id| self.exists(id));
                if places.history.here().session.is_some() {
                    places.follow_panes();
                }
            });
        }
        let places = self.places();
        let history = &places.history;
        let Location { page, session } = history.here().clone();
        let session = session.filter(|id| self.exists(id));
        Whereabouts {
            page: page.into(),
            panes: if session.is_some() {
                places.panes.clone()
            } else {
                Panes::default()
            },
            session,
            can_go_back: history.can_go_back(),
            can_go_forward: history.can_go_forward(),
        }
    }

    /// Goes to a page.
    pub fn show(&self, page: Page) {
        self.go(|places| {
            places.history.go_to(Location {
                page: page.into(),
                session: None,
            });
        });
    }

    /// Opens a session's chat, which Fleet's page leads to.
    pub fn open(&self, session_id: String) {
        self.go(|places| {
            places.history.go_to(Location {
                page: vm::Page::Fleet,
                session: Some(session_id),
            });
        });
    }

    /// Goes to Fleet if this session is open: it is on its way out.
    pub fn leave(&self, session_id: String) {
        let (is_open, is_pane) = {
            let places = self.places();
            let is_pane = places.panes.sessions.contains(&session_id);
            let here = places.history.here();
            (here.session.as_ref() == Some(&session_id), is_pane)
        };
        if is_pane {
            self.close_pane(&session_id);
        } else if is_open {
            self.show(Page::Fleet);
        }
    }

    /// The user drops `session_id` onto the chat of the session `over`.
    pub fn drop_in(&self, over: &str, zone: Zone, session_id: &str) {
        self.go(|places| {
            places.panes.drop_on(over, zone, session_id);
            places.follow_panes();
        });
    }

    /// Closes one of the chats that are side by side.
    pub fn close_pane(&self, session_id: &str) {
        self.go(|places| {
            places.panes.close(session_id);
            if places.history.here().session.is_some() {
                places.follow_panes();
            }
        });
    }

    /// The user turns to one of the chats that are side by side.
    pub fn focus_pane(&self, session_id: &str) {
        self.go(|places| {
            places.panes.focus(session_id);
            places.follow_panes();
        });
    }

    /// Gives the one at `left` so much, from 0 to 1, of what it and the next one
    /// have.
    pub fn part_panes(&self, left: u32, share: f64) {
        self.places().panes.part(left as usize, share);
    }

    /// A session that isn't started yet has all of the page.
    pub fn leave_panes(&self) {
        self.places().panes.leave();
    }

    pub fn back(&self) {
        self.go(|places| {
            places.history.back(|id| self.exists(id));
        });
    }

    pub fn forward(&self) {
        self.go(|places| {
            places.history.forward(|id| self.exists(id));
        });
    }
}

/// How many chats stand in a row that is so wide. The others go below.
#[uniffi::export]
pub fn pane_columns(panes: &Panes, width: f64) -> u32 {
    u32::try_from(panes.columns(width)).unwrap_or(1)
}

/// Where a dragged session is that is so far from the left of a chat this wide.
#[uniffi::export]
pub fn drop_zone(from_left: f64, width: f64, is_split: bool) -> Zone {
    Zone::at(from_left, width, is_split)
}

/// What happens to what is dropped there.
#[uniffi::export]
pub fn drop_says(zone: Zone, is_split: bool) -> String {
    zone.says(is_split).to_owned()
}
