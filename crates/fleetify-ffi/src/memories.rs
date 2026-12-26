//! What the agent of a session remembers.

use std::sync::Arc;

use fleetify_host::session_memories::SessionMemories;
use fleetify_viewmodel::draft;
use fleetify_viewmodel::workspace::memories::{self as vm, Memories, MemoriesLook, MemoryKind};
use tokio::sync::{watch, Notify};

use crate::Core;

/// The memories of a session. They are read as this is made.
#[derive(uniffi::Object)]
pub struct MemoryBook {
    own: SessionMemories,
    now: watch::Receiver<Arc<Memories>>,
    /// Held by whoever waits for the next change.
    changes: tokio::sync::Mutex<watch::Receiver<Arc<Memories>>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    /// Nothing for a session that isn't started yet.
    pub fn memory_book(&self, session_id: &str) -> Option<Arc<MemoryBook>> {
        if session_id == draft::ID {
            return None;
        }
        let (client, runtime) = (self.link.client().clone(), self.link.handle().clone());
        let own = SessionMemories::new(client, runtime, session_id);
        let now = own.watch();
        Some(Arc::new(MemoryBook {
            own,
            changes: tokio::sync::Mutex::new(now.clone()),
            now,
            closed: Notify::new(),
        }))
    }
}

#[uniffi::export]
impl MemoryBook {
    /// What shows at `now`, in Unix milliseconds, while they are searched for
    /// `query`.
    pub fn look(&self, query: &str, now: i64) -> MemoriesLook {
        self.now.borrow().look(query, now)
    }

    /// Reads all of them again, unless that is under way.
    pub fn read(&self) {
        self.own.read_anew();
    }

    /// Saves what the user wrote in a card, or without a `key` in a new note.
    /// Whether that worked out. Only a note has a `title`.
    pub async fn save(
        &self,
        kind: MemoryKind,
        key: Option<String>,
        title: &str,
        text: &str,
    ) -> bool {
        self.own.save(kind, key.as_deref(), title, text).await
    }

    pub fn delete(&self, kind: MemoryKind, key: &str) {
        self.own.delete(kind, key);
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

/// What the view of the memories says.
#[derive(Debug, Clone, uniffi::Record)]
pub struct MemoryWords {
    pub title_hint: String,
    pub text_hint: String,
    pub search_hint: String,
    pub nothing: String,
    pub nothing_text: String,
}

#[uniffi::export]
pub fn memory_words() -> MemoryWords {
    MemoryWords {
        title_hint: vm::TITLE_HINT.to_owned(),
        text_hint: vm::TEXT_HINT.to_owned(),
        search_hint: vm::SEARCH_HINT.to_owned(),
        nothing: vm::NOTHING.to_owned(),
        nothing_text: vm::NOTHING_TEXT.to_owned(),
    }
}
