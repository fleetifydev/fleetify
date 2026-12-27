//! The session that isn't started yet, as the window has it: it opens, is set
//! up, and becomes one of the backend's with its first message.

use fleetify_client::protocol::{NewSession, Session, SessionChange};
use fleetify_client::{Client, ClientError};
use fleetify_desktop::config;
use fleetify_viewmodel::chat::{ChatTranscriptVm, Outgoing, Role};
use fleetify_viewmodel::draft::{self, Defaults, Draft, Source};
use fleetify_viewmodel::navigation::{Location, Page};
use gpui::{AsyncApp, Context};

use crate::chat::Unsent;
use crate::state::AppState;

/// The message that greets.
const WELCOME: &str = "welcome-__composer__";

/// The draft that is open.
pub(crate) struct Composing {
    draft: Draft,
    /// Which one it is, of all there were.
    number: usize,
    /// Its session is being started.
    is_starting: bool,
    /// The message it couldn't be started with, for its composer.
    unsent: Option<Unsent>,
    /// The kind of place whose choices its composer opens with.
    opens_at: Option<Source>,
}

/// What to start a session from.
struct Start {
    clone: Option<draft::Clone>,
    folder: String,
    draft: Draft,
}

impl AppState {
    /// The session that isn't started yet, while its chat shows.
    pub fn draft(&self) -> Option<&Draft> {
        self.composing.as_ref().map(|composing| &composing.draft)
    }

    /// Which draft shows, of all there were.
    pub fn draft_number(&self) -> Option<usize> {
        self.composing.as_ref().map(|composing| composing.number)
    }

    /// What the user wants new sessions to start with.
    pub(crate) fn defaults(&self) -> Defaults {
        let config = self.services.data_dir();
        let config = config.map(|dir| config::load_config_from(&dir));
        let config = config.unwrap_or_default();
        let default = config::session_default_from(&config);
        Defaults {
            folder: config::default_folder_from(&config).map(str::to_owned),
            model: default.model,
            effort: default.effort,
            first_model: config::first_model_from(&config),
        }
    }

    /// Opens a new session, which starts with its first message.
    pub fn new_session(&mut self, cx: &mut Context<Self>) {
        self.history.go_to(Location {
            page: Page::Fleet,
            session: None,
        });
        self.moved(cx);
        let draft = Draft::new(self.defaults(), self.agents_sessions());
        self.drafts += 1;
        self.composing = Some(Composing {
            draft,
            number: self.drafts,
            is_starting: false,
            unsent: None,
            opens_at: None,
        });
        self.heal_draft();
    }

    /// Opens `draft` again, whose session couldn't be started with `unsent`.
    pub(crate) fn reopen_draft(&mut self, draft: Draft, unsent: Unsent, cx: &mut Context<Self>) {
        self.new_session(cx);
        if let Some(composing) = &mut self.composing {
            composing.draft = draft;
            composing.unsent = Some(unsent);
        }
        self.heal_draft();
    }

    /// Opens a new session with the choice of a place of this kind.
    pub fn new_session_from(&mut self, source: Source, cx: &mut Context<Self>) {
        self.new_session(cx);
        if let Some(composing) = &mut self.composing {
            composing.opens_at = Some(source);
        }
    }

    pub(crate) fn take_source(&mut self) -> Option<Source> {
        self.composing.as_mut()?.opens_at.take()
    }

    /// The message the draft couldn't be started with, for its composer.
    pub(crate) fn take_unsent(&mut self) -> Option<Unsent> {
        self.composing.as_mut()?.unsent.take()
    }

    /// The sessions of the user's own agents.
    pub fn agents_sessions(&self) -> impl Iterator<Item = &Session> {
        let hidden = &self.list().options.hidden;
        let all = self.sessions().map(|one| &**one);
        all.filter(|one| !hidden.contains(&one.id) && !self.is_fleets(&one.id))
    }

    /// Has the draft use only what there is, now that this may have changed.
    fn heal_draft(&mut self) {
        let lineup = self.lineup().clone();
        if let Some(composing) = &mut self.composing {
            composing.draft.heal(&lineup);
        }
    }

    pub(crate) fn drop_draft(&mut self) {
        self.composing = None;
        self.handed_over = None;
    }

