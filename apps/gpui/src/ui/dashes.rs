//! A dashed edge, with the dashes that a browser gives it. GPUI's own are
//! shorter.

use gpui::{canvas, point, prelude::*, px, Bounds, Hsla, PathBuilder, Pixels};

/// How long a dash is, and what is free after it.
const DASHES: [Pixels; 2] = [px(3.0), px(2.0)];

/// Gives `element` a dashed edge of one pixel, with corners of `radius`.
pub fn dashed<E: Styled + ParentElement>(element: E, radius: f32, color: Hsla) -> E {
    let radius = px(radius);
    let edge = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if let Ok(path) = around(bounds, radius).build() {
                window.paint_path(path, color);
            }
        },
    );
    // What is laid over an element starts inside its border.
    let out = px(-1.0);
    let edge = edge.absolute().top(out).right(out).bottom(out).left(out);
    element
        .relative()
        .rounded(radius)
        .border_1()
        .border_color(gpui::transparent_black())
        .child(edge)
}

/// The line along the middle of the edge.
fn around(bounds: Bounds<Pixels>, radius: Pixels) -> PathBuilder {
    let half = px(0.5);
    let start = bounds.origin + point(half, half);
    let end = bounds.bottom_right() - point(half, half);
    // More than half a side is as much as half, as with an element's own corners.
    let most = bounds.size.width.min(bounds.size.height) / 2.0;
    let radius = radius.min(most) - half;
    let mut path = PathBuilder::stroke(px(1.0)).dash_array(&DASHES);
    path.move_to(point(start.x + radius, start.y));
    let sides = [
        (
            point(end.x - radius, start.y),
            point(end.x, start.y + radius),
        ),
        (point(end.x, end.y - radius), point(end.x - radius, end.y)),
        (
            point(start.x + radius, end.y),
            point(start.x, end.y - radius),
        ),
        (
            point(start.x, start.y + radius),
            point(start.x + radius, start.y),
        ),
    ];
    for (side, turned) in sides {
        path.line_to(side);
        path.arc_to(point(radius, radius), px(0.0), false, true, turned);
    }
    path
}
