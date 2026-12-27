//! The frame of the pages that are one column which scrolls.

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, AnyElement, App, Div, Entity, Pixels, Window,
};

use crate::state::{AppState, PAGE_GAP};
use crate::theme::{curve, hsla, Palette};
use crate::ui::scroll::SmoothScroll;

/// How wide the whole page is.
pub fn page_width(state: &Entity<AppState>, window: &Window, cx: &App) -> Pixels {
    let state = state.read(cx);
    let sidebar = if state.sidebar_open {
        state.sidebar_width
    } else {
        0.0
    };
    window.viewport_size().width - px(sidebar + PAGE_GAP)
}

/// The column in the middle of a page.
pub struct Column {
    pub widest: f32,
    pub beside: f32,
    pub below: f32,
}

impl Column {
    /// How wide what is in it is.
    pub fn room(&self, state: &Entity<AppState>, window: &Window, cx: &App) -> Pixels {
        page_width(state, window, cx).min(px(self.widest)) - px(2.0 * self.beside)
    }

    pub fn show(&self, parts: Vec<AnyElement>) -> Div {
        div()
            .w_full()
            .max_w(px(self.widest))
            .mx_auto()
            .pt(px(4.0))
            .px(px(self.beside))
            .pb(px(self.below))
            .children(parts)
    }
}

/// A page that scrolls, under the strip that the window is moved by.
pub fn page(
    name: &'static str,
    scroll: &SmoothScroll,
    content: Div,
    palette: Palette,
    window: &mut Window,
    cx: &App,
) -> Div {
    const STRIP: f32 = 44.0;
    let area = scroll
        .area(name, window, cx)
        .child(content)
        // Its own padding is not in what scrolls.
        .child(div());
    let area = scroll.with_thumb(name, area, palette);
    div()
        .relative()
        .flex()
        .flex_col()
        .size_full()
        .bg(hsla(palette.theme.color.surface.card))
        .text_color(palette.high())
        .child(div().flex_none().h(px(STRIP)))
        .child(area.flex_1().min_h_0().w_full())
}

/// Has a page come up from `below`.
pub fn coming(name: &'static str, below: f32, page: Div) -> impl IntoElement {
    const COMES: Duration = Duration::from_millis(260);
    let comes = Animation::new(COMES).with_easing(curve(easing::ARRIVE));
    page.with_animation(name, comes, move |page, time| {
        page.opacity(time).top(px(below * (1.0 - time)))
    })
}
