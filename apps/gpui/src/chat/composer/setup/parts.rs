//! What the row over the composer and its menus are made of (`Chip`, `Menu`
//! and `MenuRow` in `chat/session-toolbar.tsx`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    canvas, deferred, div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, App,
    Bounds, Div, ElementId, Entity, FontWeight, Hsla, MouseButton, Pixels, SharedString, Stateful,
    Window,
};
use gpui_base::input::InputState;

use crate::assets::Icon;
use crate::settings::parts::line;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{faded, own_focus, pressable};
use crate::ui::field::hinted;
use crate::ui::icon::icon;
use crate::ui::motion::{over, Hover};
use crate::ui::text::{label, lettered};
use crate::ui::tooltip::titled;

const CHANGES: Duration = Duration::from_millis(120);
const TURNS: Duration = Duration::from_millis(150);
const ROW_CHANGES: Duration = Duration::from_millis(100);
const COMES: Duration = Duration::from_millis(140);
/// How high a menu can be, and how much of the window at the most.
const HIGHEST: (f32, f32) = (420.0, 0.6);
pub const TEXT: f32 = 11.5;

/// Something to press that shows nothing of the keyboard, as today's don't.
/// Tab passes it by unless it `is_enabled`. The keyboard stays where it is
/// when the mouse presses it.
pub fn quiet(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (id, name) = (id.into(), name.into());
    window.with_id(id.clone(), |window| {
        let focus = own_focus("focus", window, cx).tab_stop(is_enabled);
        pressable(id, name)
            .track_focus(&focus)
            .when(!is_enabled, |button| button.cursor_default())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    })
}

/// How a chip is.
#[derive(Clone, Copy)]
pub struct Is {
    pub open: bool,
    pub enabled: bool,
    /// Whether it opens a menu, which its arrow says.
    pub opens: bool,
}

impl Is {
    pub const PLAIN: Self = Self {
        open: false,
        enabled: true,
        opens: false,
    };
}

/// The colour of a chip that `is` like this, which fades under the pointer.
pub fn wash(is: Is, hover: &Hover, palette: Palette, window: &mut Window, cx: &mut App) -> Hsla {
    let strength = match is {
        Is { open: true, .. } => 0.10,
        Is { enabled: true, .. } if hover.is_on(cx) => 0.06,
        _ => 0.0,
    };
    faded("wash", palette.fg(strength), CHANGES, window, cx)
}

/// A chip of the row, to put its parts in.
pub fn chip(
    id: &'static str,
    name: impl Into<SharedString>,
    title: Option<SharedString>,
    is: Is,
    parts: Vec<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let palette = palette(window, cx);
    window.with_id(id, |window| {
        let hover = Hover::of("hover", window, cx);
        let wash = wash(is, &hover, palette, window, cx);
        let turned = if is.open { 180.0 } else { 0.0 };
        let turned =
            gpui_base::motion::transition("arrow", turned, over(TURNS, easing::EASE), window, cx);
        let arrow = is.opens.then(|| {
            div()
                .ml(px(-1.0))
                .text_color(palette.dim())
                .child(icon(Icon::ChevronDown, 10.0).turned(turned))
        });
        let chip = quiet(id, name, is.enabled, window, cx);
        let chip = match title {
            Some(title) => titled(chip, title),
            None => chip,
        };
        chip.flex_none()
            .gap(px(5.0))
            .h(px(24.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .bg(wash)
            .text_size(px(TEXT))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .when(!is.enabled, |chip| chip.opacity(0.5))
            .on_hover(hover.listen())
            .children(parts)
            .children(arrow)
    })
}

/// A chip's icon.
pub fn mark(which: Icon, color: Hsla) -> AnyElement {
    div()
        .flex_none()
        .text_color(color)
        .child(icon(which, 11.0))
        .into_any_element()
}

/// A menu over a chip, which goes into the element that the chip is in. `at`
/// keeps where it is.
pub fn menu(
    id: &'static str,
    width: f32,
    content: impl IntoElement,
    at: &Rc<Cell<Bounds<Pixels>>>,
    palette: Palette,
    window: &Window,
) -> impl IntoElement {
    let (most, part) = HIGHEST;
    let highest = most.min(f32::from(window.viewport_size().height) * part);
    let at = at.clone();
    let place = canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ())
        .absolute()
        .inset_0();
    let shadow = cast(gpui::black().opacity(0.35), [0.0, -14.0], 36.0, 0.0);
    let surface = div()
        .relative()
        .occlude()
        .w(px(width))
        .rounded(px(8.0))
        .border_1()
        .border_color(line(palette))
        .bg(hsla(palette.theme.color.surface.popover))
        .shadow(vec![shadow])
        .text_color(palette.high())
        .child(place)
        .child(
            div()
                .id(id)
                .max_h(px(highest - 2.0))
                .overflow_y_scroll()
                .child(content),
        );
    let coming = Animation::new(COMES).with_easing(curve(easing::EASE_OUT));
    deferred(
        lettered(div(), palette)
            .absolute()
            .left_0()
            .bottom(relative(1.0))
            .pb(px(6.0))
            .child(surface.with_animation(id, coming, |surface, time| {
                surface.opacity(time).top(px(4.0 * (1.0 - time)))
            })),
    )
    // Over the card with the last folder.
    .with_priority(1)
}

/// A row of a menu, which the pointer fills with this colour.
pub fn row(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    fill: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    window.with_id(id.clone(), |window| {
        let hover = Hover::of("hover", window, cx);
        let strength = if hover.is_on(cx) { 1.0 } else { 0.0 };
        let fill = faded("fill", fill.opacity(strength), ROW_CHANGES, window, cx);
        quiet(id, name, true, window, cx)
            .w_full()
            .bg(fill)
            .on_hover(hover.listen())
    })
}

/// Words of `size`, as heavy as this.
pub fn words(text: impl Into<SharedString>, size: f32, weight: FontWeight, color: Hsla) -> Div {
    div()
        .flex()
        .min_w_0()
        .text_size(px(size))
        .font_weight(weight)
        .text_color(color)
        .child(label(text).cut())
}

/// A menu's heading, in capitals.
pub fn heading(text: &str, size: f32, weight: FontWeight, spacing: f32, palette: Palette) -> Div {
    div()
        .flex()
        .text_size(px(size))
        .font_weight(weight)
        .text_color(palette.dim())
        .child(label(text.to_uppercase()).spacing(spacing / size))
}

/// A field with no box of its own.
pub fn bare<V: 'static>(
    field: &Entity<InputState>,
    size: f32,
    palette: Palette,
    cx: &mut gpui::Context<V>,
) -> Div {
    // What a browser gives a field that says nothing about its hint.
    let hint = palette.high().opacity(0.5);
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(size))
        .child(hinted(field, hint, palette, cx))
}
