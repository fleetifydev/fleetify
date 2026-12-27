//! The MCP servers that need the user, which the composer's "…" lists.

use std::sync::{Arc, PoisonError};

use fleetify_host::mcp_servers::Known;
use fleetify_viewmodel::chat::brands::{troubles, ServerTrouble};
use tokio::sync::{watch, Mutex, Notify};

use crate::core::Core;

#[derive(uniffi::Object)]
pub struct TroubleUpdates {
    known: Mutex<watch::Receiver<Known>>,
    told: std::sync::Mutex<Option<Vec<ServerTrouble>>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    /// Follows how the servers stand, which are read once for that.
    pub fn server_troubles(&self) -> Arc<TroubleUpdates> {
        self.mcp.read_quietly();
        let mut known = self.mcp.watch();
        known.mark_changed();
        Arc::new(TroubleUpdates {
            known: Mutex::new(known),
            told: std::sync::Mutex::default(),
            closed: Notify::new(),
        })
    }
}

#[uniffi::export]
impl TroubleUpdates {
    /// Those that need the user, once they are others. Nothing once this is
    /// closed. One caller at a time.
    pub async fn next(&self) -> Option<Vec<ServerTrouble>> {
        let mut known = self.known.lock().await;
        loop {
            let goes_on = tokio::select! {
                changed = known.changed() => changed.is_ok(),
                () = self.closed.notified() => false,
            };
            if !goes_on {
                return None;
            }
            let now = troubles(known.borrow_and_update().servers.all());
            let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
            if told.as_ref() != Some(&now) {
                *told = Some(now.clone());
                return Some(now);
            }
        }
    }

    pub fn close(&self) {
        self.closed.notify_one();
    }
}
