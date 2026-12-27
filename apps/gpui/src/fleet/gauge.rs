//! The round marks of the island: the fleet as rings, and the one beside a
//! fact.

use std::f32::consts::TAU;
use std::time::Duration;

use fleetify_client::protocol::WindowStatus;
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::fleet::island::{Counts, Mark};
use gpui::{
    canvas, div, fill, point, prelude::*, px, size, svg, AnyElement, App, Bounds, Div, Hsla,
    LineCap, PathBuilder, PathStyle, Pixels, Point, StrokeOptions, TimedTransformation,
    Transformation, Window,
};
use gpui_base::motion::transition;

use super::colored;
use crate::theme::Palette;
use crate::ui::motion::over;

/// How large the rings are, and the mark beside a fact.
pub const RINGS: f32 = 32.0;
const MARK: f32 = 18.0;
const RINGS_RADIUS: f32 = 14.0;
const RINGS_STROKE: f32 = 2.0;
const MARK_RADIUS: f32 = 6.5;
const MARK_STROKE: f32 = 1.6;

const ORANGE: u32 = 0x00ff_9f0a;
const RED: u32 = 0x00ff_453a;

const GROWS: Duration = Duration::from_millis(600);
const ALONG: CubicBezier = CubicBezier {
    x1: 0.2,
    y1: 0.8,
    x2: 0.2,
    y2: 1.0,
};
const TURNS: Duration = Duration::from_millis(1600);

/// A part of a circle, in turns from its top.
#[derive(Clone, Copy)]
struct Arc {
    from: f32,
    long: f32,
}

/// Lines of one width around the middle of a square.
#[derive(Clone, Copy)]
struct Pen {
    width: f32,
    cap: LineCap,
}

impl Pen {
    fn path(self) -> PathBuilder {
        let options = StrokeOptions {
            line_width: self.width,
            line_cap: self.cap,
            ..StrokeOptions::default()
        };
        PathBuilder::default().with_style(PathStyle::Stroke(options))
    }

    fn arc(self, middle: Point<Pixels>, radius: f32, arc: Arc, color: Hsla, window: &mut Window) {
        let at = |turn: f32| {
            let (sin, cos) = (turn * TAU).sin_cos();
            middle + point(px(radius * sin), px(-radius * cos))
        };
        let long = arc.long.min(1.0);
        if long <= 0.0 {
            // Of a round end nothing is left but the dot.
            if self.cap == LineCap::Round {
                let half = self.width / 2.0;
                let corner = at(arc.from) - point(px(half), px(half));
                let dot = Bounds::new(corner, size(px(self.width), px(self.width)));
                window.paint_quad(fill(dot, color).corner_radii(px(half)));
            }
            return;
        }
        let mut path = self.path();
        path.move_to(at(arc.from));
        // An arc can't end where it starts, so a circle is three of them.
        for part in 1..=3 {
            let to = at(arc.from + long * part as f32 / 3.0);
            path.arc_to(point(px(radius), px(radius)), px(0.0), false, true, to);
        }
        paint(path, color, window);
    }

    /// Lines from the middle on, each through points around it.
    fn lines(
        self,
        middle: Point<Pixels>,
        lines: &[&[(f32, f32)]],
        color: Hsla,
        window: &mut Window,
    ) {
        let mut path = self.path();
        for line in lines {
            for (nth, (x, y)) in line.iter().enumerate() {
                let at = middle + point(px(*x), px(*y));
                if nth == 0 {
                    path.move_to(at);
                } else {
                    path.line_to(at);
                }
            }
        }
        paint(path, color, window);
    }
}

fn paint(path: PathBuilder, color: Hsla, window: &mut Window) {
    match path.build() {
        Ok(path) => window.paint_path(path, color),
        Err(error) => tracing::debug!(%error, "couldn't draw a mark of the island"),
    }
}

/// A ring all around: a border is as smooth as an arc and cheaper.
fn track(across: f32, radius: f32, stroke: f32, color: Hsla) -> Div {
    let outer = radius + stroke / 2.0;
    div()
        .absolute()
        .inset(px(across / 2.0 - outer))
        .rounded_full()
        .border(px(stroke))
        .border_color(color)
}

/// How many of the fleet's agents run, wait for the user and failed, each as
/// its part of the ring, one after the other.
pub struct Rings([Arc; 3]);

impl Rings {
    /// They go to where `counts` has them.
    pub fn of(counts: Counts, window: &mut Window, cx: &mut App) -> Self {
        let all = counts.all().max(1) as f32;
        let mut from = 0.0;
        let parts = [
            ("running", counts.working),
            ("waiting", counts.needs),
            ("failed", counts.failed),
        ];
        Self(parts.map(|(name, count)| {
            let to = Arc {
                from,
                long: count as f32 / all,
            };
            from += to.long;
            // One that wasn't there comes at once.
            if count == 0 {
                return to;
            }
            window.with_id(name, |window| {
                let mut goes =
                    |id: &'static str, to: f32| transition(id, to, over(GROWS, ALONG), window, cx);
                Arc {
                    from: goes("from", to.from),
                    long: goes("long", to.long),
                }
            })
        }))
    }

