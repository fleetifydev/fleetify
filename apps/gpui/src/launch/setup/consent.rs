//! The questions about the user's privacy: two equal buttons, neither of them
//! picked for the user (`consent-widget.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::first_setup::words::Choice;
use gpui::{div, prelude::*, px, relative, App, Div, FontWeight, Window};
use gpui_base::motion::transition;

use super::kit::white;
use crate::theme::{hsla, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::motion::over;
use crate::ui::text::label;

pub fn consent(
    choices: &[Choice; 2],
    is_answered: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
    answer: impl Fn(bool, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let shown = if is_answered { 0.6 } else { 1.0 };
    let fades = over(Duration::from_millis(200), easing::EASE);
    let shown = transition("answered", shown, fades, window, cx);
    let buttons = choices.iter().map(|choice| {
        let (says, is_on) = (choice.says, choice.is_on);
        let answer = answer.clone();
        ringed(pressable(says, says), says, 8.0, window, cx)
            .flex_none()
            .justify_center()
            .py(px(9.0))
            .px(px(16.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(white(0.08))
            .bg(hsla(palette.theme.color.surface.secondary))
            .text_size(px(13.0))
            .line_height(relative(1.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(palette.high())
            .opacity(shown)
            .when(is_answered, |button| button.cursor_default())
            .when(!is_answered, |button| {
                button.on_click(move |_, window, cx| answer(is_on, window, cx))
            })
            .child(label(says))
    });
    let buttons: Vec<_> = buttons.collect();
    div()
        .flex()
        .flex_wrap()
        .gap(px(8.0))
        .mt(px(10.0))
        .children(buttons)
}
