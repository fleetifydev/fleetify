//! What a session has used, and which agents wait where no chat shows it.

use std::sync::{Arc, Mutex, PoisonError};

use fleetify_viewmodel::chat::ChatsVm;
use fleetify_viewmodel::sessions::used::Used;
use fleetify_viewmodel::sessions::waiting::{Waiting, WaitingLook};
use fleetify_viewmodel::sessions::SessionListVm;

use crate::core::Core;
use crate::routines::now;

/// What the user is told of agents that wait, for as long as a window is there.
#[derive(uniffi::Object)]
pub struct WaitingBook {
    sessions: SessionListVm,
    chats: ChatsVm,
    waiting: Mutex<Waiting>,
}

#[uniffi::export]
impl Core {
    pub fn waiting(&self) -> Arc<WaitingBook> {
        Arc::new(WaitingBook {
            sessions: self.view_models.sessions.clone(),
            chats: self.view_models.chats.clone(),
            waiting: Mutex::default(),
        })
    }

    /// What a session has used. `is_whole`: with its replies.
    pub fn session_used(&self, session_id: &str, is_whole: bool) -> Option<Used> {
        let sessions = self.view_models.sessions.sessions().snapshot().0;
        let session = sessions.iter().find(|session| session.id == session_id)?;
        let chats = &self.view_models.chats;
        let chat = is_whole.then(|| chats.known(session_id)).flatten();
        let now = now();
        Some(Used::of(
            session,
            chat.as_ref(),
            &chats.usage().snapshot(),
            now,
        ))
    }
}

#[uniffi::export]
impl WaitingBook {
    /// Who waits. `open` are the sessions whose chats show, and the user
    /// `is_here` while the window is in front.
    pub fn look(&self, open: Vec<String>, is_here: bool) -> WaitingLook {
        // Those that wait as the app starts were waiting before.
        if !self.sessions.list().snapshot().loaded {
            return WaitingLook::default();
        }
        let sessions = self.sessions.sessions().snapshot().0;
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.look(&sessions, &open, is_here, |id| self.chats.asks_about(id))
    }

    pub fn dismiss(&self, session_id: &str) {
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        waiting.dismiss(session_id);
    }
}
