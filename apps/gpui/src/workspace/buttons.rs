//! The buttons at the end of a header that show what is open beside the page,
//! and the menu of what can be (`PanelViewMenu` in `chat/chat-view.tsx`).

use gpui::{
    canvas, div, prelude::*, px, Context, DismissEvent, Entity, MouseButton, Render, Window,
};

use super::menu::{open_menu, ViewMenu};
use super::{head_button, toggle};
use crate::assets::Icon;
use crate::state::AppState;
use crate::theme::palette;
use crate::ui::motion::Hover;
use crate::workspace::quick_menu::At;

/// Once something shows, it has them itself, and these are left out.
pub struct PanelButtons {
    state: Entity<AppState>,
    at: At,
    menu: Option<Entity<ViewMenu>>,
}

impl PanelButtons {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self {
            state,
            at: At::default(),
            menu: None,
        }
    }

    fn turn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.menu.take() {
            menu.update(cx, |_, cx| cx.emit(DismissEvent));
            return;
        }
        let menu = open_menu(&self.state, self.at.clone(), 6.0, true, window, cx);
        cx.subscribe(&menu, |this, closed, _: &DismissEvent, cx| {
            this.menu.take_if(|menu| *menu == closed);
            cx.notify();
        })
        .detach();
        self.menu = Some(menu);
    }
}

impl Render for PanelButtons {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let at = self.at.clone();
        let place = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
            .absolute()
            .inset_0();
        let hover = Hover::of("panel hover", window, cx);
        let dim = if hover.is_on(cx) {
            palette.dim()
        } else {
            palette.ghost()
        };
        let state = self.state.clone();
        let show = head_button("Show panel", Icon::PanelRight, 16.0, false, palette)
            .rounded_r(px(3.0))
            .on_click(move |_, _, cx| toggle(&state, cx))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| this.turn(window, cx)),
            );
        let more = head_button(
            "Open panel section",
            Icon::ChevronDown,
            13.0,
            false,
            palette,
        )
        .min_w(px(16.0))
        .w(px(16.0))
        .rounded_l(px(3.0))
        .text_color(dim)
        .on_click(cx.listener(|this, _, window, cx| this.turn(window, cx)));
        div()
            .id("panel buttons")
            .relative()
            .flex()
            .flex_none()
            .on_hover(hover.listen())
            .child(place)
            .child(show)
            .child(more)
    }
}
