//! The command palette (`command-palette.tsx`): goes to a session or a page,
//! and gives an agent a task from anywhere.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_host::ui_state::{FleetView, ThemeMode};
use fleetify_tokens::motion::easing;
use fleetify_viewmodel::chat::Outgoing;
use fleetify_viewmodel::fleet::turn::FleetMode;
use fleetify_viewmodel::navigation::Page;
use fleetify_viewmodel::palette::{commands, matching, Command, Does, Standing};
use gpui::{
    canvas, deferred, div, prelude::*, px, relative, svg, Animation, AnimationExt as _, AnyElement,
    App, Context, DismissEvent, Div, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    Role, SharedString, Stateful, Window,
};
use gpui_base::input::{Enter, Escape, InputEvent, InputState, MoveDown, MoveUp};

use crate::assets::Icon;
use crate::fleet::{colored, key_chip, AMBER, RED};
use crate::settings::parts::line;
use crate::settings::Tab;
use crate::shell::{Cancel, OpenPalette};
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::pressable;
use crate::ui::field::{field, show};
use crate::ui::icon::icon;
use crate::ui::mark::spinner;
use crate::ui::scroll::SmoothScroll;
use crate::ui::text::{label, lettered};

const WIDTH: f32 = 640.0;
const HIGHEST: f32 = 560.0;
/// The most it takes of the window's height, and what is over it.
const SHARE: f32 = 0.72;
const ABOVE: f32 = 0.14;
const RADIUS: f32 = 14.0;
const TOP: f32 = 52.0;
const TASK: f32 = 44.0;
const FOOT: f32 = 32.0;
const ROW: f32 = 34.0;
const HEADING: f32 = 31.5;
/// What is between two sections, and around the list.
const APART: f32 = 4.0;
const AROUND: f32 = 6.0;
const NOTHING: f32 = 75.5;
const FADES: Duration = Duration::from_millis(140);
const COMES: Duration = Duration::from_millis(160);
const WAITS: Duration = Duration::from_millis(2200);

/// The agent that is given a task.
struct Task {
    id: String,
    name: SharedString,
    field: Entity<InputState>,
}

/// Opens it over the window.
pub fn open(state: &Entity<AppState>, window: &mut Window, cx: &mut App) {
    let palette = cx.new(|cx| CommandPalette::new(state.clone(), window, cx));
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |over, cx| over.open_dialog(&palette, window, cx));
}

pub struct CommandPalette {
    state: Entity<AppState>,
    field: Entity<InputState>,
    task: Option<Task>,
    /// The row that Enter runs, and what it does: the list changes as the
    /// agents go on.
    at: usize,
    lit: Option<Does>,
    list: SmoothScroll,
    /// The row is to be brought in sight.
    reveals: Rc<Cell<bool>>,
}

impl EventEmitter<DismissEvent> for CommandPalette {}

