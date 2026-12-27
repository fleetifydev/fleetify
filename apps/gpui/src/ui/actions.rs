//! The menu under the "⋯" of a card or a row.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::CubicBezier;
use gpui::{
    canvas, div, prelude::*, px, relative, Animation, AnimationExt as _, App, Bounds, Context,
    DismissEvent, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseDownEvent,
    Pixels, Role, Window,
};

use super::button::{is_ringed, own_ring, pressable};
use super::icon::icon;
use super::menu::{go_round, place};
use super::text::label;
use crate::assets::Icon;
use crate::settings::parts::{filled, line};
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, curve, hsla, palette};

const COMES: Duration = Duration::from_millis(120);

/// How the menu looks where it is used.
#[derive(Clone, Copy)]
pub struct Look {
    pub width: f32,
    pub size: f32,
    pub gap: f32,
    pub y: f32,
    pub x: f32,
    pub radius: f32,
    /// How large an item's icon is, and how much room that has.
    pub mark: [f32; 2],
    /// Of what can't be undone.
    pub red: u32,
    /// How strong its two shadows are.
    pub shadows: [f32; 2],
    /// From how far above it comes, and along what.
    pub from: f32,
    pub along: CubicBezier,
}

/// Something that can be done, which is `what` to the one who asked.
#[derive(Clone, Copy)]
pub struct Act<A> {
    pub what: A,
    pub name: &'static str,
    pub mark: Icon,
    pub is_dangerous: bool,
}

/// A line of the menu.
pub enum Item<A> {
    Act(Act<A>),
    Separator,
}

type Run<A> = Rc<dyn Fn(A, &mut Window, &mut App)>;

/// Where a view has its menus, by their names.
type Menus<V, A> = fn(&mut V) -> &mut HashMap<String, Actions<A>>;

/// The menu itself.
pub struct Menu<A: 'static> {
    items: Vec<(Item<A>, FocusHandle)>,
    look: Look,
    /// Where its button is.
    at: Rc<Cell<Bounds<Pixels>>>,
    /// Has the keyboard at first.
    focus: FocusHandle,
    run: Run<A>,
}

impl<A: Copy + 'static> Menu<A> {
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.items.iter();
        let rows = rows.filter(|(item, _)| matches!(item, Item::Act(_)));
        let rows: Vec<_> = rows.map(|(_, focus)| focus.clone()).collect();
        if go_round(&rows, event, window, cx) {
            cx.notify();
        }
    }

    fn item(
        &self,
        act: Act<A>,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (palette, look) = (palette(window, cx), self.look);
        let red = gpui::rgb(look.red).into();
        let (text, mark) = if act.is_dangerous {
            (red, red)
        } else {
            (palette.high(), palette.dim())
        };
        let [mark_size, room] = look.mark;
        let run = self.run.clone();
        pressable(act.name, act.name)
            .role(Role::MenuItem)
            .track_focus(focus)
            .relative()
            .w_full()
            .gap(px(look.gap))
            .py(px(look.y))
            .px(px(look.x))
            .rounded(px(look.radius))
            .text_size(px(look.size))
            .text_color(text)
            .hover(|item| item.bg(filled(palette)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w(px(room))
                    .text_color(mark)
                    .child(icon(act.mark, mark_size)),
            )
            .child(label(act.name))
            .children(own_ring(is_ringed(focus, window, cx), look.radius, 0.0))
            .on_click(cx.listener(move |_, _, window, cx| {
                cx.emit(DismissEvent);
                // After the menu gave the keyboard back.
                let (run, what) = (run.clone(), act.what);
                window.defer(cx, move |window, cx| run(what, window, cx));
            }))
    }
}

impl<A> EventEmitter<DismissEvent> for Menu<A> {}

impl<A> Focusable for Menu<A> {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl<A: Copy + 'static> Render for Menu<A> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// What is around the items, and how high a separator is.
        const AROUND: f32 = 10.0;
        const SEPARATOR: f32 = 9.0;
        let (palette, look) = (palette(window, cx), self.look);
        let at = self.at.get();
        let mut height = AROUND;
        let mut items = Vec::with_capacity(self.items.len());
        for (item, focus) in &self.items {
            items.push(match item {
                Item::Act(act) => {
                    height += look.size * 1.5 + 2.0 * look.y;
                    self.item(*act, focus, window, cx).into_any_element()
                }
                Item::Separator => {
                    height += SEPARATOR;
                    div()
                        .h(px(1.0))
                        .my(px(4.0))
                        .mx(px(2.0))
                        .bg(line(palette))
                        .into_any_element()
                }
            });
        }
        let shadow = |alpha, down, blur| {
            let color = gpui::black().opacity(alpha);
            cast(color, [0.0, down], blur, 0.0)
        };
        let [far, near] = look.shadows;
        let button = self.at.clone();
        let place = place(at, height, window);
        let comes = Animation::new(COMES).with_easing(curve(look.along));
        div()
            .id("actions")
            .role(Role::Menu)
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .right(relative(1.0 - at.right() / window.viewport_size().width))
            .min_w(px(look.width))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.card))
            .shadow(vec![shadow(far, 10.0, 28.0), shadow(near, 2.0, 6.0)])
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !button.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(items)
            .with_animation("in", comes, move |menu, time| {
                place.put(menu.opacity(time), look.from * (1.0 - time))
            })
    }
}

/// What a card or a row knows of its menu.
pub struct Actions<A: 'static> {
    at: Rc<Cell<Bounds<Pixels>>>,
    open: Option<Entity<Menu<A>>>,
}

impl<A> Default for Actions<A> {
    fn default() -> Self {
        Self {
            at: Rc::default(),
            open: None,
        }
    }
}

impl<A: Copy + 'static> Actions<A> {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Goes over the menu's button, to know where that is.
    pub fn place(&self) -> Div {
        let at = self.at.clone();
        let places = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ());
        div()
            .absolute()
            .inset_0()
            .child(places.absolute().inset_0())
    }

    /// Opens the menu with these `items`, or closes it. The view that it is in
    /// has it under this name in `menus`.
    pub fn turn<V: 'static>(
        &mut self,
        (state, look): (&Entity<AppState>, Look),
        items: Vec<Item<A>>,
        (menus, name): (Menus<V, A>, String),
        run: impl Fn(A, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        if let Some(menu) = self.open.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let at = self.at.clone();
        let menu = cx.new(|cx| {
            let items = items.into_iter();
            Menu {
                items: items
                    .map(|item| (item, cx.focus_handle().tab_stop(true)))
                    .collect(),
                look,
                at,
                focus: cx.focus_handle(),
                run: Rc::new(run),
            }
        });
        cx.subscribe(&menu, move |this, closed, _: &DismissEvent, cx| {
            if let Some(menu) = menus(this).get_mut(&name) {
                menu.open.take_if(|open| *open == closed);
            }
            cx.notify();
        })
        .detach();
        let overlays = state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        self.open = Some(menu);
        cx.notify();
    }
}
