//! The parts the screens are drawn with, in the design's look
//! (docs/native/adr/0009-design-and-motion-tokens.md).

use gpui::{div, prelude::*, px, relative, Div};

use crate::theme::Palette;

pub mod actions;
pub mod body;
pub mod button;
pub mod collapse;
pub mod dashes;
pub mod dialog;
pub mod field;
pub mod follow;
mod frames;
pub mod glow;
pub mod held;
pub mod icon;
pub mod light;
pub mod logo;
pub mod mark;
pub mod math;
pub mod menu;
pub mod motion;
pub mod page;
pub mod picture;
pub mod rich;
pub mod scroll;
pub mod segments;
pub mod selection;
pub mod text;
pub mod tooltip;
pub mod trace;

/// Of a view's size, how far everything in it is moved right and down: nothing
/// to see, but what falls on half a pixel then goes to the next one, as in a
/// browser. GPUI would take the one before.
const HAIR: f32 = 0.000_02;

/// What a view's content goes into, all of it. Each view that GPUI caches needs
/// its own, because GPUI starts those on a whole pixel.
pub fn nudged() -> Div {
    div()
        .absolute()
        .size_full()
        .top(relative(HAIR))
        .left(relative(HAIR))
}

/// A group that Tab comes to in its turn: after what is around it (whose turn
/// is 0) and after the groups of a lower `nth`. Without one, Tab goes by what is
/// drawn first, so a control drawn over others would come after them.
pub fn in_turn(nth: isize) -> Div {
    div().tab_group().tab_index(nth)
}

/// Gives what it is in a height that GPUI leaves as it is. GPUI makes every
/// length a whole number of device pixels before it lays anything out, so the
/// parts of a pixel that rows have in a browser would add up to a shift. It
/// doesn't round proportions: this is a sliver of the wanted one.
pub fn strut(height: f32, scale: f32) -> Div {
    div()
        .flex_none()
        .w(px(1.0 / scale))
        .mr(px(-1.0 / scale))
        .aspect_ratio(1.0 / (height * scale))
}

/// A line that is as high as a browser makes it, to parts of a pixel. GPUI
/// rounds the height of a text up, which would add up from row to row.
pub fn high(height: f32, line: impl IntoElement, palette: Palette) -> Div {
    div()
        .flex()
        .min_w_0()
        .items_center()
        .child(strut(height, palette.scale))
        .child(div().flex_1().min_w_0().my(px(-2.0)).child(line))
}
