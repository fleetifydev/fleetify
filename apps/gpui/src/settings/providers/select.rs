//! One of several values, picked from a list that opens under the field that
//! shows it. A browser's own `<select>` in today's UI.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, Bounds, Context, DismissEvent, Div, ElementId,
    Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Pixels, Role, ScrollHandle,
    SharedString, Window,
};

use crate::assets::{mono, Icon};
use crate::overlays::Overlays;
use crate::settings::parts::{line, strong_line};
use crate::shell::Cancel;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{is_ringed, own_focus, own_ring, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::text::label;

/// How a [`Select`] looks.
#[derive(Clone, Copy)]
pub struct Shape {
    pub y: f32,
    pub before: f32,
    pub after: f32,
    pub radius: f32,
    pub size: f32,
    /// How far the arrow is from the end.
    pub arrow: f32,
    /// How large that is.
    pub mark: f32,
    pub is_mono: bool,
    /// On the card's colour, not on a surface of its own.
    pub is_flat: bool,
    /// As wide as what it is in, not as the longest value.
    pub is_wide: bool,
}

pub struct Select {
    /// Where its list opens.
    overlays: Entity<Overlays>,
    name: &'static str,
    shape: Shape,
    /// Each as it is kept, and as it is shown.
    options: Vec<(String, SharedString)>,
    picked: usize,
    /// The first of them only says what to pick.
    has_hint: bool,
    /// Its edge is stronger while it has the keyboard, in place of a ring.
    is_lit: bool,
    /// Only its value and a small arrow show, in a tile that is drawn around it.
    is_bare: bool,
    /// With the arrow that a browser draws, on the sidebar's colour.
    is_plain: bool,
    at: Rc<Cell<Bounds<Pixels>>>,
    list: Option<Entity<List>>,
}

impl Select {
    pub fn new(
        overlays: Entity<Overlays>,
        name: &'static str,
        shape: Shape,
        options: Vec<(String, SharedString)>,
    ) -> Self {
        Self {
            overlays,
            name,
            shape,
            options,
            picked: 0,
            has_hint: false,
            is_lit: false,
            is_bare: false,
            is_plain: false,
            at: Rc::default(),
            list: None,
        }
    }

    /// Has the first of the values say what to pick, and not be one itself.
    pub fn hinted(mut self) -> Self {
        self.has_hint = true;
        self
    }

    /// Shows that it has the keyboard as a text field does.
    pub fn lit(mut self) -> Self {
        self.is_lit = true;
        self
    }

    /// Leaves its surface to what it is in.
    pub fn bare(mut self) -> Self {
        self.is_bare = true;
        self
    }

    /// Leaves its arrow as a browser draws it, and puts it on the sidebar's
    /// colour.
    pub fn plain(mut self) -> Self {
        self.is_plain = true;
        self
    }

    /// Starts with `value`, where it is one of them.
    pub fn picked(mut self, value: &str) -> Self {
        let at = self.options.iter().position(|(one, _)| one == value);
        self.picked = at.unwrap_or_default();
        self
    }

    /// Shows `value` as picked, where it is one of them.
    pub fn show(&mut self, value: &str, cx: &mut Context<Self>) {
        let at = self.options.iter().position(|(one, _)| one == value);
        let at = at.unwrap_or_default();
        if self.picked != at {
            self.picked = at;
            cx.notify();
        }
    }

    /// What is picked: the first until the user picks another.
    pub fn value(&self) -> Option<&str> {
        let picked = self.options.get(self.picked).or(self.options.first());
        picked.map(|(value, _)| value.as_str())
    }

    /// Offers others. What is picked stays where it is among them.
    pub fn offer(&mut self, options: Vec<(String, SharedString)>, cx: &mut Context<Self>) {
        if self.options == options {
            return;
        }
        let picked = self.value().map(str::to_owned);
        let at = options
            .iter()
            .position(|(value, _)| Some(value) == picked.as_ref());
        self.picked = at.unwrap_or_default();
        self.options = options;
        cx.notify();
    }

    fn turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = &self.list {
            list.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let (of, at) = (cx.entity(), self.at.clone());
        let list = cx.new(|cx| List::new(&of, self, at, cx));
        cx.subscribe(&list, |this, _, _: &DismissEvent, cx| {
            this.list = None;
            cx.notify();
        })
        .detach();
        self.list = Some(list.clone());
        self.overlays
            .clone()
            .update(cx, |overlays, cx| overlays.open_menu(&list, window, cx));
        cx.notify();
    }

    fn pick(&mut self, nth: usize, cx: &mut Context<Self>) {
        self.picked = nth;
        cx.notify();
    }
}

impl Render for Select {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let shape = self.shape;
        let at = self.at.clone();
        let places = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| {});
        let shown = self.options.get(self.picked).or(self.options.first());
        let shown = shown.map(|(_, shown)| shown.clone()).unwrap_or_default();
        // As wide as the longest of them.
        let sizes = if shape.is_wide {
            &[]
        } else {
            self.options.as_slice()
        };
        let widest = sizes.iter().map(|(_, shown)| {
            div()
                .flex()
                .h(px(0.0))
                .overflow_hidden()
                .child(label(shown.clone()))
        });
        let surface = &palette.theme.color.surface;
        let fill = if self.is_plain {
            hsla(surface.sidebar)
        } else if shape.is_flat {
            hsla(surface.card)
        } else {
            palette.srf()
        };
        let select = pressable("select", self.name);
        if self.is_bare {
            let select = ringed(select, "select", 2.0, window, cx);
            return select
                .role(Role::ComboBox)
                .aria_expanded(self.list.is_some())
                .w_full()
                .min_w_0()
                .pr(px(14.0))
                .text_size(px(shape.size))
                .text_color(palette.high())
                .child(places.absolute().inset_0())
                .child(div().flex().min_w_0().child(label(shown).cut()))
                .child(small_arrow(palette))
                .on_click(cx.listener(|this, _, window, cx| this.turn(window, cx)));
        }
        let (select, edge) = if self.is_lit {
            let focus = own_focus("focus", window, cx);
            let is_on = self.list.is_some() || focus.is_focused(window);
            let edge = if is_on {
                strong_line(palette)
            } else {
                line(palette)
            };
            (select.track_focus(&focus).relative(), edge)
        } else {
            let select = ringed(select, "select", shape.radius, window, cx);
            (select, line(palette))
        };
        select
            .role(Role::ComboBox)
            .aria_expanded(self.list.is_some())
            .flex_none()
            .when(shape.is_wide, |field| field.w_full())
            .py(px(shape.y))
            .pl(px(shape.before))
            .pr(px(shape.after))
            .rounded(px(shape.radius))
            .border_1()
            .border_color(edge)
            .bg(fill)
            .text_size(px(shape.size))
            .text_color(palette.high())
            .when(shape.is_mono, |field| field.font_family(mono(cx)))
            .child(places.absolute().inset(px(-1.0)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(widest)
                    .child(div().flex().child(label(shown))),
            )
            .child(
                div()
                    .absolute()
                    .right(px(shape.arrow))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .text_color(if self.is_plain {
                        palette.high()
                    } else {
                        palette.dim()
                    })
                    .child(
                        icon(Icon::ChevronDown, shape.mark).stroke(if self.is_plain {
                            4.0
                        } else {
                            2.0
                        }),
                    ),
            )
            .on_click(cx.listener(|this, _, window, cx| this.turn(window, cx)))
    }
}

