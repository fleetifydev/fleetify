//! What this page and its dialogs are made of. Their buttons change at once,
//! and none has a look of its own for the keyboard.

use gpui::{
    div, prelude::*, px, App, Context, DismissEvent, Div, ElementId, Entity, EventEmitter,
    FocusHandle, FontWeight, Hsla, SharedString, Stateful, Toggled, Window,
};
use gpui_base::input::InputState;

use crate::assets::Icon;
use crate::settings::parts::{line, small_text, strong_line};
use crate::settings::providers::kit::Boxed;
use crate::shell::Cancel;
use crate::theme::{cast, hsla, palette, Palette};
use crate::ui::button::{is_ringed, own_focus, own_ring, pressable};
use crate::ui::dialog::scrim;
use crate::ui::icon::icon;
use crate::ui::text::label;

/// `#ef4444`
pub const RED: u32 = 0xef_44_44;

/// The box of a field.
pub const FIELD: Boxed = Boxed {
    radius: 7.0,
    y: 7.0,
    x: 10.0,
    size: 13.0,
    is_mono: false,
    is_flat: false,
    is_lit: false,
};

/// Something to press, with corners of `radius` and a border as wide as this.
/// Tab passes it by unless it `is_enabled`.
pub fn press(
    name: impl Into<SharedString>,
    [radius, border]: [f32; 2],
    is_enabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let name = name.into();
    let id = ElementId::Name(name.clone());
    window.with_id(id.clone(), |window| {
        let focus = own_focus("focus", window, cx).tab_stop(is_enabled);
        let ring = own_ring(is_ringed(&focus, window, cx), radius, border);
        pressable(id, name)
            .track_focus(&focus)
            .relative()
            .flex_none()
            .rounded(px(radius))
            .children(ring)
            .when(!is_enabled, |button| button.cursor_default())
    })
}

/// One of a few values, or something to turn on.
pub fn segment(
    name: &'static str,
    is_on: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let (fill, text) = if is_on {
        (palette.high(), hsla(palette.theme.color.surface.card))
    } else {
        (palette.srf(), palette.med())
    };
    press(name, [7.0, 1.0], true, window, cx)
        .aria_toggled(if is_on { Toggled::True } else { Toggled::False })
        .py(px(5.0))
        .px(px(12.0))
        .border_1()
        .border_color(line(palette))
        .bg(fill)
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
        .child(label(name))
}

/// A row of them.
pub fn segments(all: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    div().flex().gap(px(6.0)).children(all)
}

/// An outline to press, called `name` and with these words in it.
pub fn outline(
    name: &'static str,
    words: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    press(name, [7.0, 1.0], true, window, cx)
        .justify_center()
        .py(px(5.0))
        .px(px(12.0))
        .border_1()
        .border_color(strong_line(palette))
        .text_size(px(12.0))
        .text_color(palette.med())
        .child(label(words))
}

/// The buttons at the end of a dialog. `does` is what the second one says, and
/// says while it `is_busy`.
pub fn buttons<V: Dialog>(
    does: [&'static str; 2],
    is_busy: bool,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Div {
    let palette = palette(window, cx);
    let cancel = outline("Cancel", "Cancel", palette, window, cx)
        .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
    let says = does[usize::from(is_busy)];
    // One button whatever it says, so that it keeps the keyboard.
    let agree = press("agree", [7.0, 0.0], true, window, cx)
        .aria_label(says)
        .py(px(6.0))
        .px(px(14.0))
        .bg(palette.high())
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(palette.theme.color.surface.card))
        .child(label(says))
        .on_click(cx.listener(|this, _, _, cx| this.agree(cx)));
    div()
        .flex()
        .justify_end()
        .gap(px(8.0))
        .child(cancel)
        .child(agree)
}

/// The words over a part of a form, which are this far apart.
pub fn over(name: impl Into<SharedString>, spacing: f32, palette: Palette) -> Div {
    div()
        .flex()
        .mb(px(5.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.med())
        .child(label(name).spacing(spacing))
}

/// Something that went wrong, in a box of its own.
pub fn error_box(text: SharedString, x: f32) -> Div {
    let red: Hsla = gpui::rgb(RED).into();
    small_text(text, red)
        .py(px(8.0))
        .px(px(x))
        .rounded(px(7.0))
        .bg(red.opacity(0.1))
}

/// A dialog of this page.
pub trait Dialog: Sized + EventEmitter<DismissEvent> + 'static {
    /// What its second button does.
    fn agree(&mut self, cx: &mut Context<Self>);

    /// Whether what it does goes on. It stays open for that long, to say what
    /// went wrong.
    fn is_busy(&self) -> bool;

    fn close(&mut self, cx: &mut Context<Self>) {
        if !self.is_busy() {
            cx.emit(DismissEvent);
        }
    }
}

/// What a dialog's title is, with the cross at its end.
pub fn title<V: Dialog>(
    words: impl IntoElement,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Div {
    let close = press("Close", [2.0, 0.0], true, window, cx)
        .text_color(palette.dim())
        .child(icon(Icon::X, 16.0))
        .on_click(cx.listener(|this, _, _, cx| this.close(cx)));
    div()
        .flex()
        .justify_between()
        .text_size(px(15.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(words)
        .child(close)
}

/// The whole of a dialog. It has the keyboard as `focus` until one of its
/// parts does.
pub fn dialog<V: Dialog>(
    width: f32,
    focus: &FocusHandle,
    parts: Div,
    window: &mut Window,
    cx: &mut Context<V>,
) -> impl IntoElement {
    let palette = palette(window, cx);
    let shadow = cast(gpui::black().opacity(0.4), [0.0, 20.0], 60.0, 0.0);
    let panel = div()
        .id("panel")
        .occlude()
        .w(px(width))
        .max_w_full()
        .max_h(window.viewport_size().height * 0.85)
        .overflow_y_scroll()
        .p(px(20.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(line(palette))
        .bg(hsla(palette.theme.color.surface.card))
        .shadow(vec![shadow])
        // A press on the panel isn't one on what is around it.
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(parts);
    scrim(panel)
        .track_focus(focus)
        .on_action(cx.listener(|this, _: &Cancel, _, cx| this.close(cx)))
        .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
}

pub fn show_field<V: 'static>(
    field: &Entity<InputState>,
    is_mono: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Div {
    let shape = Boxed { is_mono, ..FIELD };
    shape.show(field, palette, window, cx)
}
