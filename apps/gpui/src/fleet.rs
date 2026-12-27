//! What stands where Fleet would, in a build that comes without it
//! (`fleet/fleet-unavailable.tsx`).

use gpui::{div, prelude::*, px, relative, App, FontWeight, Window};

use crate::assets::Icon;
use crate::state::open_page;
use crate::theme::{hsla, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::text::{label, paragraph};

const DOWNLOAD: &str = "https://github.com/fleetifydev/fleetify/releases/latest";
const TITLE: &str = "Fleet is part of the official Fleetify app";
const ABOUT: &str = "This build runs your agents and sessions; Fleet, the orchestrator that \
                     plans and hands out work across them, comes with the official app.";

/// Says that this build has no Fleet, and where there is one.
pub fn unavailable(palette: Palette, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let strong = hsla(palette.theme.color.text.primary);
    let name = "Download the official app";
    let link = ringed(pressable("download", name), "download", 2.0, window, cx)
        .relative()
        .mt(px(4.0))
        .gap(px(6.0))
        .text_size(px(12.0))
        .text_color(strong)
        .child(icon(Icon::Download, 12.0))
        .child(
            div().relative().child(label(name)).child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(1.0))
                    .h(px(1.0))
                    .bg(strong),
            ),
        )
        .on_click(|_, _, cx| {
            open_page(DOWNLOAD, cx);
        });
    div()
        .max_w(px(420.0))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .p(px(24.0))
        .text_center()
        .text_size(px(13.0))
        .line_height(relative(1.5))
        .text_color(palette.low())
        .child(
            div()
                .text_size(px(15.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(strong)
                .child(label(TITLE)),
        )
        .child(paragraph(ABOUT).within(px(372.0)))
        .child(link)
}