/// The arrow of a bare one: two triangles of 4 px beside each other.
fn small_arrow(palette: Palette) -> impl IntoElement {
    const ARROW: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="4" viewBox="0 0 8 4"><path d="M0 0H8L4 4Z" fill="#000"/></svg>"##;
    div()
        .absolute()
        .right(px(1.0))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(
            gpui::svg()
                .data(ARROW)
                .relative()
                .top(px(1.0))
                .w(px(8.0))
                .h(px(4.0))
                .text_color(palette.dim()),
        )
}

/// The values to pick from.
struct List {
    of: Entity<Select>,
    /// Has the keyboard where there is no value to be on.
    focus: FocusHandle,
    rows: Vec<(SharedString, FocusHandle)>,
    picked: usize,
    has_hint: bool,
    shape: Shape,
    at: Rc<Cell<Bounds<Pixels>>>,
    scroll: ScrollHandle,
}

impl EventEmitter<DismissEvent> for List {}

impl Focusable for List {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        // The hint has no row to be on.
        let first = self.rows.get(usize::from(self.has_hint));
        let picked = self.rows.get(self.picked);
        let picked = picked.filter(|_| !self.has_hint || self.picked > 0);
        picked
            .or(first)
            .map_or(&self.focus, |(_, focus)| focus)
            .clone()
    }
}

