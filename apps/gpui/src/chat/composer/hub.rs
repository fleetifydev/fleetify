//! The composer under Fleet's map: it writes to Fleet, or to the agents that
//! are selected there (`handleStaffSend` in `chat-view.tsx`, and
//! `chat/fleet-mode-chip.tsx`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_client::protocol::{AgentMode, Session, SessionChange};
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::{Block, ChatTranscriptVm, Outgoing, Role};
use fleetify_viewmodel::draft::{self, Source, FLEET_ID};
use fleetify_viewmodel::fleet::plan::{is_goal, PLANS_NEXT};
use fleetify_viewmodel::fleet::turn::{
    fleet_turn, invites, is_in_roster, to_everyone, FleetMode, FleetOrder, Mention, Target,
};
use gpui::{
    canvas, div, prelude::*, px, relative, rgba, Animation, AnimationExt as _, AnyElement,
    AsyncApp, Bounds, BoxShadow, Context, Div, ElementId, Entity, EventEmitter, FontWeight, Hsla,
    MouseButton, MouseDownEvent, Pixels, ScrollEvent, SharedString, Stateful, Window,
};
use gpui_base::motion::transition;

use super::files::Added;
use super::menus::{item, Menu};
use super::picking::{surface, Picking};
use super::{noted, Composer, Open, Unsent, SIDE};
use crate::assets::Icon;
use crate::chat::transcript::TranscriptView;
use crate::fleet::{mark, mention_sign, PlanBox, Scene, Toolbar};
use crate::settings::parts::line;
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::{faded, pressable, ringed, soft_ring};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::motion::{over, Hover};
use crate::ui::text::{label, lettered, paragraph};
use crate::ui::tooltip::titled;

const QUICK: Duration = Duration::from_millis(120);
const FADES: Duration = Duration::from_millis(150);
const TURNS: Duration = Duration::from_millis(200);
const COMES: Duration = Duration::from_millis(140);
/// How far the wheel goes for a step of the effort.
const STEP: f32 = 40.0;
/// `rgba(245,158,11,.95)`
const AMBER: u32 = 0xf5_9e_0b_f2;
const BLUE: u32 = 0x60_a5_fa_f2;

/// The user is done with the composer: the keys are the map's again.
pub struct Leaves;

impl EventEmitter<Leaves> for Composer {}

/// What the composer has more of under the map.
pub(super) struct Hub {
    scene: Entity<Scene>,
    pub bar: Entity<Toolbar>,
    /// Who a message goes to. `None` when that is Fleet.
    target: Option<Target>,
    is_hub_selected: bool,
    /// Whether the bar with what is selected is on it.
    is_docked: bool,
    /// How the agents run that Fleet starts, once that was read.
    access: Option<AgentMode>,
    /// The goal that Fleet plans, over the composer.
    plan: Entity<PlanBox>,
    /// The questions in a message of Fleet's that are done with.
    pub done_with: Option<String>,
    /// How far the wheel went over the model's button.
    wheeled: f32,
    /// How much of the page's height is for what else stands over and under the
    /// composer.
    beside: f32,
    /// Where the composer and the model's button are in the window.
    place: Rc<Cell<Bounds<Pixels>>>,
    chip: Rc<Cell<Bounds<Pixels>>>,
}

impl Hub {
    pub fn has_target(&self) -> bool {
        self.target.is_some()
    }

    /// The bar on it, while it has one.
    pub fn docked(&self) -> Option<&Entity<Toolbar>> {
        self.is_docked.then_some(&self.bar)
    }

