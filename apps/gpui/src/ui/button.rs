//! Things to press.

use std::sync::Arc;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    deferred, div, prelude::*, px, App, Div, ElementId, FocusHandle, Global, Hsla, Role,
    SharedString, Stateful, WeakFocusHandle, Window,
};
use gpui_base::motion::transition;

use crate::theme::Palette;
use crate::ui::icon::IconView;
use crate::ui::motion::{over, Hover};
use crate::ui::tooltip::{titled, titled_by};

/// Something to press, with the mouse or from the keyboard. `name` is what a
/// screen reader says.
pub fn pressable(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .role(Role::Button)
        .aria_label(name)
}

/// A small icon button (`Ib` in the sidebar): 24 px, quiet until the pointer
/// is on it.
pub fn icon_button(
    id: impl Into<ElementId>,
    title: &'static str,
    icon: IconView,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    ringed(titled(pressable(id, title), title), title, 5.0, window, cx)
        .justify_center()
        .flex_none()
        .size(px(24.0))
        .rounded(px(5.0))
        .text_color(palette.dim())
        .hover(|style| style.bg(palette.srf()).text_color(palette.med()))
        .child(icon)
}

/// A colour that takes `duration` to become another, as a CSS transition of
/// one. A colour that isn't there is that colour with no alpha.
pub fn faded(
    id: &'static str,
    color: Hsla,
    duration: Duration,
    window: &mut Window,
    cx: &mut App,
) -> Hsla {
    transition(id, color, over(duration, easing::EASE), window, cx)
}

/// What a button's colours are at rest and under the pointer.
pub struct Fades {
    pub rest: Hsla,
    pub hovered: Hsla,
    pub background: Hsla,
    pub duration: Duration,
}

/// A button whose colours fade as the pointer comes and goes. It has to be in
/// an element of its own `id`, so that its state is.
pub fn fading(
    id: &'static str,
    title: impl Into<SharedString>,
    fades: &Fades,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let title = title.into();
    window.with_id(id, |window| {
        let hover = Hover::of("hover", window, cx);
        let on = hover.is_on(cx);
        let color = if on { fades.hovered } else { fades.rest };
        let background = fades.background.opacity(if on { 1.0 } else { 0.0 });
        let color = faded("color", color, fades.duration, window, cx);
        let background = faded("background", background, fades.duration, window, cx);
        // A press can change what the button says while its tooltip is on the way.
        let says = window.use_keyed_state("title", cx, |_, _| title.clone());
        says.update(cx, |says, _| says.clone_from(&title));
        let button = titled_by(pressable(id, title), move |cx| says.read(cx).clone());
        ringed(button, id, 0.0, window, cx)
            .justify_center()
            .flex_none()
            .text_color(color)
            .bg(background)
            .on_hover(hover.listen())
    })
}

/// The control that has the keyboard, and whether it came to it from the
/// keyboard.
struct Reached(WeakFocusHandle, bool);

impl Global for Reached {}

/// Whether `focus` shows its ring: CSS's `:focus-visible`. GPUI's own answer
/// changes when the pointer moves.
pub fn is_ringed(focus: &FocusHandle, window: &Window, cx: &mut App) -> bool {
    if !focus.is_focused(window) {
        return false;
    }
    if let Some(Reached(which, by_key)) = cx.try_global() {
        if which == focus {
            return *by_key;
        }
    }
    let by_key = window.last_input_was_keyboard();
    cx.set_global(Reached(focus.downgrade(), by_key));
    by_key
}

/// The focus handle of a control that has to know when it has the keyboard, for
/// its `track_focus`. Tab stops at it: of an element with a handle, GPUI asks
/// the handle and not the element.
pub fn own_focus(key: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> FocusHandle {
    let focus = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle().tab_stop(true));
    focus.read(cx).clone()
}

/// Something to press that gets a browser's own ring from the keyboard. `key`
/// is what no other in the view has; its corners are `radius`.
pub fn ringed(
    button: Stateful<Div>,
    key: impl Into<SharedString>,
    radius: f32,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let key = ElementId::NamedChild(Arc::new("focus".into()), key.into());
    let focus = own_focus(key, window, cx);
    let ring = own_ring(is_ringed(&focus, window, cx), radius, 0.0);
    button.track_focus(&focus).relative().children(ring)
}

/// Gives the keyboard back to a control, with the ring it had or without.
pub fn give_back(focus: &FocusHandle, ringed: bool, window: &mut Window, cx: &mut App) {
    cx.set_global(Reached(focus.downgrade(), ringed));
    focus.focus(window, cx);
}

/// The ring a browser itself puts around a control that has the keyboard, for
/// one whose CSS has none: 2 px, and a light one around it. It starts on the
/// control's border, or 1 px outside a control that has none. Goes into the
/// control, whose corners are `radius` and whose border is `border`.
pub fn own_ring(shown: bool, radius: f32, border: f32) -> Option<impl IntoElement> {
    // How far it is from the inside of the border, and from the outside.
    let start = border.max(1.0);
    let outside = start - border;
    let ring = move |out: f32| {
        div()
            .absolute()
            .inset(px(-out - start))
            .rounded(px(radius + outside + out))
    };
    shown.then(|| {
        let light = ring(1.0).border_1().border_color(gpui::white());
        let dark = ring(0.0).border_2().border_color(gpui::rgb(0x10_10_10));
        deferred(div().absolute().inset_0().child(light).child(dark))
    })
}

/// The ring of a control that has the keyboard: `outline: 2px` at an offset of
/// 1 px. Goes into the control, whose corners are `radius`.
pub fn focus_ring(shown: bool, radius: f32, palette: Palette) -> Option<impl IntoElement> {
    shown.then(|| {
        deferred(
            div()
                .absolute()
                .inset(px(-3.0))
                .rounded(px(radius + 3.0))
                .border_2()
                .border_color(palette.fg(0.35)),
        )
    })
}

/// Something to press with corners of `radius`, that gets a soft ring from
/// the keyboard: `0 0 0 2px` around it. It is in an element of its own ID.
pub fn soft_ring(
    button: Stateful<Div>,
    radius: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let focus = own_focus("focus", window, cx);
    let ring = is_ringed(&focus, window, cx).then(|| {
        deferred(
            div()
                .absolute()
                .inset(px(-2.0))
                .rounded(px(radius + 2.0))
                .border_2()
                .border_color(palette.fg(0.16)),
        )
    });
    button.track_focus(&focus).relative().children(ring)
}