impl List {
    fn new(
        of: &Entity<Select>,
        select: &Select,
        at: Rc<Cell<Bounds<Pixels>>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = select.options.iter();
        let rows = rows.map(|(_, shown)| (shown.clone(), cx.focus_handle().tab_stop(true)));
        // The one that is picked may be far down.
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(select.picked);
        Self {
            of: of.clone(),
            focus: cx.focus_handle(),
            rows: rows.collect(),
            picked: select.picked,
            has_hint: select.has_hint,
            shape: select.shape,
            at,
            scroll,
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.rows.len().saturating_sub(1);
        let at = self
            .rows
            .iter()
            .position(|(_, focus)| focus.is_focused(window));
        let to = match (&*event.keystroke.key, at) {
            ("down", at) => at.map_or(0, |at| (at + 1).min(last)),
            ("up", at) => at.map_or(last, |at| at.saturating_sub(1)),
            ("home", _) => 0,
            ("end", _) => last,
            _ => return,
        };
        let to = to.max(usize::from(self.has_hint));
        cx.stop_propagation();
        if let Some((_, focus)) = self.rows.get(to) {
            focus.focus(window, cx);
            self.scroll.scroll_to_item(to);
        }
        cx.notify();
    }

    fn row(
        &self,
        nth: usize,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (shown, focus) = &self.rows[nth];
        let washed = palette.fg(0.06);
        if self.has_hint && nth == 0 {
            return div()
                .flex()
                .flex_none()
                .py(px(5.0))
                .px(px(self.shape.before - 4.0))
                .text_color(palette.dim())
                .child(label(shown.clone()))
                .into_any_element();
        }
        pressable(ElementId::from(("option", nth)), shown.clone())
            .role(Role::ListBoxOption)
            .track_focus(focus)
            .relative()
            .flex_none()
            .w_full()
            .justify_between()
            .gap(px(10.0))
            .py(px(5.0))
            .px(px(self.shape.before - 4.0))
            .rounded(px(5.0))
            .when(focus.is_focused(window), |row| row.bg(washed))
            .hover(|style| style.bg(washed))
            .child(label(shown.clone()))
            .children((nth == self.picked).then(|| {
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(icon(Icon::Check, 10.0))
            }))
            .children(own_ring(is_ringed(focus, window, cx), 5.0, 0.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.of.update(cx, |of, cx| of.pick(nth, cx));
                cx.emit(DismissEvent);
            }))
            .into_any_element()
    }
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// What stays free between it and the window's edge.
        const EDGE: f32 = 8.0;
        let most = px(if self.shape.is_wide { 360.0 } else { 260.0 });
        let palette = palette(window, cx);
        let field = self.at.get();
        let rows: Vec<_> = (0..self.rows.len())
            .map(|nth| self.row(nth, palette, window, cx))
            .collect();
        let under = window.viewport_size().height - field.bottom();
        let is_low = under < most && field.top() > under;
        let room = if is_low { field.top() } else { under };
        let place = self.at.clone();
        let list = div()
            .id("list")
            .role(Role::ListBox)
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .left(field.left())
            .min_w(field.size.width)
            .max_h(most.min(room - px(EDGE)))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .p(px(3.0))
            .rounded(px(self.shape.radius + 1.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![cast(
                gpui::black().opacity(0.45),
                [0.0, 10.0],
                24.0,
                0.0,
            )])
            .text_size(px(self.shape.size))
            .text_color(palette.high())
            .when(self.shape.is_mono, |list| list.font_family(mono(cx)))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(move |_, event: &gpui::MouseDownEvent, _, cx| {
                // Its field closes it itself.
                if !place.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(rows);
        placed(list, field, is_low, window)
    }
}

/// Under the field, or over it where there is no room under it.
fn placed(
    list: gpui::Stateful<Div>,
    field: Bounds<Pixels>,
    is_low: bool,
    window: &Window,
) -> gpui::Stateful<Div> {
    if is_low {
        list.bottom(window.viewport_size().height - field.top() + px(2.0))
    } else {
        list.top(field.bottom() + px(2.0))
    }
}
