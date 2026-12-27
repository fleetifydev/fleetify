//! Text fields with none of a look of their own.

use gpui::{div, prelude::*, px, Context, Entity, Hsla, SharedString, Window};
use gpui_base::input::{
    IndentInline, Input, InputEditorStyle, InputState, OutdentInline, Textarea, TextareaState,
    WrappingIndent,
};

use crate::theme::Palette;

/// What GPUI leaves free after the lines of an [`area`].
pub const FREE: f32 = 10.0;

/// The state of a one-line field that shows `hint` while it is empty.
pub fn field<V: 'static>(
    hint: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let hint = hint.into();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(hint)
            .context_menu(false)
    })
}

/// The state of a field of several lines. A line that is too long goes on at
/// the field's edge, however far in it starts.
pub fn area(window: &mut Window, cx: &mut Context<TextareaState>) -> TextareaState {
    let mut area = TextareaState::new(window, cx).context_menu(false);
    area.set_wrapping_indent(WrappingIndent::None, window, cx);
    area
}

/// The field of several lines itself. Its lines are as long as what it is in.
/// Tab leaves it, as it does in a browser.
pub fn show_area(area: &Entity<TextareaState>) -> impl IntoElement {
    div()
        .mr(px(-FREE))
        .capture_action(|_: &IndentInline, window, cx| {
            cx.stop_propagation();
            window.focus_next(cx);
        })
        .capture_action(|_: &OutdentInline, window, cx| {
            cx.stop_propagation();
            window.focus_prev(cx);
        })
        .child(Textarea::new(area))
}

/// The one-line field itself, in the colours of the theme that is on.
pub fn show<V: 'static>(
    field: &Entity<InputState>,
    palette: Palette,
    cx: &mut Context<V>,
) -> impl IntoElement {
    hinted(field, palette.ghost(), palette, cx)
}

/// The same, with a hint in the color `hint`.
pub fn hinted<V: 'static>(
    field: &Entity<InputState>,
    hint: Hsla,
    palette: Palette,
    cx: &mut Context<V>,
) -> impl IntoElement {
    field.update(cx, |field, _| {
        field.set_editor_style(InputEditorStyle {
            foreground: palette.high(),
            muted_foreground: hint,
            caret: palette.high(),
            selection: palette.fg(0.2),
            ..InputEditorStyle::default()
        });
    });
    // GPUI's baseline is a pixel under a browser's.
    div().relative().top(px(-1.0)).child(Input::new(field))
}
