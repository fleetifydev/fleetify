//! The menu of what an agent may do without asking (`PermissionPicker`).

use std::cell::Cell;
use std::rc::Rc;

use fleetify_viewmodel::agents::modes::{self, is_allowed, is_loud, Mode};
use gpui::{
    div, prelude::*, px, relative, App, Bounds, Context, DismissEvent, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Role,
    SharedString, Stateful, WeakEntity, Window,
};

use super::RoutineForm;
use crate::assets::{mono, Icon};
use crate::settings::parts::line;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{is_ringed, own_ring, pressable};
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::menu::go_round;
use crate::ui::motion::Hover;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

/// Of the modes that never ask.
pub(super) const LOUD: u32 = 0xea_b3_08;

pub(super) struct ModeMenu {
    state: Entity<AppState>,
    form: WeakEntity<RoutineForm>,
    all: Vec<Mode>,
    /// The one that is picked.
    now: String,
    /// Where its button is.
    at: Rc<Cell<Bounds<Pixels>>>,
    /// Has the keyboard at first.
    focus: FocusHandle,
    rows: Vec<FocusHandle>,
}

impl EventEmitter<DismissEvent> for ModeMenu {}

impl Focusable for ModeMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModeMenu {
    fn is_locked(&self, mode: &Mode, cx: &App) -> bool {
        let bypass = self.state.read(cx).lineup().bypass_allowed;
        !is_allowed(&mode.id, bypass) && mode.id != self.now
    }

    fn pick(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = self.all.get(nth) else {
            return;
        };
        let (id, is_locked) = (mode.id.clone(), self.is_locked(mode, cx));
        cx.emit(DismissEvent);
        if is_locked {
            // After the menu gave the keyboard back.
            let state = self.state.clone();
            window.defer(cx, move |_, cx| {
                state.update(cx, |state, cx| state.point_at_bypass(cx));
            });
            return;
        }
        let _ = self.form.update(cx, |form, cx| {
            form.routine.permission_mode = id;
            cx.notify();
        });
    }

    fn row(
        &self,
        nth: usize,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const RADIUS: f32 = 5.0;
        const SIZE: f32 = 12.5;
        let (mode, focus) = (&self.all[nth], &self.rows[nth]);
        let is_on = mode.id == self.now;
        let is_locked = self.is_locked(mode, cx);
        let name = SharedString::from(&mode.label);
        let hover = Hover::of(("hover", nth), window, cx);
        let (weight, color) = match is_on {
            true if is_loud(&mode.id) => (FontWeight::SEMIBOLD, gpui::rgb(LOUD).into()),
            true => (FontWeight::SEMIBOLD, palette.high()),
            false => (FontWeight::MEDIUM, palette.high()),
        };
        let words = div()
            .flex()
            .min_w_0()
            .text_size(px(SIZE))
            .font_weight(weight)
            .text_color(color)
            .child(label(name.clone()).cut());
        let number = div()
            .flex()
            .font_family(mono(cx))
            .text_size(px(10.5))
            .child(label((nth + 1).to_string()));
        let end = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.0))
            .text_color(palette.dim())
            .children(is_on.then(|| icon(Icon::Check, 10.0)))
            .child(number);
        let title = is_locked
            .then(|| format!("{name}: turned off. Allow it in Settings → General → Permissions."));
        let row = pressable(("mode", nth), name)
            .role(Role::MenuItemRadio)
            .aria_selected(is_on)
            .track_focus(focus)
            .relative()
            .w_full()
            .justify_between()
            .gap(px(10.0))
            .py(px(5.0))
            .px(px(10.0))
            .rounded(px(RADIUS))
            .when(is_on || hover.is_on(cx), |row| row.bg(palette.srf()))
            .on_hover(hover.listen())
            .child(
                high(1.5 * SIZE, words, palette)
                    .min_w_0()
                    .when(is_locked, |words| words.opacity(0.45)),
            )
            .child(end)
            .children(own_ring(is_ringed(focus, window, cx), RADIUS, 0.0))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, window, cx| this.pick(nth, window, cx)));
        match title {
            Some(title) => titled(row, title),
            None => row,
        }
    }
}

impl Render for ModeMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// How much room it takes at most, and how far it is from its button.
        const NEEDS: Pixels = px(220.0);
        const APART: Pixels = px(6.0);
        let palette = palette(window, cx);
        let (at, whole) = (self.at.get(), window.viewport_size());
        let is_over = at.top() >= NEEDS || at.top() >= whole.height - at.bottom();
        let head = div()
            .flex()
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.dim())
            .child(label("Mode"));
        let head = high(15.75, head, palette)
            .pt(px(5.0))
            .pb(px(4.0))
            .px(px(9.0));
        let rows = 0..self.all.len();
        let rows = rows.map(|nth| self.row(nth, palette, window, cx));
        let rows: Vec<_> = rows.collect();
        let button = self.at.clone();
        let down = if is_over { -8.0 } else { 8.0 };
        let menu = div()
            .id("modes")
            .role(Role::Menu)
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .right(relative(1.0 - at.right() / whole.width))
            .min_w(px(240.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![cast(
                gpui::black().opacity(0.42),
                [0.0, down],
                28.0,
                0.0,
            )])
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if go_round(&this.rows, event, window, cx) {
                    return cx.notify();
                }
                let pressed = &event.keystroke;
                let nth = pressed.key.parse::<usize>().ok();
                let nth = nth.filter(|_| !pressed.modifiers.modified());
                if let Some(nth) = nth.and_then(|nth| nth.checked_sub(1)) {
                    cx.stop_propagation();
                    this.pick(nth, window, cx);
                }
            }))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !button.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .child(head)
            .children(rows);
        if is_over {
            menu.bottom(whole.height - at.top() + APART)
        } else {
            menu.top(at.bottom() + APART)
        }
    }
}

impl RoutineForm {
    /// Opens the menu of the modes, or closes it.
    pub(super) fn turn_modes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.modes {
            open.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let state = self.state.read(cx);
        let overlays = state.overlays.clone();
        let agents = &state.lineup().agents;
        let all = modes::permission_of(agents, &self.routine.provider).modes();
        let now = modes::current(&all, &self.routine.permission_mode);
        let now = now.map(|mode| mode.id.clone()).unwrap_or_default();
        let (form, state, at) = (cx.weak_entity(), self.state.clone(), self.mode_at.clone());
        let menu = cx.new(|cx| ModeMenu {
            state,
            form,
            now,
            at,
            focus: cx.focus_handle(),
            rows: all
                .iter()
                .map(|_| cx.focus_handle().tab_stop(true))
                .collect(),
            all,
        });
        cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
            this.modes = None;
            cx.notify();
        })
        .detach();
        self.modes = Some(menu.clone());
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        cx.notify();
    }
}
