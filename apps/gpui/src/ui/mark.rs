//! The marks that say what an agent does: the spinner, and Fleet's lines.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use fleetify_tokens::CubicBezier;
use gpui::{
    canvas, div, point, prelude::*, px, size, svg, Animation, AnimationExt as _, AnyElement, App,
    Bounds, ContentMask, Context, Hsla, IntoElement, Pixels, Render, SharedString,
    TextStyleRefinement, TimedTransformation, Transformation, TransformationMatrix, Window,
};

use crate::assets::Icon;
use crate::theme::curve;
use crate::ui::icon::paint_svg;

/// A turning arc on a faint ring (`ui/spinner.tsx`), `across` px wide, its
/// lines `stroke` wide on a grid of 16.
pub fn spinner(across: f32, stroke: f32, color: Hsla) -> impl IntoElement {
    let radius = 8.0 - stroke / 2.0 - 0.5;
    let around = std::f32::consts::TAU * radius;
    let ring = |more: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none"><circle cx="8" cy="8" r="{radius}" stroke="#000" stroke-width="{stroke}"{more}/></svg>"##
        )
    };
    let arc = ring(&format!(
        r#" stroke-linecap="round" stroke-dasharray="{} {around}""#,
        around * 0.28
    ));
    let whole = || svg().absolute().inset_0().size(px(across));
    div()
        .relative()
        .flex_none()
        .size(px(across))
        .child(
            whole()
                .data(ring("").as_bytes())
                .text_color(color.opacity(0.18)),
        )
        .child(
            whole()
                .data(arc.as_bytes())
                .text_color(color)
                .with_timed_transformation(TimedTransformation::rotation(
                    Duration::from_millis(900),
                    Transformation::default(),
                )),
        )
}

/// Lucide's turning arc, `across` px wide (`Loader2` with `animate-spin`).
pub fn loader(across: f32, color: Hsla) -> impl IntoElement {
    turning(Icon::LoaderCircle, across, color, Duration::from_secs(1))
}

/// A `mark` that goes round once in the time that it `takes`.
pub fn turning(mark: Icon, across: f32, color: Hsla, takes: Duration) -> impl IntoElement {
    svg()
        .path(mark.path(2.0))
        .flex_none()
        .size(px(across))
        .text_color(color)
        .with_timed_transformation(TimedTransformation::rotation(
            takes,
            Transformation::default(),
        ))
}

/// How far right each of Fleet's lines goes, and how high it is, on a grid of 24.
const FLEET_LINES: [(f32, f32); 3] = [(20.0, 5.5), (14.0, 12.0), (9.5, 18.5)];
const FLEET_LEFT: f32 = 4.0;
const FLEET_SIZE: f32 = 16.0;

/// While agents work, the lines go in and out one after the other.
const UNDERWAY: Duration = Duration::from_millis(2200);
const UNDERWAY_CURVE: CubicBezier = CubicBezier {
    x1: 0.45,
    y1: 0.0,
    x2: 0.55,
    y2: 1.0,
};
/// Under the pointer, they do it once.
const WAVE: Duration = Duration::from_millis(620);
const WAVE_CURVE: CubicBezier = CubicBezier {
    x1: 0.3,
    y1: 1.3,
    x2: 0.5,
    y2: 1.0,
};
const WAVE_DELAY: Duration = Duration::from_millis(60);

/// Fleet's mark at rest: three lines, in the colour of the text around it
/// (`.fleet-glyph`).
pub fn fleet_glyph(hovered: bool) -> AnyElement {
    let still = |lengths: [f32; 3]| {
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| paint_fleet(bounds, lengths, window, cx),
        )
        .flex_none()
        .size(px(FLEET_SIZE))
    };
    if hovered {
        let along = curve(WAVE_CURVE);
        let whole = WAVE + 2 * WAVE_DELAY;
        return div()
            .flex_none()
            .with_animation("wave", Animation::new(whole), move |glyph, time| {
                let lengths = [0, 1, 2].map(|nth| {
                    let past = whole.as_secs_f32() * time - WAVE_DELAY.as_secs_f32() * nth as f32;
                    let time = (past / WAVE.as_secs_f32()).clamp(0.0, 1.0);
                    keyframed(time, 0.4, 0.45, &along)
                });
                glyph.child(still(lengths))
            })
            .into_any_element();
    }
    div().flex_none().child(still([1.0; 3])).into_any_element()
}

/// Where Fleet's mark goes while agents work.
#[derive(Clone, Default)]
pub struct FleetPlace(Rc<Cell<Option<Placed>>>);

#[derive(Clone, Copy)]
struct Placed {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    color: Hsla,
}

impl FleetPlace {
    /// Leaves room for the mark, and notes where that is and in which colour.
    pub fn keep(&self) -> impl IntoElement {
        let place = self.0.clone();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                place.set(Some(Placed {
                    bounds,
                    mask: window.content_mask(),
                    color: window.text_style().color,
                }));
            },
        )
        .flex_none()
        .size(px(FLEET_SIZE))
    }
}

/// Fleet's mark while agents work. It goes over the view that keeps its place,
/// not into it: each of its frames draws the view it is in anew, and the sidebar
/// takes longer the more sessions there are.
pub struct FleetUnderway(FleetPlace);

impl FleetUnderway {
    pub fn new(place: FleetPlace) -> Self {
        Self(place)
    }
}

impl Render for FleetUnderway {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let place = self.0.clone();
        let along = curve(UNDERWAY_CURVE);
        // A line this small moves less than a pixel between two of these frames.
        let animation = Animation::new(UNDERWAY).repeat().with_max_fps(30.0);
        div()
            .absolute()
            .with_animation("underway", animation, move |over, time| {
                // The delays are a tenth of the period each.
                let lengths = [0.0, 0.1, 0.2]
                    .map(|delay| keyframed((time - delay).rem_euclid(1.0), 0.45, 0.62, &along));
                let place = place.0.clone();
                over.child(canvas(
                    |_, _, _| (),
                    move |_, (), window, cx| {
                        let Some(at) = place.get() else { return };
                        let colored = TextStyleRefinement {
                            color: Some(at.color),
                            ..Default::default()
                        };
                        window.with_text_style(Some(colored), |window| {
                            window.with_content_mask(Some(at.mask), |window| {
                                paint_fleet(at.bounds, lengths, window, cx);
                            });
                        });
                    },
                ))
            })
    }
}

/// From 1 to `low` at `turn`, and back. CSS eases each part of its own.
fn keyframed(time: f32, turn: f32, low: f32, along: &impl Fn(f32) -> f32) -> f32 {
    if time < turn {
        1.0 + (low - 1.0) * along(time / turn)
    } else {
        low + (1.0 - low) * along((time - turn) / (1.0 - turn))
    }
}

fn paint_fleet(bounds: Bounds<Pixels>, lengths: [f32; 3], window: &mut Window, cx: &mut App) {
    let scale = window.scale_factor();
    let grid = bounds.size.width / 24.0;
    for (nth, ((right, height), length)) in FLEET_LINES.into_iter().zip(lengths).enumerate() {
        let line = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2.1" stroke-linecap="round"><path d="M{FLEET_LEFT} {height}H{right}"/></svg>"##
        );
        let left = point(bounds.left() + grid * FLEET_LEFT, bounds.top()).scale(scale);
        let shortened = TransformationMatrix::unit()
            .translate(left)
            .scale(size(length, 1.0))
            .translate(left.map(|along| along * -1.0));
        let name = SharedString::from(format!("fleet-line-{nth}"));
        paint_svg(bounds, name, Some(line.as_bytes()), shortened, window, cx);
    }
}
