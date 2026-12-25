//! Fleet's page: its header, and the map under it.

use std::time::Duration;

use fleetify_viewmodel::fleet::layout::Size;
use gpui::{
    actions, canvas, div, prelude::*, px, App, Context, CursorStyle, DispatchPhase, Entity,
    FocusHandle, Focusable, FontWeight, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Render, ScrollEvent, StyleRefinement, Window,
};

use super::cards::Cards;
use super::feed::{self, Feed};
use super::help::{self, Help};
use super::island::{Breath, Island, RINGS_AT};
use super::menu;
use super::overlay::Overlay;
use super::scene::{Scene, Spot};
use super::wires::Wires;
use crate::assets::{system_ui, Icon};
use crate::chat::header::HEIGHT;
use crate::state::{not_here_yet, AppState};
use crate::theme::{palette, Palette};
use crate::ui::button::{fading, is_ringed, Fades};
use crate::ui::icon::icon;
use crate::ui::text::label;

actions!(
    fleet_map,
    [
        /// Goes to the next session that waits for the user.
        NextWaiting,
        PreviousWaiting
    ]
);

/// Where the map's keys work: in the whole window, while it is open.
pub const CONTEXT: &str = "FleetMap";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextWaiting, Some(CONTEXT)),
        KeyBinding::new("shift-tab", PreviousWaiting, Some(CONTEXT)),
    ]);
}

pub struct FleetPage {
    state: Entity<AppState>,
    scene: Entity<Scene>,
    wires: Entity<Wires>,
    cards: Entity<Cards>,
    overlay: Entity<Overlay>,
    island: Entity<Island>,
    breath: Entity<Breath>,
    feed: Option<Entity<Feed>>,
    help: Option<Entity<Help>>,
    focus: FocusHandle,
}

