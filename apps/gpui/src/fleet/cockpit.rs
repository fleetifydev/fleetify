//! The page of an agent that the user dived into: its conversation under one
//! line that sums up the run, and what goes into the header over it: who it is
//! and what can be done with it (`FleetCockpit` in `fleet/cockpit.tsx`,
//! `AgentControls` in `fleet/card-controls.tsx`).

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use fleetify_viewmodel::fleet::control::find::SessionOrder;
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::unfold::EASE;
use gpui::{
    canvas, div, prelude::*, px, Animation, AnimationExt as _, App, Bounds, ClickEvent, Context,
    DismissEvent, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla,
    MouseDownEvent, Pixels, Render, SharedString, Stateful, Subscription, WeakEntity, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::body::{self, Ink};
use super::control::parts::state_sign;
use super::facts::Facts;
use super::scene::{unix_now, Scene};
use super::{colored, urgent, RED};
use crate::assets::Icon;
use crate::chat::ChatPage;
use crate::settings::parts::filled;
use crate::shell::Cancel;
use crate::state::not_here_yet;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{faded, fading, pressable, ringed, Fades};
use crate::ui::field::{field, show};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const QUICK: Duration = Duration::from_millis(120);
const FADES: Duration = Duration::from_millis(150);
/// How long who it is takes to show in the header.
pub(super) const SHOWS: Duration = Duration::from_millis(250);
const MENU_IN: Duration = Duration::from_millis(140);
const MENU_WIDTH: f32 = 210.0;

pub struct Cockpit {
    scene: Entity<Scene>,
    id: String,
    facts: Entity<Facts>,
    /// Its conversation, which is built once the dive is over.
    chat: Option<Entity<ChatPage>>,
    renaming: Option<Renaming>,
    /// Where the button is that opens the menu.
    more: Rc<Cell<Bounds<Pixels>>>,
    /// That menu, while it is open.
    menu: Option<WeakEntity<More>>,
    /// What was pressed last in the header, until it is done.
    underway: Weak<()>,
}

struct Renaming {
    field: Entity<InputState>,
    before: Option<FocusHandle>,
    _done: Subscription,
}

impl Cockpit {
    pub fn new(scene: Entity<Scene>, id: &str, cx: &mut Context<Self>) -> Self {
        cx.observe(&scene, |_, _, cx| cx.notify()).detach();
        let facts = cx.new(|cx| Facts::new(scene.clone(), cx));
        facts.update(cx, |facts, cx| facts.tell_of(Some(id.to_owned()), cx));
        Self {
            scene,
            id: id.to_owned(),
            facts,
            chat: None,
            renaming: None,
            more: Rc::default(),
            menu: None,
            underway: Weak::new(),
        }
    }

    pub fn is_of(&self, id: &str) -> bool {
        self.id == id
    }

    pub fn chat(&self) -> Option<&Entity<ChatPage>> {
        self.chat.as_ref()
    }

    /// Builds the conversation. False when it is there already.
    pub fn land(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.chat.is_some() {
            return false;
        }
        let state = self.scene.read(cx).state.clone();
        self.chat = Some(cx.new(|cx| ChatPage::inside(state, &self.id, window, cx)));
        cx.notify();
        true
    }

    // ── The header ──

    /// Who it is, after the way back.
    pub fn who(&self, palette: Palette, cx: &mut App) -> Div {
        let scene = self.scene.read(cx);
        let (state, title) = (scene.stage.state_of(&self.id), scene.title_of(&self.id));
        let lead = self.facts.read(cx).lead(state, palette, cx);
        named(lead, title, palette)
            .child(div().ml(px(2.0)).flex().min_w_0().child(self.facts.clone()))
    }

    /// What can be done with it.
    pub fn controls(
        &mut self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let renaming = self
            .renaming
            .is_some()
            .then(|| self.name_field(palette, window, cx));
        let scene = self.scene.read(cx);
        let is_working = scene.stage.works(&self.id);
        let is_pinned = scene
            .stage
            .session(&self.id)
            .is_some_and(|session| session.pinned);
        let red = colored(RED);
        let stop = is_working.then(|| {
            // `<Square size={10} fill="currentColor" />`
            let square = div().size(px(8.0)).rounded(px(1.25)).bg(red);
            control("Stop", red, palette, window, cx)
                .child(square)
                .on_click(cx.listener(|this, click, _, cx| {
                    this.order(SessionOrder::Stop, click, cx);
                }))
        });
        let mut does = |name: &'static str, sign: Icon, order: SessionOrder| {
            control(name, palette.dim(), palette, window, cx)
                .child(icon(sign, 12.0))
                .on_click(cx.listener(move |this, click, _, cx| this.order(order, click, cx)))
        };
        let restart = does("Restart", Icon::RotateCcw, SessionOrder::Restart);
        let fork = does("Fork", Icon::GitFork, SessionOrder::Fork);
        let pin = does(
            if is_pinned { "Unpin" } else { "Pin" },
            Icon::Pin,
            SessionOrder::Pin(!is_pinned),
        );
        let place = self.more.clone();
        let noted = canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| ());
        let more = control("More", palette.dim(), palette, window, cx)
            .when(self.menu.is_some(), |more| {
                more.text_color(palette.high()).bg(palette.srf())
            })
            .relative()
            .child(noted.absolute().inset_0())
            .child(icon(Icon::Ellipsis, 13.0))
            .on_click(cx.listener(|this, _, window, cx| this.turn_menu(window, cx)));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .children(renaming)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .children(stop)
                    .child(restart)
                    .child(fork)
                    .child(pin)
                    .child(more),
            )
    }

    fn order(&mut self, order: SessionOrder, click: &ClickEvent, cx: &mut Context<Self>) {
        // One thing after the other, and a double click is one press.
        if self.underway.strong_count() > 0 || click.click_count() > 1 {
            return;
        }
        self.underway = self
            .scene
            .update(cx, |scene, cx| scene.order(&self.id, order, cx));
    }

    /// Opens the menu, or closes it.
    fn turn_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take().and_then(|menu| menu.upgrade()) {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return cx.notify();
        }
        let cockpit = cx.entity();
        let at = self.more.get();
        let menu = cx.new(|cx| {
            cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    cx.emit(DismissEvent);
                }
            })
            .detach();
            More {
                cockpit,
                at,
                asks: None,
                focus: cx.focus_handle(),
            }
        });
        cx.observe_release(&menu, |this, _, cx| {
            this.menu = None;
            cx.notify();
        })
        .detach();
        self.menu = Some(menu.downgrade());
        let state = self.scene.read(cx).state.read(cx);
        let overlays = state.overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        cx.notify();
    }

    fn reset(&self, cx: &mut Context<Self>) {
        self.scene.update(cx, |scene, cx| {
            let resets = scene.state.read(cx).vm.reset(&self.id);
            scene.carry_out("Reset", resets, cx);
        });
    }

    fn archive(&self, cx: &mut Context<Self>) {
        self.scene.update(cx, |scene, cx| {
            scene.archive(std::slice::from_ref(&self.id), cx)
        });
    }

    // ── Its name ──

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.scene.read(cx).stage.session(&self.id);
        let title = title.map_or_else(String::new, |session| session.title.clone());
        let before = window.focused(cx);
        let field = field("Name", window, cx);
        field.update(cx, |field, cx| {
            field.set_value(title, window, cx);
            field.focus(window, cx);
        });
        let done = cx.subscribe_in(&field, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_name(window, cx);
            }
        });
        self.renaming = Some(Renaming {
            field,
            before,
            _done: done,
        });
        cx.notify();
    }

    fn save_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = &self.renaming else {
            return;
        };
        let name = renaming.field.read(cx).value().trim().to_owned();
        self.scene.update(cx, |scene, cx| {
            let before = scene.stage.session(&self.id).map(|session| &session.title);
            if !name.is_empty() && before.is_some_and(|before| *before != name) {
                let renames = scene.state.read(cx).vm.rename(&self.id, &name);
                scene.carry_out("Rename", renames, cx);
            }
        });
        self.stop_renaming(window, cx);
    }

    fn stop_renaming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        let field = renaming.field.read(cx).focus_handle(cx);
        if let Some(before) = renaming.before.filter(|_| field.is_focused(window)) {
            before.focus(window, cx);
        }
        cx.notify();
    }

    fn name_field(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        const WIDE: f32 = 205.0;
        let Some(renaming) = &self.renaming else {
            return div();
        };
        let is_typed = renaming.field.read(cx).focus_handle(cx).is_focused(window);
        let edge = if is_typed {
            palette.high().opacity(0.3)
        } else {
            hsla(palette.theme.color.border.strong)
        };
        let ink = Ink::new(1.0, unix_now(), palette, cx);
        let saves = cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
            this.save_name(window, cx);
        });
        let save = body::button("Save", true, Box::new(saves), &ink, window, cx);
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.stop_renaming(window, cx)))
            .child(
                div()
                    .w(px(WIDE))
                    .h(px(28.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(edge)
                    .bg(hsla(palette.theme.color.surface.sidebar))
                    .text_size(px(13.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(show(&renaming.field, palette, cx)),
                    ),
            )
            .child(save.flex_none())
    }

    // ── The page ──

    /// The run in one line: how it stands and what it amounts to.
    fn status(&self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let now = self
            .facts
            .update(cx, |facts, cx| facts.now(5.0, palette, window, cx));
        let scene = self.scene.read(cx);
        let state = scene.stage.state_of(&self.id);
        let about = scene.chats.get(&self.id).map(|chat| chat.about());
        let word = match state {
            NodeState::Needs => "Needs you",
            NodeState::Failed => "Failed",
            NodeState::Working => "Working",
            NodeState::Done => "Done",
        };
        let s = |count: usize| if count == 1 { "" } else { "s" };
        let mut bits: Vec<(String, Option<Hsla>)> = Vec::new();
        if let Some(about) = &about {
            let (steps, failed, files) = (about.steps, about.failed, about.files);
            if steps > 0 {
                bits.push((format!("{steps} step{}", s(steps)), None));
            }
            if failed > 0 {
                bits.push((format!("{failed} failed"), Some(colored(RED))));
            }
            if let Some(plan) = &about.plan {
                bits.push((format!("plan {}/{}", plan.done, plan.total), None));
            }
            if files > 0 {
                bits.push((format!("{files} file{} changed", s(files)), None));
            }
        }
        let bits = bits.into_iter().map(|(text, color)| {
            div()
                .flex_none()
                .when_some(color, |bit, color| bit.text_color(color))
                .child(label(text))
                .into_any_element()
        });
        let small = |shown: Stateful<Div>| shown.text_size(px(11.5)).line_height(px(17.25));
        let live = now.live.map(|live| small(live).into_any_element());
        let used = now.used.map(IntoElement::into_any_element);
        let context = now.context.map(IntoElement::into_any_element);
        let parts = live.into_iter().chain(bits).chain(used).chain(context);
        let parts = parts.map(|part| {
            let dot = div().flex_none().text_color(palette.ghost()).child("·");
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(10.0))
                .child(dot)
                .child(part)
        });
        let hover = Hover::of("status hover", window, cx);
        let is_on = hover.is_on(cx);
        let (color, ground) = if is_on {
            (palette.med(), filled(palette))
        } else {
            (palette.dim(), palette.srf())
        };
        let color = faded("status color", color, FADES, window, cx);
        let ground = faded("status ground", ground, FADES, window, cx);
        const SAYS: &str = "Its workspace (I)";
        let line = titled(pressable("status", SAYS), SAYS);
        let line = ringed(line, "status ring", 14.0, window, cx)
            .on_hover(hover.listen())
            .max_w_full()
            .min_w_0()
            .overflow_hidden()
            .h(px(28.0))
            .px(px(12.0))
            .gap(px(10.0))
            .rounded_full()
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(color)
            .bg(ground)
            .child(state_sign(state, 11.0, palette, cx))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(urgent(state).unwrap_or(palette.high()))
                    .child(label(word)),
            )
            .children(parts)
            .on_click(cx.listener(|this, _, window, cx| {
                let state = this.scene.read(cx).state.clone();
                not_here_yet(&state, "The workspace", window, cx);
            }));
        div()
            .flex_none()
            .flex()
            .justify_center()
            .w_full()
            .pt(px(10.0))
            .pb(px(2.0))
            .px(px(16.0))
            .child(line)
    }
}

