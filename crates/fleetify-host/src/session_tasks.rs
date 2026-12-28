//! What goes on beside the chats of the sessions
//! (`workspace/panes/tasks-pane.tsx`), followed while somebody looks.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_client::Client;
use fleetify_viewmodel::chat::{ChatsVm, Transcript};
use fleetify_viewmodel::sessions::SessionListVm;
use fleetify_viewmodel::workspace::tasks::{folder_of, plain, tasks, Board, Heard, Tasks};
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};
use tokio::time::Instant;

use crate::browser::KnownServers;

/// How often it is asked whether the servers still answer.
const ASKS: Duration = Duration::from_secs(4);
/// How often a command's output is read again while it runs.
pub const READS: Duration = Duration::from_millis(1500);

/// Cheap to clone.
#[derive(Clone)]
pub struct SessionTasks {
    client: Client,
    runtime: Handle,
    chats: ChatsVm,
    sessions: SessionListVm,
    servers: KnownServers,
    all: Arc<Mutex<HashMap<String, Arc<Kept>>>>,
}

/// What is kept of a session, for as long as the user is signed in.
#[derive(Default)]
struct Kept {
    board: Mutex<Board>,
    now: watch::Sender<Arc<Tasks>>,
    cleared: Notify,
    /// Changed only with all of them locked.
    is_followed: Mutex<bool>,
}

/// What a command wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    pub text: String,
    /// There was more of it before.
    pub is_cut: bool,
}

/// What such a lock guards is whole between any two calls.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SessionTasks {
    pub fn new(
        client: Client,
        runtime: Handle,
        chats: ChatsVm,
        sessions: SessionListVm,
        servers: KnownServers,
    ) -> Self {
        Self {
            client,
            runtime,
            chats,
            sessions,
            servers,
            all: Arc::default(),
        }
    }

    /// The tasks of a session, as they change. They are followed for as long as
    /// somebody has this.
    pub fn watch(&self, session: &str) -> watch::Receiver<Arc<Tasks>> {
        let mut all = lock(&self.all);
        let kept = all.entry(session.to_owned()).or_default().clone();
        let watched = kept.now.subscribe();
        if !std::mem::replace(&mut *lock(&kept.is_followed), true) {
            self.runtime
                .spawn(follow(self.clone(), session.into(), kept));
        }
        watched
    }

    /// Takes those that are done off the list.
    pub fn clear_finished(&self, session: &str) {
        let Some(kept) = lock(&self.all).get(session).cloned() else {
            return;
        };
        let now = kept.now.borrow().clone();
        lock(&kept.board).clear(&now.finished);
        kept.cleared.notify_one();
        self.chats.open(session).clear_finished_subagents();
    }

    /// Stops the turn, and with it what its agent left running.
    pub fn stop(&self, session: &str) {
        self.chats.open(session).stop();
    }

    /// The end of what a command wrote into `file`, or nothing once that is
    /// gone.
    pub async fn output(&self, file: &str) -> Option<Output> {
        let read = self.client.task_output(file).await;
        let read = read.inspect_err(|error| tracing::debug!(%error, "no output was read"));
        let read = read.ok().flatten()?;
        Some(Output {
            text: plain(&read.text),
            is_cut: read.truncated,
        })
    }

    /// What the chat of a session says, and all the servers that there are for it.
    fn heard(&self, session: &str, said: &Transcript) -> Heard {
        let heard = Heard::of(&said.messages, &said.answer);
        let servers = self.servers.list(&self.folder(session), &heard);
        heard.with_servers(servers)
    }

    /// Whether nobody looks any more, and then this is no longer followed.
    fn lets_go(&self, kept: &Kept) -> bool {
        let _all = lock(&self.all);
        let is_over = kept.now.receiver_count() == 0;
        if is_over {
            *lock(&kept.is_followed) = false;
        }
        is_over
    }

    fn folder(&self, session: &str) -> String {
        let all = self.sessions.sessions().snapshot().0;
        let session = all.iter().find(|one| one.id == session);
        session.map_or_else(String::new, |session| folder_of(session).to_owned())
    }
}

async fn follow(all: SessionTasks, session: Box<str>, kept: Arc<Kept>) {
    let chat = all.chats.open(&session);
    let mut changes = chat.transcript().subscribe();
    let mut now = chat.transcript().snapshot();
    let mut servers = all.servers.watch();
    let mut heard = all.heard(&session, &now);
    let mut ports = heard.ports();
    let mut asks_at = Instant::now();
    let mut asking = None;
    loop {
        let folder = all.folder(&session);
        let next = tasks(&now.subagents, &heard, &folder, &lock(&kept.board));
        kept.now.send_if_modified(|shown| {
            let is_new = **shown != next;
            if is_new {
                *shown = Arc::new(next);
            }
            is_new
        });
        // Until something is to be shown differently.
        loop {
            if asking.is_none() && !ports.is_empty() {
                let (client, ports) = (all.client.clone(), ports.clone());
                asking = Some(Box::pin(async move {
                    tokio::time::sleep_until(asks_at).await;
                    client.open_ports(&ports).await
                }));
            }
            let answer = async {
                match &mut asking {
                    Some(asking) => asking.await,
                    None => std::future::pending().await,
                }
            };
            let has_said = tokio::select! {
                change = changes.next() => {
                    if change.is_none() {
                        *lock(&kept.is_followed) = false;
                        return;
                    }
                    let next = chat.transcript().snapshot();
                    let has_messages = !Arc::ptr_eq(&next.messages, &now.messages)
                        || next.answer.len() != now.answer.len();
                    let has_agents = !Arc::ptr_eq(&next.subagents, &now.subagents);
                    now = next;
                    if has_agents && !has_messages {
                        break;
                    }
                    has_messages
                }
                // A terminal told of one.
                changed = servers.changed() => changed.is_ok(),
                answer = answer => {
                    asking = None;
                    asks_at = Instant::now() + ASKS;
                    if let Ok(open) = answer {
                        lock(&kept.board).hear(&open, since_epoch());
                        break;
                    }
                    false
                }
                () = kept.cleared.notified() => break,
                () = kept.now.closed() => {
                    if all.lets_go(&kept) {
                        return;
                    }
                    false
                }
            };
            if has_said {
                heard = all.heard(&session, &now);
                let next = heard.ports();
                if next != ports {
                    ports = next;
                    asks_at = Instant::now();
                    asking = None;
                }
                break;
            }
        }
    }
}

fn since_epoch() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| i64::try_from(now.as_millis()).unwrap_or(i64::MAX))
}
