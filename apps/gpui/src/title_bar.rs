//! The row at the window's top: the sidebar's controls, room to drag the window
//! by, and the window's own buttons.

use std::time::Duration;

use fleetify_viewmodel::sessions::list::SortBy;
use gpui::{
    div, point, prelude::*, px, size, App, Bounds, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, MouseButton, SharedString, Window, WindowControlArea,
};

use crate::assets::Icon;
use crate::shell::Cancel;
use crate::state::AppState;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{fading, icon_button, pressable, Fades};
use crate::ui::icon::icon;
use crate::ui::nudged;
use crate::ui::text::label;

pub const HEIGHT: f32 = 32.0;
const BUTTON_WIDTH: f32 = 46.0;

pub struct TitleBar {
    state: Entity<AppState>,
    /// The button is down on the bar: a move drags the window.
    pressed: bool,
    sort_menu: Option<Entity<SortMenu>>,
}

impl TitleBar {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            pressed: false,
            sort_menu: None,
        }
    }

    fn toggle_sort_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.sort_menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let menu = cx.new(|cx| SortMenu::new(self.state.clone(), cx));
        cx.subscribe(&menu, |this, _, _: &DismissEvent, _| this.sort_menu = None)
            .detach();
        let overlays = self.state.read(cx).overlays.clone();
        overlays.update(cx, |overlays, cx| overlays.open_menu(&menu, window, cx));
        self.sort_menu = Some(menu);
    }

    fn sidebar_controls(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let toggle = self.state.clone();
        let search = self.state.clone();
        div()
            .flex()
            .items_center()
            .gap(px(1.0))
            .child(
                icon_button(
                    "toggle",
                    "Toggle sidebar",
                    icon(Icon::PanelLeft, 12.0),
                    palette,
                    window,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    toggle.update(cx, |state, cx| state.toggle_sidebar(cx));
                }),
            )
            .child(
                icon_button(
                    "search",
                    "Search",
                    icon(Icon::Search, 12.0),
                    palette,
                    window,
                    cx,
                )
                .on_click(move |_, _, cx| search.update(cx, |state, cx| state.toggle_search(cx))),
            )
            .child(
                icon_button(
                    "sort",
                    "Sort agents",
                    icon(Icon::Sliders, 14.0),
                    palette,
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_sort_menu(window, cx))),
            )
    }
}

/// Leaves a page that is over the whole window.
fn back(
    state: Entity<AppState>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let arrow = icon(Icon::ArrowLeft, 12.0);
    icon_button("back", "Back to workspace", arrow, palette, window, cx)
        .on_click(move |_, _, cx| state.update(cx, |state, cx| state.uncover(cx)))
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let quiet = Fades {
            rest: palette.med(),
            hovered: palette.high(),
            background: palette.srf(),
            duration: Duration::from_millis(80),
        };
        let close = Fades {
            hovered: gpui::white(),
            background: gpui::rgb(0xc4_2b_1c).into(),
            ..quiet
        };
        let button = |id, title, shown, area, fades: &Fades, window: &mut Window, cx: &mut App| {
            fading(id, title, fades, window, cx)
                .w(px(BUTTON_WIDTH))
                .h(px(HEIGHT))
                .window_control_area(area)
                .child(icon(shown, if shown == Icon::Square { 11.0 } else { 14.0 }).stroke(1.6))
        };
        let minimize = button(
            "minimize",
            "Minimize",
            Icon::Minus,
            WindowControlArea::Min,
            &quiet,
            window,
            cx,
        )
        .on_click(|_, window, _| window.minimize_window());
        let maximize = button(
            "maximize",
            "Maximize",
            Icon::Square,
            WindowControlArea::Max,
            &quiet,
            window,
            cx,
        )
        .on_click(|_, window, _| window.zoom_window());
        let launch = self.state.read(cx).launch.clone();
        let close = button(
            "close",
            "Close",
            Icon::X,
            WindowControlArea::Close,
            &close,
            window,
            cx,
        )
        .on_click(move |_, window, cx| {
            if launch.update(cx, |launch, cx| launch.closes(window, cx)) {
                window.remove_window();
            }
        });

        let controls = if self.state.read(cx).is_covered() {
            back(self.state.clone(), palette, window, cx).into_any_element()
        } else {
            self.sidebar_controls(palette, window, cx)
                .into_any_element()
        };
        let content = nudged()
            .flex()
            .items_center()
            .pl(px(8.0))
            .child(controls)
            .child(
                div()
                    .id("drag")
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, window, _| {
                            this.pressed = event.click_count == 1;
                            // On Windows the system does it itself.
                            if event.click_count == 2 && !cfg!(windows) {
                                window.zoom_window();
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.pressed = false),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.pressed = false),
                    )
                    .on_mouse_move(cx.listener(|this, _, window, _| {
                        if std::mem::take(&mut this.pressed) {
                            window.start_window_move();
                        }
                    })),
            )
            .child(minimize)
            .child(maximize)
            .child(close);
        div()
            .size_full()
            .bg(hsla(palette.theme.color.surface.card))
            .child(content)
    }
}

/// The three ways the session list sorts, by their names.
pub const SORTS: [(SortBy, &str); 3] = [
    (SortBy::Recent, "Recent"),
    (SortBy::Status, "Status"),
    (SortBy::Name, "Name"),
];

/// The menu under the sort button.
struct SortMenu {
    state: Entity<AppState>,
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for SortMenu {}

impl Focusable for SortMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SortMenu {
    fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        Self {
            state,
            focus: cx.focus_handle(),
        }
    }
}

impl Render for SortMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let sorted = self.state.read(cx).list().options.sort_by;
        let row = |(by, name): (SortBy, &'static str)| {
            let chosen = by == sorted;
            pressable(name, name)
                .w_full()
                .gap(px(8.0))
                .py(px(6.0))
                .px(px(10.0))
                .text_size(px(12.5))
                .text_color(if chosen {
                    palette.high()
                } else {
                    palette.low()
                })
                .hover(|style| style.bg(hsla(palette.theme.color.surface.accent)))
                .child(div().flex_1().child(label(name)))
                .when(chosen, |row| {
                    row.child(
                        div()
                            .text_color(palette.low())
                            .child(icon(Icon::Check, 11.0)),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state.read(cx).vm.sort_by(by);
                    cx.emit(DismissEvent);
                }))
        };
        // Under the third of the controls, whose top is 4 px down the bar.
        let left = 8.0 + 2.0 * (24.0 + 1.0);
        let button = Bounds::new(point(px(left), px(4.0)), size(px(24.0), px(24.0)));
        div()
            .id("sort-menu")
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .left(px(left))
            .top(px(4.0 + 28.0))
            .w(px(120.0))
            .py(px(3.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(palette.theme.color.border.subtle))
            .bg(hsla(palette.theme.color.surface.popover))
            .shadow(vec![cast(
                gpui::black().opacity(0.55),
                [0.0, 6.0],
                20.0,
                0.0,
            )])
            .on_mouse_down_out(cx.listener(move |_, event: &gpui::MouseDownEvent, _, cx| {
                // Its button closes it by itself.
                if !button.contains(&event.position) {
                    cx.emit(DismissEvent);
                }
            }))
            .on_action(cx.listener(|_, _: &Cancel, _, cx| cx.emit(DismissEvent)))
            .child(
                div()
                    .pt(px(5.0))
                    .px(px(10.0))
                    .pb(px(3.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.dim())
                    .child(label(SharedString::new_static("Sort"))),
            )
            .children(SORTS.map(row))
    }
}