impl Render for Cockpit {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let status = self.status(palette, window, cx);
        let chat = self.chat.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(status)
            .child(div().flex().flex_1().min_h_0().w_full().children(chat))
    }
}

// ── Parts of the header ──

/// The way back out of a dive, and the slash after it.
pub(super) fn back(
    to: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
    does: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let fades = Fades {
        rest: palette.dim(),
        hovered: palette.high(),
        background: filled(palette),
        duration: QUICK,
    };
    let button = fading("back", "Back to the map (Esc)", &fades, window, cx)
        .ml(px(-4.0))
        .h(px(26.0))
        .pl(px(6.0))
        .pr(px(8.0))
        .gap(px(5.0))
        .rounded(px(6.0))
        .child(icon(Icon::ArrowLeft, 14.0))
        .child(label(to))
        .on_click(does);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .text_size(px(13.0))
        .line_height(px(19.5))
        .child(button)
        .child(div().mx(px(-2.0)).text_color(palette.ghost()).child("/"))
}

/// Whose page it is, after its sign.
pub(super) fn named(lead: impl IntoElement, title: SharedString, palette: Palette) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(8.0))
        .text_size(px(13.0))
        .line_height(px(19.5))
        .child(lead)
        .child(
            titled(div().id("title"), title.clone())
                .flex()
                .min_w(px(40.0))
                .max_w(px(240.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.high())
                .child(label(title).cut()),
        )
}

