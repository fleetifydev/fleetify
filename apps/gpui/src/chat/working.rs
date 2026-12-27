//! The line under an answer that is being written
//! (`message/streaming-message.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::chat::working::{so_far, Working};
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, App, FontWeight, SharedString,
    Window,
};
use gpui_base::motion::transition;

use crate::assets::Icon;
use crate::chat::ink::{folded, Flow, Folding, Ink};
use crate::fleet::scene::unix_now;
use crate::theme::curve;
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::light::{glowing_mark, lit};
use crate::ui::motion::over;
use crate::ui::text::label;
use crate::ui::tooltip::titled;

const SWAPS: Duration = Duration::from_millis(260);
/// The most that shows at once of what the agent thinks.
const HIGHEST: f32 = 200.0;

/// Says what the agent does. A press shows what it thinks.
pub fn working(now: &Working, ink: &Ink, window: &mut Window, cx: &mut App) -> Flow {
    const KEY: &str = "working";
    let palette = ink.palette;
    let is_open = now.thinks.is_some() && ink.kept.is_open(KEY);
    let says = lit(now.says.clone(), -0.006, palette, cx);
    let says = div()
        .flex()
        .min_w_0()
        .max_w(px(460.0))
        .text_size(px(sizes::S13))
        .font_weight(FontWeight::MEDIUM)
        .child(says);
    let says = if cx.reduce_motion() {
        says.into_any_element()
    } else {
        // Each word comes in anew.
        let comes = Animation::new(SWAPS).with_easing(curve(easing::ARRIVE));
        let id = SharedString::from(format!("says {}", now.says));
        says.relative()
            .with_animation(id, comes, |says, time| {
                says.opacity(time).top(px(2.0 * (1.0 - time)))
            })
            .into_any_element()
    };
    let turned = transition(
        "working turn",
        if is_open { 90.0 } else { 0.0 },
        over(Duration::from_millis(150), easing::EASE),
        window,
        cx,
    );
    let opens = now.thinks.is_some().then(|| {
        div()
            .flex_none()
            .text_color(palette.ghost())
            .child(icon(Icon::ChevronRight, 11.0).turned(turned))
    });
    let took = now.since.and_then(|since| so_far(since, unix_now()));
    let facts: Vec<_> = now.steps.clone().into_iter().chain(took).collect();
    let facts = (!facts.is_empty()).then(|| {
        div()
            .flex_none()
            .text_size(px(sizes::S12))
            .text_color(palette.dim())
            .child(label(facts.join(" · ")).tabular())
    });
    let line = |line: gpui::Stateful<gpui::Div>| {
        line.flex()
            .min_w_0()
            .items_center()
            .gap(px(7.0))
            .child(glowing_mark(13.0, palette.high(), cx))
            .child(says)
            .children(opens)
            .children(facts)
    };
    let line = if now.thinks.is_some() {
        let title = if is_open {
            "Hide reasoning"
        } else {
            "Show reasoning"
        };
        let (kept, view) = (ink.kept.clone(), window.current_view());
        let button = Ink::held(pressable("working", title));
        let button = line(button).on_click(move |_, _, cx| {
            kept.turn(KEY.into());
            cx.notify(view);
        });
        titled(button, title).into_any_element()
    } else {
        line(div().id("working")).into_any_element()
    };
    let folding = Folding {
        height: Duration::from_millis(250),
        along: easing::EASE,
        fade: None,
    };
    let thinks = SharedString::from(now.thinks.clone().unwrap_or_default());
    let thinks = folded("thinks", is_open, folding, ink, window, cx, |ink, _, _| {
        let text = ink.plain(thinks, palette.dim());
        div()
            .id("thinks")
            .mt(px(7.0))
            .ml(px(2.0))
            .pl(px(11.0))
            .border_l_2()
            .border_color(ink.line())
            .max_h(px(HIGHEST))
            .overflow_y_scroll()
            .text_size(px(sizes::S12_5))
            .line_height(relative(1.65))
            .child(text)
            .into_any_element()
    });
    let whole = div()
        .max_w(px(640.0))
        .child(div().flex().child(line))
        .children(thinks);
    Flow::new(8.0, 8.0, whole)
}
