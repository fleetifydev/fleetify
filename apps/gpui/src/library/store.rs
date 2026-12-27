//! What is in the library, as the whole app knows it.

use std::future::Future;

use fleetify_client::protocol::{LibraryDraft, LibraryItem};
use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::library::{refusal, Library};
use gpui::{Context, SharedString, Task};
use tokio::runtime::Handle;

use crate::ask::ask;

pub struct LibraryStore {
    runtime: Handle,
    client: Client,
    known: Library,
    /// How often this app has changed the items.
    changes: usize,
    /// Why the items couldn't be read the last time.
    error: Option<SharedString>,
    /// The same of the plugins.
    plugins_error: Option<SharedString>,
    reading: Option<Task<()>>,
    reading_plugins: Option<Task<()>>,
}

impl LibraryStore {
    pub fn new(runtime: Handle, client: Client) -> Self {
        Self {
            runtime,
            client,
            known: Library::default(),
            changes: 0,
            error: None,
            plugins_error: None,
            reading: None,
            reading_plugins: None,
        }
    }

    pub fn runtime(&self) -> &Handle {
        &self.runtime
    }

    pub fn known(&self) -> &Library {
        &self.known
    }

    pub fn error(&self) -> Option<SharedString> {
        self.error.clone()
    }

    pub fn plugins_error(&self) -> Option<SharedString> {
        self.plugins_error.clone()
    }

    /// Reads the items and the plugins again.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.read_items(cx);
        let client = self.client.clone();
        let asked = self.ask(async move { client.plugins().await });
        self.reading_plugins = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.reading_plugins = None;
                this.plugins_error = answer
                    .map(|all| this.known.list_plugins(all))
                    .err()
                    .map(Into::into);
                cx.notify();
            });
        }));
    }

    fn read_items(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let changes = self.changes;
        let asked = self.ask(async move { client.library_items().await });
        self.reading = Some(cx.spawn(async move |this, cx| {
            let answer = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                // The list may be from before the change.
                if this.changes != changes {
                    this.read_items(cx);
                } else {
                    this.keep(answer, cx);
                }
            });
        }));
    }

    fn keep(&mut self, answer: Result<Vec<LibraryItem>, String>, cx: &mut Context<Self>) {
        self.error = answer.map(|all| self.known.list(all)).err().map(Into::into);
        cx.notify();
    }

    /// Saves something new, or in place of the item with this `id`. Done once
    /// the list has it.
    pub fn save(
        &mut self,
        id: Option<String>,
        draft: LibraryDraft,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        self.change(
            |client| async move {
                match id {
                    Some(id) => client.set_library_item(&id, &draft).await,
                    None => client.add_library_item(&draft).await,
                }
                .map(|_| ())
            },
            cx,
        )
    }

    /// Deletes the item `id`, and what was written for the agents from it.
    pub fn remove(&mut self, id: String, cx: &mut Context<Self>) -> Task<Result<(), String>> {
        self.change(
            |client| async move { client.remove_library_item(&id).await },
            cx,
        )
    }

    /// Changes the items, and lists what is there then. Also if that fails: it
    /// may have been done in part, or the item may be gone.
    fn change<F>(
        &mut self,
        call: impl FnOnce(Client) -> F,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>>
    where
        F: Future<Output = Result<(), ClientError>> + Send + 'static,
    {
        let client = self.client.clone();
        let changed = self.ask(call(self.client.clone()));
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let changed = changed.await;
            let Ok(changes) = this.update(cx, |this, _| {
                this.changes += 1;
                this.changes
            }) else {
                return changed;
            };
            let listed = ask(
                &runtime,
                refusal,
                async move { client.library_items().await },
            );
            let listed = listed.await;
            let _ = this.update(cx, |this, cx| {
                // Else a later change lists them.
                if this.changes == changes {
                    this.keep(listed, cx);
                }
            });
            changed
        })
    }

    fn ask<T: Send + 'static>(
        &self,
        call: impl Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> impl Future<Output = Result<T, String>> {
        ask(&self.runtime, refusal, call)
    }
}