fn control(
    name: &'static str,
    color: Hsla,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let fades = Fades {
        rest: color,
        hovered: if name == "Stop" {
            color
        } else {
            palette.high()
        },
        background: palette.srf(),
        duration: QUICK,
    };
    fading(name, name, &fades, window, cx)
        .size(px(26.0))
        .rounded(px(6.0))
}

// ── Its menu ──

/// What asks to be pressed again.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    Reset,
    Archive,
}

/// What is rarely done with an agent.
struct More {
    cockpit: Entity<Cockpit>,
    /// The button that opened it.
    at: Bounds<Pixels>,
    asks: Option<Asks>,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for More {}

impl Focusable for More {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl More {
    fn ask(&mut self, asks: Asks, cx: &mut Context<Self>) {
        self.asks = (self.asks != Some(asks)).then_some(asks);
        cx.notify();
    }

    fn row(
        &self,
        id: &'static str,
        sign: Icon,
        says: &'static str,
        palette: Palette,
    ) -> Stateful<Div> {
        let is_danger = id.starts_with("yes");
        div()
            .id(id)
            .flex()
            .items_center()
            .h(px(28.0))
            .px(px(9.0))
            .gap(px(8.0))
            .rounded(px(7.0))
            .cursor_pointer()
            .text_color(if is_danger {
                colored(RED)
            } else {
                palette.med()
            })
            .hover(|style| {
                let style = style.bg(filled(palette));
                if is_danger {
                    style
                } else {
                    style.text_color(palette.high())
                }
            })
            .child(icon(sign, 12.0))
            .child(label(says))
    }
}

impl Render for More {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let resets = self.asks == Some(Asks::Reset);
        let archives = self.asks == Some(Asks::Archive);
        let rename = self
            .row("rename", Icon::Pencil, "Rename", palette)
            .on_click(cx.listener(|this, _, window, cx| {
                cx.emit(DismissEvent);
                // The menu gives the keyboard back first.
                let cockpit = this.cockpit.clone();
                window.defer(cx, move |window, cx| {
                    cockpit.update(cx, |cockpit, cx| cockpit.rename(window, cx));
                });
            }));
        let says = if resets {
            "Start over? Click again"
        } else {
            "Reset the conversation"
        };
        let reset = self
            .row("reset", Icon::RotateCcw, says, palette)
            .on_click(cx.listener(|this, _, _, cx| this.ask(Asks::Reset, cx)));
        let does_reset = resets.then(|| {
            self.row("yes, reset", Icon::Check, "Yes, reset it", palette)
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.emit(DismissEvent);
                    this.cockpit.update(cx, |cockpit, cx| cockpit.reset(cx));
                }))
        });
        let says = if archives {
            "Archive it? Click again"
        } else {
            "Archive"
        };
        let archive = self
            .row("archive", Icon::Archive, says, palette)
            .on_click(cx.listener(|this, _, _, cx| this.ask(Asks::Archive, cx)));
        let does_archive = archives.then(|| {
            self.row("yes, archive", Icon::Check, "Yes, archive it", palette)
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.emit(DismissEvent);
                    this.cockpit.update(cx, |cockpit, cx| cockpit.archive(cx));
                }))
        });
        let shadow = cast(gpui::black().opacity(0.7), [0.0, 14.0], 36.0, -14.0);
        let page = window.viewport_size();
        let menu = div()
            .id("agent-menu")
            .absolute()
            .top(self.at.bottom() + px(4.0))
            .right(page.width - self.at.right())
            .occlude()
            .track_focus(&self.focus)
            .min_w(px(MENU_WIDTH))
            .p(px(4.0))
            .rounded(px(10.0))
            .border(px(1.0))
            .border_color(hsla(palette.theme.color.border.strong))
            .bg(hsla(palette.theme.color.surface.sidebar))
            .shadow(vec![shadow])
            .text_size(px(13.0))
            .line_height(px(19.5))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !this.at.contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .child(rename)
            .child(reset)
            .children(does_reset)
            .child(archive)
            .children(does_archive);
        let coming = Animation::new(MENU_IN).with_easing(curve(EASE));
        div().absolute().inset_0().child(menu).with_animation(
            "agent-menu-in",
            coming,
            |menu, time| menu.opacity(time),
        )
    }
}
