//! Which agents wait for the user's word where no chat shows it
//! (`waiting-notice.tsx`).

use std::collections::HashSet;
use std::sync::Arc;

use fleetify_client::protocol::Session;

/// How many are named. The others are counted.
const ROWS: usize = 3;

/// What the user was told, for as long as a window is there.
#[derive(Debug, Default)]
pub struct Waiting {
    /// Those that the user doesn't want to see until they wait anew.
    dismissed: HashSet<String>,
    /// Those that waited when this was looked at last. None before that.
    before: Option<HashSet<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct WaitingLook {
    pub rows: Vec<WaitingRow>,
    /// "+2 more waiting"
    pub more: Option<String>,
    /// One began to wait since, and the user is elsewhere: the system is to say so.
    pub calls: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct WaitingRow {
    pub session: String,
    pub says: String,
}

impl Waiting {
    /// `open` are the sessions whose chats show. The user `is_here` while the
    /// window is in front. `server` gives the name of the attached server that a
    /// session asks about, if it does.
    pub fn look(
        &mut self,
        sessions: &[Arc<Session>],
        open: &[String],
        is_here: bool,
        server: impl Fn(&str) -> Option<String>,
    ) -> WaitingLook {
        let waits = |session: &&Arc<Session>| session.status == "waiting";
        let waiting: Vec<_> = sessions.iter().filter(waits).collect();
        let now: HashSet<_> = waiting.iter().map(|session| session.id.clone()).collect();
        // It is dismissed for as long as it waits.
        self.dismissed.retain(|id| now.contains(id));
        let before = self.before.replace(now);
        let is_new = |session: &&&Arc<Session>| {
            let known = before.as_ref();
            known.is_some_and(|known| !known.contains(&session.id))
        };
        let calls = !is_here && waiting.iter().any(|session| is_new(&session));
        let shown: Vec<_> = waiting
            .into_iter()
            .filter(|session| !self.dismissed.contains(&session.id))
            .filter(|session| !is_here || !open.contains(&session.id))
            .collect();
        let rows = shown.iter().take(ROWS).map(|session| WaitingRow {
            session: session.id.clone(),
            says: match server(&session.id) {
                Some(server) => format!("The agent on {server} is waiting for approval"),
                None => format!("{} is waiting for approval", session.title),
            },
        });
        WaitingLook {
            rows: rows.collect(),
            more: (shown.len() > ROWS).then(|| format!("+{} more waiting", shown.len() - ROWS)),
            calls,
        }
    }

    pub fn dismiss(&mut self, session: &str) {
        self.dismissed.insert(session.to_owned());
    }
}
