//! What stands at the top of the map: the island, or the control centre that
//! it opens to.
//!
//! It opens while the pointer rests on it, and stays open once the user presses
//! it or is at work in it.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, BoxShadow, Context, Div, Entity, Hsla,
    Render, StyleRefinement, Task, Window,
};
use gpui_base::motion::transition;

use super::control::{self, Closed, Control, Held};
use super::island::{self, Breath, Island, Wants, RINGS_AT};
use super::scene::{Scene, Searched};
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::motion::over;

/// How long the pointer rests on it before it opens, so that passing over it
/// does nothing, and how long it stays open without it.
const OPENS: Duration = Duration::from_millis(140);
const CLOSES: Duration = Duration::from_millis(260);
/// How long its frame takes to its new size, and what is in it to come.
const GROWS: Duration = Duration::from_millis(500);
const COMES: Duration = Duration::from_millis(260);
const SPRING: CubicBezier = CubicBezier {
    x1: 0.32,
    y1: 1.28,
    x2: 0.48,
    y2: 1.0,
};
const RADII: (f32, f32) = (12.0, 8.0);

/// The room it may take, from the window's top.
pub const TOP: f32 = 6.0;
pub const HEIGHT: f32 = control::HEIGHT + 60.0;

pub struct Dock {
    scene: Entity<Scene>,
    island: Entity<Island>,
    breath: Entity<Breath>,
    control: Option<Entity<Control>>,
    /// How often it opened, each of which fades in.
    openings: usize,
    /// It stays open without the pointer.
    is_held: bool,
    /// It stays closed until the pointer has left it.
    is_quiet: bool,
    /// The pointer is where it opens.
    is_armed: bool,
    /// Opens it, or closes it.
    waiting: Task<()>,
}

impl Dock {
    pub fn new(scene: Entity<Scene>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let island = cx.new(|cx| Island::new(scene.clone(), cx));
        // Whether its mark breathes is drawn here.
        cx.observe(&island, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&island, window, |this, _, wants, window, cx| match wants {
            Wants::Open => {
                this.open(window, cx);
                this.hold();
            }
            Wants::Quiet => {
                this.is_quiet = true;
                this.waiting = Task::ready(());
            }
        })
        .detach();
        cx.subscribe_in(&scene, window, |this, _, _: &Searched, window, cx| {
            this.search(window, cx);
        })
        .detach();
        Self {
            breath: cx.new(|_| Breath),
            island,
            scene,
            control: None,
            openings: 0,
            is_held: false,
            is_quiet: false,
            is_armed: false,
            waiting: Task::ready(()),
        }
    }

    fn hold(&mut self) {
        self.is_held = true;
        self.waiting = Task::ready(());
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.control.is_some() {
            return;
        }
        let scene = self.scene.clone();
        let control = cx.new(|cx| Control::new(scene, window, cx));
        cx.subscribe(&control, |this, _, _: &Closed, cx| this.close(cx))
            .detach();
        cx.subscribe(&control, |this, _, _: &Held, _| this.hold())
            .detach();
        self.control = Some(control);
        self.openings += 1;
        cx.notify();
    }

    /// Keeps what is typed in it, where that is kept without being saved.
    fn settle(&self, cx: &mut Context<Self>) {
        if let Some(control) = &self.control {
            control.update(cx, |control, cx| control.settle(cx));
        }
    }

