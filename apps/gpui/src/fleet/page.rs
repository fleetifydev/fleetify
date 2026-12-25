//! Fleet's page: its header, and the map under it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_viewmodel::fleet::layout::Size;
use gpui::{
    actions, canvas, div, prelude::*, px, App, Context, CursorStyle, DispatchPhase, Entity,
    FocusHandle, Focusable, FontWeight, KeyBinding, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollEvent, StyleRefinement, Window,
};

use super::cards::Cards;
use super::dock::{self, Dock};
use super::empty::{Begins, Empty};
use super::feed::{self, Feed};
use super::help::{self, Help};
use super::menu;
use super::notes::{plan_badge, plan_notice, Elsewhere};
use super::overlay::Overlay;
use super::scene::{Scene, Spot};
use super::talk::Writes;
use super::wires::Wires;
use crate::assets::{system_ui, Icon};
use crate::chat::header::HEIGHT;
use crate::chat::transcript::TranscriptView;
use crate::chat::{Composer, Leaves, Unsent};
use crate::state::{not_here_yet, AppState};
use crate::theme::{palette, Palette};
use crate::ui::button::{fading, is_ringed, Fades};
use crate::ui::icon::icon;
use crate::ui::strut;
use crate::ui::text::label;

actions!(
    fleet_map,
    [
        /// Goes to the next session that waits for the user.
        NextWaiting,
        PreviousWaiting
    ]
);

