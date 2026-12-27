//! Says that the system's keychain didn't take the sign-in
//! (`layout/keychain-warning-banner.tsx`).

use std::time::Duration;

use fleetify_viewmodel::account::NOT_KEPT;
use gpui::{div, prelude::*, px, relative, App, Div, Entity, FontWeight, Window};

use super::Launch;
use crate::assets::Icon;
use crate::settings::parts::line;
use crate::theme::{hsla, Palette};
use crate::ui::button::{faded, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};

/// Goes under the app's title bar, over its whole width.
pub fn warning(
    launch: &Entity<Launch>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Option<Div> {
    if !launch.read(cx).is_not_kept {
        return None;
    }
    let error = hsla(palette.theme.color.error.text);
    let says = div()
        .flex_1()
        .min_w_0()
        .text_size(px(12.0))
        .line_height(relative(1.5))
        .text_color(palette.high())
        .child(paragraph(NOT_KEPT));
    let dismiss = window.with_id("not kept", |window| dismiss(launch, palette, window, cx));
    Some(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .mt(px(8.0))
            .mx(px(8.0))
            .py(px(6.0))
            .pl(px(12.0))
            .pr(px(6.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(line(palette))
            .bg(hsla(palette.theme.color.surface.sidebar))
            .child(
                div()
                    .flex_none()
                    .text_color(error)
                    .child(icon(Icon::CircleAlert, 14.0)),
            )
            .child(says)
            .child(dismiss),
    )
}

fn dismiss(
    launch: &Entity<Launch>,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    const FADES: Duration = Duration::from_millis(80);
    const NAME: &str = "Dismiss";
    let hover = Hover::of("hover", window, cx);
    let (fill, text) = if hover.is_on(cx) {
        (palette.srf(), palette.high())
    } else {
        (palette.srf().opacity(0.0), palette.med())
    };
    let fill = faded("fill", fill, FADES, window, cx);
    let text = faded("text", text, FADES, window, cx);
    let launch = launch.clone();
    ringed(pressable(NAME, NAME), NAME, 7.0, window, cx)
        .flex_none()
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(hsla(palette.theme.color.border.sidebar))
        .bg(fill)
        .text_size(px(11.5))
        .line_height(relative(1.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
        .on_hover(hover.listen())
        .on_click(move |_, _, cx| {
            launch.update(cx, |launch, cx| {
                launch.is_not_kept = false;
                cx.notify();
            });
        })
        .child(label(NAME))
}
