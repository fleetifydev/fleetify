//! The folders of the user's servers, to pick one for a new session
//! (`chat/remote-ssh-panel.tsx`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use fleetify_client::protocol::ServerPlace;
use fleetify_viewmodel::remote::folders::{Browsing, Doing};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::remote_servers::RemoteServers;

/// What the user looks at of a server, if they look at one.
#[derive(Clone)]
pub struct ServerFolders {
    servers: RemoteServers,
    runtime: Handle,
    now: watch::Sender<Option<Browsing>>,
    /// Counts what was asked for: only the last answer counts.
    asked: Arc<AtomicU64>,
}

impl ServerFolders {
    pub fn new(servers: RemoteServers, runtime: Handle) -> Self {
        Self {
            servers,
            runtime,
            now: watch::Sender::default(),
            asked: Arc::default(),
        }
    }

    pub fn watch(&self) -> watch::Receiver<Option<Browsing>> {
        self.now.subscribe()
    }

    /// Reads `at` on the server `id`, which it connects to first if need be.
    pub fn open(&self, id: &str, at: ServerPlace) {
        let number = self.asked.fetch_add(1, Ordering::Relaxed) + 1;
        let doing = if self.servers.is_connected(id) {
            Doing::Reading
        } else {
            Doing::Connecting
        };
        self.now.send_modify(|now| {
            let folder = now.take().filter(|had| had.server == id);
            *now = Some(Browsing {
                server: id.to_owned(),
                folder: folder.and_then(|had| had.folder),
                doing,
            });
        });
        let this = self.clone();
        let id = id.to_owned();
        self.runtime.spawn(async move {
            let reads = || this.put(number, |now| now.doing = Doing::Reading);
            let read = this.servers.folder(&id, &at, reads).await;
            this.put(number, |now| match read {
                Ok(folder) => {
                    now.folder = Some(folder);
                    now.doing = Doing::Nothing;
                }
                Err(why) => now.doing = Doing::Failed { at, why },
            });
        });
    }

    /// Goes back to the servers.
    pub fn leave(&self) {
        self.asked.fetch_add(1, Ordering::Relaxed);
        self.now.send_replace(None);
    }

    /// Takes the answer to what was asked for `number`th, unless something else
    /// was since.
    fn put(&self, number: u64, change: impl FnOnce(&mut Browsing)) {
        self.now.send_if_modified(|now| {
            let is_last = self.asked.load(Ordering::Relaxed) == number;
            match now {
                Some(now) if is_last => {
                    change(now);
                    true
                }
                _ => false,
            }
        });
    }
}