    pub fn show(self, palette: Palette) -> Div {
        let colors = [palette.fg(0.88), colored(ORANGE), colored(RED)];
        let pen = Pen {
            width: RINGS_STROKE,
            cap: LineCap::Butt,
        };
        let arcs = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                for (arc, color) in self.0.into_iter().zip(colors) {
                    pen.arc(bounds.center(), RINGS_RADIUS, arc, color, window);
                }
            },
        );
        div()
            .absolute()
            .inset_0()
            .child(track(RINGS, RINGS_RADIUS, RINGS_STROKE, palette.fg(0.16)))
            .child(arcs.absolute().inset_0())
    }
}

/// Fleetify's three lines, true in the middle of the rings: the shape is heavy
/// on its left, so it stands a little to the right.
pub fn fleetify(color: Hsla) -> impl IntoElement {
    const LINES: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="-16.7 -16 32 32" fill="#000"><rect x="-5.3" y="-4.5" width="10.6" height="2.2" rx="1.1"/><rect x="-5.3" y="-1.1" width="7.4" height="2.2" rx="1.1" opacity=".85"/><rect x="-5.3" y="2.3" width="4.7" height="2.2" rx="1.1" opacity=".7"/></svg>"##;
    svg()
        .absolute()
        .inset_0()
        .size(px(RINGS))
        .data(LINES)
        .text_color(color)
}

/// The mark beside a fact: a share fills its circle, a time is a small clock.
pub fn fact_mark(mark: Mark, palette: Palette, window: &mut Window, cx: &mut App) -> Div {
    let is_face = matches!(mark, Mark::Wait | Mark::Run | Mark::Done);
    let ring = track(
        MARK,
        MARK_RADIUS,
        MARK_STROKE,
        palette.fg(if is_face { 0.5 } else { 0.16 }),
    );
    let ink = palette.high();
    let pen = Pen {
        width: if mark == Mark::Wait { 1.5 } else { MARK_STROKE },
        cap: LineCap::Round,
    };
    let within: AnyElement = match mark {
        Mark::Share(share, status) => {
            let to = share as f32 / 100.0;
            let long = transition("share", to, over(GROWS, ALONG), window, cx);
            let color = match status {
                WindowStatus::Ok => palette.fg(0.85),
                WindowStatus::Warning => colored(ORANGE),
                WindowStatus::Limited => colored(RED),
            };
            let arc = Arc { from: 0.0, long };
            on_it(move |middle, window| pen.arc(middle, MARK_RADIUS, arc, color, window))
        }
        Mark::Retry => turning(cx.reduce_motion()),
        Mark::Wait => on_it(move |middle, window| {
            let hands: [&[_]; 2] = [&[(0.0, 0.0), (0.0, -3.8)], &[(0.0, 0.0), (2.6, 1.6)]];
            pen.lines(middle, &hands, ink, window);
        }),
        Mark::Run => on_it(move |middle, window| {
            let hands: [&[_]; 2] = [&[(0.0, 0.0), (0.0, -4.0)], &[(0.0, 0.0), (-2.4, -1.8)]];
            pen.lines(middle, &hands, ink, window);
        }),
        Mark::Done => on_it(move |middle, window| {
            pen.lines(
                middle,
                &[&[(-2.8, 0.2), (-0.8, 2.2), (3.0, -2.0)]],
                ink,
                window,
            );
        }),
    };
    div()
        .relative()
        .flex_none()
        .size(px(MARK))
        .child(ring)
        .child(within)
}

fn on_it(draws: impl Fn(Point<Pixels>, &mut Window) + 'static) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| draws(bounds.center(), window),
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// The arc of an agent that tries again. The graphics card turns it.
fn turning(is_still: bool) -> AnyElement {
    let around = TAU * MARK_RADIUS;
    let arc = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="18" height="18" viewBox="-9 -9 18 18" fill="none"><circle r="{MARK_RADIUS}" stroke="#000" stroke-width="{MARK_STROKE}" stroke-linecap="round" stroke-dasharray="{} {around}"/></svg>"##,
        around * 0.3
    );
    let arc = svg()
        .absolute()
        .inset_0()
        .size(px(MARK))
        .data(arc.as_bytes())
        .text_color(colored(ORANGE));
    if is_still {
        return arc.into_any_element();
    }
    let turns = TimedTransformation::rotation(TURNS, Transformation::default());
    arc.with_timed_transformation(turns).into_any_element()
}