    /// Notes where the composer is. What Fleet plans is as high as the page has
    /// room for, so that is drawn anew when this changes.
    pub fn placed(&self, cx: &Context<Composer>) -> impl IntoElement {
        let (place, composer) = (self.place.clone(), cx.weak_entity());
        let planner = self.scene.read(cx).state.read(cx).planner.clone();
        canvas(
            move |bounds, window, cx| {
                let before = place.replace(bounds);
                let is_other = before.top() != bounds.top() || before.size != bounds.size;
                if is_other && !planner.read(cx).is_idle() {
                    window.defer(cx, move |_, cx| {
                        let _ = composer.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0()
    }

    /// Where the panel with the models starts, which is `wide`: a little before
    /// the button that opens it.
    pub fn panel_left(&self, wide: f32) -> Pixels {
        let place = self.place.get();
        let left = self.chip.get().left() - place.left() - px(4.0);
        left.min(place.size.width - px(wide)).max(px(0.0))
    }
}

/// `/fleet` colours of the modes (`fleet-mode-meta.ts`).
fn colour(mode: FleetMode, palette: Palette) -> Hsla {
    match mode {
        FleetMode::Manual => palette.dim(),
        FleetMode::RefineOnly => rgba(0x94_a3_b8_f2).into(),
        FleetMode::Copilot => rgba(BLUE).into(),
        FleetMode::Auto => rgba(0x40_b4_78_f2).into(),
    }
}

impl Composer {
    /// The one under the map that `scene` shows.
    pub fn on_map(
        state: Entity<AppState>,
        chat: ChatTranscriptVm,
        transcript: Entity<TranscriptView>,
        scene: Entity<Scene>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = state.read(cx).fleet_id().to_owned();
        let bar = cx.new(|cx| Toolbar::new(scene.clone(), &transcript, cx));
        let mut this = Self::new(state, &id, chat, transcript, window, cx);
        cx.observe(&bar, |_, _, cx| cx.notify()).detach();
        cx.observe(&scene, |this, _, cx| this.look_at_map(cx))
            .detach();
        let state = this.state.clone();
        cx.observe(&state, |this, state, cx| {
            let access = state.read(cx).fleet_access.shown();
            if let Some(hub) = this.hub.as_mut().filter(|hub| hub.access != access) {
                hub.access = access;
                cx.notify();
            }
        })
        .detach();
        let planner = state.read(cx).planner.clone();
        cx.observe(&planner, |_, _, cx| cx.notify()).detach();
        this.hub = Some(Hub {
            scene,
            bar,
            plan: cx.new(|cx| PlanBox::new(state.clone(), window, cx)),
            target: None,
            is_hub_selected: false,
            is_docked: false,
            access: state.read(cx).fleet_access.shown(),
            done_with: None,
            wheeled: 0.0,
            beside: 0.0,
            place: Rc::default(),
            chip: Rc::default(),
        });
        this.follow_branches(cx);
        this.look_at_map(cx);
        this.look_at_questions(window, cx);
        this.ask_for_access(cx);
        this
    }

    fn look_at_map(&mut self, cx: &mut Context<Self>) {
        let Some(hub) = &mut self.hub else { return };
        let scene = hub.scene.read(cx);
        let (target, is_hub_selected) = (scene.target(), scene.is_hub_selected());
        // Without a map there is only what Fleet said last to show.
        let is_docked = scene.is_docked(cx);
        if hub.target == target
            && hub.is_hub_selected == is_hub_selected
            && hub.is_docked == is_docked
        {
            return;
        }
        hub.is_docked = is_docked;
        // These are about Fleet's own model and mode.
        let goes = hub.target.is_none()
            && target.is_some()
            && matches!(self.open, Some(Open::Run(_) | Open::Menu(Menu::Fleet)));
        hub.target = target;
        hub.is_hub_selected = is_hub_selected;
        if goes {
            self.open = None;
        }
        cx.notify();
    }

    pub(super) fn has_target(&self) -> bool {
        self.hub.as_ref().is_some_and(Hub::has_target)
    }

    /// Begins the message like this, after what is there, for the user to go on.
    pub fn begin(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = match &*self.text {
            "" => text.to_owned(),
            before => format!("{before}\n{text}"),
        };
        self.set_text(&text, window, cx);
        self.focus(window, cx);
    }

    /// What the empty field says under the map, unless Fleet asks something.
    pub(super) fn invites(&self, cx: &Context<Self>) -> Option<String> {
        let hub = self.hub.as_ref()?;
        if self.is_locked() || self.answering.is_some() {
            return None;
        }
        let mode = self.state.read(cx).remembered.get().fleet_mode;
        Some(invites(hub.target.as_ref(), hub.is_hub_selected, mode))
    }

    /// Escape in the field: closes what is open, or stops Fleet as its button
    /// does. False when the field is all there is to leave.
    pub(super) fn escape_here(&mut self, cx: &mut Context<Self>) -> bool {
        if self.dismiss_picking(cx) || self.close(cx) {
            return true;
        }
        // From inside of Fleet's conversation it only leads back to the map.
        let hub = self.hub.as_ref();
        if hub.is_some_and(|hub| hub.scene.read(cx).dived().is_some()) {
            cx.emit(Leaves);
            return false;
        }
        let stops = self.seen.turn.running && !self.has_target();
        let asks = self.asking.is_some();
        if stops || asks {
            self.chat.stop();
        }
        self.deny(cx);
        if stops || asks {
            return true;
        }
        cx.emit(Leaves);
        false
    }

    /// Closes what is open of it, though the user isn't in its field. False when
    /// nothing is.
    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.close_open(cx) {
            return true;
        }
        let hub = self.hub.as_ref();
        hub.is_some_and(|hub| hub.bar.update(cx, |bar, cx| bar.close_peek(cx)))
    }

    // ── What goes out ──

    /// Sends what was typed to the agents it is for, at once.
    pub(super) fn send_to_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.trim().to_owned();
        if !self.has_target() || text.is_empty() && self.files.is_empty() {
            return;
        }
        let files = self.files.clone();
        self.tell_target(&text, &files, cx);
        self.sent_it(false, window, cx);
    }

    /// Sends a message to the agents that are selected.
    pub(super) fn tell_target(&mut self, text: &str, files: &[Added], cx: &Context<Self>) {
        let target = self.hub.as_ref().and_then(|hub| hub.target.as_ref());
        let (Some(hub), Some(target)) = (&self.hub, target) else {
            return;
        };
        let images = files.iter().map(|added| added.file.content.clone());
        let message = Outgoing {
            text: text.to_owned(),
            images: images.collect(),
            ..Outgoing::default()
        };
        let scene = hub.scene.read(cx);
        for id in &target.ids {
            scene.send(id, message.clone());
        }
        self.sent.add(text);
    }

    /// Does what a message to Fleet says that the app carries out itself.
    /// False when it is none.
    pub(super) fn order_fleet(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(order) = FleetOrder::read(text).filter(|_| self.hub.is_some()) else {
            return false;
        };
        let state = self.state.read(cx);
        let agents: Vec<&Session> = if order == FleetOrder::Status {
            state.agents_sessions().collect()
        } else {
            order.agents(state.agents_sessions())
        };
        let reply = order.reply(&agents);
        for session in &agents {
            let (name, id) = (session.title.clone(), session.id.clone());
            let does = match order {
                FleetOrder::Stop(_) => {
                    let stops = state.vm.stop(&id);
                    state.runtime.spawn(async move { stops.await.map(drop) })
                }
                FleetOrder::Restart(_) => {
                    let restarts = state.vm.restart(&id);
                    state.runtime.spawn(async move { restarts.await.map(drop) })
                }
                FleetOrder::New | FleetOrder::Status => continue,
            };
            let chat = self.chat.clone();
            cx.background_executor()
                .spawn(async move {
                    if !matches!(does.await, Ok(Ok(()))) {
                        chat.note_error(&format!("{name}: that did not work"));
                    }
                })
                .detach();
        }
        let text = text.to_owned();
        self.chat.note(Role::User, Block::Text { text });
        let text = reply;
        self.chat.note(Role::Assistant, Block::Text { text });
        true
    }

    /// Has Fleet plan what the user wrote, if that is a goal in the mode that
    /// is on. False when it is none.
    pub(super) fn plan(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let state = self.state.read(cx);
        let mode = state.remembered.get().fleet_mode;
        if self.hub.is_none() || !is_goal(text, mode) {
            return false;
        }
        let gives_out = mode == FleetMode::Auto;
        state.planner.clone().update(cx, |planner, cx| {
            planner.plan(text, gives_out, window, cx);
        });
        true
    }

    /// What goes to Fleet with a message.
    pub(super) fn with_roster(&self, message: Outgoing, cx: &Context<Self>) -> Outgoing {
        if self.hub.is_none() {
            return message;
        }
        let state = self.state.read(cx);
        let mode = state.remembered.get().fleet_mode;
        let turn = fleet_turn(state.agents_sessions(), mode == FleetMode::Auto);
        Outgoing {
            fleet_turn: Some(turn),
            ..message
        }
    }

    /// Tells every agent what a message to Fleet says to all of them as well.
    pub(super) fn tell_everyone(&self, message: &Outgoing, cx: &Context<Self>) {
        if let Some(hub) = &self.hub {
            tell_everyone(message, Some(hub.scene.read(cx)), self.state.read(cx));
        }
    }

    /// Starts Fleet's own session with its first message, and then tells every
    /// agent if it is for all of them. False while one is being started, or when
    /// it is there and this composer is about to go.
    pub(super) fn start_fleet(
        &mut self,
        message: Outgoing,
        files: Vec<Added>,
        change: SessionChange,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let state = self.state.read(cx);
        if state.is_fleet_starting() || state.fleet_draft().is_none() {
            return false;
        }
        self.change(change, cx);
        let text = message.text.clone();
        self.chat
            .note(Role::User, Block::Text { text: text.clone() });
        let unsent = Unsent { text, files };
        let told = message.clone();
        let scene = self.hub.as_ref().map(|hub| hub.scene.downgrade());
        let (this, window) = (cx.weak_entity(), window.window_handle());
        let state = self.state.clone();
        let done = move |started: Result<(), String>, cx: &mut AsyncApp| {
            let Err(why) = started else {
                return cx.update(|cx| {
                    let scene = scene.and_then(|scene| scene.upgrade());
                    let scene = scene.as_ref().map(|scene| scene.read(cx));
                    tell_everyone(&told, scene, state.read(cx));
                });
            };
            let _ = window.update(cx, |_, window, cx| match this.upgrade() {
                Some(this) => {
                    this.update(cx, |this, cx| this.not_started(unsent, &why, window, cx));
                }
                None => state.update(cx, |state, cx| state.keep_for_fleet(unsent, why, cx)),
            });
        };
        self.state
            .update(cx, |state, cx| state.start_fleet(message, done, cx));
        true
    }

    /// Fleet's session couldn't be started: says why, and has the message in
    /// the field again.
    pub fn not_started(
        &mut self,
        unsent: Unsent,
        why: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = draft::not_started(why);
        self.chat.note(Role::Assistant, Block::Text { text });
        self.put_back(unsent, window, cx);
    }

    // ── What Fleet does with a message, and how its agents run ──

    fn ask_for_access(&self, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| state.read_access(cx));
    }

    fn set_access(&self, access: AgentMode, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| state.set_access(access, cx));
    }

    fn set_fleet_mode(&mut self, mode: FleetMode, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let state = self.state.read(cx);
        state.remembered.update(|kept| kept.fleet_mode = mode);
        cx.notify();
    }

    /// Takes how much of the page's height is for what else stands over and under
    /// it.
    pub fn set_beside(&mut self, beside: f32, cx: &mut Context<Self>) {
        let Some(hub) = self.hub.as_mut().filter(|hub| hub.beside != beside) else {
            return;
        };
        hub.beside = beside;
        if !self.state.read(cx).planner.read(cx).is_idle() {
            cx.notify();
        }
    }

    /// What stands over the composer: the goal that Fleet plans, or that the
    /// next message is one.
    pub(super) fn planned(
        &self,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hub = self.hub.as_ref()?;
        let state = self.state.read(cx);
        if !state.planner.read(cx).is_idle() {
            // Where the composer is at the moment says nothing of the room for it:
            // before anything was said, it goes down as the box gets higher.
            let whole = f32::from(window.viewport_size().height);
            let height = f32::from(hub.place.get().size.height);
            let end = whole - hub.beside - SIDE - height;
            let width = self.width;
            hub.plan.update(cx, |plan, _| plan.set_room(width, end));
            return Some(hub.plan.clone().into_any_element());
        }
        // One for an agent goes to that agent.
        if hub.has_target() || !state.remembered.get().fleet_mode.plans() {
            return None;
        }
        let note = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .mb(px(8.0))
            .py(px(7.0))
            .px(px(11.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_color(palette.low())
            .occlude()
            .child(
                div()
                    .flex_none()
                    .text_color(rgba(BLUE))
                    .child(icon(Icon::Sparkles, 12.0).stroke(2.2)),
            )
            .child(paragraph(PLANS_NEXT).within(px(self.width - 24.0 - 19.0)));
        Some(note.into_any_element())
    }

    /// The row under the field: the button to attach something, what Fleet
    /// does and with what, and the button with the rest.
    pub(super) fn hub_row(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        self.hub.as_ref()?;
        let attach = self.hub_tool(Menu::Attach, palette, window, cx);
        let more = self.hub_tool(Menu::More, palette, window, cx);
        let runs = (!self.has_target()).then(|| {
            let mode = self.mode_chip(palette, window, cx).into_any_element();
            let model = self.model_chip(palette, window, cx).into_any_element();
            [mode, model]
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(2.0))
                .px(px(8.0))
                .pb(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(px(2.0))
                        .child(attach)
                        .children(runs.into_iter().flatten()),
                )
                .child(more),
        )
    }

    fn mode_chip(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = self.state.read(cx).remembered.get().fleet_mode;
        let is_open = matches!(self.open, Some(Open::Menu(Menu::Fleet)));
        let is_full = self
            .hub
            .as_ref()
            .is_some_and(|hub| hub.access == Some(AgentMode::Full));
        let color = match mode {
            FleetMode::Manual => palette.med(),
            mode => colour(mode, palette),
        };
        let button = window.with_id("fleet-mode", |window| {
            let hover = Hover::of("hover", window, cx);
            let wash = match (is_open, hover.is_on(cx)) {
                (true, _) => hsla(palette.theme.color.surface.active),
                (false, true) => palette.srf(),
                (false, false) => palette.srf().opacity(0.0),
            };
            let wash = faded("wash", wash, QUICK, window, cx);
            let turned = if is_open { 180.0 } else { 0.0 };
            let turned = transition("turned", turned, over(FADES, easing::EASE), window, cx);
            let name = format!("Fleet mode: {}", mode.name());
            let button = pressable("fleet-mode", name);
            let button = if is_open {
                button
            } else {
                titled(button, "Fleet mode")
            };
            let shield = is_full.then(|| {
                let title = "Fleet's agents start with full access";
                titled(div().id("full"), title)
                    .flex_none()
                    .text_color(rgba(AMBER))
                    .child(icon(Icon::ShieldAlert, 10.0).stroke(2.2))
            });
            ringed(button, "focus", 5.0, window, cx)
                .flex_none()
                .gap(px(5.0))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(wash)
                .text_size(px(sizes::S12))
                .line_height(px(18.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .on_hover(hover.listen())
                .child(mark(11.0, palette.high()))
                .child(label(mode.name()))
                .children(shield)
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.low())
                        .child(icon(Icon::ChevronDown, 9.0).stroke(2.0).turned(turned)),
                )
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_menu(Menu::Fleet, cx);
                    this.ask_for_access(cx);
                }))
        });
        div()
            .relative()
            .flex_none()
            .children(is_open.then(|| noted(&self.opener)))
            .child(button)
    }

