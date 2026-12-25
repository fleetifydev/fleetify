//! The session behind Fleet's own chat, as the window has it: until the user
//! first writes to Fleet there is only a draft of it.

use fleetify_client::protocol::{Session, SessionChange};
use fleetify_viewmodel::chat::{ChatTranscriptVm, Outgoing};
use fleetify_viewmodel::draft::{Draft, FLEET_ID};
use gpui::{AsyncApp, Context};

use crate::chat::Unsent;
use crate::draft::said;
use crate::state::AppState;

/// Fleet's own session while there is none yet.
pub(crate) struct Own {
    draft: Draft,
    /// It is being started.
    is_starting: bool,
    /// The message it couldn't be started with, for the composer.
    unsent: Option<Unsent>,
}

impl AppState {
    /// What Fleet's own session goes by.
    pub fn fleet_id(&self) -> &str {
        self.list().fleet.as_deref().unwrap_or(FLEET_ID)
    }

    /// Whether a session is Fleet's own.
    pub fn is_fleets(&self, id: &str) -> bool {
        self.list().fleet.as_deref() == Some(id)
    }

    /// The draft of Fleet's own session.
    pub fn fleet_draft(&self) -> Option<&Draft> {
        self.fleet_own.as_ref().map(|own| &own.draft)
    }

    /// Has Fleet be there to write to. What the user chose for it stays.
    pub fn need_fleet(&mut self) {
        let is_kept = self
            .fleet_own
            .as_ref()
            .is_some_and(|own| own.is_starting || own.unsent.is_some() || own.draft.is_chosen());
        if self.list().fleet.is_some() || is_kept {
            return;
        }
        let draft = Draft::of_fleet(self.defaults());
        self.fleet_own = Some(Own {
            draft,
            is_starting: false,
            unsent: None,
        });
        self.look_at_fleet();
    }

    /// Looks at the draft again, now that there may be other agents or models,
    /// or its session.
    pub(crate) fn look_at_fleet(&mut self) {
        if self.list().fleet.is_some() {
            self.fleet_own = None;
        }
        let lineup = self.lineup().clone();
        if let Some(own) = &mut self.fleet_own {
            own.draft.heal(&lineup);
        }
    }

    /// Changes what Fleet's own session is going to be.
    pub fn change_fleet(&mut self, change: &SessionChange, cx: &mut Context<Self>) {
        if let Some(own) = &mut self.fleet_own {
            own.draft.change(change);
            cx.notify();
        }
    }

    /// Fleet's own chat, to show it.
    pub(crate) fn fleet_chat(&mut self, cx: &mut Context<Self>) -> ChatTranscriptVm {
        let id = self.fleet_id().to_owned();
        if id == FLEET_ID {
            return self.chats().open_new(FLEET_ID);
        }
        let started = self.fleet_started.take();
        let started = started.filter(|chat| chat.session_id() == id);
        started.unwrap_or_else(|| self.chat(&id, cx))
    }

    /// Whether Fleet's own session is being started.
    pub fn is_fleet_starting(&self) -> bool {
        self.fleet_own.as_ref().is_some_and(|own| own.is_starting)
    }

    /// Keeps the message that Fleet's session couldn't be started with until its
    /// composer is there again.
    pub(crate) fn keep_for_fleet(&mut self, unsent: Unsent) {
        if let Some(own) = &mut self.fleet_own {
            own.unsent = Some(unsent);
        }
    }

    pub(crate) fn take_for_fleet(&mut self) -> Option<Unsent> {
        self.fleet_own.as_mut()?.unsent.take()
    }

    /// Starts Fleet's own session with this message. `failed` is called when
    /// that doesn't work, with the reason.
    pub fn start_fleet(
        &mut self,
        message: Outgoing,
        failed: impl FnOnce(String, &mut AsyncApp) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(own) = self.fleet_own.as_mut().filter(|own| !own.is_starting) else {
            return;
        };
        own.is_starting = true;
        let (client, new) = (self.client.clone(), own.draft.body(""));
        let asked = async move { client.create_session(&new).await };
        let started = self.runtime.spawn(asked);
        cx.spawn(async move |this, cx| {
            let started = match started.await {
                Ok(started) => started.map_err(said),
                Err(error) => Err(error.to_string()),
            };
            match started {
                Ok(session) => {
                    let _ = this.update(cx, |this, cx| this.fleet_started(session, message, cx));
                }
                Err(why) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(own) = &mut this.fleet_own {
                            own.is_starting = false;
                        }
                        cx.notify();
                    });
                    failed(why, cx);
                }
            }
        })
        .detach();
    }

    /// Sends the first `message`. The map goes over to the session's chat once
    /// that is in the list.
    fn fleet_started(&mut self, session: Session, message: Outgoing, cx: &mut Context<Self>) {
        let id = session.id.clone();
        self.vm.add(session);
        let chat = self.chats().open(&id);
        chat.send(message);
        self.fleet_started = Some(chat);
        cx.notify();
    }
}
