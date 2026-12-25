//! How an agent stands in the list that `@` opens under the map
//! (`chat-input.tsx`).

use std::time::Duration;

use gpui::{div, prelude::*, px, svg, AnyElement, Hsla, TimedTransformation, Transformation};

use super::{colored, AMBER};
use crate::theme::Palette;

/// The sign for a session's `status`, 14 px across at most.
pub(crate) fn mention_sign(status: &str, palette: Palette) -> AnyElement {
    let row = || div().flex().gap(px(2.0));
    match status {
        "running" => {
            let dot = || div().size(px(3.0)).rounded_full().bg(palette.high());
            row().children([dot(), dot(), dot()]).into_any_element()
        }
        "waiting" => {
            let bar = || {
                let bar = div().w(px(2.5)).h(px(7.0)).rounded(px(2.0));
                bar.bg(colored(AMBER))
            };
            row().children([bar(), bar()]).into_any_element()
        }
        "starting" => {
            let turns = TimedTransformation::rotation(
                Duration::from_millis(1200),
                Transformation::default(),
            );
            let ring = dashed(1.5, r#"stroke-dasharray="3 2" stroke-linecap="round""#);
            ring(palette.fg(0.45))
                .with_timed_transformation(turns)
                .into_any_element()
        }
        _ => dashed(1.4, r#"stroke-dasharray="2.5 2.5""#)(palette.fg(0.22)).into_any_element(),
    }
}

fn dashed(stroke: f32, dashes: &str) -> impl FnOnce(Hsla) -> gpui::Svg {
    let data = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10" fill="none"><circle cx="5" cy="5" r="3.5" stroke="#000" stroke-width="{stroke}" {dashes}/></svg>"##
    );
    move |color| {
        let ring = svg().data(data.as_bytes()).flex_none().size(px(10.0));
        ring.text_color(color)
    }
}
