//! Questions about a session beside its chat.

use std::sync::Arc;

use fleetify_host::side_chat::SideChats;
use fleetify_viewmodel::workspace::side_chat::{self as vm, SideTurn};
use tokio::sync::{watch, Notify};

use crate::Core;

/// The side chat of a session. The core keeps it, so another one of the same
/// session shows the same.
#[derive(uniffi::Object)]
pub struct SideChat {
    chats: SideChats,
    session: String,
    now: watch::Receiver<Arc<vm::SideChat>>,
    /// Held by whoever waits for the next change.
    changes: tokio::sync::Mutex<watch::Receiver<Arc<vm::SideChat>>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    pub fn side_chat(&self, session_id: &str) -> Arc<SideChat> {
        let chats = self.view_models.side_chats.clone();
        let now = chats.watch(session_id);
        Arc::new(SideChat {
            chats,
            session: session_id.to_owned(),
            changes: tokio::sync::Mutex::new(now.clone()),
            now,
            closed: Notify::new(),
        })
    }
}

#[uniffi::export]
impl SideChat {
    pub fn turns(&self) -> Vec<SideTurn> {
        self.now.borrow().turns().to_vec()
    }

    /// Asks, unless there is nothing in `question` or another one still waits
    /// for its answer. Whether it was asked.
    pub fn ask(&self, question: &str) -> bool {
        self.chats.ask(&self.session, question)
    }

    /// Gives up the answer that is waited for.
    pub fn stop(&self) {
        self.chats.stop(&self.session);
    }

    /// Forgets what was asked.
    pub fn clear(&self) {
        self.chats.clear(&self.session);
    }

    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}

/// What people ask most.
#[uniffi::export]
pub fn side_chat_suggestions() -> Vec<String> {
    vm::SUGGESTIONS.map(str::to_owned).to_vec()
}

/// What the empty field says for a session with `title`.
#[uniffi::export]
pub fn side_chat_hint(title: &str) -> String {
    vm::hint(title)
}

/// What an empty side chat says it is for. `is_working`: the agent is at it.
#[uniffi::export]
pub fn side_chat_intro(is_working: bool) -> String {
    vm::intro(is_working).to_owned()
}
