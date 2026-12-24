//! A one-line text field with none of a look of its own.

use gpui::{div, prelude::*, px, Context, Entity, SharedString, Window};
use gpui_base::input::{Input, InputEditorStyle, InputState};

use crate::theme::Palette;

/// The state of a field that shows `hint` while it is empty.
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

/// The field itself, in the colours of the theme that is on.
pub fn show<V: 'static>(
    field: &Entity<InputState>,
    palette: Palette,
    cx: &mut Context<V>,
) -> impl IntoElement {
    field.update(cx, |field, _| {
        field.set_editor_style(InputEditorStyle {
            foreground: palette.high(),
            muted_foreground: palette.ghost(),
            caret: palette.high(),
            selection: palette.fg(0.2),
            ..InputEditorStyle::default()
        });
    });
    // GPUI's baseline is a pixel under a browser's.
    div().relative().top(px(-1.0)).child(Input::new(field))
}
