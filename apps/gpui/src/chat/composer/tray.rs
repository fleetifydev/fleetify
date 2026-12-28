//! The line under the field: what the next message runs with, and the
//! branches the session works on (`git/branch-strip.tsx`).

use std::time::Duration;

use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::agents::models::effort_label;
use gpui::{div, prelude::*, px, Context, MouseButton, ScrollEvent, Window};

use super::run_panel::usage_ring;
use super::{noted, Composer};
use crate::theme::{hsla, Palette};
use crate::ui::button::{faded, pressable};
use crate::ui::motion::Hover;
use crate::ui::nudged;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

impl Composer {
    pub(super) fn tray(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // What the agents selected on the map run with is on their cards.
        let runs_with = (!self.has_target()).then(|| self.runs_with(palette, window, cx));
        let place = self.place(palette, window, cx);
        let line = nudged()
            .flex()
            .items_center()
            .gap(px(10.0))
            .pl(px(12.0))
            .pr(px(10.0))
            .children(runs_with)
            .children(place);
        div()
            .relative()
            .h(px(32.0))
            .border_t_1()
            .border_color(hsla(palette.theme.color.border.control))
            .child(line)
    }

    /// The button that says what runs the next message.
    fn runs_with(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_here = self.hub.is_none();
        let percent = if is_here {
            self.context(cx).percent()
        } else {
            0
        };
        let is_open = self.is_run_panel_open();
        window.with_id("runs-with", |window| {
            let quick = Duration::from_millis(150);
            let hover = Hover::of("hover", window, cx);
            let on = hover.is_on(cx);
            let rest = if on { palette.low() } else { palette.dim() };
            let rest = faded("rest", rest, quick, window, cx);
            let strong = if on { palette.high() } else { palette.med() };
            let strong = faded("strong", strong, quick, window, cx);
            let wash = palette.fg(if on { 0.04 } else { 0.0 });
            let wash = faded("wash", wash, quick, window, cx);
            let dot = || div().opacity(0.5).child(label("·"));
            let mode = self.choices.mode().filter(|_| is_here);
            let mode = mode.map(|mode| mode.word().into_owned());
            let effort = effort_label(self.choices.effort()).to_owned();
            let title = "Model, effort, permissions and usage";
            let button = pressable("runs-with", title);
            // With the panel open, its name would lie over it.
            let button = if is_open {
                button
            } else {
                titled(button, title)
            };
            let button = button
                .flex_none()
                .gap(px(5.0))
                .h(px(24.0))
                .ml(px(-6.0))
                .px(px(6.0))
                .rounded(px(6.0))
                .bg(wash)
                .text_size(px(sizes::S12))
                .text_color(rest)
                .on_hover(hover.listen())
                .child(
                    div()
                        .text_color(strong)
                        .child(label(self.choices.model.clone())),
                )
                .child(label(effort))
                .children(
                    mode.map(|mode| [dot(), div().child(label(mode))])
                        .into_iter()
                        .flatten(),
                )
                .when(percent > 0, |button| {
                    button
                        .child(dot())
                        .child(usage_ring(percent, 11.0, palette))
                        .child(label(format!("{percent}%")))
                })
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_run_panel(cx)))
                .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                    let by = event.delta.pixel_delta(px(20.0)).y;
                    if by != px(0.0) {
                        this.turn_effort(by > px(0.0), cx);
                        cx.stop_propagation();
                    }
                }));
            div()
                .relative()
                .flex_none()
                .children((is_open && is_here).then(|| noted(&self.opener)))
                .child(button)
        })
    }
}
