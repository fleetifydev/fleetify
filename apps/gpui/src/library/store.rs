//! What is in the library, as the window shows it.

use fleetify_client::protocol::LibraryDraft;
use fleetify_client::Client;
use fleetify_host::library::{self, Known};
use fleetify_viewmodel::library::Library;
use gpui::{Context, SharedString, Task};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub struct LibraryStore {
    runtime: Handle,
    library: library::LibraryStore,
    changes: watch::Receiver<Known>,
    /// How it was when it last changed.
    now: Known,
    _follows: Task<()>,
}

impl LibraryStore {
    pub fn new(runtime: Handle, client: Client, cx: &mut Context<Self>) -> Self {
        let library = library::LibraryStore::new(client, runtime.clone());
        let changes = library.watch();
        let mut changed = changes.clone();
        let follows = cx.spawn(async move |this, cx| {
            while changed.changed().await.is_ok() {
                if this.update(cx, Self::catch_up).is_err() {
                    return;
                }
            }
        });
        Self {
            runtime,
            library,
            changes,
            now: Known::default(),
            _follows: follows,
        }
    }

    pub fn runtime(&self) -> &Handle {
        &self.runtime
    }

    pub fn known(&self) -> &Library {
        &self.now.library
    }

    pub fn error(&self) -> Option<SharedString> {
        self.now.error.clone().map(Into::into)
    }

    pub fn plugins_error(&self) -> Option<SharedString> {
        self.now.plugins_error.clone().map(Into::into)
    }

    fn catch_up(&mut self, cx: &mut Context<Self>) {
        self.now.clone_from(&self.changes.borrow());
        cx.notify();
    }

    /// Reads the items and the plugins again.
    pub fn read(&self) {
        self.library.read();
    }

    /// Saves something new, or in place of the item with this `id`. Done once
    /// the list has it.
    pub fn save(
        &self,
        id: Option<String>,
        draft: LibraryDraft,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        Self::done(self.library.save(id, draft), cx)
    }

    /// Deletes the item `id`, and what was written for the agents from it.
    pub fn remove(&self, id: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        Self::done(self.library.remove(id), cx)
    }

    /// Done once the change is, and this shows it.
    fn done(
        change: JoinHandle<Result<(), String>>,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        cx.spawn(async move |this, cx| {
            let changed = change.await;
            let _ = this.update(cx, Self::catch_up);
            changed.unwrap_or_else(|error| Err(error.to_string()))
        })
    }
}
