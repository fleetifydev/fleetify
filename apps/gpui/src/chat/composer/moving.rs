//! Another place to work for a session that is there already, as today's app
//! offers it where a server refused a turn: the row over the composer comes
//! back until something was picked in it (`chat/chat-view.tsx`).

use fleetify_host::new_session;
use fleetify_viewmodel::draft::Draft;
use fleetify_viewmodel::remote::attached::Change;
use gpui::{prelude::*, Context, Window};

use super::setup::{Picked, Setup};
use super::Composer;
use crate::ask::run;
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
        cx.observe_in(&setup, window, |this, setup, window, cx| {
            cx.notify();
            // An older one, which another took the place of.
            if this.setup.as_ref() != Some(&setup) || !setup.read(cx).is_over() {
                return;
            }
            this.setup = None;
            match setup.update(cx, |setup, _| setup.take_picked()) {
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
            let answer = move |_, window: &mut Window, cx: &mut gpui::App| {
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
                                let overlays = state.read(cx).overlays.clone();
                                overlays.update(cx, |overlays, cx| {
                                    overlays.tell("Couldn't move the session", why, window, cx);
                                });
                            }
                        });
                    })
                    .detach();
            };
            overlays.ask(question, answer, window, cx);
        });
    }
}