    /// Closes it, with what is typed in it kept.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.settle(cx);
        self.close(cx);
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.is_held = false;
        self.waiting = Task::ready(());
        if self.control.take().is_some() {
            self.scene.update(cx, |scene, cx| {
                scene.show_search(false, cx);
                scene.show_found(None, cx);
            });
            self.island.update(cx, |island, cx| island.come_back(cx));
            cx.notify();
        }
    }

    pub fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open(window, cx);
        self.hold();
        self.scene
            .update(cx, |scene, cx| scene.show_search(true, cx));
        if let Some(control) = &self.control {
            control.update(cx, |control, cx| control.search(window, cx));
        }
    }

    /// Escape was pressed outside of its fields. False when it is closed.
    pub fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        let is_open = self.control.is_some();
        self.close(cx);
        is_open
    }

    // ── The pointer ──

    fn entered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // While the map is dragged over it, the pointer is the map's.
        let is_dragged = cx.has_active_drag() || self.scene.read(cx).stage.is_pressed();
        if self.is_quiet || is_dragged {
            self.is_armed = false;
            return;
        }
        self.is_armed = true;
        self.waiting = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(OPENS).await;
            let _ = this.update_in(cx, Self::open);
        });
    }

    fn left(&mut self, cx: &mut Context<Self>) {
        self.is_quiet = false;
        self.is_armed = false;
        if self.is_held || self.control.is_none() {
            self.waiting = Task::ready(());
            return;
        }
        self.waiting = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(CLOSES).await;
            let is_done = this.update(cx, |this, cx| {
                // The list of one of its fields is open over it.
                let is_busy = this.is_busy(cx);
                if !is_busy {
                    this.leave(cx);
                }
                !is_busy
            });
            if is_done.unwrap_or(true) {
                return;
            }
        });
    }

    /// The pointer moved on it, maybe `on_button` that has to be reached while
    /// it is closed.
    fn moved(&mut self, on_button: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.control.is_some() {
            return;
        }
        if on_button {
            self.waiting = Task::ready(());
            self.is_armed = false;
        } else if !self.is_armed {
            self.entered(window, cx);
        }
    }

    fn is_busy(&self, cx: &Context<Self>) -> bool {
        let state = self.scene.read(cx).state.read(cx);
        state.overlays.read(cx).is_busy()
    }

    // ── How it looks ──

    /// Its surface, `open` that far, and its edge, which goes over what is in it.
    fn frame(open: f32, is_open: bool, palette: Palette) -> (Div, Div) {
        let colors = &palette.theme.color;
        let radius = px(RADII.0 + (RADII.1 - RADII.0) * open.clamp(0.0, 1.0));
        let shadow = is_open.then(|| {
            let black = Hsla::black().opacity(0.32 * open.clamp(0.0, 1.0));
            vec![cast(black, [0.0, 16.0], 40.0, 0.0)]
        });
        let shadow: Vec<BoxShadow> = shadow.unwrap_or_default();
        let edge = if is_open {
            hsla(colors.border.strong)
        } else {
            hsla(colors.border.subtle)
        };
        let surface = div()
            .relative()
            .rounded(radius)
            .bg(hsla(colors.surface.sidebar))
            .shadow(shadow);
        let edge = div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .border_1()
            .border_color(edge);
        (surface, edge)
    }

    fn closed(&self, cx: &Context<Self>) -> Div {
        let (left, top) = RINGS_AT;
        let breath = self.island.read(cx).breathes().then(|| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .child(self.breath.clone())
        });
        let whole = StyleRefinement::default().size_full();
        div()
            .size_full()
            .child(self.island.clone().cached(whole))
            .children(breath)
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let is_open = self.control.is_some();
        let to = if is_open { 1.0 } else { 0.0 };
        let open = transition("open", to, over(GROWS, SPRING), window, cx);
        let between = |from: f32, to: f32| from + (to - from) * open;
        let least = Island::width(window);
        let (width, height) = (
            between(least, control::WIDTH),
            between(island::HEIGHT, control::HEIGHT),
        );
        let inside = match &self.control {
            None => {
                // Its line stays where it is, in the middle.
                div()
                    .flex_none()
                    .w(px(least))
                    .h(px(island::HEIGHT))
                    .child(self.closed(cx))
                    .into_any_element()
            }
            Some(control) => {
                let whole = StyleRefinement::default().size_full();
                let panel = div()
                    .flex_none()
                    .w(px(control::WIDTH))
                    .h(px(control::HEIGHT))
                    .child(control.clone().cached(whole));
                if cx.reduce_motion() {
                    panel.into_any_element()
                } else {
                    let comes = Animation::new(COMES).with_easing(curve(easing::EASE_OUT));
                    panel
                        .with_animation(("open", self.openings), comes, |panel, come| {
                            panel.opacity(come)
                        })
                        .into_any_element()
                }
            }
        };
        let (surface, edge) = Self::frame(open, is_open, palette);
        let inside = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .flex()
            .justify_center()
            .items_start()
            .child(inside);
        let frame = surface
            .id("dock")
            .occlude()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .on_hover(cx.listener(|this, is_on: &bool, window, cx| {
                if *is_on {
                    this.entered(window, cx);
                } else {
                    this.left(cx);
                }
            }))
            .on_mouse_move(cx.listener(|this, _, window, cx| {
                this.moved(window.default_prevented(), window, cx);
            }))
            .when(is_open, |frame| {
                frame.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    if !this.is_busy(cx) {
                        this.leave(cx);
                    }
                }))
            })
            .child(inside)
            .child(edge);
        div()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .child(frame)
    }
}