    /// Looks at the draft again, now that there may be other sessions, agents
    /// or models.
    pub(crate) fn look_at_draft(&mut self, cx: &mut Context<Self>) {
        self.heal_draft();
        // The session that was started from it may be there now.
        let Some(chat) = self.handed_over.take() else {
            return;
        };
        let id = chat.session_id().to_owned();
        if self.sessions().any(|session| session.id == id) {
            self.open_session(&id, cx);
        }
        self.handed_over = Some(chat);
    }

    /// Changes what the session is going to be.
    pub fn set_draft(&mut self, change: impl FnOnce(&mut Draft), cx: &mut Context<Self>) {
        if let Some(composing) = &mut self.composing {
            change(&mut composing.draft);
            cx.notify();
        }
    }

    /// As [`set_draft`](Self::set_draft), for what a session can change too.
    pub fn change_draft(&mut self, change: &SessionChange, cx: &mut Context<Self>) {
        self.set_draft(|draft| draft.change(change), cx);
    }

    /// The draft's chat, to show it.
    pub(crate) fn draft_chat(&self) -> ChatTranscriptVm {
        let chat = self.chats().open_draft();
        self.greet(&chat);
        chat
    }

    /// Says what comes next in the draft's `chat`.
    pub fn greet(&self, chat: &ChatTranscriptVm) {
        if let Some(draft) = self.draft() {
            chat.put(WELCOME, Role::Assistant, &draft.welcome());
        }
    }

    /// Whether the draft's session is being started.
    pub fn is_starting(&self) -> bool {
        self.composing.as_ref().is_some_and(|c| c.is_starting)
    }

    /// Starts the draft's session with this message. `failed` is called when
    /// that doesn't work, with the reason.
    pub fn start_draft(
        &mut self,
        message: Outgoing,
        failed: impl FnOnce(String, &mut AsyncApp) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(composing) = self.composing.as_mut().filter(|c| !c.is_starting) else {
            return;
        };
        composing.is_starting = true;
        let number = composing.number;
        let start = Start {
            clone: composing.draft.to_clone(),
            folder: composing.draft.folder().unwrap_or_default().to_owned(),
            draft: composing.draft.clone(),
        };
        let started = self.runtime.spawn(begin(self.client.clone(), start));
        cx.spawn(async move |this, cx| {
            let started = match started.await {
                Ok(started) => started,
                Err(error) => Err(error.to_string()),
            };
            let session = match started {
                Ok(session) => session,
                Err(why) => {
                    let _ = this.update(cx, |this, cx| {
                        this.not_started(number);
                        cx.notify();
                    });
                    return failed(why, cx);
                }
            };
            let _ = this.update(cx, |this, cx| this.started(number, session, message, cx));
        })
        .detach();
    }

    fn not_started(&mut self, number: usize) {
        let composing = self.composing.as_mut();
        if let Some(composing) = composing.filter(|c| c.number == number) {
            composing.is_starting = false;
        }
    }

    /// Sends the first `message` to `session`, and shows its chat unless the
    /// user went on to something else.
    fn started(
        &mut self,
        number: usize,
        session: Session,
        message: Outgoing,
        cx: &mut Context<Self>,
    ) {
        let id = session.id.clone();
        self.vm.add(session);
        let chat = self.chats().open(&id);
        chat.send(message);
        if self.draft_number() == Some(number) {
            self.handed_over = Some(chat);
            self.look_at_draft(cx);
        }
    }
}

/// Clones what is to be cloned, and creates the session.
async fn begin(client: Client, start: Start) -> Result<Session, String> {
    let folder = match &start.clone {
        Some(draft::Clone { url, branch }) => {
            let cloned = client.clone_repository(url, branch.as_deref()).await;
            cloned.map_err(said)?.path
        }
        None => start.folder,
    };
    let new: NewSession = start.draft.body(&folder);
    let session = client.create_session(&new).await;
    let session = session.map_err(said)?;
    if let Some(change) = start.draft.after() {
        let changed = client.update_session(&session.id, &change).await;
        if let Err(error) = &changed {
            tracing::warn!(%error, "couldn't set a new session's sandbox");
        }
        return Ok(changed.unwrap_or(session));
    }
    Ok(session)
}

/// What went wrong, in the backend's own words if it has any.
pub fn said(error: ClientError) -> String {
    match error {
        ClientError::Refused { message, .. } if !message.is_empty() => message,
        error => error.to_string(),
    }
}
