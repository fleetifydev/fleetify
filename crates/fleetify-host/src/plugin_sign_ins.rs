//! Signing in to the MCP servers of the plugins, for as long as their page shows
//! (`detail/PluginConnections.tsx`). The user does it in the browser, whose page
//! the app opens.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use fleetify_viewmodel::plugins::{Connection, SignIns, Wanted};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinHandle};

use crate::mcp_servers::{self, McpStore};

/// How often a server is looked at while the user signs in to it, and for how
/// long.
const LOOKS: Duration = Duration::from_secs(2);
const LONGEST: Duration = Duration::from_secs(5 * 60);

/// Nobody waits for a sign-in any more once this is dropped.
pub struct PluginSignIns {
    kept: Arc<Kept>,
    follows: AbortHandle,
}

struct Kept {
    mcp: McpStore,
    runtime: Handle,
    now: watch::Sender<SignIns>,
    /// Who looks at a server until the user is signed in to it.
    waits: Mutex<HashMap<String, AbortHandle>>,
}

impl PluginSignIns {
    /// Lists the servers again, too.
    pub fn new(mcp: McpStore, runtime: Handle) -> Self {
        mcp.read();
        let mut servers = mcp.watch();
        let kept = Arc::new(Kept {
            mcp,
            runtime: runtime.clone(),
            now: watch::Sender::default(),
            waits: Mutex::default(),
        });
        let this = kept.clone();
        let follows = runtime.spawn(async move {
            loop {
                this.follow();
                if servers.changed().await.is_err() {
                    return;
                }
            }
        });
        Self {
            kept,
            follows: follows.abort_handle(),
        }
    }

    pub fn watch(&self) -> watch::Receiver<SignIns> {
        self.kept.now.subscribe()
    }

    /// Lists the servers again.
    pub fn retry(&self) {
        self.kept.mcp.read();
    }

    /// Has these servers looked at.
    pub fn look(&self, servers: &[String], wanted: Wanted) {
        self.kept.now.send_if_modified(|now| {
            now.want(servers, wanted);
            false
        });
        self.kept.follow();
    }

    /// Has the user sign in to a server. Gives the page that the app is to open
    /// for it, and to say of with [`Self::opened`] whether it did. Nothing where
    /// somebody is at it already, or where it failed.
    pub fn sign_in(&self, name: &str) -> JoinHandle<Option<String>> {
        let is_first = self.kept.now.send_if_modified(|now| {
            let is_free = !now.signing.contains(name) && !now.busy.contains(name);
            if is_free {
                now.errors.remove(name);
                now.busy.insert(name.to_owned());
                now.signing.insert(name.to_owned());
            }
            is_free
        });
        let (kept, name) = (self.kept.clone(), name.to_owned());
        self.kept.runtime.spawn(async move {
            if !is_first {
                return None;
            }
            let page = kept.mcp.sign_in(&name).await;
            kept.now.send_modify(|now| {
                now.busy.remove(&name);
                if let Err(why) = &page {
                    now.errors.insert(name.clone(), why.clone());
                    now.signing.remove(&name);
                }
            });
            page.ok()
        })
    }

    /// The page of a sign-in was opened, or none could be. Waits for the user
    /// then.
    pub fn opened(&self, name: &str, is_open: bool) {
        const NO_PAGE: &str = "The server names no page that can be opened.";
        // The user may not want to any more by now.
        if !self.kept.now.borrow().signing.contains(name) {
            return;
        }
        if !is_open {
            self.kept.now.send_modify(|now| {
                now.errors.insert(name.to_owned(), NO_PAGE.to_owned());
                now.signing.remove(name);
            });
            return;
        }
        // What was found out about its sign-in is saved with it.
        self.kept.mcp.read_quietly();
        let mut waits = self.kept.waits();
        let (kept, of) = (self.kept.clone(), name.to_owned());
        let waiting = self.kept.runtime.spawn(async move {
            kept.wait_for(&of).await;
            kept.now.send_modify(|now| {
                now.signing.remove(&of);
            });
        });
        if let Some(before) = waits.insert(name.to_owned(), waiting.abort_handle()) {
            before.abort();
        }
    }

    /// The user doesn't go on with a sign-in.
    pub fn cancel(&self, name: &str) {
        if let Some(waiting) = self.kept.waits().remove(name) {
            waiting.abort();
        }
        self.kept
            .now
            .send_if_modified(|now| now.signing.remove(name));
    }

    /// Goes on whether it is waited for or not.
    pub fn sign_out(&self, name: &str) {
        let is_first = self.kept.now.send_if_modified(|now| {
            let is_first = now.busy.insert(name.to_owned());
            if is_first {
                now.errors.remove(name);
            }
            is_first
        });
        if !is_first {
            return;
        }
        let (kept, name) = (self.kept.clone(), name.to_owned());
        self.kept.runtime.spawn(async move {
            let answer = kept.mcp.sign_out(&name).await;
            if answer.is_ok() {
                // It says itself what went wrong.
                let _ = kept.mcp.probe(&name).await;
            }
            kept.now.send_modify(|now| {
                if let Err(why) = answer {
                    now.errors.insert(name.clone(), why);
                }
                now.busy.remove(&name);
            });
        });
    }
}

impl Drop for PluginSignIns {
    fn drop(&mut self) {
        self.follows.abort();
        for (_, waiting) in self.kept.waits().drain() {
            waiting.abort();
        }
    }
}

/// Why nothing is known of any server.
pub fn list_error(servers: &mcp_servers::Known) -> Option<&str> {
    let is_unknown = !servers.servers.is_listed() && !servers.is_reading;
    servers.error.as_deref().filter(|_| is_unknown)
}

impl Kept {
    fn waits(&self) -> MutexGuard<'_, HashMap<String, AbortHandle>> {
        // Whole between any two calls, whoever panicked with it.
        self.waits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes note of how the servers stand now, and has those looked at that are
    /// listed by now.
    fn follow(&self) {
        let servers = self.mcp.watch().borrow().servers.clone();
        let mut looked_at = Vec::new();
        self.now.send_if_modified(|now| {
            // Whoever hears of it may want them looked at again: nobody is told of
            // that alone, or it would go round and round.
            let is_new;
            (looked_at, is_new) = now.follow(&servers);
            is_new
        });
        for name in looked_at {
            // It goes on by itself.
            drop(self.mcp.probe(&name));
        }
    }

    /// Looks at a server until the user is signed in to it.
    async fn wait_for(&self, name: &str) {
        let started = Instant::now();
        while started.elapsed() < LONGEST {
            tokio::time::sleep(LOOKS).await;
            // It says itself what went wrong.
            let _ = self.mcp.probe(name).await;
            let is_over = {
                let servers = self.mcp.watch();
                let servers = servers.borrow();
                let server = servers.servers.get(name);
                server.is_none_or(|server| Connection::of(&server.status) == Connection::Connected)
            };
            if is_over {
                // Its settings may have changed with the sign-in.
                self.mcp.read_quietly();
                return;
            }
        }
    }
}
