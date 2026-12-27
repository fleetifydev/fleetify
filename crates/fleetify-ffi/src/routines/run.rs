//! What became of one run (`RunDetailView`): how it stands, and what its agent
//! says and does meanwhile.

use std::future::poll_fn;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::task::Poll;

use fleetify_client::protocol::Attachment;
use fleetify_client::Client;
use fleetify_host::routines::Routines;
use fleetify_viewmodel::chat::{ChatTranscriptVm, ChatsVm, Transcript};
use fleetify_viewmodel::routines::activity::{lacks_start, of_run, parts, summary, Call, Part};
use fleetify_viewmodel::routines::{Book, Run};
use fleetify_viewmodel::sessions::Sessions;
use fleetify_viewmodel::steps::{Line, Names};
use tokio::runtime::Handle;
use tokio::sync::{watch, Mutex, Notify};

use super::{count, Around, RoutineLead, RoutineRunRow, Scene};
use crate::updates::Updates;
use crate::Core;

/// The page of a run.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineRunLook {
    /// Where it leads back to.
    pub routine: Option<RoutineLead>,
    /// `None` once the run is deleted.
    pub shown: Option<RoutineRunShown>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineRunShown {
    pub run: RoutineRunRow,
    pub is_live: bool,
    pub agent: String,
    pub model: String,
    /// Why it failed.
    pub error: Option<String>,
    /// The session it works in.
    pub session: Option<String>,
    pub instructions: String,
    /// How many messages there are, those without anything to show included.
    pub count: u32,
    pub messages: Vec<RoutineRunMessage>,
    /// What stands in place of the messages while there are none.
    pub says: String,
    /// Why they couldn't be read.
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineRunMessage {
    pub id: String,
    pub parts: Vec<RoutineRunPart>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RoutineRunPart {
    /// What the agent said, in markdown.
    Text { text: String },
    /// What it did one after the other, in short and one by one.
    Tools { summary: String, lines: Vec<String> },
}

/// One run, while its page is open. Swift has it [`look`](RoutineRunPage::look)
/// after each [`next`](RoutineRunPage::next), and from time to time.
#[derive(uniffi::Object)]
pub struct RoutineRunPage {
    id: String,
    routine: Option<String>,
    routines: Routines,
    known: Around,
    chats: ChatsVm,
    client: Client,
    runtime: Handle,
    /// Held by whoever waits for the next change.
    book: Mutex<watch::Receiver<Arc<Book>>>,
    sessions: Updates<Sessions>,
    /// A run gets its session a moment after it began.
    followed: std::sync::Mutex<Option<Arc<Followed>>>,
    closed: Notify,
}

/// The chat of the run's session.
struct Followed {
    chat: ChatTranscriptVm,
    updates: Updates<Transcript>,
    /// The servers attached to it, once they were asked for. Held by whoever waits
    /// for that.
    servers: Mutex<watch::Receiver<Vec<Attachment>>>,
    attached: watch::Receiver<Vec<Attachment>>,
    /// The oldest message when older ones were asked for.
    read_before: std::sync::Mutex<Option<String>>,
}

#[uniffi::export]
impl Core {
    /// Opens the page of a run.
    pub fn routine_run(&self, id: String) -> RoutineRunPage {
        let known = Around::of(self);
        let book = self.routines.known();
        let page = RoutineRunPage {
            routine: book.run(&id).map(|run| run.routine_id.clone()),
            id,
            routines: self.routines.clone(),
            chats: self.view_models.chats.clone(),
            client: self.link.client().clone(),
            runtime: self.link.handle().clone(),
            book: Mutex::new(self.routines.book()),
            sessions: Updates::of(known.sessions.sessions()),
            known,
            followed: std::sync::Mutex::default(),
            closed: Notify::new(),
        };
        page.follow();
        page
    }
}

#[uniffi::export]
impl RoutineRunPage {
    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut book = self.book.lock().await;
        let followed = self.followed().clone();
        let attached = async {
            let told = match &followed {
                Some(followed) => followed.servers.lock().await.changed().await.is_ok(),
                None => false,
            };
            // Once they are told, nobody is left to tell more.
            if !told {
                std::future::pending::<()>().await;
            }
        };
        let around = poll_fn(|cx| {
            let chat = followed.as_ref().map(|followed| followed.updates.drain(cx));
            let polled = [self.sessions.drain(cx), chat.unwrap_or(Some(false))];
            if polled.contains(&None) {
                Poll::Ready(false)
            } else if polled.contains(&Some(true)) {
                Poll::Ready(true)
            } else {
                Poll::Pending
            }
        });
        let goes_on = tokio::select! {
            () = self.closed.notified() => false,
            changed = book.changed() => changed.is_ok(),
            () = attached => true,
            goes_on = around => goes_on,
        };
        if goes_on {
            self.follow();
        }
        goes_on
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.sessions.close();
        if let Some(followed) = &*self.followed() {
            followed.updates.close();
        }
        self.closed.notify_one();
    }

    pub fn look(&self) -> RoutineRunLook {
        let book = self.routines.known();
        let scene = self.known.scene(&book, &[]);
        let routine = self.routine.as_deref().and_then(|id| book.routine(id));
        let shown = book.run(&self.id).map(|run| self.shown(run, &scene));
        RoutineRunLook {
            routine: routine.map(|routine| RoutineLead {
                id: routine.id.clone(),
                name: routine.name.clone(),
            }),
            shown: shown.flatten(),
        }
    }

    pub fn stop(&self) {
        self.routines.stop_run(&self.id);
    }
}

impl RoutineRunPage {
    fn followed(&self) -> MutexGuard<'_, Option<Arc<Followed>>> {
        self.followed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Follows the chat of the run's session, once it has one, and reads on
    /// until the run's first message is there.
    fn follow(&self) {
        let book = self.routines.known();
        let Some(run) = book.run(&self.id) else {
            return;
        };
        let Some(session) = &run.session_id else {
            return;
        };
        let mut followed = self.followed();
        let is_it = |followed: &Arc<Followed>| followed.chat.session_id() == session;
        if !followed.as_ref().is_some_and(is_it) {
            *followed = Some(Arc::new(self.open(session)));
        }
        if let Some(followed) = &*followed {
            followed.read_on(run);
        }
    }

    fn open(&self, session: &str) -> Followed {
        let (tell, servers) = watch::channel(Vec::new());
        let (client, chats, id) = (self.client.clone(), self.chats.clone(), session.to_owned());
        self.runtime.spawn(async move {
            // Without an answer their tools are named by the servers' slugs.
            if let Ok(attached) = client.attached_servers(&id).await {
                chats.set_servers(&id, attached.clone());
                tell.send_replace(attached);
            }
        });
        let chat = self.chats.open(session);
        Followed {
            updates: Updates::of(chat.transcript()),
            chat,
            servers: Mutex::new(servers.clone()),
            attached: servers,
            read_before: std::sync::Mutex::default(),
        }
    }

    fn shown(&self, run: &Run, scene: &Scene<'_>) -> Option<RoutineRunShown> {
        let routine = scene.book.routine(&run.routine_id)?;
        let facts = scene.facts(routine);
        let followed = self.followed().clone();
        let transcript = followed
            .as_ref()
            .map(|followed| followed.chat.transcript().snapshot());
        let history = transcript.as_ref().map(|transcript| &transcript.history);
        let is_loading = history.is_some_and(|history| !history.loaded || history.loading_older);
        let says = if is_loading {
            "Loading messages…"
        } else if run.is_running() {
            "Waiting for the first message…"
        } else {
            "No messages recorded for this run."
        };
        let servers = followed.as_ref();
        let servers = servers.map(|followed| followed.attached.borrow().clone());
        let servers = servers.unwrap_or_default();
        let messages = transcript.as_ref();
        let messages = messages.map(|transcript| of_run(&transcript.messages, run));
        let messages = messages.unwrap_or_default();
        let shown = messages.iter().map(|message| RoutineRunMessage {
            id: message.id.clone(),
            parts: parts(message)
                .into_iter()
                .map(|part| match part {
                    Part::Text(text) => RoutineRunPart::Text { text },
                    Part::Tools(calls) => RoutineRunPart::Tools {
                        summary: summary(&calls),
                        lines: calls
                            .iter()
                            .map(|call| line(call, scene, &servers))
                            .collect(),
                    },
                })
                .collect(),
        });
        Some(RoutineRunShown {
            run: scene.run(run),
            is_live: run.is_running(),
            agent: facts.agent,
            model: facts.model,
            error: run.error.clone(),
            session: run.session_id.clone(),
            instructions: routine.instructions.clone(),
            count: count(messages.len()),
            messages: shown.filter(|message| !message.parts.is_empty()).collect(),
            says: says.to_owned(),
            trouble: history.and_then(|history| history.trouble.as_deref().map(str::to_owned)),
        })
    }
}

impl Followed {
    /// Reads older messages, until the run's first is there.
    fn read_on(&self, run: &Run) {
        let transcript = self.chat.transcript().snapshot();
        if !lacks_start(&transcript, run) {
            return;
        }
        let oldest = transcript.messages.first();
        let oldest = oldest.map(|message| message.id.clone());
        let mut before = self
            .read_before
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Asked for once: if they couldn't be read, they are still missing.
        if *before != oldest {
            *before = oldest;
            self.chat.load_older();
        }
    }
}

/// What a call did, in a line.
fn line(call: &Call, scene: &Scene<'_>, servers: &[Attachment]) -> String {
    let server = |slug: &str| {
        let server = servers.iter().find(|server| server.slug == slug);
        server.map_or_else(|| slug.to_owned(), |server| server.server.name.clone())
    };
    let agent = |id: &str| scene.session(id).map(|session| session.title.clone());
    let names = Names {
        server: &server,
        agent: &agent,
    };
    Line::of(&call.tool, &call.input, names).summary()
}
