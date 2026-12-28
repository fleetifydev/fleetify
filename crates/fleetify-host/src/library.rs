//! What is in the library (`library-page.tsx`), as the whole app knows it, and
//! the files that the user picks for it. What an error says is for the user.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::{HandlerFile, LibraryDraft};
use fleetify_client::Client;
use fleetify_viewmodel::library::{refusal, Library};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// The largest file that is read: the backend takes little more in one call.
const LIMIT: u64 = 1024 * 1024;

/// What is known of the library.
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub library: Library,
    /// Why the items couldn't be read the last time.
    pub error: Option<String>,
    /// The same of the plugins.
    pub plugins_error: Option<String>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct LibraryStore {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    runtime: Handle,
    now: watch::Sender<Known>,
    state: Mutex<State>,
}

/// How often something was done. What was asked for later knows more.
#[derive(Default)]
struct State {
    reads: usize,
    plugin_reads: usize,
    /// This app changed the items. A list that was asked for before that may
    /// not know of it.
    changes: usize,
}

impl LibraryStore {
    pub fn new(client: Client, runtime: Handle) -> Self {
        Self {
            kept: Arc::new(Kept {
                client,
                runtime,
                now: watch::Sender::default(),
                state: Mutex::default(),
            }),
        }
    }

    pub fn watch(&self) -> watch::Receiver<Known> {
        self.kept.now.subscribe()
    }

    /// Reads the items and the plugins again.
    pub fn read(&self) {
        let (items, plugins) = {
            let mut state = self.state();
            state.reads += 1;
            state.plugin_reads += 1;
            (state.reads, state.plugin_reads)
        };
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            tokio::join!(this.list(items), this.list_plugins(plugins));
        });
    }

    async fn list(&self, nth: usize) {
        loop {
            let changes = self.state().changes;
            let answer = self.kept.client.library_items().await;
            let state = self.state();
            if state.reads != nth {
                return;
            }
            if state.changes != changes {
                continue;
            }
            self.kept.now.send_modify(|now| match answer {
                Ok(all) => {
                    now.library.list(all);
                    now.error = None;
                }
                Err(why) => now.error = Some(refusal(&why)),
            });
            return;
        }
    }

    async fn list_plugins(&self, nth: usize) {
        let answer = self.kept.client.plugins().await;
        if self.state().plugin_reads != nth {
            return;
        }
        self.kept.now.send_modify(|now| match answer {
            Ok(all) => {
                now.library.list_plugins(all);
                now.plugins_error = None;
            }
            Err(why) => now.plugins_error = Some(refusal(&why)),
        });
    }

    /// Saves something new, or in place of the item with this `id`. Done once
    /// the list has it. Goes on whether it is waited for or not.
    pub fn save(&self, id: Option<String>, draft: LibraryDraft) -> JoinHandle<Result<(), String>> {
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            let client = &this.kept.client;
            let saved = match id {
                Some(id) => client.set_library_item(&id, &draft).await,
                None => client.add_library_item(&draft).await,
            };
            this.changed().await;
            saved.map(|_| ()).map_err(|why| refusal(&why))
        })
    }

    /// Deletes the item `id`, and what was written for the agents from it. Goes
    /// on whether it is waited for or not.
    pub fn remove(&self, id: String) -> JoinHandle<Result<(), String>> {
        let this = self.clone();
        self.kept.runtime.spawn(async move {
            let removed = this.kept.client.remove_library_item(&id).await;
            this.changed().await;
            removed.map_err(|why| refusal(&why))
        })
    }

    /// Lists what is there after a change. Also if that failed: it may have been
    /// done in part, or the item may be gone.
    async fn changed(&self) {
        let nth = {
            let mut state = self.state();
            state.changes += 1;
            state.reads += 1;
            state.reads
        };
        self.list(nth).await;
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two calls, whoever panicked with it.
        self.kept
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// A file that the user picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub name: String,
    pub content: Vec<u8>,
}

impl Picked {
    /// Reads the file at `path`.
    ///
    /// # Errors
    ///
    /// When it can't be read, or is too large.
    pub async fn read(path: &Path) -> Result<Self, String> {
        let about = tokio::fs::metadata(path).await;
        let about = about.map_err(|error| error.to_string())?;
        if about.len() > LIMIT {
            return Err("The file is larger than 1 MB.".to_owned());
        }
        let content = tokio::fs::read(path).await;
        let content = content.map_err(|error| error.to_string())?;
        let name = path.file_name().unwrap_or_default();
        Ok(Self {
            name: name.to_string_lossy().into_owned(),
            content,
        })
    }

    /// What is written in it, as a browser reads it into a field.
    pub fn text(&self) -> String {
        let text = String::from_utf8_lossy(&self.content);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        text.replace("\r\n", "\n").replace('\r', "\n")
    }

    /// As it is sent with a hook.
    pub fn into_handler(self) -> HandlerFile {
        use base64::Engine as _;
        HandlerFile {
            content_base64: base64::engine::general_purpose::STANDARD.encode(&self.content),
            name: self.name,
        }
    }
}
