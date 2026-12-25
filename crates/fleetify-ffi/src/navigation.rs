//! Where the user is in a window, and the way back.

use std::sync::{Mutex, MutexGuard, PoisonError};

use fleetify_viewmodel::navigation::{self as vm, History, Location};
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
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Whereabouts {
    pub page: Page,
    /// The session whose chat shows in place of the page. One that is gone
    /// doesn't.
    pub session: Option<String>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

/// The places the user went in a window. What it does shows with the next
/// `here`.
#[derive(uniffi::Object)]
pub struct Navigation {
    history: Mutex<History>,
    sessions: SessionListVm,
}

impl Navigation {
    pub(crate) fn new(sessions: SessionListVm) -> Self {
        Self {
            history: Mutex::new(History::new(Location::default())),
            sessions,
        }
    }

    fn exists(&self, id: &str) -> bool {
        let sessions = self.sessions.sessions().snapshot();
        sessions.0.iter().any(|session| session.id == id)
    }

    /// Goes somewhere, and marks the session that is open then.
    fn go(&self, go: impl FnOnce(&mut History)) {
        let open = {
            let mut history = self.history();
            go(&mut history);
            history.here().session.clone()
        };
        self.sessions.set_open(open.into_iter().collect());
    }

    fn history(&self) -> MutexGuard<'_, History> {
        // Whole between any two calls, whoever panicked with it.
        self.history.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[uniffi::export]
impl Navigation {
    /// Where the user is. Ask again when the sessions change: the one that is
    /// open may be gone.
    pub fn here(&self) -> Whereabouts {
        let history = self.history();
        let Location { page, session } = history.here().clone();
        Whereabouts {
            page: page.into(),
            session: session.filter(|id| self.exists(id)),
            can_go_back: history.can_go_back(),
            can_go_forward: history.can_go_forward(),
        }
    }

    /// Goes to a page.
    pub fn show(&self, page: Page) {
        self.go(|history| {
            history.go_to(Location {
                page: page.into(),
                session: None,
            });
        });
    }

    /// Opens a session's chat, which Fleet's page leads to.
    pub fn open(&self, session_id: String) {
        self.go(|history| {
            history.go_to(Location {
                page: vm::Page::Fleet,
                session: Some(session_id),
            });
        });
    }

    /// Goes to Fleet if this session is open: it is on its way out.
    pub fn leave(&self, session_id: String) {
        let is_open = self.history().here().session.as_ref() == Some(&session_id);
        if is_open {
            self.show(Page::Fleet);
        }
    }

    pub fn back(&self) {
        self.go(|history| {
            history.back(|id| self.exists(id));
        });
    }

    pub fn forward(&self) {
        self.go(|history| {
            history.forward(|id| self.exists(id));
        });
    }
}
