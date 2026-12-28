//! What can be opened in the workspace while nothing is
//! (`PanelLauncher` in `workspace/panel-views.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{
    div, prelude::*, px, Animation, AnimationExt as _, Context, Entity, FontWeight, Window,
};

use super::{icon_of, key_of, listed, note_of, WorkspacePanel};
use crate::state::AppState;
use crate::theme::{curve, hsla, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::motion::Hover;
use crate::ui::text::label;

const COMES: Duration = Duration::from_millis(320);

pub fn list(
    state: &Entity<AppState>,
    palette: Palette,
    window: &mut Window,
    cx: &mut Context<WorkspacePanel>,
) -> impl IntoElement {
    let line = hsla(palette.theme.color.border.subtle);
    let mut rows = Vec::new();
    for view in listed(state.read(cx)) {
        if view.starts_group() {
            let rule = div().h(px(1.0)).mx(px(10.0)).my(px(5.0)).bg(line);
            rows.push(rule.into_any_element());
        }
        let row = window.with_id(view.name(), |window| {
            let hover = Hover::of("hover", window, cx);
            let is_on = hover.is_on(cx);
            let note = note_of(view, state.read(cx)).map(|note| {
                div()
                    .min_w_0()
                    .text_size(px(13.5 * 0.87))
                    .text_color(palette.dim())
                    .child(label(note).cut())
            });
            let state = state.clone();
            let key = key_of(view).map(|key| {
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(if is_on {
                        palette.dim()
                    } else {
                        palette.ghost()
                    })
                    .child(label(key).spacing(0.04))
            });
            pressable("open", view.name())
                .w_full()
                .gap(px(11.0))
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .text_size(px(13.5))
                .text_color(palette.fg(0.9))
                .when(is_on, |row| row.bg(palette.fg(0.07)))
                .on_hover(hover.listen())
                .child(
                    div()
                        .flex_none()
                        .text_color(if is_on { palette.high() } else { palette.dim() })
                        .child(icon(icon_of(view), 16.0).stroke(1.75)),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .min_w_0()
                        .gap(px(8.0))
                        .child(div().flex_none().child(label(view.name())))
                        .children(note),
                )
                .children(key)
                .on_click(move |_, _, cx| {
                    state.update(cx, |state, cx| {
                        state.change_workspace(|workspace| workspace.open(view), cx);
                    });
                })
        });
        rows.push(row.into_any_element());
    }
    let comes = Animation::new(COMES).with_easing(curve(easing::SNAP));
    div()
        .flex()
        .justify_center()
        .size_full()
        .p(px(24.0))
        .pt(window.viewport_size().height * 0.18)
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(288.0))
                .max_w_full()
                .child(
                    div()
                        .px(px(10.0))
                        .pb(px(8.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.dim())
                        .child(label("Open in the panel")),
                )
                .children(rows)
                .relative()
                .with_animation("comes", comes, |list, time| {
                    list.opacity(time).top(px(8.0 * (1.0 - time)))
                }),
        )
}
