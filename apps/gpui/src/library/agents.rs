//! The agents that something is for (`ProviderMultiSelect` in
//! `library/create-item-dialog.tsx`): those that are picked, and a list to pick
//! them from.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::library::agent_title;
use gpui::{
    canvas, div, prelude::*, px, App, Bounds, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, MouseDownEvent, Pixels, Role, ScrollHandle, SharedString,
    Toggled, Window,
};
use gpui_base::motion::transition;

use super::kit::sunken;
use crate::assets::Icon;
use crate::settings::parts::line;
use crate::settings::tools::press;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{is_ringed, own_ring, pressable};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::menu::go_round;
use crate::ui::motion::over;
use crate::ui::text::label;

const RADIUS: f32 = 7.0;
/// `transition: transform 0.15s`
const TURNS: Duration = Duration::from_millis(150);

pub struct AgentSelect {
    state: Entity<AppState>,
    offered: &'static [&'static str],
    /// In the order they were picked.
    picked: Vec<String>,
    /// Whether it is for one agent only.
    is_single: bool,
    at: Rc<Cell<Bounds<Pixels>>>,
    list: Option<Entity<List>>,
}

impl AgentSelect {
    pub fn new(
        state: Entity<AppState>,
        offered: &'static [&'static str],
        picked: Vec<String>,
    ) -> Self {
        Self {
            state,
            offered,
            picked,
            is_single: false,
            at: Rc::default(),
            list: None,
        }
    }

    /// Lets one agent be picked at the most.
    pub fn single(mut self) -> Self {
        self.is_single = true;
        self
    }

    pub fn picked(&self) -> &[String] {
        &self.picked
    }

    fn is_picked(&self, agent: &str) -> bool {
        self.picked.iter().any(|picked| picked == agent)
    }

    /// Picks an agent, or no longer.
    fn toggle(&mut self, agent: &str, cx: &mut Context<Self>) {
        if self.is_single {
            self.picked = vec![agent.to_owned()];
        } else if self.is_picked(agent) {
            self.picked.retain(|picked| picked != agent);
        } else {
            self.picked.push(agent.to_owned());
        }
        cx.notify();
    }

    fn turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = &self.list {
            list.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let of = cx.entity();
        let list = cx.new(|cx| List {
            of,
            rows: self
                .offered
                .iter()
                .map(|agent| (*agent, cx.focus_handle().tab_stop(true)))
                .collect(),
            at: self.at.clone(),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            last: None,
        });
        cx.subscribe(&list, |this, _, _: &DismissEvent, cx| {
            this.list = None;
            cx.notify();
        })
        .detach();
        self.list = Some(list.clone());
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&list, window, cx));
        cx.notify();
    }
}

fn chip(agent: &str, palette: Palette) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.0))
        .py(px(2.0))
        .px(px(7.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
        .text_size(px(12.0))
        .child(logo(agent.to_owned(), 13.0))
        .child(label(agent_title(agent)))
}

impl Render for AgentSelect {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let is_open = self.list.is_some();
        // The list is over the window, and goes where this goes.
        let (at, list) = (self.at.clone(), self.list.clone());
        let places = canvas(
            move |bounds, window, cx| {
                if at.replace(bounds) != bounds {
                    if let Some(list) = list {
                        window.defer(cx, move |_, cx| list.update(cx, |_, cx| cx.notify()));
                    }
                }
            },
            |_, (), _, _| (),
        );
        let hint = if self.is_single {
            "Select a provider…"
        } else {
            "Select providers…"
        };
        let hint = self
            .picked
            .is_empty()
            .then(|| div().flex().text_color(palette.dim()).child(label(hint)));
        let chips = self.picked.iter().map(|agent| chip(agent, palette));
        let turned = transition(
            "turned",
            if is_open { 180.0 } else { 0.0 },
            over(TURNS, easing::EASE),
            window,
            cx,
        );
        press("Providers", [RADIUS, 1.0], true, window, cx)
            .role(Role::ComboBox)
            .aria_expanded(is_open)
            .w_full()
            .min_h(px(36.0))
            .gap(px(8.0))
            .py(px(7.0))
            .px(px(10.0))
            .border_1()
            .border_color(line(palette))
            .bg(sunken(palette))
            .text_size(px(13.0))
            .text_color(palette.high())
            .child(places.absolute().inset(px(-1.0)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(5.0))
                    .children(hint)
                    .children(chips),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(icon(Icon::ChevronDown, 15.0).turned(turned)),
            )
            .on_click(cx.listener(|this, _, window, cx| this.turn(window, cx)))
    }
}

