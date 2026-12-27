//! Has the agent of a session without messages take a look at its project
//! first, while its chat shows (`fleetify_viewmodel::chat::introduction`).
//! Which sessions are past that is kept: a chat that was cleared looks new too.

use std::time::Duration;

use fleetify_client::protocol::Session;
use fleetify_viewmodel::chat::introduction as words;
use fleetify_viewmodel::chat::{ChatTranscriptVm, ChatsVm, Outgoing, Role, Transcript};
use fleetify_viewmodel::sessions::SessionListVm;
use tokio::runtime::Handle;
use tokio::task::AbortHandle;
use tokio::time::{sleep, sleep_until, timeout, Instant};

use crate::session_removal::is_terminal_linked;
use crate::ui_state::UiStateStore;

/// When the second line comes, and when the agent is asked: once both are
/// written.
const LOOKS_AFTER: Duration = Duration::from_millis(700);
const ASKS_AFTER: Duration = Duration::from_secs(2);
const READY_AFTER: Duration = Duration::from_millis(350);
/// How long nothing may happen in the chat while no turn runs.
const IDLE_LIMIT: Duration = Duration::from_secs(30);
/// How long a letter takes.
const LETTER: Duration = Duration::from_millis(15);

/// A chat that shows. Once it is gone, no introduction begins there; one whose
/// agent was asked already goes on.
#[must_use]
pub struct Shown(AbortHandle);

impl Drop for Shown {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Introduces the session `id` in its `chats`, if it is new.
pub fn show(
    sessions: &SessionListVm,
    chats: &ChatsVm,
    remembered: &UiStateStore,
    runtime: &Handle,
    id: &str,
) -> Shown {
    let introduction = Introduction {
        sessions: sessions.clone(),
        chat: chats.open(id),
        remembered: remembered.clone(),
        id: id.to_owned(),
    };
    let handle = runtime.clone();
    let follows = runtime.spawn(async move {
        let Some(session) = introduction.is_due().await else {
            return;
        };
        if introduction.asks(&session).await {
            handle.spawn(async move { introduction.ends().await });
        }
    });
    Shown(follows.abort_handle())
}

/// Whether where `session` works can still be picked over its composer.
pub fn is_unset(session: &Session, chat: &Transcript, remembered: &UiStateStore) -> bool {
    words::is_unused(chat)
        && !words::is_on(chat)
        && !is_terminal_linked(session)
        && !remembered.has_begun(&session.id)
}

struct Introduction {
    sessions: SessionListVm,
    chat: ChatTranscriptVm,
    remembered: UiStateStore,
    id: String,
}

impl Introduction {
    fn shown(&self) -> Transcript {
        self.chat.transcript().snapshot()
    }

    /// Waits until the session has a folder and is known to have no messages.
    /// `None` once it is past all this.
    async fn is_due(&self) -> Option<Session> {
        let mut chat = self.chat.transcript().subscribe();
        let mut sessions = self.sessions.sessions().subscribe();
        loop {
            let shown = self.shown();
            if words::has_begun(&shown) {
                self.remembered.note_begun(&self.id);
                return None;
            }
            if self.remembered.has_begun(&self.id) || words::has_users(&shown) {
                return None;
            }
            let known = self.sessions.sessions().snapshot();
            let session = known.0.iter().find(|session| session.id == self.id);
            // The hidden prompt would become a turn of the conversation that the
            // user has in a terminal.
            let session = session
                .filter(|session| !session.project_path.is_empty() && !is_terminal_linked(session));
            if let Some(session) = session.filter(|_| words::is_unused(&shown)) {
                return Some(Session::clone(session));
            }
            tokio::select! {
                update = chat.next() => update.map(drop)?,
                update = sessions.next() => update.map(drop)?,
            }
        }
    }

    /// Says what is going to happen, and asks the agent. False if the user was
    /// quicker.
    async fn asks(&self, session: &Session) -> bool {
        let begins = Instant::now();
        let (setting_id, setting) = (words::setting_id(&self.id), words::setting(session));
        tokio::join!(
            self.writes(&setting_id, &setting),
            async {
                sleep_until(begins + LOOKS_AFTER).await;
                self.writes(&words::looks_id(&self.id), words::LOOKS).await;
            },
            sleep_until(begins + ASKS_AFTER),
        );
        let shown = self.shown();
        let is_free = words::is_unused(&shown) && !words::has_users(&shown);
        // Two pages may show it, and one of them asks.
        if !self.remembered.note_begun(&self.id) || !is_free {
            return false;
        }
        let title = words::title(session);
        if title != session.title {
            // The agent names it better soon.
            drop(self.sessions.rename(&self.id, &title));
        }
        self.chat.send(Outgoing {
            text: words::PROMPT.to_owned(),
            quiet: true,
            ..Outgoing::default()
        });
        true
    }

    /// Names the session as its agent does, and says that it is the user's turn.
    async fn ends(&self) {
        let mut updates = self.chat.transcript().subscribe();
        let answer = loop {
            let shown = self.shown();
            let runs = shown.turn.running;
            if let Some(answer) = words::answer(&shown).filter(|_| !runs) {
                break answer;
            }
            // The user went on without it.
            if words::has_users(&shown) {
                return;
            }
            // One that doesn't start, or ends without an answer, won't give any.
            let next = match timeout(IDLE_LIMIT, updates.next()).await {
                Ok(next) => next.is_some(),
                Err(_) => runs,
            };
            if !next {
                return;
            }
        };
        if let Some(name) = words::name_in(&answer) {
            drop(self.sessions.rename(&self.id, &name).await);
        }
        sleep(READY_AFTER).await;
        if !words::has_users(&self.shown()) {
            self.writes(&words::ready_id(&self.id), words::READY).await;
        }
    }

    /// Writes `text` into the chat, letter by letter.
    async fn writes(&self, message: &str, text: &str) {
        for (at, letter) in text.char_indices() {
            let so_far = &text[..at + letter.len_utf8()];
            self.chat.put(message, Role::Assistant, so_far);
            sleep(LETTER).await;
        }
    }
}
