//! Fleet's page: its header, and under it the map, the page of what the user
//! dived into there, or Fleet's own chat.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_host::ui_state::FleetView;
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::turns::Style;
use fleetify_viewmodel::fleet::cockpit::fleet_says;
use fleetify_viewmodel::fleet::dive::Inside;
use fleetify_viewmodel::fleet::layout::Size;
use fleetify_viewmodel::fleet::stage::Spot;
use gpui::{
    actions, canvas, div, prelude::*, px, Animation, AnimationExt as _, App, Context, CursorStyle,
    DispatchPhase, Entity, FocusHandle, Focusable, FontWeight, KeyBinding, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollEvent,
    StyleRefinement, Window,
};

use super::cards::Cards;
use super::cockpit::{self, Cockpit};
use super::dock::{self, Dock};
use super::empty::{Begins, Empty};
use super::feed::{self, Feed};
use super::help::{self, Help};
use super::menu;
use super::menu::Failed;
use super::notes::{plan_badge, plan_notice, Elsewhere};
use super::overlay::{mark, Overlay};
use super::scene::Scene;
use super::talk::Writes;
use super::welcome::{self, greeting, Welcome};
use super::wires::Wires;
use crate::assets::{system_ui, Icon};
use crate::chat::header::{cover, HEIGHT};
use crate::chat::ink::column;
use crate::chat::landing::{self, Landing, Place};
use crate::chat::transcript::TranscriptView;
use crate::chat::{Composer, Leaves, Unsent};
use crate::launch::way_in::{self, Part};
use crate::state::{AppState, PAGE_GAP};
use crate::theme::{curve, hsla, palette, Palette};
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

/// How far the cards keep from it, and it from the window's end before there
/// are any.
const UNDER: f64 = 14.0;
/// How far under its place the composer is on the way in.
const COMES_FROM: f32 = 6.0;

/// Where the map's keys work: in the whole window, while it is open.
pub const CONTEXT: &str = "FleetMap";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", NextWaiting, Some(CONTEXT)),
        KeyBinding::new("shift-tab", PreviousWaiting, Some(CONTEXT)),
    ]);
}

