//! What the next message uses up: the room in the chat, and the agent's plan.

use std::future::Future;
use std::time::Duration;

use fleetify_desktop::system::on_the_clock;
use fleetify_viewmodel::chat::limits::{limits, Limits};
use fleetify_viewmodel::chat::orders::Context;
use tokio::time::timeout;

use super::{Composer, Now};
use crate::fleet::unix_now;

/// How often to look when a window starts over.
const LOOKS: Duration = Duration::from_secs(60);

impl Composer {
    /// Has the composer looked at once more whenever something is told of what
    /// the agents used, and as time goes by.
    pub(super) fn limits_change(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut usage = self.links.chats.usage().subscribe();
        let door = self.now().door.clone();
        async move {
            // Without an answer only the time went on.
            while !matches!(timeout(LOOKS, usage.next()).await, Ok(None)) {
                door.knock();
            }
        }
    }
}

impl Now {
    /// None for Fleet itself.
    pub(super) fn limits(&self, context: Context) -> Option<Limits> {
        if self.links.map.is_some() {
            return None;
        }
        let usage = self.links.chats.usage().snapshot();
        limits(&usage, self.session(), context, unix_now(), &on_the_clock)
    }
}