/// The agents to pick from.
struct List {
    of: Entity<AgentSelect>,
    rows: Vec<(&'static str, FocusHandle)>,
    at: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The row that had the keyboard the last time.
    last: Option<usize>,
}

impl EventEmitter<DismissEvent> for List {}

impl Focusable for List {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl List {
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<_> = self.rows.iter().map(|(_, focus)| focus.clone()).collect();
        if go_round(&rows, event, window, cx) {
            cx.notify();
        }
    }

    /// Keeps the row in sight that the keyboard goes to.
    fn follow(&mut self, window: &Window) {
        let mut rows = self.rows.iter();
        let at = rows.position(|(_, focus)| focus.is_focused(window));
        if let Some(at) = at.filter(|_| at != self.last && window.last_input_was_keyboard()) {
            self.scroll.scroll_to_item(at);
        }
        self.last = at;
    }

    fn row(
        &self,
        (agent, focus): &(&'static str, FocusHandle),
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const RADIUS: f32 = 6.0;
        let agent = *agent;
        let is_on = self.of.read(cx).is_picked(agent);
        let ring = own_ring(is_ringed(focus, window, cx), RADIUS, 0.0);
        let name = SharedString::from(agent_title(agent));
        let tick = is_on.then(|| icon(Icon::Check, 14.0).stroke(2.5));
        pressable(agent, name.clone())
            .role(Role::ListBoxOption)
            .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
            .track_focus(focus)
            .relative()
            .flex_none()
            .w_full()
            .gap(px(9.0))
            .py(px(7.0))
            .px(px(9.0))
            .rounded(px(RADIUS))
            .text_size(px(13.0))
            .map(|row| {
                if is_on {
                    row.bg(palette.srf()).text_color(palette.high())
                } else {
                    row.text_color(palette.med())
                        .hover(|row| row.bg(palette.srf()))
                }
            })
            .child(logo(agent, 15.0))
            .child(div().flex().flex_1().child(label(name)))
            .children(tick)
            .children(ring)
            .on_click(cx.listener(move |this, _, _, cx| {
                let is_done = this.of.update(cx, |of, cx| {
                    of.toggle(agent, cx);
                    of.is_single
                });
                if is_done {
                    cx.emit(DismissEvent);
                }
                cx.notify();
            }))
    }
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// How far it is from its field, and stays from the window's edge.
        const APART: Pixels = px(6.0);
        const EDGE: Pixels = px(8.0);
        const MOST: Pixels = px(240.0);
        self.follow(window);
        let palette = palette(window, cx);
        let field = self.at.get();
        let whole = window.viewport_size().height;
        let under = whole - field.bottom() - APART - EDGE;
        let above = field.top() - APART - EDGE;
        let is_low = under < MOST && above > under;
        let room = if is_low { above } else { under };
        let rows = self.rows.iter();
        let rows: Vec<_> = rows.map(|row| self.row(row, palette, window, cx)).collect();
        let shadow = cast(gpui::black().opacity(0.3), [0.0, 10.0], 30.0, 0.0);
        let button = self.at.clone();
        div()
            .id("agents")
            .role(Role::ListBox)
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .left(field.left())
            .w(field.size.width)
            .map(|list| {
                if is_low {
                    list.bottom(whole - field.top() + APART)
                } else {
                    list.top(field.bottom() + APART)
                }
            })
            .max_h(MOST.min(room))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![shadow])
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its field closes it itself.
                if !button.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(rows)
    }
}
