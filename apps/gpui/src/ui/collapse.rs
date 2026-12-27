//! A part that folds away (`ui/collapse.tsx`).

use std::time::Duration;

use fleetify_tokens::motion::easing;
use gpui::{div, prelude::*, px, AnyElement, App, ElementId, Window};
use gpui_base::motion::{transition, MotionReveal};

use crate::ui::motion::over;

const HEIGHT: Duration = Duration::from_millis(300);
const FADE: Duration = Duration::from_millis(220);

/// Shows `content`, or folds it away: its height closes, and it fades and
/// moves up a little.
pub fn collapse(
    id: impl Into<ElementId>,
    open: bool,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = id.into();
    window.with_id(id.clone(), |window| {
        let target = if open { 1.0 } else { 0.0 };
        let height = transition("height", target, over(HEIGHT, easing::SNAP), window, cx);
        let lift = transition("lift", target, over(HEIGHT, easing::SNAP), window, cx);
        let opacity = transition("opacity", target, over(FADE, easing::EASE), window, cx);
        // Kept when it is closed: it then knows the height to open to.
        let content = div()
            .relative()
            .top(px(-4.0 * (1.0 - lift)))
            .opacity(opacity)
            .child(content);
        MotionReveal::new(id, height, content.into_any_element()).into_any_element()
    })
}
