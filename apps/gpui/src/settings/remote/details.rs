//! The end of what ssh wrote, folded away under what it means
//! (`settings/remote/error-details.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{div, prelude::*, px, relative, AnyElement, App, FontWeight, SharedString, Window};
use gpui_base::motion::transition;

use crate::assets::{mono, Icon};
use crate::settings::parts::line;
use crate::theme::palette;
use crate::ui::button::{pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::motion::over;
use crate::ui::rich::{rich, Look};
use crate::ui::text::label;

const TURNS: Duration = Duration::from_millis(120);

/// Nothing where ssh wrote nothing.
pub fn details(
    text: &str,
    is_open: bool,
    window: &mut Window,
    cx: &mut App,
    turn: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    if text.trim().is_empty() {
        return None;
    }
    let palette = palette(window, cx);
    let turned = if is_open { 90.0 } else { 0.0 };
    let turned = transition(
        "details-turn",
        turned,
        over(TURNS, easing::EASE),
        window,
        cx,
    );
    let button = ringed(pressable("details", "Details"), "details", 2.0, window, cx)
        .aria_expanded(is_open)
        .flex_none()
        .gap(px(3.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.dim())
        .child(label("Details"))
        .child(icon(Icon::ChevronRight, 12.0).turned(turned))
        .on_click(move |_, window, cx| turn(window, cx));
    let shown = is_open.then(|| {
        div()
            .id("output")
            .mt(px(6.0))
            .max_h(px(180.0))
            .overflow_y_scroll()
            .py(px(8.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(line(palette))
            .bg(palette.srf())
            .font_family(mono(cx))
            .text_size(px(11.5))
            .line_height(relative(1.5))
            .text_color(palette.med())
            .child(rich(vec![(
                SharedString::from(text.to_owned()),
                Look::default(),
            )]))
    });
    let shown = div()
        .mt(px(6.0))
        // It stands on a line of text.
        .child(div().flex().pt(px(1.0)).child(button))
        .children(shown);
    Some(shown.into_any_element())
}
