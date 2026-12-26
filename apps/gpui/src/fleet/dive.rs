//! Diving into an agent or into Fleet itself, and out again. The shared
//! `fleet::dive` says how that looks; this gives it to the views.

use fleetify_viewmodel::fleet::dive::{Inside, Look};
use gpui::{App, Context, Entity, Window};

use super::scene::Scene;
use crate::chat::Composer;

impl Scene {
    /// Whose page is in front of the map, also on its way out.
    pub fn inside(&self) -> Option<&Inside> {
        self.front.inside()
    }

    /// The same, while the user is in there.
    pub fn dived(&self) -> Option<&Inside> {
        self.front.dived()
    }

    /// Whether the page is where it belongs and can be built.
    pub fn has_landed(&self) -> bool {
        self.front.has_landed()
    }

    /// Whether the map can be seen.
    pub fn is_map_seen(&self) -> bool {
        self.front.is_map_seen()
    }

    pub fn dive_look(&self) -> Look {
        self.front.look(self.stage.now())
    }

    /// Where the camera is, with how far it is into what the user dives into.
    pub fn camera(&self) -> (f64, f64, f64) {
        self.front.camera(&self.stage)
    }

    /// Dives into an agent or into Fleet's conversation.
    pub fn dive(&mut self, inside: Inside, window: &mut Window, cx: &mut Context<Self>) {
        self.stage.set_reduced(cx.reduce_motion());
        if self.front.dive(&mut self.stage, inside) {
            self.writer = None;
            self.stir(window, cx);
            cx.notify();
        }
    }

    /// The page of the agent that the user is inside of has this composer.
    pub fn set_writer(&mut self, writer: Entity<Composer>) {
        if self.inside().is_some() {
            self.writer = Some(writer);
        }
    }

    /// Whether the user is at something inside of an agent that would be lost
    /// with its page.
    pub(super) fn is_busy_inside(&self, window: &Window, cx: &App) -> bool {
        if self.dived().is_none() {
            return false;
        }
        let around = window.context_stack();
        let is_typing = around.iter().any(|context| context.contains("Input"));
        let writer = self.writer.as_ref();
        is_typing || writer.is_some_and(|writer| writer.read(cx).holds_something())
    }

    /// Goes back to the map.
    pub fn surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stage.set_reduced(cx.reduce_motion());
        if self.front.surface(&mut self.stage) {
            self.let_go_of_writer();
            self.stir(window, cx);
            cx.notify();
        }
    }

    /// The page may be gone by now, and its composer with it.
    pub(super) fn let_go_of_writer(&mut self) {
        if self.inside().is_none() {
            self.writer = None;
        }
    }
}
