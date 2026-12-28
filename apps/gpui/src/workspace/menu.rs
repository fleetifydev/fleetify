//! The views that can be opened, under a button
//! (`workspace/panel-views.tsx`).

use std::cell::Cell;
use std::rc::Rc;

use fleetify_viewmodel::workspace::View;
use gpui::{
    div, prelude::*, px, App, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseDownEvent, Pixels, Role, Window,
};

use super::{icon_of, key_of, listed, note_of};
use crate::assets::Icon;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::button::{is_ringed, pressable};
use crate::ui::icon::icon;
use crate::ui::menu::{coming_in, float, go_round};
use crate::ui::text::label;

const WIDTH: f32 = 260.0;

pub struct ViewMenu {
    state: Entity<AppState>,
    rows: Vec<(View, FocusHandle)>,
    /// Where its button is, and how far it is under that.
    at: Rc<Cell<Bounds<Pixels>>>,
    below: f32,
}

/// Opens the menu under the button that is `at`. One that `has_agent` also has
/// what the agents do that the one started which the user is inside of.
pub fn open_menu(
    state: &Entity<AppState>,
    at: Rc<Cell<Bounds<Pixels>>>,
    below: f32,
    has_agent: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ViewMenu> {
    let own = state.read(cx);
    let mut views = listed(own);
    if has_agent && own.workspaces.inside().is_some() {
        views.push(View::Agent);
    }
    let menu = cx.new(|cx| ViewMenu {
        state: state.clone(),
        rows: views
            .into_iter()
            .map(|view| (view, cx.focus_handle().tab_stop(true)))
            .collect(),
        at,
        below,
    });
    let overlays = state.read(cx).overlays.clone();
    overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
    menu
}

impl EventEmitter<DismissEvent> for ViewMenu {}

impl Focusable for ViewMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.rows[0].1.clone()
    }
}

impl ViewMenu {
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<_> = self.rows.iter().map(|(_, row)| row.clone()).collect();
        if go_round(&rows, event, window, cx) {
            cx.notify();
        }
    }
}

impl Render for ViewMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let workspace = self.state.read(cx).workspaces.now().clone();
        let mut rows = Vec::with_capacity(self.rows.len());
        for (view, focus) in &self.rows {
            let view = *view;
            let is_open = workspace.is_open() && workspace.views().contains(&view);
            let note = note_of(view, self.state.read(cx)).map(|note| {
                div()
                    .min_w_0()
                    .text_size(px(13.5 * 0.87))
                    .text_color(palette.dim())
                    .child(label(note).cut())
            });
            let row = pressable(view.name(), view.name())
                .role(Role::MenuItem)
                .track_focus(focus)
                .w_full()
                .gap(px(8.0))
                .h(px(30.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .text_size(px(13.5))
                .text_color(palette.fg(0.92))
                .when(is_ringed(focus, window, cx), |row| {
                    row.bg(palette.fg(0.085))
                })
                .hover(|row| row.bg(palette.fg(0.085)))
                .child(
                    div()
                        .flex_none()
                        .text_color(palette.dim())
                        .child(icon(icon_of(view), 15.0).stroke(1.75)),
                )
                .child(div().flex_none().child(label(view.name())))
                .children(note)
                .child(div().flex_1())
                .when(is_open, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .text_color(palette.high())
                            .child(icon(Icon::Check, 14.0)),
                    )
                })
                .children(key_of(view).map(|key| {
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .text_color(palette.ghost())
                        .child(label(key))
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.emit(DismissEvent);
                    this.state.update(cx, |state, cx| {
                        state.change_workspace(
                            |workspace| {
                                if is_open {
                                    workspace.close_view(view);
                                } else {
                                    workspace.open(view);
                                }
                            },
                            cx,
                        );
                    });
                }));
            rows.push(row);
        }
        let button = self.at.get();
        let own = self.at.clone();
        let menu = float("views", palette)
            .role(Role::Menu)
            .top(button.bottom() + px(self.below))
            .left(button.right() - px(WIDTH))
            .w(px(WIDTH))
            .p(px(5.0))
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                // Its button closes it itself.
                if !own.get().contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .children(rows);
        coming_in("views coming", menu)
    }
}
