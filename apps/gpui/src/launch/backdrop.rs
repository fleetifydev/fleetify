//! The light behind the screens before the app
//! (`onboarding/onboarding-backdrop.tsx`): three soft pools of it, which drift
//! slowly from side to side.

use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_tokens::motion::easing;
use gpui::{
    canvas, div, point, prelude::*, px, size, Animation, AnimationExt as _, App, Bounds, Context,
    Corners, Hsla, Pixels, RenderImage, Rgba, Window,
};
use image::{Frame, RgbaImage};

use crate::theme::{curve, hsla, palette, Palette};

/// A pool of light. Its measures are in hundredths of the window's longer side.
struct Pool {
    across: f32,
    /// Its middle, from the window's corner that is this far right and down.
    corner: (f32, f32),
    middle: (f32, f32),
    strength: f32,
    /// How long it takes from one end to the other, in seconds.
    takes: f32,
    /// Where it is at each end, and how large.
    ends: [((f32, f32), f32); 2],
}

const POOLS: [Pool; 3] = [
    Pool {
        across: 95.0,
        corner: (0.0, 0.0),
        middle: (-0.5, 7.5),
        strength: 0.16,
        takes: 24.0,
        ends: [((0.0, 0.0), 1.0), ((38.0, 10.0), 1.12)],
    },
    Pool {
        across: 85.0,
        corner: (1.0, 1.0),
        middle: (1.5, -0.5),
        strength: 0.13,
        takes: 30.0,
        ends: [((0.0, 0.0), 1.08), ((-36.0, -12.0), 0.94)],
    },
    // A faint one that crosses behind the content.
    Pool {
        across: 60.0,
        corner: (0.5, 0.5),
        middle: (0.0, 0.0),
        strength: 0.035,
        takes: 19.0,
        ends: [((-22.0, 4.0), 1.0), ((22.0, -4.0), 1.0)],
    },
];

/// So slow that more frames wouldn't show.
const FRAMES: f32 = 30.0;

impl Pool {
    /// Where it is after so many seconds, or while nothing moves.
    fn at(&self, seconds: Option<f32>, window: Bounds<Pixels>) -> Bounds<Pixels> {
        let ((right, down), scale) = match seconds {
            Some(seconds) => {
                let round = (seconds / self.takes) % 2.0;
                let along = curve(easing::EASE_IN_OUT)(1.0 - (1.0 - round).abs());
                let between = |from: f32, to: f32| from + (to - from) * along;
                let [((right, down), scale), ((to_right, to_down), to_scale)] = self.ends;
                (
                    (between(right, to_right), between(down, to_down)),
                    between(scale, to_scale),
                )
            }
            None => ((0.0, 0.0), 1.0),
        };
        let unit = window.size.width.max(window.size.height) / 100.0;
        let middle = window.origin
            + point(
                window.size.width * self.corner.0 + unit * (self.middle.0 + right),
                window.size.height * self.corner.1 + unit * (self.middle.1 + down),
            );
        let across = unit * self.across * scale;
        Bounds::centered_at(middle, size(across, across))
    }
}

pub struct Backdrop {
    /// When it began to move.
    since: Instant,
    /// Its lights, for a theme.
    lights: Option<(bool, [Arc<RenderImage>; 2])>,
}

impl Backdrop {
    pub fn new(since: Instant) -> Self {
        Self {
            since,
            lights: None,
        }
    }

    fn lights(&mut self, palette: Palette) -> [Arc<RenderImage>; 2] {
        let kept = self.lights.take().filter(|(dark, _)| *dark == palette.dark);
        let (_, lights) = self.lights.insert(kept.unwrap_or_else(|| {
            let color = &palette.theme.color;
            let faint = |out: f32| 1.0 - out;
            let lights = [
                light(hsla(color.brand), faint),
                light(hsla(color.text.page), faint),
            ];
            (palette.dark, lights)
        }));
        lights.clone()
    }
}

impl Render for Backdrop {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let [brand, text] = self.lights(palette(window, cx));
        let since = self.since;
        let moves = !cx.reduce_motion();
        let pools = move || {
            let seconds = moves.then(|| since.elapsed().as_secs_f32());
            let pool = |(nth, pool): (usize, &'static Pool)| {
                let light = if nth == 2 { &text } else { &brand }.clone();
                painted(pool.strength, move |bounds, window| {
                    paint(&light, pool.at(seconds, bounds), window);
                })
            };
            POOLS.iter().enumerate().map(pool).collect::<Vec<_>>()
        };
        let still = div().absolute().inset_0().overflow_hidden();
        if !moves {
            return still.children(pools()).into_any_element();
        }
        let always = Animation::new(Duration::from_secs(1)).repeat();
        still
            .with_animation("drift", always.with_max_fps(FRAMES), move |all, _| {
                all.children(pools())
            })
            .into_any_element()
    }
}

/// `radial-gradient(closest-side, …)`: how strong it is, by how far out of 1 it
/// is from the middle.
pub fn light(color: Hsla, strength: impl Fn(f32) -> f32) -> Arc<RenderImage> {
    /// GPUI makes it as large as it is needed.
    const PIXELS: u32 = 256;
    let byte = |part: f32| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
    let color = Rgba::from(color);
    let middle = PIXELS as f32 / 2.0;
    let image = RgbaImage::from_fn(PIXELS, PIXELS, |x, y| {
        let (across, down) = (x as f32 + 0.5 - middle, y as f32 + 0.5 - middle);
        let out = (across.hypot(down) / middle).min(1.0);
        // GPUI takes its images as BGRA.
        image::Rgba([
            byte(color.b),
            byte(color.g),
            byte(color.r),
            byte(strength(out)),
        ])
    });
    Arc::new(RenderImage::new(vec![Frame::new(image)]))
}

/// Paints over all of what it is in. The strength is a `div`'s: a `canvas` takes
/// none.
pub fn painted(
    strength: f32,
    paint: impl FnOnce(Bounds<Pixels>, &mut Window) + 'static,
) -> impl IntoElement {
    let paint = move |bounds, (), window: &mut Window, _: &mut App| paint(bounds, window);
    let all = canvas(|_, _, _| (), paint).size_full();
    div().absolute().inset_0().opacity(strength).child(all)
}

pub fn paint(image: &Arc<RenderImage>, at: Bounds<Pixels>, window: &mut Window) {
    let painted = window.paint_image(at, at, Corners::all(px(0.0)), image.clone(), 0, false);
    if let Err(error) = painted {
        tracing::debug!(%error, "couldn't draw a light");
    }
}
