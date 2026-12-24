//! What a button says of itself when the pointer rests on it. The React UI
//! leaves it to the browser (`title`), which draws the system's.

use gpui::{div, prelude::*, px, Context, Div, SharedString, Stateful, Window};

use crate::theme::{hsla, palette};
use crate::ui::text::{label, lettered};

struct Tooltip(SharedString);

/// Gives an element a tooltip.
pub fn titled(element: Stateful<Div>, title: impl Into<SharedString>) -> Stateful<Div> {
    let title = title.into();
    element.tooltip(move |_, cx| cx.new(|_| Tooltip(title.clone())).into())
}

impl Render for Tooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        lettered(div(), palette)
            .flex()
            .items_center()
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .bg(hsla(palette.theme.color.surface.popover))
            .border_1()
            .border_color(palette.fg(0.12))
            .text_size(px(11.5))
            .text_color(palette.med())
            .child(label(self.0.clone()))
    }
}
