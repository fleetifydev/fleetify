//! How the agents run that Fleet starts: whether they ask first. The backend
//! keeps it, and the composer under the map shows and sets it.

use fleetify_client::protocol::AgentMode;

/// What is known of it. One request goes out after the other, so that it ends
/// with what the user picked last.
#[derive(Debug, Default)]
pub struct Access {
    /// What the backend said last.
    said: Option<AgentMode>,
    /// What the user picked since.
    wanted: Option<AgentMode>,
    /// The backend is being asked or told.
    is_under_way: bool,
}

/// What to tell the backend, or to ask it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Ask,
    Tell(AgentMode),
}

impl Access {
    /// `None` until it was read.
    pub fn shown(&self) -> Option<AgentMode> {
        self.wanted.or(self.said)
    }

    /// The user picked `mode`. False when that is so already.
    pub fn want(&mut self, mode: AgentMode) -> bool {
        let is_new = self.shown() != Some(mode);
        if is_new {
            self.wanted = Some(mode);
        }
        is_new
    }

    /// The request to send now. `None` while one is under way.
    pub fn next_request(&mut self) -> Option<Request> {
        if std::mem::replace(&mut self.is_under_way, true) {
            return None;
        }
        Some(self.wanted.map_or(Request::Ask, Request::Tell))
    }

    /// The backend answered `request`: it has `said` now, or `None` when that
    /// failed. True when there is another request to send.
    pub fn came(&mut self, request: Request, said: Option<AgentMode>) -> bool {
        self.is_under_way = false;
        self.said = said.or(self.said);
        let told = match request {
            Request::Ask => None,
            Request::Tell(mode) => Some(mode),
        };
        let is_last = self.wanted == told;
        if is_last {
            self.wanted = None;
        }
        // After a change that failed, what the backend has is what counts.
        !is_last || (told.is_some() && said.is_none())
    }
}