/// What the page has under its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Map,
    /// What is there instead of the map before there is an agent.
    Empty,
    /// Fleet's own chat.
    Talk,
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
    kind: Kind,
    empty: Option<Entity<Empty>>,
    /// What stands under the composer before anything was said to Fleet.
    welcome: Option<Entity<Welcome>>,
    elsewhere: Option<Entity<Elsewhere>>,
    /// The page of the agent that the user dived into.
    cockpit: Option<Entity<Cockpit>>,
    /// Whether the user is inside of an agent or of Fleet.
    is_dived: bool,
    /// How often they went into one, whose name fades in each time.
    dives: usize,
    composer: Entity<Composer>,
    transcript: Entity<TranscriptView>,
    /// Where the composer is.
    landing: Landing,
    width: f32,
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
        cx.observe_in(&scene, window, |this, _, window, cx| {
            this.look_at_dive(window, cx);
            cx.notify();
        })
        .detach();
        // The island, which says it on the map, isn't there inside of an agent.
        cx.subscribe_in(&scene, window, |this, _, failed: &Failed, window, cx| {
            if this.is_dived {
                let title = format!("{} did not work", failed.what);
                let overlays = this.state.read(cx).overlays.clone();
                overlays.update(cx, |overlays, cx| {
                    overlays.tell(title, failed.why.clone(), window, cx);
                });
            }
        })
        .detach();
        cx.subscribe_in(&scene, window, |this, _, _: &Writes, window, cx| {
            this.write(window, cx);
        })
        .detach();
        cx.observe_in(&state, window, |this, state, window, cx| {
            // The settings have some of what the control centre has.
            if state.read(cx).is_covered() {
                this.dock.update(cx, |dock, cx| dock.leave(cx));
            }
            this.look_at_fleet(window, cx);
            this.look_at_kind(window, cx);
        })
        .detach();
        let (composer, transcript) = Self::new_composer(&state, &scene, None, window, cx);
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
            kind: Kind::Map,
            empty: None,
            welcome: None,
            elsewhere: None,
            cockpit: None,
            is_dived: false,
            dives: 0,
            composer,
            transcript,
            landing: Landing::new(Place::Map),
            width: 0.0,
            fleet: state.read(cx).fleet_id().to_owned(),
            composer_height: Rc::default(),
            is_measured: false,
            state,
            scene,
            focus,
        };
        this.look_at_kind(window, cx);
        this.landing = Landing::new(this.place(cx));
        if this.kind == Kind::Talk && this.focus.is_focused(window) {
            this.write(window, cx);
        }
        this
    }

    /// Whether there are agents, and they show on the map.
    pub fn has_map(&self) -> bool {
        self.kind == Kind::Map
    }

    /// Whether nothing was said to Fleet yet.
    fn is_silent(&self, cx: &App) -> bool {
        let chat = self.transcript.read(cx).transcript();
        chat.messages.is_empty() && !chat.turn.running
    }

    fn place(&self, cx: &App) -> Place {
        match self.kind {
            Kind::Map | Kind::Empty => Place::Map,
            Kind::Talk => Place::of_chat(self.is_silent(cx)),
        }
    }

    /// Goes over to the map once there is an agent, or back when none is left,
    /// and to Fleet's chat when the user wants that.
    fn look_at_kind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_silent = self.is_silent(cx);
        let state = self.state.read(cx);
        let kind = match state.fleet_view() {
            FleetView::Map if state.agents().next().is_some() => Kind::Map,
            FleetView::Map if is_silent => Kind::Empty,
            FleetView::Map | FleetView::Chat => Kind::Talk,
        };
        if let Some(way) = state.way_in.as_ref().filter(|_| kind == Kind::Talk) {
            way.lands_nowhere();
        }
        if kind != self.kind {
            self.kind = kind;
            cx.notify();
        }
        self.scene.update(cx, |scene, cx| {
            scene.set_talking(kind == Kind::Talk, window, cx);
        });
        let has_header = kind == Kind::Talk;
        self.transcript.update(cx, |transcript, cx| {
            transcript.set_header(has_header, cx);
        });
        if kind != Kind::Map {
            self.dock.update(cx, |dock, cx| dock.escape(cx));
            self.elsewhere = None;
        } else if self.elsewhere.is_none() {
            let state = self.state.clone();
            self.elsewhere = Some(cx.new(|cx| Elsewhere::new(state, cx)));
        }
        if kind != Kind::Empty {
            self.empty = None;
        } else if self.empty.is_none() {
            let state = self.state.clone();
            let empty = cx.new(|cx| Empty::new(state, cx));
            cx.subscribe_in(&empty, window, Self::begin).detach();
            self.empty = Some(empty);
        }
        if kind != Kind::Talk {
            self.welcome = None;
        } else if self.welcome.is_none() && is_silent {
            let state = self.state.clone();
            let welcome = cx.new(|cx| Welcome::new(state, cx));
            cx.subscribe_in(&welcome, window, Self::begin).detach();
            self.welcome = Some(welcome);
        }
    }

    /// The user picked a way to start.
    fn begin<V>(
        &mut self,
        _: &Entity<V>,
        Begins(text): &Begins,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer
            .update(cx, |composer, cx| composer.begin(text, window, cx));
    }

    /// The composer that shows: Fleet's, or the one of the agent that the user
    /// is inside of.
    fn shown_composer(&self, cx: &App) -> Option<Entity<Composer>> {
        match self.scene.read(cx).dived() {
            Some(Inside::Agent(_)) => {
                let chat = self.cockpit.as_ref()?.read(cx).chat()?;
                Some(chat.read(cx).composer_view().clone())
            }
            Some(Inside::Fleet) | None => Some(self.composer.clone()),
        }
    }

    /// Gives the keyboard to the composer.
    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(composer) = self.shown_composer(cx) {
            composer.update(cx, |composer, cx| composer.focus(window, cx));
        }
    }

    /// The user left a composer: the keys are the page's again.
    fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // In Fleet's chat there is nothing else for them.
        if self.kind == Kind::Talk {
            return;
        }
        self.focus.focus(window, cx);
        self.scene.update(cx, |scene, cx| {
            scene.stage.keyboard = true;
            cx.notify();
        });
    }

    /// Follows the user into an agent or into Fleet, and out again.
    fn look_at_dive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scene = self.scene.read(cx);
        let (is_dived, has_landed) = (scene.dived().is_some(), scene.has_landed());
        let agent = match scene.inside() {
            Some(Inside::Agent(id)) => Some(id.clone()),
            Some(Inside::Fleet) | None => None,
        };
        let is_same = match (&self.cockpit, &agent) {
            (Some(cockpit), Some(id)) => cockpit.read(cx).is_of(id),
            (cockpit, agent) => cockpit.is_none() && agent.is_none(),
        };
        let is_there = is_dived && has_landed;
        self.state.update(cx, |state, cx| {
            state.follow_inside(agent.as_deref(), is_there, cx);
        });
        if !is_same {
            self.cockpit = agent.map(|id| {
                self.dives += 1;
                let scene = self.scene.clone();
                let cockpit = cx.new(|cx| Cockpit::new(scene, &id, cx));
                cx.observe(&cockpit, |_, _, cx| cx.notify()).detach();
                cockpit
            });
        }
        if self.is_dived != is_dived || (is_dived && !is_same) {
            self.dives += 1;
            self.is_dived = is_dived;
            if is_dived {
                self.dock.update(cx, |dock, cx| dock.escape(cx));
            }
            self.composer.update(cx, |composer, cx| composer.close(cx));
            // The composer that had the keyboard may go.
            if self.kind != Kind::Talk && !self.state.read(cx).overlays.read(cx).is_busy() {
                self.focus.focus(window, cx);
            }
        }
        let Some(cockpit) = self.cockpit.clone().filter(|_| has_landed) else {
            return;
        };
        let is_new = cockpit.update(cx, |cockpit, cx| cockpit.land(window, cx));
        let chat = cockpit.read(cx).chat().filter(|_| is_new).cloned();
        if let Some(chat) = chat {
            let composer = chat.read(cx).composer_view().clone();
            self.scene
                .update(cx, |scene, _| scene.set_writer(composer.clone()));
            cx.subscribe_in(&composer, window, |this, _, _: &Leaves, window, cx| {
                this.take_keys(window, cx);
            })
            .detach();
        }
    }

    fn new_composer(
        state: &Entity<AppState>,
        scene: &Entity<Scene>,
        unsent: Option<Unsent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Composer>, Entity<TranscriptView>) {
        let (chat, kept) = state.update(cx, |state, cx| {
            state.need_fleet();
            (state.fleet_chat(cx), state.take_for_fleet())
        });
        let id = state.read(cx).fleet_id().to_owned();
        let transcript = cx.new(|cx| TranscriptView::new(state.clone(), &id, chat.clone(), cx));
        // The first thing said ends the greeting.
        cx.observe_in(&transcript, window, |this, transcript, window, cx| {
            if this.transcript == transcript {
                this.look_at_kind(window, cx);
                if this.landing.is_landed() != (this.place(cx) == Place::Middle) {
                    cx.notify();
                }
            }
        })
        .detach();
        let written = transcript.clone();
        let composer = cx.new(|cx| {
            let (state, scene) = (state.clone(), scene.clone());
            let mut composer = Composer::on_map(state, chat, written, scene, window, cx);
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
            this.take_keys(window, cx);
        })
        .detach();
        (composer, transcript)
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
        let (composer, transcript) =
            Self::new_composer(&self.state, &self.scene, Some(unsent), window, cx);
        self.composer = composer;
        self.transcript = transcript;
        self.width = 0.0;
        self.is_measured = false;
        self.look_at_kind(window, cx);
        if is_focused {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
        }
        cx.notify();
    }

    /// Escape was pressed. False when there is nothing to let go of.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.kind == Kind::Talk {
            return self.composer.update(cx, |composer, cx| composer.escape(cx));
        }
        let shown = self.shown_composer(cx);
        if self.dock.update(cx, |dock, cx| dock.escape(cx))
            || shown.is_some_and(|shown| shown.update(cx, |composer, cx| composer.close(cx)))
        {
            return true;
        }
        self.scene.update(cx, |scene, cx| {
            if scene.dived().is_some() {
                scene.surface(window, cx);
                return true;
            }
            scene.escape(window, cx)
        })
    }

    /// Opens the control centre to search in it.
    pub fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_dived {
            // The page looks at the way out first, which gives the map the
            // keyboard.
            return self.scene.update(cx, |scene, cx| {
                scene.surface(window, cx);
                scene.search(cx);
            });
        }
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
        let inside = self.scene.read(cx).dived().cloned();
        let header = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .pl(px(16.0))
            .pr(px(10.0));
        if let Some(inside) = inside {
            let (to, who) = match &self.cockpit {
                Some(cockpit) if matches!(inside, Inside::Agent(_)) => {
                    let cockpit = cockpit.clone();
                    (
                        "Fleet",
                        cockpit.update(cx, |cockpit, cx| cockpit.who(palette, cx)),
                    )
                }
                _ => ("Map", self.who_is_fleet(palette, cx)),
            };
            let scene = self.scene.clone();
            let back = cockpit::back(to, palette, window, cx, move |_, window, cx| {
                scene.update(cx, |scene, cx| scene.surface(window, cx));
            });
            let shows = Animation::new(cockpit::SHOWS).with_easing(curve(easing::EASE));
            let who = div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(8.0))
                .child(back)
                .child(who)
                .with_animation(("who", self.dives), shows, |who, time| who.opacity(time));
            let acts = match &self.cockpit {
                Some(cockpit) if matches!(inside, Inside::Agent(_)) => {
                    let cockpit = cockpit.clone();
                    let acts =
                        cockpit.update(cx, |cockpit, cx| cockpit.controls(palette, window, cx));
                    acts.into_any_element()
                }
                _ => self.panel_button(palette, window, cx).into_any_element(),
            };
            return header.gap(px(12.0)).child(who).child(acts);
        }
        let way = self.state.read(cx).way_in.clone();
        let is_free = self.state.read(cx).lineup().features.early_access;
        let badge = is_free.then(|| div().ml(px(14.0)).child(plan_badge(palette)));
        // Fleet's messages are scrolled under it.
        let is_over = self.kind == Kind::Talk && !self.landing.is_landed();
        header
            .when(is_over, |header| header.occlude().child(cover(palette)))
            .child(
                div()
                    .relative()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label("Fleet").spacing(-0.01)),
            )
            .children(badge)
            .opacity(way_in::shows(way.as_ref(), Part::Header, window))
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
            .child(self.panel_button(palette, window, cx))
    }

    fn panel_button(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_open = self.state.read(cx).panel_open;
        let title = if is_open {
            "Hide Fleet panel"
        } else {
            "Show Fleet panel"
        };
        let fades = Fades {
            rest: palette.dim(),
            hovered: palette.high(),
            background: palette.fg(0.07),
            duration: Duration::from_millis(120),
        };
        fading("fleet panel", title, &fades, window, cx)
            .size(px(28.0))
            .rounded(px(7.0))
            .when(is_open, |button| {
                button.bg(palette.fg(0.07)).text_color(palette.high())
            })
            .child(icon(Icon::PanelRight, 16.0).stroke(1.75))
            .on_click(cx.listener(|this, _, _, cx| {
                this.state.update(cx, |state, cx| state.toggle_panel(cx));
            }))
    }

    fn who_is_fleet(&self, palette: Palette, cx: &App) -> gpui::Div {
        let runs = self.transcript.read(cx).transcript().turn.running;
        let says = fleet_says(runs);
        let lead = mark(16.0, palette.high());
        cockpit::named(lead, "Fleet".into(), palette).child(
            div()
                .ml(px(2.0))
                .flex()
                .min_w_0()
                .text_size(px(11.5))
                .line_height(px(17.25))
                .text_color(palette.ghost())
                .child(label(says).cut()),
        )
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
        let is_dived = scene.dived().is_some();
        let has_feed = scene.is_feed_open && !is_dived;
        let has_help = scene.is_help_open && !is_dived;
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
        let cursor = match &scene.stage.hover {
            _ if scene.stage.is_dragging() => CursorStyle::ClosedHand,
            Some(Spot::Node(_) | Spot::Station(_)) => CursorStyle::PointingHand,
            Some(Spot::Body(_)) | None => CursorStyle::OpenHand,
        };
        let (is_seen, shows) = (scene.is_map_seen(), scene.dive_look().map);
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
                    this.scene.update(cx, |scene, _| scene.stage.forget_click());
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pressed))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::pressed))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::asked))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                // While a button is down, the whole window is listened to.
                if !this.scene.read(cx).stage.is_pressed() {
                    this.moved(event, window, cx);
                }
            }))
            .on_hover(cx.listener(|this, is_on: &bool, window, cx| {
                if !*is_on {
                    this.scene.update(cx, |scene, cx| scene.left(window, cx));
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.scene
                    .update(cx, |scene, cx| scene.scrolled(event, window, cx));
            }))
            .child(self.watch(cx))
            .when(is_seen, |map| {
                let layer = || layer().opacity(shows);
                map.child(layer().child(self.wires.clone().cached(whole())))
                    .child(layer().child(self.cards.clone().cached(whole())))
                    .child(layer().child(self.overlay.clone().cached(whole())))
                    .children(panels.into_iter().flatten())
            })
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

    /// What the user dived into, in front of the map.
    fn inside(&self, palette: Palette, cx: &App) -> Option<impl IntoElement> {
        let scene = self.scene.read(cx);
        let look = scene.dive_look();
        let whole = StyleRefinement::default().size_full();
        let page = match scene.inside()? {
            Inside::Agent(_) => {
                let cockpit = self.cockpit.clone()?;
                div().size_full().child(cockpit.cached(whole))
            }
            Inside::Fleet => {
                let transcript = scene.has_landed().then(|| {
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(self.transcript.clone().cached(whole))
                });
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .pb(self.composer_height.get())
                    .children(transcript)
            }
        };
        Some(
            div()
                .absolute()
                .top(px(HEIGHT))
                .left_0()
                .right_0()
                .bottom_0()
                .occlude()
                .bg(hsla(palette.theme.color.surface.card))
                .opacity(look.page)
                .child(page.opacity(look.content)),
        )
    }

    /// The composer, which is `room` wide with what is free beside it.
    fn composer(&mut self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        if self.width != room {
            self.width = room;
            self.is_measured = false;
            self.composer.update(cx, |composer, cx| {
                composer.set_width(room, column(Style::Clean), cx)
            });
        }
        let height = self.composer_height.clone();
        let scale = window.scale_factor();
        let place = div().flex_none().w_full().flex().justify_center();
        if std::mem::replace(&mut self.is_measured, true) {
            let whole = StyleRefinement::default().size_full();
            // As on a chat's page: a cached view starts on a whole pixel.
            let whole_height = (f32::from(height.get()) * scale).ceil() / scale;
            return place.child(
                div()
                    .relative()
                    .flex()
                    .w(px(room))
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
                .w(px(room))
                .child(measured.absolute().inset_0())
                .child(self.composer.clone()),
        )
    }

    /// Whether the user is inside of an agent, whose page has no panel.
    pub fn is_in_agent(&self, cx: &App) -> bool {
        matches!(self.scene.read(cx).dived(), Some(Inside::Agent(_)))
    }

    fn page_width(&self, window: &Window, cx: &App) -> f32 {
        let state = self.state.read(cx);
        let sidebar = if state.sidebar_open {
            state.sidebar_width
        } else {
            0.0
        };
        f32::from(window.viewport_size().width)
            - sidebar
            - PAGE_GAP
            - state.panel_takes
            - state.workspace_takes
    }

    /// Fleet's composer where it belongs, with what is over and under it.
    fn column(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let page = self.page_width(window, cx);
        self.transcript
            .update(cx, |transcript, cx| transcript.set_width(page, cx));
        let place = self.place(cx);
        let landing = self.landing.now(place, window, cx);
        // An agent's page has a composer of its own.
        let shows = self.scene.read(cx).dive_look().composer;
        if shows <= 0.0 {
            return None;
        }
        let greeting = greeting(palette, cx);
        let up = 1.0 - landing.docked;
        let beside = up * (greeting.height + welcome::HIGHEST);
        self.composer
            .update(cx, |composer, cx| composer.set_beside(beside, cx));
        let composer = self.composer(landing.composer_room(page), window, cx);
        let has_chat = self.kind == Kind::Talk && place == Place::End;
        let whole = StyleRefinement::default().size_full();
        let over = landing::share(landing.docked)
            .w_full()
            .overflow_hidden()
            .children(has_chat.then(|| self.transcript.clone().cached(whole)));
        let welcome = self.welcome.clone().filter(|_| up > 0.0).map(|welcome| {
            div()
                .flex_none()
                .w_full()
                .max_h(px(welcome::HIGHEST * up))
                .overflow_hidden()
                .opacity(landing.shows)
                .child(welcome)
        });
        let (mark, wave) = {
            let composer = self.composer.read(cx);
            (composer.mark(), composer.wave())
        };
        let column = div()
            .size_full()
            .flex()
            .flex_col()
            .when(self.kind == Kind::Empty, |column| {
                column.pb(px(UNDER as f32))
            })
            .children(landing.above(greeting).into_iter().flatten())
            .child(over)
            .child(composer)
            .children(welcome)
            .children(landing.below());
        let way = self.state.read(cx).way_in.clone();
        let comes = way_in::shows(way.as_ref(), Part::Composer, window);
        let rise = way_in::shows(way.as_ref(), Part::ComposerRise, window);
        let below = px(COMES_FROM * (1.0 - rise));
        let shown = div()
            .absolute()
            .left_0()
            .right_0()
            .top(below)
            .bottom(-below)
            .opacity(shows * comes)
            .child(column)
            .child(mark)
            .child(wave);
        Some(shown)
    }

    /// The map keeps what it shows clear of the composer.
    fn composer_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let covered = f64::from(f32::from(self.composer_height.get())) + UNDER;
        self.scene
            .update(cx, |scene, cx| scene.set_covered(covered, window, cx));
        self.transcript
            .update(cx, |transcript, cx| transcript.room_changed(cx));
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
            scene.pressed(event.button, event.position, window, cx)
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
                    page.scene.read(cx).stage.is_pressed()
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
        let column = self.column(palette, window, cx);
        let header = self.header(palette, window, cx);
        let state = self.state.read(cx);
        let is_dived = self.is_dived;
        let says_free = state.lineup().features.early_access && !state.remembered.get().knows_plan;
        let notice = (says_free && !is_dived).then(|| {
            let room = self.page_width(window, cx);
            plan_notice(&self.state, room, palette, window, cx)
        });
        let elsewhere = self.elsewhere.clone().filter(|_| !is_dived);
        let elsewhere = elsewhere.map(|asks| {
            div()
                .absolute()
                .bottom(self.composer_height.get() + px(UNDER as f32))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(asks)
        });
        let has_dock = self.has_map() && !is_dived;
        let base = match self.empty.clone() {
            Some(empty) => Some(self.before(empty, cx).into_any_element()),
            None if self.has_map() => Some(self.map(cx).into_any_element()),
            None => None,
        };
        div()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .pt(px(HEIGHT))
            .track_focus(&self.focus)
            .children(base)
            .children(self.inside(palette, cx))
            .children(column)
            .children(elsewhere)
            .child(header)
            .children(has_dock.then(|| self.dock()))
            .children(notice)
    }
}
