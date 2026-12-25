//! A light that goes round an edge while something is being written
//! (`border-trace` in `globals.css`).

use std::f32::consts::FRAC_PI_2;
use std::time::Duration;

use gpui::{
    canvas, div, point, prelude::*, px, Animation, AnimationExt as _, Bounds, Hsla, PathBuilder,
    Pixels, Point,
};

/// How long the light is, and what is dark after it.
const LIGHT: f32 = 120.0;
const DARK: f32 = 700.0;
const TAKES: Duration = Duration::from_millis(3200);

/// Goes into an element whose corners have this `radius`.
pub fn trace(radius: f32, color: Hsla) -> impl IntoElement {
    let goes = Animation::new(TAKES).repeat().with_max_fps(30.0);
    div()
        .absolute()
        .inset_0()
        .with_animation("trace", goes, move |edge, time| {
            let light = canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let way = Way::around(bounds, radius - 0.5);
                    // The first may have begun before the start of the way.
                    let mut from = time * (LIGHT + DARK) - (LIGHT + DARK);
                    while from < way.long() {
                        if let Some(path) = way.part(from.max(0.0), from + LIGHT) {
                            window.paint_path(path, color);
                        }
                        from += LIGHT + DARK;
                    }
                },
            );
            edge.child(light.size_full())
        })
}

/// The way along an edge, from its top left to the right: its points, and how
/// far each is from the start.
struct Way(Vec<(f32, Point<Pixels>)>);

impl Way {
    fn around(bounds: Bounds<Pixels>, radius: f32) -> Self {
        /// In how many straight lines a corner goes.
        const STEPS: u8 = 8;
        let half = px(0.5);
        let start = bounds.origin + point(half, half);
        let end = bounds.bottom_right() - point(half, half);
        let r = px(radius);
        // The middle of each corner, and where the way around it starts.
        let corners = [
            (point(end.x - r, start.y + r), -1.0),
            (point(end.x - r, end.y - r), 0.0),
            (point(start.x + r, end.y - r), 1.0),
            (point(start.x + r, start.y + r), 2.0),
        ];
        let mut way = Self(vec![(0.0, point(start.x + r, start.y))]);
        for (middle, turns) in corners {
            for step in 0..=STEPS {
                let turned = (turns + f32::from(step) / f32::from(STEPS)) * FRAC_PI_2;
                let (up, along) = turned.sin_cos();
                way.go_to(middle + point(r * along, r * up));
            }
        }
        way.go_to(point(start.x + r, start.y));
        way
    }

    fn go_to(&mut self, to: Point<Pixels>) {
        let Some(&(far, from)) = self.0.last() else {
            return;
        };
        let way = to - from;
        self.0
            .push((far + f32::from(way.x).hypot(f32::from(way.y)), to));
    }

    fn long(&self) -> f32 {
        self.0.last().map_or(0.0, |(far, _)| *far)
    }

    /// The line between two places on it.
    fn part(&self, from: f32, to: f32) -> Option<gpui::Path> {
        let mut path = PathBuilder::stroke(px(1.0));
        let mut is_begun = false;
        for pair in self.0.windows(2) {
            let [(near, start), (far, end)] = [pair[0], pair[1]];
            if far <= from || near >= to || far <= near {
                continue;
            }
            let at = |place: f32| {
                let along = (place - near) / (far - near);
                start + point((end.x - start.x) * along, (end.y - start.y) * along)
            };
            if !is_begun {
                path.move_to(at(from.max(near)));
                is_begun = true;
            }
            path.line_to(at(to.min(far)));
        }
        is_begun.then(|| path.build().ok()).flatten()
    }
}
