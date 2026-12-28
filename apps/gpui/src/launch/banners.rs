//! The bars under the title bar: that the system's keychain didn't take the
//! sign-in (`layout/keychain-warning-banner.tsx`), and that an update is ready
//! (`layout/update-ready-banner.tsx`).

use std::time::Duration;

use fleetify_host::updates::{LATER, RESTART};
use fleetify_viewmodel::account::NOT_KEPT;
use gpui::{div, prelude::*, px, relative, App, Div, Entity, FontWeight, Hsla, SharedString};
use gpui::{Stateful, Window};

use super::{Launch, Screen};
use crate::assets::Icon;
use crate::settings::parts::{filled, line};
use crate::theme::{cast, hsla, Palette};
use crate::title_bar;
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
    let launch = launch.clone();
    let dismiss = window.with_id("not kept", |window| {
        plain("Dismiss", palette, window, cx).on_click(move |_, _, cx| {
            launch.update(cx, |launch, cx| {
                launch.is_not_kept = false;
                cx.notify();
            });
        })
    });
    let says = says(palette).child(paragraph(NOT_KEPT));
    Some(
        bar(Icon::CircleAlert, error, palette)
            .child(says)
            .child(dismiss),
    )
}

/// Offers the update that is ready: under the title bar and the other bar, or
/// afloat where the app has no place for it.
pub fn update(
    launch: &Entity<Launch>,
    is_afloat: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Option<Div> {
    let (offer, error, updates) = {
        let launch = launch.read(cx);
        if matches!(launch.screen, Screen::Splash) {
            return None;
        }
        let standing = &launch.updates;
        let updates = launch.updater();
        (standing.offer()?, standing.error.clone(), updates)
    };
    let (sign, tone) = match error {
        Some(_) => (Icon::CircleAlert, hsla(palette.theme.color.error.text)),
        None => (Icon::CircleArrowDown, palette.med()),
    };
    // In one paragraph, so that a long reason wraps after the offer.
    let text = match error {
        Some(why) => format!("{offer}  {why}"),
        None => offer,
    };
    let [restart, later] = window.with_id("update", |window| {
        let puts_off = updates.clone();
        [
            strong(RESTART, palette, window, cx).on_click(move |_, _, _| updates.restart()),
            plain(LATER, palette, window, cx).on_click(move |_, _, _| puts_off.put_off()),
        ]
    });
    let bar = bar(sign, tone, palette)
        .child(says(palette).child(paragraph(text)))
        .child(restart)
        .child(later);
    if !is_afloat {
        return Some(bar);
    }
    let shadow = cast(gpui::black().opacity(0.25), [0.0, 4.0], 12.0, 0.0);
    Some(
        div()
            .absolute()
            .top(px(title_bar::HEIGHT))
            .left_0()
            .right_0()
            // Only the card takes clicks.
            .child(bar.shadow(vec![shadow]).occlude()),
    )
}

fn bar(sign: Icon, tone: Hsla, palette: Palette) -> Div {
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
        .child(div().flex_none().text_color(tone).child(icon(sign, 14.0)))
}

fn says(palette: Palette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(12.0))
        .line_height(relative(1.5))
        .text_color(palette.high())
}

/// The button that the bar is there for.
fn strong(
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let fill = filled(palette);
    button(name, fill, palette.high(), palette, window, cx)
}

fn plain(name: &'static str, palette: Palette, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    const FADES: Duration = Duration::from_millis(80);
    window.with_id(name, |window| {
        let hover = Hover::of("hover", window, cx);
        let (fill, text) = if hover.is_on(cx) {
            (palette.srf(), palette.high())
        } else {
            (palette.srf().opacity(0.0), palette.med())
        };
        let fill = faded("fill", fill, FADES, window, cx);
        let text = faded("text", text, FADES, window, cx);
        button(name, fill, text, palette, window, cx).on_hover(hover.listen())
    })
}

fn button(
    name: &'static str,
    fill: Hsla,
    text: Hsla,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let named = SharedString::from(name);
    ringed(pressable(name, named.clone()), name, 7.0, window, cx)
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
        .child(label(named))
}
