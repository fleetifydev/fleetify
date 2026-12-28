//! The session that isn't started yet, as the window has it: it opens, is set
//! up, and becomes one of the backend's with its first message.

use fleetify_client::protocol::{Session, SessionChange};
use fleetify_host::new_session;
use fleetify_viewmodel::chat::{ChatTranscriptVm, Outgoing, Role};
use fleetify_viewmodel::draft::{Defaults, Draft, Source, WELCOME};
use fleetify_viewmodel::navigation::{Location, Page};
use gpui::{AsyncApp, Context};

use crate::chat::Unsent;
use crate::state::AppState;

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
        new_session::defaults(&*self.services)
    }

    /// Opens a new session, which starts with its first message.
    pub fn new_session(&mut self, cx: &mut Context<Self>) {
        self.history.go_to(Location {
            page: Page::Fleet,
            session: None,
        });
        self.leave_panes();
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
        self.close_gone_panes(cx);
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
        let (client, draft) = (self.client.clone(), composing.draft.clone());
        let started = async move { new_session::start(&client, &draft).await };
        let started = self.runtime.spawn(started);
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
