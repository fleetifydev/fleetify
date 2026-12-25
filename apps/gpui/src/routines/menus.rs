//! The menu of a routine's card (`RowMenu`).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use fleetify_viewmodel::routines::Routine;
use gpui::{
    canvas, div, prelude::*, px, relative, App, Bounds, Context, DismissEvent, Entity,
    EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, MouseDownEvent, Pixels, Role,
    Stateful, WeakEntity, Window,
};

use super::kit::row_button;
use super::RoutinesPage;
use crate::assets::Icon;
use crate::settings::parts::{strong_line, RED};
use crate::shell::Cancel;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{faded, is_ringed, own_ring, pressable};
use crate::ui::high;
use crate::ui::icon::icon;
use crate::ui::menu::{go_round, place};
use crate::ui::motion::Hover;
use crate::ui::text::label;

const FADES: Duration = Duration::from_millis(80);
const SIZE: f32 = 12.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Edit,
    Delete,
}

impl Act {
    const ALL: [Self; 2] = [Self::Edit, Self::Delete];

    fn name(self) -> &'static str {
        match self {
            Self::Edit => "Edit",
            Self::Delete => "Delete",
        }
    }
}

/// What can be done with a routine.
pub struct RowMenu {
    page: WeakEntity<RoutinesPage>,
    routine: Arc<Routine>,
    /// Where its button is.
    at: Rc<Cell<Bounds<Pixels>>>,
    /// Has the keyboard at first.
    focus: FocusHandle,
    rows: [FocusHandle; 2],
}

impl EventEmitter<DismissEvent> for RowMenu {}

impl Focusable for RowMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl RowMenu {
    pub fn is_of(&self, routine: &Routine) -> bool {
        self.routine.id == routine.id
    }

    fn row(
        &self,
        act: Act,
        focus: &FocusHandle,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        const RADIUS: f32 = 6.0;
        let red: Hsla = gpui::rgb(RED).into();
        let hover = Hover::of(act.name(), window, cx);
        let is_over = hover.is_on(cx);
        let (mark, text, lit) = match act {
            Act::Edit => {
                let text = if is_over {
                    palette.high()
                } else {
                    palette.med()
                };
                let mark = div().text_color(palette.ghost());
                (mark.child(icon(Icon::Pencil, 11.0)), text, palette.srf())
            }
            Act::Delete => {
                let mark = div().text_color(red).child(icon(Icon::Trash2, 11.0));
                (mark, red, red.opacity(0.09))
            }
        };
        let fill = if is_over { lit } else { lit.opacity(0.0) };
        let [fill_key, text_key] = match act {
            Act::Edit => ["edit fill", "edit text"],
            Act::Delete => ["delete fill", "delete text"],
        };
        let fill = faded(fill_key, fill, FADES, window, cx);
        let text = faded(text_key, text, FADES, window, cx);
        pressable(act.name(), act.name())
            .role(Role::MenuItem)
            .track_focus(focus)
            .relative()
            .w_full()
            .gap(px(8.0))
            .py(px(5.0))
            .px(px(8.0))
            .rounded(px(RADIUS))
            .bg(fill)
            .text_size(px(SIZE))
            .text_color(text)
            .on_hover(hover.listen())
            .child(mark.flex().flex_none())
            .child(high(1.5 * SIZE, label(act.name()), palette))
            .children(own_ring(is_ringed(focus, window, cx), RADIUS, 0.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.emit(DismissEvent);
                let (page, routine) = (this.page.clone(), this.routine.clone());
                // After the menu gave the keyboard back.
                window.defer(cx, move |window, cx| {
                    let _ = page.update(cx, |page, cx| match act {
                        Act::Edit => page.fill_in((*routine).clone(), window, cx),
                        Act::Delete => page.ask_to_delete(&routine, window, cx),
                    });
                });
            }))
    }
}

impl Render for RowMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        /// What is around the rows.
        const AROUND: f32 = 10.0;
        let palette = palette(window, cx);
        let at = self.at.get();
        let height = AROUND + 2.0 * (1.5 * SIZE + 10.0);
        let place = place(at, height, window);
        let rows = self.rows.clone();
        let rows = Act::ALL
            .into_iter()
            .zip(&rows)
            .map(|(act, focus)| self.row(act, focus, palette, window, cx));
        let rows: Vec<_> = rows.collect();
        let shadow = |shown, down, blur, spread| {
            let color = gpui::black().opacity(shown);
            cast(color, [0.0, down], blur, spread)
        };
        let button = self.at.clone();
        let menu = div()
            .id("routine")
            .role(Role::Menu)
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .right(relative(1.0 - at.right() / window.viewport_size().width))
            .min_w(px(180.0))
            .p(px(4.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(strong_line(palette))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![
                shadow(0.18, 8.0, 24.0, 0.0),
                shadow(0.10, 2.0, 8.0, 0.0),
                shadow(0.06, 0.0, 0.0, 0.5),
            ])
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if go_round(&this.rows, event, window, cx) {
                    cx.notify();
                }
            }))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !button.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(rows);
        place.put(menu, 0.0)
    }
}

impl RoutinesPage {
    /// The button of a card's menu.
    pub(super) fn more(
        &self,
        routine: &Arc<Routine>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let at = window.use_keyed_state("menu", cx, |_, _| Rc::<Cell<Bounds<Pixels>>>::default());
        let at = at.read(cx).clone();
        let placed = at.clone();
        let places = canvas(move |bounds, _, _| placed.set(bounds), |_, (), _, _| ());
        let routine = routine.clone();
        row_button(
            "More",
            "More",
            icon(Icon::Ellipsis, 12.0),
            None,
            palette,
            window,
            cx,
        )
        .child(places.absolute().inset_0())
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.turn_menu(&routine, at.clone(), window, cx);
        }))
    }

    /// Opens a card's menu, or closes it.
    fn turn_menu(
        &mut self,
        routine: &Arc<Routine>,
        at: Rc<Cell<Bounds<Pixels>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.menu.take();
        if let Some(open) = open.filter(|open| open.read(cx).is_of(routine)) {
            open.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let page = cx.weak_entity();
        let menu = cx.new(|cx| RowMenu {
            page,
            routine: routine.clone(),
            at,
            focus: cx.focus_handle(),
            rows: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        });
        cx.subscribe(
            &menu,
            |this, closed: Entity<RowMenu>, _: &DismissEvent, _| {
                this.menu.take_if(|open| *open == closed);
            },
        )
        .detach();
        self.menu = Some(menu.clone());
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
    }
}