impl Focusable for FleetPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FleetPage {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let scene = cx.new(|cx| Scene::new(state.clone(), window, cx));
        cx.observe(&scene, |_, _, cx| cx.notify()).detach();
        let focus = cx.focus_handle();
        // Its keys work at once, unless something is open over it.
        if !state.read(cx).overlays.read(cx).is_busy() {
            focus.focus(window, cx);
        }
        Self {
            wires: cx.new(|cx| Wires::new(scene.clone(), cx)),
            cards: cx.new(|cx| Cards::new(scene.clone(), cx)),
            overlay: cx.new(|cx| Overlay::new(scene.clone(), cx)),
            island: cx.new(|cx| Island::new(scene.clone(), cx)),
            breath: cx.new(|_| Breath),
            feed: None,
            help: None,
            state,
            scene,
            focus,
        }
    }

    /// Escape was pressed. False when the map has nothing to let go of.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.scene.update(cx, |scene, cx| scene.escape(window, cx))
    }

    /// A key was pressed, and nothing else took it. False when it means
    /// nothing on the map either. It `repeats` while it is held down.
    pub fn key(
        &mut self,
        event: &KeyDownEvent,
        repeats: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // These press the button that has the keyboard, if a key brought it
        // there: one that was only clicked, as in the sidebar, lets go of it.
        let presses = matches!(&*event.keystroke.key, "enter" | "space");
        if presses && !event.keystroke.modifiers.modified() {
            if let Some(focused) = window.focused(cx).filter(|focused| *focused != self.focus) {
                if is_ringed(&focused, window, cx) {
                    return false;
                }
                self.focus.focus(window, cx);
            }
        }
        self.scene
            .update(cx, |scene, cx| scene.key(event, repeats, window, cx))
    }

    pub fn step_waiting(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.scene
            .update(cx, |scene, cx| scene.step_waiting(forward, window, cx));
    }

    fn header(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let fades = Fades {
            rest: palette.dim(),
            hovered: palette.high(),
            background: palette.fg(0.07),
            duration: Duration::from_millis(120),
        };
        let panel = fading("fleet panel", "Show Fleet panel", &fades, window, cx)
            .size(px(28.0))
            .rounded(px(7.0))
            .child(icon(Icon::PanelRight, 16.0).stroke(1.75))
            .on_click(cx.listener(|this, _, window, cx| {
                not_here_yet(&this.state, "Fleet's panel", window, cx);
            }));
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .pl(px(16.0))
            .pr(px(10.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label("Fleet").spacing(-0.01)),
            )
            .child(
                div()
                    .ml(px(16.0))
                    .font_family(system_ui(cx))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label("Fleet").spacing(-0.01)),
            )
            .child(div().flex_1())
            .child(panel)
    }

    /// The island, in the middle over the header.
    fn island(&self, window: &Window, cx: &App) -> impl IntoElement {
        let (left, top) = RINGS_AT;
        let breath = self.island.read(cx).breathes().then(|| {
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .child(self.breath.clone())
        });
        let whole = StyleRefinement::default().size_full();
        let island = div()
            .relative()
            .w(px(Island::width(window)))
            .h(px(super::island::HEIGHT))
            .child(self.island.clone().cached(whole))
            .children(breath);
        div()
            .absolute()
            .top(px(6.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(island)
    }

    /// The feed and the sheet of keys, while they are open.
    fn panels(&mut self, cx: &mut Context<Self>) -> [Option<gpui::Div>; 2] {
        let scene = self.scene.read(cx);
        let (has_feed, has_help) = (scene.is_feed_open, scene.is_help_open);
        let scene = &self.scene;
        if !has_feed {
            self.feed = None;
        } else if self.feed.is_none() {
            self.feed = Some(cx.new(|cx| Feed::new(scene.clone(), cx)));
        }
        if !has_help {
            self.help = None;
        } else if self.help.is_none() {
            self.help = Some(cx.new(|cx| Help::new(scene.clone(), cx)));
        }
        let place = || div().absolute().top(px(12.0));
        let feed = self.feed.clone().map(|panel| {
            let whole = StyleRefinement::default().size_full();
            place()
                .right_0()
                .bottom(px(142.0))
                .w(px(feed::ROOM))
                .child(panel.cached(whole))
        });
        let help = self.help.clone();
        let help = help.map(|sheet| place().right(px(14.0)).w(px(help::WIDTH)).child(sheet));
        [feed, help]
    }

    /// The map, and what the pointer does on it.
    fn map(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let panels = self.panels(cx);
        let scene = self.scene.read(cx);
        let cursor = match &scene.hover {
            _ if scene.is_dragging() => CursorStyle::ClosedHand,
            Some(Spot::Node(_) | Spot::Station(_)) => CursorStyle::PointingHand,
            Some(Spot::Body(_)) | None => CursorStyle::OpenHand,
        };
        let whole = || StyleRefinement::default().size_full();
        let layer = || div().absolute().inset_0();
        div()
            .id("fleet-map")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .cursor(cursor)
            .capture_any_mouse_down(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                if event.click_count == 1 {
                    this.scene.update(cx, |scene, _| scene.forget_click());
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pressed))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::pressed))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::asked))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                // While a button is down, the whole window is listened to.
                if !this.scene.read(cx).is_pressed() {
                    this.moved(event, window, cx);
                }
            }))
            .on_hover(cx.listener(|this, is_on: &bool, _, cx| {
                if !*is_on {
                    this.scene.update(cx, Scene::left);
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.scene
                    .update(cx, |scene, cx| scene.scrolled(event, window, cx));
            }))
            .child(self.watch(cx))
            .child(layer().child(self.wires.clone().cached(whole())))
            .child(layer().child(self.cards.clone().cached(whole())))
            .child(layer().child(self.overlay.clone().cached(whole())))
            .children(panels.into_iter().flatten())
    }

    /// The right button was pressed: on a card, for what can be done with it.
    fn asked(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = event.position;
        let card = self
            .scene
            .update(cx, |scene, cx| scene.card_at(at, window, cx));
        if let Some(id) = card {
            self.focus.focus(window, cx);
            menu::open(&self.scene, id, at, window, cx);
        }
    }

    fn pressed(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Something in an open card took it.
        if window.default_prevented() {
            return;
        }
        self.focus.focus(window, cx);
        self.scene.update(cx, |scene, cx| {
            scene.pressed(event.button, event.position, cx)
        });
    }

    fn moved(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.scene.update(cx, |scene, cx| {
            scene.moved(event.position, event.pressed_button, window, cx);
        });
    }

    /// Tells the map how large it is, and follows a drag out of it.
    fn watch(&self, cx: &Context<Self>) -> impl IntoElement {
        let (scene, page) = (self.scene.clone(), cx.entity());
        canvas(
            move |bounds, window, cx| {
                let size = Size {
                    w: f64::from(f32::from(bounds.size.width)),
                    h: f64::from(f32::from(bounds.size.height)),
                };
                let origin = bounds.origin;
                // What is drawn can't change in the middle of drawing it.
                if scene.read(cx).is_in(origin, size) {
                    return;
                }
                window.defer(cx, move |window, cx| {
                    scene.update(cx, |scene, cx| scene.set_field(origin, size, window, cx));
                });
            },
            move |_, (), window, _| {
                let is_pressed = |page: &Entity<Self>, cx: &App| {
                    let page = page.read(cx);
                    page.scene.read(cx).is_pressed()
                };
                let moves = page.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && is_pressed(&moves, cx) {
                        moves.update(cx, |page, cx| page.moved(event, window, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && is_pressed(&page, cx) {
                        let scene = page.read(cx).scene.clone();
                        scene.update(cx, |scene, cx| scene.released(event, window, cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}

impl Render for FleetPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let header = self.header(palette, window, cx);
        div()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .pt(px(HEIGHT))
            .track_focus(&self.focus)
            .child(self.map(cx))
            .child(header)
            .child(self.island(window, cx))
    }
}
