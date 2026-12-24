//! What can be done with an MCP server.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, App, Bounds, Context,
    DismissEvent, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseDownEvent, Pixels, Role,
    Window,
};

use super::kit::RED;
use crate::assets::Icon;
use crate::settings::parts::{filled, line};
use crate::shell::Cancel;
use crate::theme::{cast, curve, hsla, palette};
use crate::ui::button::{is_ringed, own_ring, pressable};
use crate::ui::icon::icon;
use crate::ui::menu::{go_round, place};
use crate::ui::text::label;

const COMES: Duration = Duration::from_millis(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Edit,
    Probe,
    SignIn,
    SignOut,
    Delete,
}

impl Pick {
    fn look(self) -> (&'static str, Icon) {
        match self {
            Self::Edit => ("Edit", Icon::Pencil),
            Self::Probe => ("Test connection", Icon::RefreshCw),
            Self::SignIn => ("Authenticate", Icon::LogIn),
            Self::SignOut => ("Sign out", Icon::LogOut),
            Self::Delete => ("Delete", Icon::Trash2),
        }
    }
}

type Run = Rc<dyn Fn(Pick, &mut Window, &mut App)>;

/// The menu under a server's button, which is `at`.
pub struct ServerMenu {
    items: Vec<(Pick, FocusHandle)>,
    at: Rc<Cell<Bounds<Pixels>>>,
    /// Has the keyboard at first.
    focus: FocusHandle,
    run: Run,
}

impl ServerMenu {
    pub fn new(
        items: Vec<Pick>,
        at: Rc<Cell<Bounds<Pixels>>>,
        run: impl Fn(Pick, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let items = items.into_iter();
        Self {
            items: items
                .map(|pick| (pick, cx.focus_handle().tab_stop(true)))
                .collect(),
            at,
            focus: cx.focus_handle(),
            run: Rc::new(run),
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows: Vec<_> = self.items.iter().map(|(_, focus)| focus.clone()).collect();
        if go_round(&rows, event, window, cx) {
            cx.notify();
        }
    }
}

impl EventEmitter<DismissEvent> for ServerMenu {}

impl Focusable for ServerMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ServerMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const RADIUS: f32 = 5.0;
        /// How high an item is, and what is around them all.
        const ITEM: f32 = 30.0;
        const AROUND: f32 = 10.0;
        let palette = palette(window, cx);
        let at = self.at.get();
        let items = self.items.iter().map(|(pick, focus)| {
            let (pick, (name, shown)) = (*pick, pick.look());
            let (text, mark) = if pick == Pick::Delete {
                (gpui::rgb(RED).into(), gpui::rgb(RED).into())
            } else {
                (palette.high(), palette.dim())
            };
            let run = self.run.clone();
            pressable(name, name)
                .role(Role::MenuItem)
                .track_focus(focus)
                .relative()
                .w_full()
                .gap(px(8.0))
                .py(px(6.0))
                .px(px(8.0))
                .rounded(px(RADIUS))
                .text_size(px(12.0))
                .text_color(text)
                .hover(|item| item.bg(filled(palette)))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .w(px(14.0))
                        .text_color(mark)
                        .child(icon(shown, 12.0)),
                )
                .child(label(name))
                .children(own_ring(is_ringed(focus, window, cx), RADIUS, 0.0))
                .on_click(cx.listener(move |_, _, window, cx| {
                    cx.emit(DismissEvent);
                    // After the menu gave the keyboard back.
                    let run = run.clone();
                    window.defer(cx, move |window, cx| run(pick, window, cx));
                }))
        });
        let items: Vec<_> = items.collect();
        let shadow = |alpha, down, blur| {
            let color = gpui::black().opacity(alpha);
            cast(color, [0.0, down], blur, 0.0)
        };
        let button = self.at.clone();
        let height = ITEM * self.items.len() as f32 + AROUND;
        let place = place(at, height, window);
        let comes = Animation::new(COMES).with_easing(curve(easing::STANDARD));
        div()
            .id("actions")
            .role(Role::Menu)
            .track_focus(&self.focus)
            .occlude()
            .absolute()
            .right(relative(1.0 - at.right() / window.viewport_size().width))
            .min_w(px(180.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.card))
            .shadow(vec![shadow(0.5, 10.0, 28.0), shadow(0.3, 2.0, 6.0)])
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
                place.put(menu.opacity(time), 4.0 * (1.0 - time))
            })
    }
}
