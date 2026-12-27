//! What the control centre and its commands do with the map and its sessions.

use std::rc::Weak;

use fleetify_viewmodel::chat::asking::{choice, one_choice};
use fleetify_viewmodel::fleet::answer::answered;
use fleetify_viewmodel::fleet::branch;
use fleetify_viewmodel::fleet::control::find::{camera_says, Order, SessionOrder, Standing};
use fleetify_viewmodel::fleet::control::{About, Deed};
use fleetify_viewmodel::fleet::dive::Inside;
use fleetify_viewmodel::fleet::map::CameraMode;
use gpui::{Context, Window};

use super::scene::Scene;

impl Scene {
    /// Whether a session still asks for what [`Followed::about`] tells: the
    /// next question may have come a moment ago.
    ///
    /// [`Followed::about`]: super::scene::Followed::about
    pub(super) fn asks_as_told(&self, id: &str) -> bool {
        let chat = self.chats.get(id);
        chat.is_some_and(|chat| chat.about().asks_as(&About::of(&chat.shown.snapshot)))
    }

    /// Answers the one question that a session asks with the option `label`,
    /// and goes on.
    pub(super) fn answer_with(
        &mut self,
        id: String,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.chats.get(&id) else {
            return;
        };
        let request = chat.shown.snapshot.questions.as_ref();
        let asked = request.and_then(|request| Some((request, one_choice(request)?)));
        let Some((request, question)) = asked else {
            return;
        };
        let answer = choice(question, label);
        chat.chat.answer_questions(&request.id, Some(vec![answer]));
        self.say(answered(label), cx);
        self.advance_from(id, window, cx);
    }

    /// Does what can be done with any session. What it returns can be upgraded
    /// until that is done.
    pub(super) fn order(&self, id: &str, order: SessionOrder, cx: &mut Context<Self>) -> Weak<()> {
        let vm = &self.state.read(cx).vm;
        let name = order.name();
        match order {
            SessionOrder::Stop => self.carry_out(name, vm.stop(id), cx),
            SessionOrder::Restart => self.carry_out(name, vm.restart(id), cx),
            SessionOrder::Fork => self.carry_out(name, vm.fork(id), cx),
            SessionOrder::Pin(pins) => self.carry_out(name, vm.pin(id, pins), cx),
        }
    }

    pub(super) fn archive(&mut self, ids: &[String], cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            for id in ids {
                state.archive(id, cx);
            }
        });
        let s = if ids.len() == 1 { "" } else { "s" };
        self.say(format!("Archived {} agent{s}", ids.len()), cx);
    }

    /// Opens the page for a new session, which starts in `folder`.
    pub(super) fn new_in(&self, folder: Option<String>, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.new_session(cx);
            if let Some(folder) = folder {
                state.set_draft(|draft| draft.pick_folder(&folder), cx);
            }
        });
    }

    /// What the commands depend on.
    pub(super) fn standing(&self) -> Standing {
        let asks_for = |id: &str| self.chats.get(id)?.about().tool.clone();
        self.stage.standing(asks_for, self.is_feed_open)
    }

    /// Carries out a command. One for a session is for the selected one.
    pub(super) fn run(&mut self, order: Order, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.stage.selection.session().map(str::to_owned);
        match (self.stage.run(order), selected) {
            (Some(Order::Allow { always }), _) => self.permit_selected(true, always, window, cx),
            (Some(Order::Deny), _) => self.permit_selected(false, false, window, cx),
            (Some(Order::Dive), _) => self.dive_selected(window, cx),
            (Some(Order::OpenPage), _) => self.open_selected(cx),
            (Some(Order::Talk), Some(id)) => self.reply_to(&id, window, cx),
            (Some(Order::MessageAll), _) => self.write_to_all(window, cx),
            (Some(Order::Session(SessionOrder::Stop)), Some(id)) => self.stop(&[id], cx),
            (Some(Order::Session(order)), Some(id)) => {
                self.order(&id, order, cx);
            }
            (Some(Order::CopyBranch), Some(id)) => {
                let session = self.stage.session(&id);
                if let Some(branch) = session.and_then(|session| branch(session)) {
                    self.copy("Branch", branch.to_owned(), cx);
                }
            }
            (Some(Order::ToggleFeed), _) => self.toggle_feed(cx),
            (Some(Order::Keys), _) => self.toggle_help(cx),
            (Some(Order::Camera(mode)), _) => {
                self.set_camera_mode(mode, window, cx);
                self.say(camera_says(mode), cx);
            }
            (Some(Order::New), _) => self.new_in(None, cx),
            (Some(Order::StopAll), _) => self.stop_all(cx),
            // The map did it, or there is no session that it is for.
            (Some(_) | None, _) => {}
        }
        self.wake(window, cx);
        cx.notify();
    }

    /// Does what a button of the control centre is for. What is about the
    /// centre itself, it does on its own.
    pub(super) fn carry_deed(&mut self, deed: Deed, window: &mut Window, cx: &mut Context<Self>) {
        match deed {
            Deed::Go(id) => self.go_to_session(&id, window, cx),
            Deed::Dive(id) => self.dive(Inside::Agent(id), window, cx),
            Deed::Write(id) => self.reply_to(&id, window, cx),
            Deed::MessageAll => self.write_to_all(window, cx),
            Deed::Allow { id, always } => self.permit_waiting(id, true, always, window, cx),
            Deed::Deny(id) => self.permit_waiting(id, false, false, window, cx),
            Deed::Answer { id, label } => self.answer_with(id, &label, window, cx),
            Deed::Session { id, order } => {
                self.order(&id, order, cx);
            }
            Deed::Stop(ids) => self.stop(&ids, cx),
            Deed::Archive(ids) => self.archive(&ids, cx),
            Deed::ShowProject(name) => self.show_project(&name, window, cx),
            Deed::New(folder) => self.new_in(folder, cx),
            Deed::Fit => self.run(Order::Fit, window, cx),
            Deed::ShowFeed => self.toggle_feed(cx),
            Deed::Since(since) => self.measure_since(since, cx),
            Deed::Follow(true) => self.set_camera_mode(CameraMode::Follow, window, cx),
            Deed::Follow(false) => self.set_camera_mode(CameraMode::Still, window, cx),
            Deed::Run(order) => self.run(order, window, cx),
            Deed::CheckSignIn
            | Deed::OpenAccounts
            | Deed::OpenProviders
            | Deed::SaveRules
            | Deed::Mode(_)
            | Deed::Effort(_)
            | Deed::CheckServer(_)
            | Deed::CheckKeys => {}
        }
    }
}
