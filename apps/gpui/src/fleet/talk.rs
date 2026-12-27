//! Who the composer under the map writes to, and what the bar on it does.

use std::time::Duration;

use fleetify_viewmodel::fleet::bar::{Bar, BarDeed, Seen, View};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::map::Node;
use fleetify_viewmodel::fleet::turn::Target;
use gpui::{Context, EventEmitter, Task, Window};

use super::dive::Inside;
use super::scene::Scene;

/// How long "Stop all" waits for its second press.
const CONFIRMS: Duration = Duration::from_secs(3);

/// The user wants to write: the keyboard goes to the composer.
pub struct Writes;

impl EventEmitter<Writes> for Scene {}

impl Scene {
    /// The cards picked, in the order of the sessions.
    fn picks(&self) -> Vec<String> {
        let sessions = self.stage.sessions().iter();
        let picked = sessions.filter(|session| self.stage.picked.contains(&session.id));
        picked.map(|session| session.id.clone()).collect()
    }

    fn working(&self) -> Vec<String> {
        let working = self.stage.all_in(NodeState::Working);
        working.map(|session| session.id.clone()).collect()
    }

    /// Who a message goes to. `None` when that is Fleet itself.
    pub fn target(&self) -> Option<Target> {
        if self.talks {
            return None;
        }
        let picks = self.picks();
        if !picks.is_empty() {
            return Some(Target::picked(picks));
        }
        if let Some(session) = self
            .stage
            .selection
            .session()
            .and_then(|id| self.stage.session(id))
        {
            return Some(Target::session(session));
        }
        self.is_to_all().then(|| Target::working(self.working()))
    }

    /// Whether a message goes to every agent that works.
    fn is_to_all(&self) -> bool {
        let is_chosen = self.writes_to_all && self.is_hub_selected();
        is_chosen && self.stage.all_in(NodeState::Working).next().is_some()
    }

    pub fn is_hub_selected(&self) -> bool {
        !self.talks && self.stage.selection.current() == Some(&Node::Hub)
    }

    /// Selects a session to write to it, and no longer to those picked.
    pub(super) fn reply_to(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.stage.picked.clear();
        if self.stage.selection.session() != Some(id) {
            self.choose(Some(Node::Card(id.to_owned())), window, cx);
        }
        cx.emit(Writes);
        cx.notify();
    }

    /// Writes to every agent that works, or to Fleet again.
    pub(super) fn write_to_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // While cards are picked, it is them that a message goes to.
        let had_picks = !self.stage.picked.is_empty();
        self.stage.picked.clear();
        self.writes_to_all = had_picks || !self.is_to_all();
        self.choose(Some(Node::Hub), window, cx);
        cx.emit(Writes);
        cx.notify();
    }

    /// Goes to Fleet's own chat, or starts one.
    pub(super) fn talk_to_fleet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.has_spoken {
            self.dive(Inside::Fleet, window, cx);
        } else {
            cx.emit(Writes);
        }
    }

    /// Whether there is something for the bar on the composer: agents on the
    /// map, or what Fleet said last.
    pub fn is_docked(&self, cx: &gpui::App) -> bool {
        !self.talks && (self.has_spoken || self.state.read(cx).agents().next().is_some())
    }

    /// Notes whether anything was said in Fleet's own chat.
    pub fn set_spoken(&mut self, has_spoken: bool, cx: &mut Context<Self>) {
        if self.has_spoken != has_spoken {
            self.has_spoken = has_spoken;
            cx.notify();
        }
    }

    /// Fleet's own chat takes the map's place, or gives it back.
    pub fn set_talking(&mut self, talks: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.talks == talks {
            return;
        }
        self.end_dive(cx);
        self.talks = talks;
        self.stage.map.set_behind(talks);
        self.wake(window, cx);
        cx.notify();
    }

    /// The control centre was opened to search in it, or closed.
    pub(super) fn show_search(&mut self, searches: bool, cx: &mut Context<Self>) {
        if self.searches != searches {
            self.searches = searches;
            cx.notify();
        }
    }

    /// What the bar on the composer shows. `None` while there is none.
    pub fn bar(&self) -> Option<Bar> {
        if self.is_searched() {
            return None;
        }
        let selected = self
            .stage
            .selection
            .session()
            .and_then(|id| self.stage.session(id));
        let about = selected.and_then(|session| self.chats.get(&session.id));
        let about = about.map(|chat| chat.about());
        let project = selected.and_then(|session| {
            let mut all = self.stage.map.sessions().iter();
            all.find(|of| of.id == session.id)
        });
        let session = selected.zip(about.as_ref()).map(|(session, about)| Seen {
            title: &session.title,
            project: project.map_or("", |of| &of.project),
            state: self.stage.state_of(&session.id),
            is_open: self.stage.is_open(&session.id),
            about,
            answer: self.picked_answer(),
        });
        Bar::of(&View {
            selected: self.stage.selection.current(),
            session,
            picked: self.stage.picked.len(),
            picked_working: self
                .stage
                .picked
                .iter()
                .filter(|id| self.stage.works(id))
                .count(),
            working: self.stage.all_in(NodeState::Working).count(),
            waiting: self.stage.map.waiting().count(),
            writes_to_all: self.is_to_all(),
            confirms_stop: self.confirms_stop,
            has_spoken: self.has_spoken,
            is_inside: self.dived() == Some(&Inside::Fleet),
            keyboard: self.stage.keyboard,
        })
    }

    /// Lets go of who the bar is about: messages go to Fleet again.
    pub fn talk_to_fleet_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stage.picked.is_empty() {
            self.deselect(window, cx);
        } else {
            self.stage.picked.clear();
            cx.notify();
        }
    }

    /// Does what a button of the bar is for.
    pub fn carry_bar(&mut self, deed: BarDeed, window: &mut Window, cx: &mut Context<Self>) {
        match deed {
            BarDeed::New => self.new_in(None, cx),
            BarDeed::WriteToAll => self.write_to_all(window, cx),
            BarDeed::StopAll if self.confirms_stop => {
                self.confirms_stop = false;
                self.confirming = Task::ready(());
                self.stop_all(cx);
            }
            BarDeed::StopAll => {
                self.confirms_stop = true;
                self.confirming = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CONFIRMS).await;
                    let _ = this.update(cx, |this, cx| {
                        this.confirms_stop = false;
                        cx.notify();
                    });
                });
            }
            BarDeed::OpenPicks => self.open_picks(true, window, cx),
            BarDeed::ClosePicks => self.open_picks(false, window, cx),
            BarDeed::ShowPicks => self.stage.map.fit_sessions(&self.picks(), self.stage.now()),
            BarDeed::StopPicks => self.stop(&self.picks(), cx),
            BarDeed::Allow { always } => self.permit_selected(true, always, window, cx),
            BarDeed::Deny => self.permit_selected(false, false, window, cx),
            BarDeed::OpenCard => {
                if let Some(id) = self.stage.selection.session().map(str::to_owned) {
                    self.toggle(&id, window, cx);
                }
            }
            BarDeed::Pick(option) => self.pick(option, cx),
            BarDeed::Send => {
                self.send_picked(window, cx);
            }
            BarDeed::Dive => self.dive_selected(window, cx),
            BarDeed::Stop => {
                if let Some(id) = self.stage.selection.session().map(str::to_owned) {
                    self.stop(&[id], cx);
                }
            }
        }
        self.wake(window, cx);
        cx.notify();
    }

    fn open_picks(&mut self, opens: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picks = self.picks();
        self.with_stage(window, cx, |stage| {
            stage.turn_all(picks.iter().map(String::as_str), opens);
        });
    }
}
