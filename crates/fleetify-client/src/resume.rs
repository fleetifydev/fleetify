//! What a window keeps to pick its sessions up after the socket was away: how
//! far it got in each session's log, and the commands the backend hasn't
//! confirmed.
//!
//! A turn belongs to the backend's session runtime, not to the socket. A
//! window that follows a session again names the last position it has and gets
//! what came after it.

use std::collections::{BTreeMap, HashMap};

use crate::protocol::{CommandFrame, LogPos};

/// The last position applied, per session.
#[derive(Debug, Default)]
pub struct Positions(HashMap<String, LogPos>);

impl Positions {
    /// A subscription starts: its frames continue after `position`.
    pub fn begin(&mut self, session_id: &str, position: LogPos) {
        self.0.insert(session_id.to_owned(), position);
    }

    /// Whether the log's frame `seq` is new, and if so moves on to it. One
    /// already applied comes again when a replay overlaps, and one that comes
    /// before its subscription has begun is of the subscription before.
    ///
    /// A `seq` can be more than one past the last: the log also numbers
    /// records that no frame shows, so nothing was lost.
    pub fn advance(&mut self, session_id: &str, seq: u64) -> bool {
        match self.0.get_mut(session_id) {
            Some(position) if seq <= position.seq => false,
            Some(position) => {
                position.seq = seq;
                true
            }
            None => false,
        }
    }

    /// Following the session again starts afresh.
    pub fn forget(&mut self, session_id: &str) {
        self.0.remove(session_id);
    }

    /// The positions of those of `session_ids` that have one, as a subscribe
    /// frame names them.
    pub fn of(&self, session_ids: &[String]) -> BTreeMap<String, LogPos> {
        session_ids
            .iter()
            .filter_map(|id| Some((id.clone(), *self.0.get(id)?)))
            .collect()
    }
}

/// The commands written, or waiting to be, that the backend hasn't answered,
/// in the order they were given.
///
/// All of them are written again on a new socket, the ones past their expiry
/// too: the backend runs those no more, and its answer says whether they had
/// landed before the old socket went.
#[derive(Debug, Default)]
pub struct Unconfirmed(Vec<CommandFrame>);

impl Unconfirmed {
    pub fn add(&mut self, command: CommandFrame) {
        self.0.push(command);
    }

    /// The backend took the command, had it already, or refused it.
    pub fn settle(&mut self, command_id: &str) {
        self.0.retain(|command| command.command_id != command_id);
    }

    /// Nothing the session was sent is written again.
    pub fn drop_session(&mut self, session_id: &str) {
        self.0.retain(|command| command.session_id != session_id);
    }

    pub fn iter(&self) -> impl Iterator<Item = &CommandFrame> {
        self.0.iter()
    }
}