/// The most room the composer gets, with what stays free beside it.
const SLOT: f32 = 720.0;
const BESIDE: f32 = 24.0;
/// How far the cards keep from it, and it from the window's end before there
/// are any.
const UNDER: f64 = 14.0;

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
    dock: Entity<Dock>,
    feed: Option<Entity<Feed>>,
    help: Option<Entity<Help>>,
    /// What is there instead of the map before there is an agent.
    empty: Option<Entity<Empty>>,
    elsewhere: Option<Entity<Elsewhere>>,
    composer: Entity<Composer>,
    /// Whose chat it writes to: Fleet's, or the draft of one.
    fleet: String,
    /// How high the composer is, as it was measured last.
    composer_height: Rc<Cell<Pixels>>,
    is_measured: bool,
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
        cx.subscribe_in(&scene, window, |this, _, _: &Writes, window, cx| {
            this.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
        })
        .detach();
        cx.observe_in(&state, window, |this, _, window, cx| {
            this.look_at_fleet(window, cx);
            this.look_at_agents(window, cx);
        })
        .detach();
        let composer = Self::new_composer(&state, &scene, None, window, cx);
        let focus = cx.focus_handle();
        // Its keys work at once, unless something is open over it.
        if !state.read(cx).overlays.read(cx).is_busy() {
            focus.focus(window, cx);
        }
        let mut this = Self {
            wires: cx.new(|cx| Wires::new(scene.clone(), cx)),
            cards: cx.new(|cx| Cards::new(scene.clone(), cx)),
            overlay: cx.new(|cx| Overlay::new(scene.clone(), cx)),
            dock: cx.new(|cx| Dock::new(scene.clone(), window, cx)),
            feed: None,
            help: None,
            empty: None,
            elsewhere: None,
            composer,
            fleet: state.read(cx).fleet_id().to_owned(),
            composer_height: Rc::default(),
            is_measured: false,
            state,
            scene,
            focus,
        };
        this.look_at_agents(window, cx);
        this
    }

    /// Whether there are agents, and so a map.
    pub fn has_map(&self) -> bool {
        self.empty.is_none()
    }

    /// Goes over to the map once there is an agent, or back when none is left.
    fn look_at_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_agents = self.state.read(cx).agents().next().is_some();
        if has_agents {
            if self.empty.take().is_some() {
                cx.notify();
            }
            if self.elsewhere.is_none() {
                let state = self.state.clone();
                self.elsewhere = Some(cx.new(|cx| Elsewhere::new(state, cx)));
            }
        } else if self.empty.is_none() {
            let state = self.state.clone();
            let empty = cx.new(|cx| Empty::new(state, cx));
            cx.subscribe_in(&empty, window, |this, _, Begins(text), window, cx| {
                this.composer
                    .update(cx, |composer, cx| composer.begin(text, window, cx));
            })
            .detach();
            self.empty = Some(empty);
            self.elsewhere = None;
            cx.notify();
        }
    }

    fn new_composer(
        state: &Entity<AppState>,
        scene: &Entity<Scene>,
        unsent: Option<Unsent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Composer> {
        let (chat, kept) = state.update(cx, |state, cx| {
            state.need_fleet();
            (state.fleet_chat(cx), state.take_for_fleet())
        });
        let id = state.read(cx).fleet_id().to_owned();
        let transcript = cx.new(|cx| TranscriptView::new(state.clone(), &id, chat.clone(), cx));
        let composer = cx.new(|cx| {
            let (state, scene) = (state.clone(), scene.clone());
            let mut composer = Composer::on_map(state, chat, transcript, scene, window, cx);
            if let Some(unsent) = unsent {
                composer.put_back(unsent, window, cx);
            }
            if let Some((unsent, why)) = kept {
                composer.not_started(unsent, &why, window, cx);
            }
            composer
        });
        cx.observe_in(&composer, window, |this, _, window, cx| {
            this.is_measured = false;
            // It may have waited for a dictation to end.
            this.look_at_fleet(window, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&composer, window, |this, _, _: &Leaves, window, cx| {
            this.focus.focus(window, cx);
            this.scene.update(cx, |scene, cx| {
                scene.keyboard = true;
                cx.notify();
            });
        })
        .detach();
        composer
    }

    /// Goes over to Fleet's own session once there is one, or to a new draft
    /// when it is gone.
    fn look_at_fleet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.state.update(cx, |state, _| state.take_for_fleet());
        if let Some((unsent, why)) = kept {
            self.composer.update(cx, |composer, cx| {
                composer.not_started(unsent, &why, window, cx);
            });
        }
        let now = self.state.read(cx).fleet_id();
        // What is being said would go with the composer.
        if self.fleet == now || self.composer.read(cx).is_dictating() {
            return;
        }
        self.fleet = now.to_owned();
        let before = self.composer.read(cx);
        let (unsent, is_focused) = (before.unsent(), before.is_focused(window, cx));
        self.composer = Self::new_composer(&self.state, &self.scene, Some(unsent), window, cx);
        self.is_measured = false;
        if is_focused {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
        }
        cx.notify();
    }

    /// Escape was pressed. False when the map has nothing to let go of.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.dock.update(cx, |dock, cx| dock.escape(cx))
            || self.composer.update(cx, |composer, cx| composer.close(cx))
            || self.scene.update(cx, |scene, cx| scene.escape(window, cx))
    }

    /// Opens the control centre to search in it.
    pub fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dock.update(cx, |dock, cx| dock.search(window, cx));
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
        let is_free = self.state.read(cx).lineup().features.early_access;
        let badge = is_free.then(|| div().ml(px(14.0)).child(plan_badge(palette)));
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
            .children(badge)
            .children(self.has_map().then(|| {
                div()
                    .ml(px(16.0))
                    .font_family(system_ui(cx))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label("Fleet").spacing(-0.01))
            }))
            .child(div().flex_1())
            .child(panel)
    }

    /// The island, in the middle over the header, or what it opens to.
    fn dock(&self) -> impl IntoElement {
        let whole = StyleRefinement::default().size_full();
        div()
            .absolute()
            .top(px(dock::TOP))
            .left_0()
            .right_0()
            .h(px(dock::HEIGHT))
            .child(self.dock.clone().cached(whole))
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
                .bottom(self.composer_height.get().max(px(130.0)) + px(12.0))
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

    /// What is there before there is a map.
    fn before(&self, empty: Entity<Empty>, cx: &Context<Self>) -> impl IntoElement {
        let whole = StyleRefinement::default().size_full();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(self.watch(cx))
            .child(div().absolute().inset_0().child(empty.cached(whole)))
    }

    /// The composer, over the lower end of the map.
    fn composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self.scene.read(cx).view().1.w as f32;
        let slot = width.min(SLOT) - 2.0 * BESIDE;
        self.composer
            .update(cx, |composer, cx| composer.set_width(slot, cx));
        let height = self.composer_height.clone();
        let scale = window.scale_factor();
        let place = div()
            .absolute()
            .bottom(px(if self.has_map() { 0.0 } else { UNDER as f32 }))
            .left_0()
            .right_0()
            .flex()
            .justify_center();
        if std::mem::replace(&mut self.is_measured, true) {
            let whole = StyleRefinement::default().size_full();
            // As on a chat's page: a cached view starts on a whole pixel.
            let whole_height = (f32::from(height.get()) * scale).ceil() / scale;
            return place.child(
                div()
                    .relative()
                    .flex()
                    .w(px(slot))
                    .child(strut(f32::from(height.get()), scale))
                    .child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(whole_height))
                            .child(self.composer.clone().cached(whole)),
                    ),
            );
        }
        let page = cx.entity();
        let measured = canvas(
            move |bounds, window, cx| {
                if height.replace(bounds.size.height) != bounds.size.height {
                    let page = page.clone();
                    window.defer(cx, move |window, cx| {
                        page.update(cx, |page, cx| page.composer_changed(window, cx));
                    });
                }
            },
            |_, (), _, _| (),
        );
        place.child(
            div()
                .relative()
                .w(px(slot))
                .child(measured.absolute().inset_0())
                .child(self.composer.clone()),
        )
    }

    /// The map keeps what it shows clear of the composer.
    fn composer_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let covered = f64::from(f32::from(self.composer_height.get())) + UNDER;
        self.scene
            .update(cx, |scene, cx| scene.set_covered(covered, window, cx));
        cx.notify();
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
        let composer = self.composer.read(cx);
        let (mark, wave) = (composer.mark(), composer.wave());
        let state = self.state.read(cx);
        let says_free = state.lineup().features.early_access && !state.remembered.get().knows_plan;
        let notice = says_free.then(|| {
            let room = self.scene.read(cx).view().1.w as f32;
            plan_notice(&self.state, room, palette, window, cx)
        });
        let elsewhere = self.elsewhere.clone().map(|asks| {
            div()
                .absolute()
                .bottom(self.composer_height.get() + px(UNDER as f32))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(asks)
        });
        div()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .pt(px(HEIGHT))
            .track_focus(&self.focus)
            .map(|page| match self.empty.clone() {
                Some(empty) => page.child(self.before(empty, cx)),
                None => page.child(self.map(cx)),
            })
            .child(self.composer(window, cx))
            .child(mark)
            .child(wave)
            .children(elsewhere)
            .child(header)
            .children(self.has_map().then(|| self.dock()))
            .children(notice)
    }
}
