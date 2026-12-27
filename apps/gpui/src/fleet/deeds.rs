//! What the control centre and its commands do with the map and its sessions.

use std::rc::Weak;

use fleetify_viewmodel::chat::asking::{choice, one_choice};
use fleetify_viewmodel::fleet::answer::answered;
use fleetify_viewmodel::fleet::branch;
use fleetify_viewmodel::fleet::control::find::{Order, Selected, SessionOrder, Standing, CAMERAS};
use fleetify_viewmodel::fleet::control::{About, Deed};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::map::{CameraMode, ZOOM_STEP};
use gpui::{Context, Window};

use super::dive::Inside;
use super::scene::Scene;

impl Scene {
    /// Whether a session still asks for what [`Followed::about`] tells: the
    /// next question may have come a moment ago.
    ///
    /// [`Followed::about`]: super::scene::Followed::about
    pub(super) fn asks_as_told(&self, id: &str) -> bool {
        self.chats.get(id).is_some_and(|chat| {
            let (told, is) = (chat.about(), About::of(&chat.shown.snapshot));
            (&told.wants, &told.tool, &told.question, &told.options)
                == (&is.wants, &is.tool, &is.question, &is.options)
        })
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
        let selected = self.stage.selection.session().and_then(|id| {
            let session = self.stage.session(id)?;
            let about = self.chats.get(id).map(|chat| chat.about());
            Some(Selected {
                title: self.title_of(id).to_string(),
                asks_for: about.and_then(|about| about.tool.clone()),
                is_open: self.stage.is_open(id),
                is_working: self.stage.works(id),
                is_pinned: session.pinned,
                has_branch: branch(session).is_some(),
            })
        });
        Standing {
            selected,
            has_open_card: self.stage.has_open_card(),
            filter: self.stage.filter,
            is_feed_open: self.is_feed_open,
            camera: self.stage.map.camera_mode(),
            working: self.stage.all_in(NodeState::Working).count(),
        }
    }

    /// Carries out a command. One for a session is for the selected one.
    pub(super) fn run(&mut self, order: Order, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.stage.now();
        match order {
            Order::Allow { always } => self.permit_selected(true, always, window, cx),
            Order::Deny => self.permit_selected(false, false, window, cx),
            Order::Dive => self.dive_selected(window, cx),
            Order::OpenPage => self.open_selected(cx),
            Order::Talk => {
                if let Some(id) = self.stage.selection.session().map(str::to_owned) {
                    self.reply_to(&id, window, cx);
                }
            }
            Order::MessageAll => self.write_to_all(window, cx),
            Order::ToggleCard => {
                if let Some(id) = self.stage.selection.session().map(str::to_owned) {
                    self.toggle(&id, window, cx);
                }
            }
            Order::Session(SessionOrder::Stop) => {
                if let Some(id) = self.stage.selection.session().map(str::to_owned) {
                    self.stop(&[id], cx);
                }
            }
            Order::Session(order) => {
                if let Some(id) = self.stage.selection.session() {
                    self.order(id, order, cx);
                }
            }
            Order::CopyBranch => {
                let session = self
                    .stage
                    .selection
                    .session()
                    .and_then(|id| self.stage.session(id));
                if let Some(branch) = session.and_then(|session| branch(session)) {
                    self.copy("Branch", branch.to_owned(), cx);
                }
            }
            Order::Next => self.step_waiting(true, window, cx),
            Order::Previous => self.step_waiting(false, window, cx),
            Order::Back => self.back(window, cx),
            Order::NextFailed => {
                let failed = self.stage.all_in(NodeState::Failed);
                let failed: Vec<_> = failed.map(|session| session.id.clone()).collect();
                self.next_of(&failed, window, cx);
            }
            Order::AtWork => self.stage.map.show_work(now),
            Order::Hub => {
                self.deselect(window, cx);
                self.stage.map.center_hub(now);
            }
            Order::ToggleCards => self.toggle_all(window, cx),
            Order::Only(state) => self.show_only(state, window, cx),
            Order::ToggleFeed => self.toggle_feed(cx),
            Order::Fit => self.stage.map.fit(now),
            Order::ToggleZoom => self.toggle_zoom(window, cx),
            Order::FullSize => self.stage.map.zoom_full(now),
            Order::ZoomIn => self.stage.map.zoom_by(ZOOM_STEP, now),
            Order::ZoomOut => self.stage.map.zoom_by(1.0 / ZOOM_STEP, now),
            Order::Keys => self.toggle_help(cx),
            Order::Camera(mode) => {
                self.set_camera_mode(mode, window, cx);
                let name = CAMERAS.iter().find(|(of, ..)| *of == mode);
                if let Some((_, name, _)) = name {
                    self.say(format!("Camera: {name}"), cx);
                }
            }
            Order::Recenter => self.recenter(window, cx),
            Order::New => self.new_in(None, cx),
            Order::StopAll => self.stop_all(cx),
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
            | Deed::Effort(_)
            | Deed::CheckServer(_)
            | Deed::CheckKeys => {}
        }
    }
}
