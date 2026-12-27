//! Reading what the sessions did and used, and what the routers do.

use std::collections::HashSet;
use std::time::Duration;

use fleetify_client::protocol::{Activity, RoutingSummary, SessionDetail};
use fleetify_client::Client;
use futures_util::stream::{iter, StreamExt as _};

use super::Ledger;

/// How often it is read while the panel can be seen.
pub const EVERY: Duration = Duration::from_secs(5);
/// How many sessions are asked after at once.
const AT_ONCE: usize = 6;
/// How many of a session's last deeds are read.
const DEEDS: u32 = 30;

/// What one round of it brought. What couldn't be read is not there.
#[derive(Debug, Default)]
pub struct Reading {
    sessions: Vec<Read>,
    routing: Option<RoutingSummary>,
}

#[derive(Debug)]
struct Read {
    id: String,
    detail: Option<SessionDetail>,
    /// Newest first.
    deeds: Option<Vec<Activity>>,
}

/// Asks after the sessions with these `ids`, and after the routers.
pub async fn read(client: &Client, ids: Vec<String>) -> Reading {
    let of = |id: String| async move {
        let (detail, deeds) = tokio::join!(client.session_detail(&id), client.activity(&id, DEEDS));
        Read {
            id,
            detail: detail.ok(),
            deeds: deeds.ok(),
        }
    };
    let sessions = iter(ids).map(of).buffer_unordered(AT_ONCE).collect();
    let (sessions, routing) = tokio::join!(sessions, client.routing_summary());
    Reading {
        sessions,
        routing: routing.ok(),
    }
}

impl Ledger {
    /// Keeps what was read, and what was known of what couldn't be. Forgets the
    /// sessions that weren't asked after.
    pub fn take(&mut self, reading: Reading) {
        let ids = reading.sessions.iter().map(|read| read.id.clone());
        let there: HashSet<_> = ids.collect();
        self.details.retain(|id, _| there.contains(id));
        self.deeds.retain(|id, _| there.contains(id));
        for Read { id, detail, deeds } in reading.sessions {
            if let Some(detail) = detail {
                self.details.insert(id.clone(), detail);
            }
            if let Some(deeds) = deeds {
                self.deeds.insert(id, deeds);
            }
        }
        if reading.routing.is_some() {
            self.routing = reading.routing;
        }
    }
}