impl Focusable for CommandPalette {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl CommandPalette {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let field = field("Find a session or run a command…", window, cx);
        cx.subscribe(&field, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                (this.at, this.lit) = (0, None);
                this.reveals.set(true);
                cx.notify();
            }
        })
        .detach();
        Self {
            state,
            field,
            task: None,
            at: 0,
            lit: None,
            list: SmoothScroll::default(),
            reveals: Rc::default(),
        }
    }

    /// The rows for what is typed.
    fn rows(&self, cx: &App) -> Vec<Command> {
        let state = self.state.read(cx);
        let kept = state.remembered.get();
        let standing = Standing {
            agents: state.agents().collect(),
            is_map: kept.fleet_view == FleetView::Map,
            is_auto: kept.fleet_mode == FleetMode::Auto,
            theme: match kept.theme {
                ThemeMode::System => "System",
                ThemeMode::Light => "Light",
                ThemeMode::Dark => "Dark",
            },
        };
        matching(&self.field.read(cx).value(), commands(&standing))
    }

    /// Where the row is now that Enter runs. None once it is gone: what took
    /// its place wasn't picked.
    fn place(&self, rows: &[Command]) -> Option<usize> {
        let Some(lit) = &self.lit else {
            return (!rows.is_empty()).then_some(0);
        };
        rows.iter().position(|row| key(&row.does) == key(lit))
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let last = rows.len().saturating_sub(1);
        self.at = match (self.place(&rows), down) {
            (Some(at), true) => (at + 1).min(last),
            (Some(at), false) => at.saturating_sub(1),
            // The row that took its place is the next one.
            (None, true) => self.at.min(last),
            (None, false) => self.at.saturating_sub(1).min(last),
        };
        self.lit = rows.into_iter().nth(self.at).map(|row| row.does);
        self.reveals.set(true);
        cx.notify();
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.task.is_some() {
            return self.send(cx);
        }
        let mut rows = self.rows(cx);
        if let Some(at) = self.place(&rows) {
            self.run(rows.swap_remove(at), window, cx);
        }
    }

    fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        if let Does::Task(id) = command.does {
            return self.ask_for_task(id, window, cx);
        }
        cx.emit(DismissEvent);
        self.state.update(cx, |state, cx| match command.does {
            Does::Task(_) => {}
            Does::Open(id) => {
                state.uncover_all(cx);
                state.open_session(&id, cx);
            }
            Does::Stop(id) => state.stop(&id),
            Does::StopAll(ids) => ids.iter().for_each(|id| state.stop(id)),
            Does::Go(page) => state.lead_to(page, cx),
            Does::Library => {
                state.uncover_all(cx);
                state.open_library(cx);
            }
            Does::Settings => state.open_settings(Tab::General, cx),
            Does::New => {
                state.uncover_all(cx);
                state.new_session(cx);
            }
            Does::Fleet { as_map } => {
                state.uncover_all(cx);
                let view = if as_map {
                    FleetView::Map
                } else {
                    FleetView::Chat
                };
                state.show_fleet(view, cx);
            }
            Does::Sidebar => {
                state.uncover_all(cx);
                state.toggle_sidebar(cx);
            }
            Does::Theme => {
                let next = match state.remembered.get().theme {
                    ThemeMode::System => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::System,
                };
                state.set_theme(next, window, cx);
            }
            Does::Auto(is_on) => {
                let mode = if is_on {
                    FleetMode::Auto
                } else {
                    FleetMode::Manual
                };
                state.remembered.update(|kept| kept.fleet_mode = mode);
                cx.notify();
            }
        });
    }

    fn ask_for_task(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let session = self.state.read(cx).session(&id);
        let Some(session) = session else { return };
        let name = SharedString::from(match &*session.title {
            "" => "Session",
            title => title,
        });
        let field = field(format!("A task for {name}…"), window, cx);
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        field.update(cx, |field, cx| field.focus(window, cx));
        self.task = Some(Task { id, name, field });
        cx.notify();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let Some(task) = &self.task else { return };
        let text = task.field.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let chat = self.state.read(cx).chats().open(&task.id);
        chat.send(Outgoing {
            text,
            ..Outgoing::default()
        });
        cx.emit(DismissEvent);
    }

    /// Lets go of the task, or closes.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.task.take().is_some() {
            self.field.update(cx, |field, cx| field.focus(window, cx));
            cx.notify();
        } else {
            cx.emit(DismissEvent);
        }
    }

    // ── How it is drawn ──

    fn top(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TOP))
            .px(px(14.0))
            .gap(px(10.0))
            .border_b_1()
            .border_color(line(palette))
            .text_color(palette.dim())
            .child(icon(Icon::Search, 15.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(15.0))
                    .text_color(palette.high())
                    .child(show(&self.field, palette, cx)),
            )
            .child(chip("esc", palette, cx))
    }

    /// The field for a task, under the search.
    fn task(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let task = self.task.as_ref()?;
        let can_send = !task.field.read(cx).value().trim().is_empty();
        let (fill, text) = if can_send {
            (palette.high(), hsla(palette.theme.color.surface.sidebar))
        } else {
            (palette.fg(0.08), palette.ghost())
        };
        let send = pressable("send", "Send")
            .flex_none()
            .h(px(26.0))
            .px(px(10.0))
            .gap(px(6.0))
            .rounded(px(7.0))
            .bg(fill)
            .text_color(text)
            .when(!can_send, |button| button.cursor_default())
            .on_click(cx.listener(|this, _, _, cx| this.send(cx)))
            .child(label("Send"))
            .child(
                key_chip("↵", palette, cx)
                    .border_color(text)
                    .text_color(text)
                    .opacity(0.7),
            );
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(TASK))
            .px(px(14.0))
            .gap(px(9.0))
            .border_b_1()
            .border_color(line(palette))
            .bg(palette.fg(0.03))
            .text_color(palette.dim())
            .child(icon(Icon::Send, 13.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .max_w(px(WIDTH / 2.0))
                    .pr(px(9.0))
                    .border_r_1()
                    .border_color(line(palette))
                    .text_size(px(12.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(palette.high())
                    .child(label(task.name.clone()).cut()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.5))
                    .text_color(palette.high())
                    .child(show(&task.field, palette, cx)),
            )
            .child(send);
        Some(row)
    }

    fn row(
        &self,
        nth: usize,
        command: Command,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = key(&command.does);
        let is_lit = self.lit.as_ref().is_some_and(|lit| key(lit) == id);
        let is_on = self.task.is_none() && is_lit;
        let red = colored(RED);
        let theme = self.state.read(cx).remembered.get().theme;
        let sign = match &command.status {
            Some(status) => ring(status, palette),
            None => icon(sign(&command.does, theme), 14.0)
                .stroke(1.75)
                .into_any_element(),
        };
        let end = match (&command.does, keys(&command.does)) {
            (Does::Task(_), _) => Some(icon(Icon::ChevronRight, 13.0).into_any_element()),
            (Does::Open(_), _) if is_on => Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(chip("↵", palette, cx))
                    .child(label("open"))
                    .into_any_element(),
            ),
            (_, Some(keys)) => Some(chip(keys, palette, cx).into_any_element()),
            _ => None,
        };
        let end = end.map(|end| {
            div()
                .flex_none()
                .text_size(px(11.0))
                .text_color(palette.ghost())
                .child(end)
        });
        let title = SharedString::from(&command.title);
        let about = SharedString::from(&command.about);
        let is_danger = command.is_danger;
        let does = command.does.clone();
        div()
            // Not its number: the list may change while the button is down.
            .id(id)
            .role(Role::ListBoxOption)
            .aria_label(title.clone())
            .aria_selected(is_on)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(ROW))
            .px(px(10.0))
            .gap(px(10.0))
            .rounded(px(8.0))
            .cursor_pointer()
            .text_color(if is_on { palette.high() } else { palette.med() })
            .when(is_on, |row| {
                row.bg(palette.fg(0.075)).child(self.revealing(cx))
            })
            .when(!is_on && self.task.is_none(), |row| {
                row.on_mouse_move(cx.listener(move |this, _, _, cx| {
                    (this.at, this.lit) = (nth, Some(does.clone()));
                    cx.notify();
                }))
            })
            // The keyboard stays in the field.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run(command.clone(), window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(14.0))
                    .text_color(if is_danger { red } else { palette.ghost() })
                    .child(sign),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .max_w(relative(0.6))
                    .child(label(title).cut()),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(11.5))
                    .text_color(palette.ghost())
                    .child(label(about).cut()),
            )
            .children(end)
    }

    /// Brings the row in sight, once where it is is known.
    fn revealing(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (reveals, list, view) = (self.reveals.clone(), self.list.clone(), cx.entity());
        canvas(
            move |bounds, window, cx| {
                if reveals.take() && list.reveal(bounds) {
                    window.defer(cx, move |_, cx| view.update(cx, |_, cx| cx.notify()));
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// The list, in at most this much `room`.
    fn list(
        &self,
        rows: Vec<Command>,
        room: f32,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut parts: Vec<AnyElement> = Vec::with_capacity(rows.len() + 7);
        let mut height = 0.0_f32;
        let mut section = "";
        if rows.is_empty() {
            height = NOTHING;
            let typed = self.field.read(cx).value();
            parts.push(nothing(&typed, palette).into_any_element());
        }
        for (nth, row) in rows.into_iter().enumerate() {
            if row.section != section {
                let apart = if section.is_empty() { 0.0 } else { APART };
                section = row.section;
                // Rows after a half pixel start on the next whole one.
                let starts = height.round();
                height += apart + HEADING;
                let high = height.round() - starts;
                parts.push(heading(section, apart, high, palette).into_any_element());
            }
            height += ROW;
            parts.push(self.row(nth, row, palette, cx).into_any_element());
        }
        let area = self.list.area("list", window, cx).role(Role::ListBox);
        let area = area.p(px(AROUND)).children(parts);
        self.list
            .with_thumb("palette list", area, palette)
            .flex_none()
            .h(px((height + 2.0 * AROUND).min(room)))
    }

    fn foot(&self, count: usize, palette: Palette, cx: &mut Context<Self>) -> Div {
        let hint = |keys: &[&'static str], says: &'static str| {
            let keys = keys.iter().map(|key| chip(key, palette, cx));
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .children(keys)
                .child(label(says))
        };
        let (runs, closes) = if self.task.is_some() {
            ("send", "back")
        } else {
            ("run", "close")
        };
        let says = match &self.task {
            Some(task) => format!("Sending to {}", task.name),
            None if self.field.read(cx).value().trim().is_empty() => {
                "Type to send a task to an agent or stop one".to_owned()
            }
            None => format!("{count} result{}", if count == 1 { "" } else { "s" }),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(FOOT))
            .px(px(14.0))
            .gap(px(14.0))
            .border_t_1()
            .border_color(line(palette))
            .text_size(px(11.0))
            .text_color(palette.ghost())
            .child(hint(&["↑", "↓"], "move"))
            .child(hint(&["↵"], runs))
            .child(hint(&["esc"], closes))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .justify_end()
                    .child(label(says).cut()),
            )
    }
}

/// What a row is known by while the list changes.
fn key(does: &Does) -> SharedString {
    match does {
        // Which ones run changes.
        Does::StopAll(_) => "stop all".into(),
        does => format!("{does:?}").into(),
    }
}

/// A key, on a ground of its own.
fn chip(key: &str, palette: Palette, cx: &App) -> Div {
    key_chip(key, palette, cx).bg(palette.srf())
}

/// The keys that do the same.
fn keys(does: &Does) -> Option<&'static str> {
    match does {
        Does::Settings => Some("⌘,"),
        Does::New => Some("⌘T"),
        Does::Sidebar => Some("⌘Shift+S"),
        _ => None,
    }
}

fn sign(does: &Does, theme: ThemeMode) -> Icon {
    match does {
        Does::Open(_) | Does::Stop(_) => Icon::Square,
        Does::Task(_) => Icon::Send,
        Does::Go(Page::Fleet) => Icon::LayoutGrid,
        Does::Go(Page::Routines) => Icon::Repeat,
        Does::Go(Page::Plugins) => Icon::Plug,
        Does::Library => Icon::Library,
        Does::Settings => Icon::Settings,
        Does::New => Icon::Plus,
        Does::Fleet { as_map: true } => Icon::Network,
        Does::Fleet { as_map: false } => Icon::MessageSquare,
        Does::Sidebar => Icon::PanelLeft,
        Does::Theme => match theme {
            ThemeMode::System => Icon::Monitor,
            ThemeMode::Light => Icon::Sun,
            ThemeMode::Dark => Icon::Moon,
        },
        Does::Auto(_) => Icon::Zap,
        Does::StopAll(_) => Icon::CircleStop,
    }
}

/// How a session stands (`AgentStatusIcon`).
fn ring(status: &str, palette: Palette) -> AnyElement {
    const ACROSS: f32 = 10.0;
    let drawn = |ring: f32, sign: &str, color| {
        let data = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="6.65" stroke="#000" stroke-width="1.7" stroke-opacity="{ring}"/>{sign}</svg>"##
        );
        svg()
            .data(data.as_bytes())
            .flex_none()
            .size(px(ACROSS))
            .text_color(color)
    };
    match status {
        "running" => spinner(ACROSS, 1.7, palette.med()).into_any_element(),
        "starting" => div()
            .opacity(0.5)
            .child(spinner(ACROSS, 1.7, palette.med()))
            .into_any_element(),
        "error" => {
            const CROSS: &str = r##"<path d="M5.75 5.75l4.5 4.5M10.25 5.75l-4.5 4.5" stroke="#000" stroke-width="1.7" stroke-linecap="round"/>"##;
            drawn(1.0, CROSS, colored(RED)).into_any_element()
        }
        "waiting" => {
            const DOT: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><circle cx="8" cy="8" r="2.7" fill="#000"/></svg>"##;
            let amber = colored(AMBER);
            let waits = Animation::new(WAITS).repeat().with_max_fps(20.0);
            let dot = svg().data(DOT).absolute().inset_0().size(px(ACROSS));
            let dot = dot
                .text_color(amber)
                .with_animation("waits", waits, |dot, time| {
                    let gone = (1.0 - (time * std::f32::consts::TAU).cos()) / 2.0;
                    dot.opacity(1.0 - 0.6 * gone)
                });
            div()
                .relative()
                .child(drawn(1.0, "", amber))
                .child(dot)
                .into_any_element()
        }
        _ => drawn(0.42, "", palette.dim()).into_any_element(),
    }
}

fn heading(section: &'static str, apart: f32, height: f32, palette: Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(height))
        .pt(px(8.0 + apart))
        .pb(px(4.0))
        .px(px(10.0))
        .text_color(palette.ghost())
        .child(label(section.to_uppercase()).spacing(0.04))
}

fn nothing(typed: &str, palette: Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(NOTHING))
        .px(px(12.0))
        .text_size(px(12.5))
        .text_color(palette.dim())
        .child(label(format!("Nothing matches “{typed}”")).cut())
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let color = &palette.theme.color;
        let whole = window.viewport_size();
        let (wide, high) = (f32::from(whole.width), f32::from(whole.height));
        let rows = self.rows(cx);
        if let Some(at) = self.place(&rows) {
            self.at = at;
            self.lit = Some(rows[at].does.clone());
        }
        let count = rows.len();
        let task = self.task(palette, cx);
        let others = 2.0 + TOP + FOOT + if task.is_some() { TASK } else { 0.0 };
        let room = (high * SHARE).min(HIGHEST) - others;
        let shadow = if palette.dark {
            cast(gpui::black().opacity(0.75), [0.0, 30.0], 80.0, -24.0)
        } else {
            cast(gpui::black().opacity(0.28), [0.0, 24.0], 64.0, -20.0)
        };
        let panel = div()
            .id("palette")
            .role(Role::Dialog)
            .aria_label("Command palette")
            .occlude()
            .relative()
            .flex()
            .flex_col()
            .w(px((wide - 32.0).min(WIDTH)))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(hsla(color.border.strong))
            .bg(hsla(color.surface.sidebar).opacity(0.88))
            .shadow(vec![shadow])
            .child(self.top(palette, cx))
            .children(task)
            .child(self.list(rows, room, palette, window, cx))
            .child(self.foot(count, palette, cx))
            .with_animation(
                "comes",
                Animation::new(COMES).with_easing(curve(easing::ARRIVE)),
                |panel, time| panel.opacity(time).top(px(-6.0 * (1.0 - time))),
            );
        let scrim = div()
            .id("palette-scrim")
            .occlude()
            .absolute()
            .top_0()
            .left_0()
            .w(whole.width)
            .h(whole.height)
            .flex()
            .justify_center()
            .items_start()
            .pt(px(high * ABOVE))
            .bg(hsla(color.surface.page).opacity(0.4))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                cx.stop_propagation();
                this.enter(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                cx.stop_propagation();
                if this.task.is_none() {
                    this.step(false, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                cx.stop_propagation();
                if this.task.is_none() {
                    this.step(true, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.leave(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Cancel, window, cx| this.leave(window, cx)))
            .on_action(cx.listener(|_, _: &OpenPalette, _, cx| cx.emit(DismissEvent)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
            )
            .child(
                div()
                    .id("around")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(panel),
            )
            .with_animation(
                "fades",
                Animation::new(FADES).with_easing(curve(easing::EASE)),
                |scrim, time| scrim.opacity(time),
            );
        let whole = lettered(div(), palette).child(scrim);
        let overlays = self.state.read(cx).overlays.read(cx);
        let is_top = overlays.focus() == Some(&self.focus_handle(cx));
        if is_top {
            // The menus of a composer are drawn over what isn't deferred.
            deferred(whole).with_priority(PRIORITY).into_any_element()
        } else {
            // Nor is a dialog that opened over it, which would lie under it.
            whole.into_any_element()
        }
    }
}

const PRIORITY: usize = 10;