    /// The menu of the modes, while it is open.
    pub(super) fn mode_menu(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !matches!(self.open, Some(Open::Menu(Menu::Fleet))) {
            return None;
        }
        let mode = self.state.read(cx).remembered.get().fleet_mode;
        let head = |says: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .pt(px(4.0))
                .px(px(8.0))
                .pb(px(5.0))
                .text_size(px(sizes::S10))
                .line_height(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.dim())
                .child(label(says.to_uppercase()).spacing(0.03))
        };
        let modes: Vec<_> = FleetMode::ALL
            .into_iter()
            .map(|one| {
                let row = Choice {
                    name: one.name(),
                    about: one.about(),
                    color: colour(one, palette),
                    on: one == mode,
                };
                row.draw(palette, window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_fleet_mode(one, cx)))
            })
            .collect();
        let access = self.hub.as_ref().and_then(|hub| hub.access);
        let ways = [
            (
                AgentMode::Ask,
                "Ask first",
                "each agent asks before it edits or runs a command",
                BLUE,
            ),
            (
                AgentMode::Full,
                "Full access",
                "agents run without asking; Fleet may task full-access agents",
                AMBER,
            ),
        ];
        let ways: Vec<_> = ways
            .into_iter()
            .map(|(way, name, about, color)| {
                let row = Choice {
                    name,
                    about,
                    color: rgba(color).into(),
                    on: access == Some(way),
                };
                row.draw(palette, window, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_access(way, cx)))
            })
            .collect();
        let border = hsla(palette.theme.color.border.subtle);
        let shadow = cast(gpui::black().opacity(0.42), [0.0, -8.0], 28.0, 0.0);
        let first = div()
            .flex()
            .items_center()
            .child(
                div()
                    .pl(px(8.0))
                    .mr(px(-2.0))
                    .pb(px(1.0))
                    .child(mark(10.0, palette.dim())),
            )
            .child(head("Fleet mode"));
        let menu = surface("fleet-mode-menu", palette)
            .left_0()
            .min_w(px(234.0))
            .p(px(3.0))
            .rounded(px(8.0))
            .shadow(vec![shadow])
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // Its own button closes it itself.
                if !this.opener.get().contains(&event.position) {
                    this.close_menu(cx);
                }
            }))
            .child(first)
            .children(modes)
            .child(div().h(px(1.0)).my(px(4.0)).mx(px(6.0)).bg(border))
            .child(head("Agents Fleet starts"))
            .children(ways);
        let coming = Animation::new(COMES).with_easing(curve(easing::EASE_OUT));
        let menu = lettered(menu, palette).with_animation("in", coming, |menu, time| {
            menu.opacity(time).bottom(px(6.0 - 4.0 * (1.0 - time)))
        });
        Some(menu.into_any_element())
    }

    fn model_chip(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_open = self.is_run_panel_open();
        let routed = self.choices.routed.as_ref();
        let routed = routed.map(|routed| routed.turn.agent.clone());
        let tool = self.choices.session().map(|session| session.tool.clone());
        let tool = routed.or(tool);
        let effort = self.choices.effort_word();
        let button = window.with_id("fleet-model", |window| {
            let hover = Hover::of("hover", window, cx);
            let on = is_open || hover.is_on(cx);
            let color = if on { palette.high() } else { palette.low() };
            let color = faded("color", color, FADES, window, cx);
            let wash = palette.fg(if on { 0.07 } else { 0.0 });
            let wash = faded("wash", wash, FADES, window, cx);
            let turned = if is_open { 180.0 } else { 0.0 };
            let turned = transition("turned", turned, over(TURNS, easing::GLIDE), window, cx);
            let name = format!("Model: {}", self.choices.model);
            let button = pressable("fleet-model", name);
            let button = if is_open {
                button
            } else {
                let routed = self.choices.routed.as_ref();
                let says = routed.map_or("Scroll to change the effort", |routed| &routed.title);
                titled(button, says.to_owned())
            };
            // Where there is too little room, its name gives way.
            ringed(button, "focus", 7.0, window, cx)
                .min_w_0()
                .h(px(26.0))
                .gap(px(6.0))
                .pl(px(7.0))
                .pr(px(6.0))
                .rounded(px(7.0))
                .bg(wash)
                .text_size(px(sizes::S12_5))
                .line_height(px(18.75))
                .text_color(color)
                .on_hover(hover.listen())
                .children(tool.map(|tool| {
                    let seen = if on { 1.0 } else { 0.85 };
                    div().flex_none().opacity(seen).child(logo(tool, 13.0))
                }))
                .child(
                    div()
                        .flex()
                        .min_w_0()
                        .gap(px(5.0))
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .child(label(self.choices.model.clone()).spacing(-0.003).cut()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(palette.dim())
                                .child(label(effort).spacing(-0.003)),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .ml(px(-1.0))
                        .opacity(0.6)
                        .text_color(palette.dim())
                        .child(icon(Icon::ChevronDown, 11.0).turned(turned)),
                )
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_run_panel(cx)))
                .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                    cx.stop_propagation();
                    // Of a wheel's notch of three lines, a browser makes 100 px.
                    let by = f32::from(event.delta.pixel_delta(px(100.0 / 3.0)).y);
                    let Some(hub) = &mut this.hub else { return };
                    hub.wheeled += by;
                    if hub.wheeled.abs() >= STEP {
                        let up = hub.wheeled > 0.0;
                        hub.wheeled = 0.0;
                        this.turn_effort(up, cx);
                    }
                }))
        });
        div()
            .relative()
            .flex()
            .min_w_0()
            .children(is_open.then(|| noted(&self.opener)))
            .children(self.hub.as_ref().map(|hub| noted(&hub.chip)))
            .child(button)
    }

    /// The rows that open a new session at a kind of place.
    pub(super) fn sources(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        const KINDS: [(Source, &str); 4] = [
            (Source::Local, "Local folder"),
            (Source::Git, "Clone from Git"),
            (Source::Remote, "Remote SSH"),
            (Source::Container, "Docker container"),
        ];
        self.hub.as_ref()?;
        let rows = KINDS.map(|(source, name)| {
            item(name, None, "", false, palette).on_click(cx.listener(move |this, _, _, cx| {
                this.close_menu(cx);
                this.state
                    .update(cx, |state, cx| state.new_session_from(source, cx));
            }))
        });
        Some(
            div()
                .child(
                    div()
                        .h(px(1.0))
                        .my(px(4.0))
                        .mx(px(6.0))
                        .bg(palette.fg(0.07)),
                )
                .children(rows),
        )
    }

    // ── Whom the user mentions ──

    /// The agents and folders whose names have `typed` in them.
    pub(super) fn mentions(&self, typed: &str, cx: &Context<Self>) -> Option<Vec<Mention>> {
        self.hub.as_ref()?;
        let agents = self.state.read(cx).agents_sessions();
        let found = Mention::all(agents.filter(|one| one.archived_at.is_none()), typed);
        (!found.is_empty()).then_some(found)
    }

    /// The names that are marked in what was typed.
    pub(super) fn known_names(&self, cx: &Context<Self>) -> Vec<String> {
        let mut names = self.mentioned.clone();
        if self.hub.is_some() {
            let agents = self.state.read(cx).agents_sessions();
            names.extend(agents.map(|session| session.title.clone()));
            names.retain(|name| !name.is_empty());
        }
        names
    }

    pub(super) fn mentionable(
        &self,
        picking: &Picking,
        mentions: &[Mention],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let head = |says: &'static str| {
            div()
                .pt(px(5.0))
                .px(px(10.0))
                .pb(px(3.0))
                .text_size(px(sizes::S10_5))
                .line_height(px(15.75))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.dim())
                .child(label(says))
        };
        let is_agent = |one: &Mention| matches!(one, Mention::Agent { .. });
        let agents = mentions.iter().filter(|one| is_agent(one)).count();
        let between = || {
            let border = hsla(palette.theme.color.border.subtle);
            div().h(px(1.0)).my(px(3.0)).opacity(0.6).bg(border)
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        for (nth, one) in mentions.iter().enumerate() {
            if nth == 0 && agents > 0 {
                rows.push(head("Agents").into_any_element());
            }
            if nth == agents {
                if agents > 0 {
                    rows.push(between().into_any_element());
                }
                rows.push(head("Folders").into_any_element());
            }
            let on = nth == picking.on;
            rows.push(self.mention(nth, one, on, palette, cx).into_any_element());
        }
        let list = div()
            .id("mentions")
            .max_h(self.room_above())
            .overflow_y_scroll()
            .track_scroll(&picking.scroll)
            .children(rows);
        let shadow = cast(gpui::black().opacity(0.55), [0.0, 16.0], 40.0, 0.0);
        surface("mention-popup", palette)
            .left_0()
            .bottom(px(6.0))
            .min_w(px(260.0))
            .max_w(px(340.0))
            .rounded(px(9.0))
            .py(px(3.0))
            .shadow(vec![shadow])
            .child(list)
    }

    /// How high a list over the composer can be.
    fn room_above(&self) -> Pixels {
        const KEEPS: f32 = 60.0;
        let place = self.hub.as_ref().map(|hub| hub.place.get());
        let top = place.map_or(px(0.0), |place| place.top());
        (top - px(KEEPS)).max(px(120.0))
    }

    fn mention(
        &self,
        nth: usize,
        one: &Mention,
        on: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (sign, beside, most) = match one {
            Mention::Agent { folder, status, .. } => {
                let sign = mention_sign(status, palette);
                let word = match &**status {
                    "running" | "waiting" | "starting" => status.clone(),
                    _ => "idle".to_owned(),
                };
                let beside = if folder.is_empty() {
                    (word, 11.0)
                } else {
                    (folder.clone(), 10.5)
                };
                (sign, beside, 80.0)
            }
            Mention::Folder { path, .. } => {
                let sign = div()
                    .text_color(palette.ghost())
                    .child(icon(Icon::FolderOpen, 11.0));
                (sign.into_any_element(), (path.clone(), 10.5), 140.0)
            }
        };
        let beside = if on {
            div()
                .flex_none()
                .font_family(crate::assets::system_ui(cx))
                .text_size(px(9.0))
                .text_color(palette.dim().opacity(0.7))
                .child(label("↵"))
        } else {
            let (says, size) = beside;
            div()
                .flex()
                .flex_none()
                .max_w(px(most))
                .text_size(px(size))
                .text_color(palette.ghost())
                .child(label(says).cut())
        };
        pressable(ElementId::from(("mention", nth)), one.name().to_owned())
            .w_full()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(5.0))
            .when(on, |row| row.bg(palette.srf()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(14.0))
                    .child(sign),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(sizes::S12_5))
                    .line_height(px(18.75))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(one.name().to_owned()).cut()),
            )
            .child(beside)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                if *over {
                    this.point_at(nth, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    this.pick(nth, window, cx);
                }),
            )
    }

    /// Whether this is Fleet's own chat before there is a session for it.
    pub(super) fn is_new_fleet(&self) -> bool {
        self.session == FLEET_ID
    }

    /// The box with the field, which lies over the line under it.
    pub(super) fn raised(&self, unit: Div, palette: Palette) -> Div {
        let light = BoxShadow {
            inset: true,
            ..cast(palette.fg(0.07), [0.0, 1.0], 0.0, 0.0)
        };
        let black = |alpha| gpui::black().opacity(alpha);
        unit.rounded_t(px(11.0))
            .bg(hsla(palette.theme.color.surface.sidebar))
            .shadow(vec![
                light,
                cast(black(0.6), [0.0, 18.0], 50.0, -12.0),
                cast(black(0.25), [0.0, 2.0], 6.0, 0.0),
            ])
    }
}

