//! A light that runs over words and over the app's mark while something goes on
//! (`.thinking-shimmer-text`, `.logo-glow`).

use std::time::Duration;

use gpui::{
    div, prelude::*, px, relative, svg, Animation, AnimationExt as _, AnyElement, App, Hsla,
    SharedString,
};

use crate::theme::{mixed, Palette};
use crate::ui::text::label;

/// It runs over the words twice in this time.
const RUNS: Duration = Duration::from_millis(2700);
/// How wide it is, where the words are 1 wide.
const WIDE: f32 = 0.48;
/// In how many parts it is drawn, each as bright all over.
const PARTS: u8 = 16;
/// How often it is drawn in a second.
const FRAMES: f32 = 30.0;

/// `says` on a line, its letters `spacing` ems apart, with the light over it.
pub fn lit(says: impl Into<SharedString>, spacing: f32, palette: Palette, cx: &App) -> AnyElement {
    let says = says.into();
    let text = &palette.theme.color.text;
    let words = div()
        .flex()
        .min_w_0()
        .text_color(palette.ghost())
        .child(label(says.clone()).spacing(spacing).cut());
    if cx.reduce_motion() {
        return words.into_any_element();
    }
    let bright = mixed(text.ghost, text.primary, 0.55);
    let light = move |time: f32| {
        // Its middle. It comes in from the left, and goes twice as far as the
        // words are wide.
        let middle = (time * 4.0) % 2.0 - WIDE / 2.0;
        let part = WIDE / f32::from(PARTS);
        (0..PARTS).filter_map({
            let says = says.clone();
            move |nth| {
                let along = (f32::from(nth) + 0.5) / f32::from(PARTS);
                let left = middle + (along - 0.5) * WIDE - part / 2.0;
                let (from, to) = (left.max(0.0), (left + part).min(1.0));
                let wide = to - from;
                (wide > 0.0).then(|| {
                    let words = div()
                        .absolute()
                        .top_0()
                        .left(relative(-from / wide))
                        .w(relative(1.0 / wide))
                        .flex()
                        .child(label(says.clone()).spacing(spacing).cut());
                    div()
                        .absolute()
                        .top_0()
                        .h_full()
                        .left(relative(from))
                        .w(relative(wide))
                        .overflow_hidden()
                        .text_color(bright)
                        .opacity(1.0 - (2.0 * along - 1.0).abs())
                        .child(words)
                })
            }
        })
    };
    let animation = Animation::new(RUNS).repeat().with_max_fps(FRAMES);
    let over = div().absolute().inset_0();
    div()
        .relative()
        .flex()
        .min_w_0()
        .child(words)
        .child(over.with_animation("light", animation, move |over, time| {
            over.children(light(time))
        }))
        .into_any_element()
}

/// The app's mark, `size` px wide, whose lines light up one after the other.
pub fn glowing_mark(size: f32, color: Hsla, cx: &App) -> AnyElement {
    const TAKES: f32 = 1.9;
    /// How far down each line is, and how long.
    const LINES: [(&str, u8); 3] = [("4", 18), ("10.5", 11), ("17", 7)];
    let line = move |nth: usize| {
        let (down, long) = LINES[nth];
        let shape = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect x="3" y="{down}" width="{long}" height="3" rx="1.5" fill="#000"/></svg>"##
        );
        svg()
            .data(shape.as_bytes())
            .absolute()
            .inset_0()
            .size(px(size))
            .text_color(color)
    };
    let mark = div().relative().flex_none().size(px(size));
    if cx.reduce_motion() {
        let lines = [1.0, 0.85, 0.7].into_iter().enumerate();
        return mark
            .children(lines.map(|(nth, seen)| line(nth).opacity(seen)))
            .into_any_element();
    }
    let animation = Animation::new(Duration::from_secs_f32(TAKES));
    let animation = animation.repeat().with_max_fps(FRAMES);
    mark.with_animation("glow", animation, move |mark, time| {
        mark.children((0..LINES.len()).map(|nth| {
            let past = (time - 0.16 * nth as f32 / TAKES).rem_euclid(1.0);
            let lit = (1.0 - (std::f32::consts::TAU * past).cos()) / 2.0;
            line(nth).opacity(0.4 + 0.6 * lit)
        }))
    })
    .into_any_element()
}
