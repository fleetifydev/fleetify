//! Who the composer under the map writes to, and what the bar on it does.

use std::time::Instant;

use fleetify_viewmodel::fleet::bar::{Bar, BarDeed};
use fleetify_viewmodel::fleet::dive::Inside;
use fleetify_viewmodel::fleet::talk::{self, Selected, CONFIRMS};
use fleetify_viewmodel::fleet::turn::Target;
use gpui::{Context, EventEmitter, Window};

use super::scene::Scene;

/// The user wants to write: the keyboard goes to the composer.
pub struct Writes;

impl EventEmitter<Writes> for Scene {}

impl Scene {
    /// Who a message goes to. `None` when that is Fleet itself.
    pub fn target(&self) -> Option<Target> {
        let target = || self.talk.target(&self.stage);
        (!self.front.talks()).then(target).flatten()
    }

    pub fn is_hub_selected(&self) -> bool {
        !self.front.talks() && talk::is_hub_selected(&self.stage)
    }

    /// Whether the next press of "Stop all" does it.
    pub(super) fn confirms_stop(&self) -> bool {
        self.talk.confirms_stop(Instant::now())
    }

    /// Selects a session to write to it, and no longer to those picked.
    pub(super) fn reply_to(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.talk.reply_to(&mut self.stage, id);
        self.stir(window, cx);
        cx.emit(Writes);
    }

    /// Writes to every agent that works, or to Fleet again.
    pub(super) fn write_to_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.talk.write_to_all(&mut self.stage);
        self.stir(window, cx);
        cx.emit(Writes);
    }

    /// Goes to Fleet's own chat, or starts one.
    pub(super) fn talk_to_fleet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.talk.has_spoken {
            self.dive(Inside::Fleet, window, cx);
        } else {
            cx.emit(Writes);
        }
    }

    /// Whether there is something for the bar on the composer: agents on the
    /// map, or what Fleet said last.
    pub fn is_docked(&self, cx: &gpui::App) -> bool {
        !self.front.talks()
            && (self.talk.has_spoken || self.state.read(cx).agents().next().is_some())
    }

    /// Notes whether anything was said in Fleet's own chat.
    pub fn set_spoken(&mut self, has_spoken: bool, cx: &mut Context<Self>) {
        if self.talk.has_spoken != has_spoken {
            self.talk.has_spoken = has_spoken;
            cx.notify();
        }
    }

    /// Fleet's own chat takes the map's place, or gives it back.
    pub fn set_talking(&mut self, talks: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.front.set_talking(&mut self.stage, talks) {
            self.let_go_of_writer();
            self.stir(window, cx);
            cx.notify();
        }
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
        let selected = about.as_ref().map(|about| Selected {
            about,
            answer: self.picked_answer(),
        });
        let is_inside = self.dived() == Some(&Inside::Fleet);
        self.talk
            .bar(&self.stage, selected, is_inside, Instant::now())
    }

    /// Lets go of who the bar is about: messages go to Fleet again.
    pub fn talk_to_fleet_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.with_stage(window, cx, talk::let_go);
    }

    /// Does what a button of the bar is for.
    pub fn carry_bar(&mut self, deed: BarDeed, window: &mut Window, cx: &mut Context<Self>) {
        match deed {
            BarDeed::New => self.new_in(None, cx),
            BarDeed::WriteToAll => self.write_to_all(window, cx),
            BarDeed::StopAll if self.talk.press_stop(Instant::now()) => self.stop_all(cx),
            BarDeed::StopAll => {
                self.confirming = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(CONFIRMS).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                });
            }
            BarDeed::OpenPicks => self.open_picks(true, window, cx),
            BarDeed::ClosePicks => self.open_picks(false, window, cx),
            BarDeed::ShowPicks => {
                let picks = talk::picks(&self.stage);
                self.stage.map.fit_sessions(&picks, self.stage.now());
            }
            BarDeed::StopPicks => self.stop(&talk::picks(&self.stage), cx),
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
        let picks = talk::picks(&self.stage);
        self.with_stage(window, cx, |stage| {
            stage.turn_all(picks.iter().map(String::as_str), opens);
        });
    }
}