/// A row of the mode's menu.
struct Choice {
    name: &'static str,
    about: &'static str,
    color: Hsla,
    on: bool,
}

impl Choice {
    fn draw(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Composer>,
    ) -> Stateful<Div> {
        let Self {
            name,
            about,
            color,
            on,
        } = *self;
        let dot = div().flex_none().size(px(7.0)).rounded_full().bg(color);
        let dot = dot.when(on, |dot| {
            dot.shadow(vec![cast(color, [0.0, 0.0], 6.0, 0.0)])
        });
        let (tint, weight) = if on {
            (palette.high(), FontWeight::SEMIBOLD)
        } else {
            (palette.med(), FontWeight::MEDIUM)
        };
        window.with_id(SharedString::from(name), |window| {
            soft_ring(pressable(name, name), 5.0, palette, window, cx)
                .w_full()
                .gap(px(9.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .map(|row| {
                    if on {
                        row.bg(palette.fg(0.06))
                    } else {
                        row.hover(|row| row.bg(palette.fg(0.04)))
                    }
                })
                .child(dot)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(sizes::S12_5))
                                .line_height(px(18.75))
                                .font_weight(weight)
                                .text_color(tint)
                                .child(label(name)),
                        )
                        .child(
                            div()
                                .text_size(px(sizes::S10_5))
                                .line_height(px(12.6))
                                .text_color(palette.dim())
                                .child(label(about)),
                        ),
                )
                .children(on.then(|| {
                    div()
                        .flex_none()
                        .text_color(palette.low())
                        .child(icon(Icon::Check, 11.0).stroke(2.2))
                }))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        })
    }
}

/// Tells every agent what a `message` to Fleet says to all of them as well.
fn tell_everyone(message: &Outgoing, scene: Option<&Scene>, state: &AppState) {
    let Some(text) = to_everyone(&message.text).filter(|text| !text.is_empty()) else {
        return;
    };
    let agents = state.agents_sessions();
    for session in agents.filter(|one| one.archived_at.is_none() && is_in_roster(one)) {
        let told = Outgoing {
            text: text.to_owned(),
            images: message.images.clone(),
            quiet: true,
            ..Outgoing::default()
        };
        // One that wasn't given a task yet isn't on the map.
        if !scene.is_some_and(|scene| scene.send(&session.id, told.clone())) {
            state.chats().open(&session.id).send(told);
        }
    }
}
