//! The side chats of the sessions, for as long as the user is signed in
//! (`lib/side-chat.ts`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::SideEvent;
use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::workspace::side_chat::{Asked, SideChat};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::AbortHandle;

/// Cheap to clone.
#[derive(Clone)]
pub struct SideChats {
    client: Client,
    runtime: Handle,
    all: Arc<Mutex<HashMap<String, Kept>>>,
}

#[derive(Default)]
struct Kept {
    chat: Arc<watch::Sender<Arc<SideChat>>>,
    /// What reads the answer. Ending it closes the stream, by which the backend
    /// knows that nobody waits for it.
    reads: Option<AbortHandle>,
}

impl SideChats {
    pub fn new(client: Client, runtime: Handle) -> Self {
        Self {
            client,
            runtime,
            all: Arc::default(),
        }
    }

    fn all(&self) -> MutexGuard<'_, HashMap<String, Kept>> {
        // Whole between any two calls, whoever panicked with it.
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The side chat of a session, as it changes.
    pub fn watch(&self, session: &str) -> watch::Receiver<Arc<SideChat>> {
        let mut all = self.all();
        let kept = all.entry(session.to_owned()).or_default();
        kept.chat.subscribe()
    }

    /// Asks about a session, unless a question still waits for its answer.
    /// Whether it was asked.
    pub fn ask(&self, session: &str, question: &str) -> bool {
        let mut all = self.all();
        let kept = all.entry(session.to_owned()).or_default();
        let mut asked = None;
        kept.chat.send_if_modified(|chat| {
            asked = Arc::make_mut(chat).ask(question);
            asked.is_some()
        });
        let Some(asked) = asked else {
            return false;
        };
        let (client, chat, id) = (self.client.clone(), kept.chat.clone(), session.to_owned());
        let reads = self.runtime.spawn(read(client, id, asked, chat));
        kept.reads = Some(reads.abort_handle());
        true
    }

    /// Gives up the answer that is waited for.
    pub fn stop(&self, session: &str) {
        self.change(session, SideChat::stop);
    }

    /// Forgets what was asked about a session.
    pub fn clear(&self, session: &str) {
        self.change(session, |chat| {
            chat.clear();
            true
        });
    }

    /// Ends the reading and changes the chat.
    fn change(&self, session: &str, change: impl FnOnce(&mut SideChat) -> bool) {
        let mut all = self.all();
        let Some(kept) = all.get_mut(session) else {
            return;
        };
        if let Some(reads) = kept.reads.take() {
            reads.abort();
        }
        kept.chat
            .send_if_modified(|chat| change(Arc::make_mut(chat)));
    }
}

/// Reads the answer to what was `asked` into `chat`.
async fn read(
    client: Client,
    session: String,
    asked: Asked,
    chat: Arc<watch::Sender<Arc<SideChat>>>,
) {
    let hear = |event| {
        chat.send_if_modified(|chat| Arc::make_mut(chat).hear(asked.id, event));
    };
    let answer = client.ask_aside(&session, &asked.question, &asked.earlier);
    let mut answer = match answer.await {
        Ok(answer) => answer,
        Err(error) => return hear(SideEvent::Failed(why(&error))),
    };
    while let Some(event) = answer.next().await {
        match event {
            Ok(event) => hear(event),
            Err(error) => return hear(SideEvent::Failed(error.to_string())),
        }
    }
    chat.send_if_modified(|chat| Arc::make_mut(chat).end(asked.id));
}

/// Why it couldn't be asked, in words for the user.
fn why(error: &ClientError) -> String {
    match error {
        ClientError::Refused { status, message } => match message.trim() {
            "" => format!("The question could not be asked ({status})."),
            message => message.to_owned(),
        },
        error => error.to_string(),
    }
}
