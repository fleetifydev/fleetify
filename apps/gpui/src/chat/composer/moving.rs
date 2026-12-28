//! Another place to work for a session that is there already, as today's app
//! offers it where nothing was said yet, and where a server refused a turn: the
//! row over the composer comes back until something was picked in it
//! (`chat/chat-view.tsx`).

use fleetify_host::{introduction, new_session};
use fleetify_viewmodel::draft::Draft;
use fleetify_viewmodel::remote::attached::Change;
use gpui::{prelude::*, App, Context, Entity, Window};

use super::setup::{Picked, Setup};
use super::Composer;
use crate::ask::run;
use crate::state::AppState;
use crate::ui::dialog::Question;

impl Composer {
    /// Has the user pick another place for the session.
    pub(super) fn pick_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One that isn't started yet has the row already.
        if self.choices.is_draft() || self.hub.is_some() {
            return;
        }
        let Some(session) = self.state.read(cx).session(&self.session).cloned() else {
            return;
        };
        self.open = None;
        let setup = cx.new(|cx| Setup::moving(self.state.clone(), &session, window, cx));
        self.follow_setup(setup, window, cx);
    }

    /// The row shows for as long as nothing was said in the session's chat.
    pub(super) fn look_at_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choices.is_draft() || self.hub.is_some() {
            return;
        }
        let state = self.state.read(cx);
        let session = state.session(&self.session).cloned();
        let session = session
            .filter(|session| introduction::is_unset(session, &self.seen, &state.remembered));
        let was_unset = std::mem::replace(&mut self.is_unset, session.is_some());
        match session {
            Some(session) if !was_unset => {
                let setup = cx.new(|cx| Setup::first(self.state.clone(), &session, window, cx));
                self.follow_setup(setup, window, cx);
            }
            None if was_unset => {
                self.setup = None;
                cx.notify();
            }
            _ => {}
        }
    }

    fn follow_setup(&mut self, setup: Entity<Setup>, window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_in(&setup, window, |this, setup, window, cx| {
            cx.notify();
            // An older one, which another took the place of.
            if this.setup.as_ref() != Some(&setup) || !setup.read(cx).is_over() {
                return;
            }
            // While nothing was said, there is nothing to ask about, and another
            // place can be picked after this one.
            if !this.is_unset {
                this.setup = None;
            }
            match setup.update(cx, |setup, _| setup.take_picked()) {
                Some(Picked::Place(draft)) if this.is_unset => this.move_to(*draft, window, cx),
                Some(Picked::Place(draft)) => this.ask_to_move(*draft, window, cx),
                Some(Picked::Tools(server)) => this.change_servers(Change::Attach(server), cx),
                None => {}
            }
        })
        .detach();
        self.setup = Some(setup);
        cx.notify();
    }

    /// Moves the session to where `draft` says, once the user agrees.
    fn ask_to_move(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let server = draft.server().map(|(id, _)| id).and_then(|id| {
            let servers = state.remote.read(cx).known();
            servers.get(id).map(|server| server.setup.name.clone())
        });
        let asked = draft.asks_to_move(server.as_deref().unwrap_or("the server"));
        let question = Question {
            title: asked.title.into(),
            message: Some(asked.message.into()),
            agree: asked.confirm.into(),
            ..Question::default()
        };
        let (overlays, state) = (state.overlays.clone(), self.state.clone());
        let id = self.session.clone();
        overlays.update(cx, |overlays, cx| {
            let answer = move |_, window: &mut Window, cx: &mut App| {
                move_session(state, id, draft, |_, _| (), window, cx);
            };
            overlays.ask(question, answer, window, cx);
        });
    }

    fn move_to(&self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let (state, id) = (self.state.clone(), self.session.clone());
        // The row has the place that it still works in then.
        let this = cx.weak_entity();
        let failed = move |window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |this, cx| {
                this.is_unset = false;
                this.setup = None;
                this.look_at_place(window, cx);
                cx.notify();
            });
        };
        move_session(state, id, draft, failed, window, cx);
    }
}

/// Has the session `id` work where `draft` says. `failed` is called where it
/// can't.
fn move_session(
    state: Entity<AppState>,
    id: String,
    draft: Draft,
    failed: impl FnOnce(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let (client, runtime) = {
        let state = state.read(cx);
        (state.client.clone(), state.runtime.clone())
    };
    let moved = run(&runtime, async move {
        new_session::move_to(&client, &id, &draft).await
    });
    window
        .spawn(cx, async move |cx| {
            let moved = moved.await;
            let _ = cx.update(|window, cx| match moved {
                Ok(session) => state.read(cx).vm.replace(session),
                Err(why) => {
                    failed(window, cx);
                    let overlays = state.read(cx).overlays.clone();
                    overlays.update(cx, |overlays, cx| {
                        overlays.tell("Couldn't move the session", why, window, cx);
                    });
                }
            });
        })
        .detach();
}
