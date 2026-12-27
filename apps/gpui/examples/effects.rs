//! How the design's effects are drawn where GPUI has none of its own
//! (docs/native/adr/0009-design-and-motion-tokens.md): one of each, to look at
//! and to measure.
//!
//! ```sh
//! cargo run -p fleetify-gpui --example effects -- <folder with Geist's fonts>
//! ```
//!
//! The folder holds `Geist-400.ttf`, `Geist-500.ttf` and `Geist-600.ttf`: Geist
//! at these weights, with the family name `Geist Static` so that an installed
//! Geist isn't used instead. `effects.html` is the page to compare with; it
//! looks for them in `fonts/` next to it.
//!
//! A second argument keeps it drawing: `glow` moves a light all the time,
//! `stream` adds text sixty times a second. It then says how many frames a
//! second it draws.

use std::borrow::Cow;
use std::cell::Cell;
use std::f32::consts::TAU;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    canvas, div, fill, font, point, prelude::*, px, rgb, rgba, size, App, AssetSource, Bounds,
    BoxShadow, Context, Corners, FontWeight, Hsla, Pixels, Point, RenderImage, Rgba, SharedString,
    TextRenderingMode, TextRun, Window, WindowBounds, WindowOptions,
};
use image::{Frame, RgbaImage};

const PAGE: Rgba = Rgba {
    r: 20.0 / 255.0,
    g: 20.0 / 255.0,
    b: 22.0 / 255.0,
    a: 1.0,
};
const FAMILY: &str = "Geist Static";

#[derive(Clone, Copy, PartialEq)]
enum Motion {
    None,
    Glow,
    Stream,
}

/// In how many steps the ring turns once.
const RING_STEPS: usize = 60;

struct Effects {
    glow: Arc<RenderImage>,
    ring: Arc<RenderImage>,
    /// A label out of focus: a little, and more.
    unfocused: [Arc<RenderImage>; 2],
    /// The rows under the frosted panels, as blurred as each panel has them.
    rows: [Vec<Arc<RenderImage>>; 2],
    shadow: Arc<RenderImage>,
    motion: Motion,
    started: Instant,
    frames: Cell<u32>,
}

/// An image GPUI can draw, from a colour for each pixel's middle.
///
/// GPUI wants its bytes as BGRA with straight alpha.
fn drawn(width: u32, height: u32, at: impl Fn(f32, f32) -> Rgba) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![frame(width, height, at)]))
}

fn frame(width: u32, height: u32, at: impl Fn(f32, f32) -> Rgba) -> Frame {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let color = at(x as f32 + 0.5, y as f32 + 0.5);
        image::Rgba([byte(color.b), byte(color.g), byte(color.r), byte(color.a)])
    });
    Frame::new(image)
}

/// The rows of a chat, with their colours.
const ROWS: [(&str, u32); 4] = [
    (
        "Messages run up under the header and show through it",
        0xf0f0f0,
    ),
    ("faintly, blurred, rather than vanishing at once", 0x4ade80),
    ("so the eye can follow where the text goes", 0xf0f0f0),
    ("and nothing is cut off", 0xfb923c),
];

/// How far around a line its blurred image reaches.
const SPREAD: f32 = 40.0;

/// CSS's `saturate()` of one colour. It is linear, as a blur is, so what is
/// blurred can be saturated first.
fn saturated(color: Rgba, by: f32) -> Rgba {
    let gray = 0.213 * color.r + 0.715 * color.g + 0.072 * color.b;
    let push = |value: f32| (gray + (value - gray) * by).clamp(0.0, 1.0);
    Rgba {
        r: push(color.r),
        g: push(color.g),
        b: push(color.b),
        a: color.a,
    }
}

/// A 13px line of text as `filter: blur()` leaves it, drawn by GPUI's own SVG
/// renderer. Its top left corner is `SPREAD` up and left of the line's.
fn blurred(text: &str, color: Rgba, by: f32, cx: &App) -> Arc<RenderImage> {
    let (width, height) = (400.0 + 2.0 * SPREAD, 20.0 + 2.0 * SPREAD);
    let byte = |value: f32| (value * 255.0).round() as u8;
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">
<filter id="b" filterUnits="userSpaceOnUse" x="0" y="0" width="{width}" height="{height}" color-interpolation-filters="sRGB"><feGaussianBlur stdDeviation="{by}"/></filter>
<text x="{SPREAD}" y="{}" filter="url(#b)" font-family="{FAMILY}" font-size="13" fill="rgb({},{},{})">{text}</text></svg>"##,
        SPREAD + 14.0,
        byte(color.r),
        byte(color.g),
        byte(color.b),
    );
    cx.svg_renderer()
        .render_single_frame(svg.as_bytes(), 1.0)
        .expect("the SVG is well-formed")
}

/// Geist for GPUI's SVG renderer, which loads no fonts of the app's but the
/// two Zed ships, by these paths. An app draws its SVGs with resvg itself, and
/// a font list of its own.
struct Fonts(PathBuf);

impl AssetSource for Fonts {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        if path != "fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf" {
            return Ok(None);
        }
        Ok(Some(std::fs::read(self.0.join("Geist-400.ttf"))?.into()))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// One line of text, 20px high.
struct Line {
    text: &'static str,
    at: Point<Pixels>,
    size: f32,
    weight: FontWeight,
    /// CSS's `letter-spacing`, in `em`.
    spacing: f32,
}

const LINE_HEIGHT: f32 = 20.0;

impl Line {
    fn new(text: &'static str, x: f32, y: f32) -> Self {
        Self {
            text,
            at: point(px(x), px(y)),
            size: 13.0,
            weight: FontWeight::NORMAL,
            spacing: 0.0,
        }
    }

    fn styled(self, size: f32, weight: FontWeight, spacing: f32) -> Self {
        Self {
            size,
            weight,
            spacing,
            ..self
        }
    }

    /// Shapes the text as usual, then sets each glyph further along by the
    /// spaces before it. `color` gives a glyph's colour from how far along the
    /// line it is.
    fn paint(&self, color: impl Fn(f32) -> Hsla, window: &mut Window) {
        let mut face = font(FAMILY);
        face.weight = self.weight;
        let run = TextRun {
            len: self.text.len(),
            font: face,
            ..TextRun::default()
        };
        let size = px(self.size);
        let line =
            window
                .text_system()
                .shape_line(SharedString::from(self.text), size, &[run], None);
        // As Chromium does: whole ascents and descents, and the smaller half of
        // what the line height adds above the text.
        let above = f32::from(line.ascent).round();
        let below = f32::from(line.descent).round();
        let baseline = px(((LINE_HEIGHT - above - below) / 2.0).floor() + above);
        let glyphs = line
            .runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(move |glyph| (run.font_id, glyph)));
        for (nth, (font, glyph)) in glyphs.enumerate() {
            let along = glyph.position.x + px(self.spacing * self.size * nth as f32);
            let placed = self.at + point(along, baseline + glyph.position.y);
            window
                .paint_glyph(placed, font, glyph.id, size, color(along.into()))
                .expect("the glyph was shaped with this font");
        }
    }
}

/// What a Gaussian blur leaves of a rounded box at a point: CSS's `box-shadow`.
fn blurred_box(x: f32, y: f32, width: f32, height: f32, radius: f32, sigma: f32) -> f32 {
    let inside = |x: f32, y: f32| {
        let dx = (x - width / 2.0).abs() - (width / 2.0 - radius);
        let dy = (y - height / 2.0).abs() - (height / 2.0 - radius);
        let out = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - radius;
        (0.5 - out).clamp(0.0, 1.0)
    };
    if sigma <= 0.0 {
        return inside(x, y);
    }
    let reach = (sigma * 3.0).ceil() as i32;
    let weight = |d: i32| (-((d * d) as f32) / (2.0 * sigma * sigma)).exp();
    let (mut sum, mut all) = (0.0, 0.0);
    for j in (-reach..=reach).step_by(2) {
        for i in (-reach..=reach).step_by(2) {
            let share = weight(i) * weight(j);
            sum += share * inside(x + i as f32, y + j as f32);
            all += share;
        }
    }
    sum / all
}

fn at(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

fn mix(from: Rgba, to: Rgba, part: f32) -> Hsla {
    let between = |a: f32, b: f32| a + (b - a) * part;
    Hsla::from(Rgba {
        r: between(from.r, to.r),
        g: between(from.g, to.g),
        b: between(from.b, to.b),
        a: between(from.a, to.a),
    })
}

impl Effects {
    fn new(motion: Motion, cx: &App) -> Self {
        // radial-gradient(closest-side, .6, .2 45%, transparent), an ellipse.
        let glow = drawn(160, 80, |x, y| {
            let far = (((x - 80.0) / 80.0).powi(2) + ((y - 40.0) / 40.0).powi(2)).sqrt();
            let alpha = if far < 0.45 {
                0.6 - 0.4 * far / 0.45
            } else {
                (0.2 * (1.0 - (far - 0.45) / 0.55)).max(0.0)
            };
            Rgba {
                a: alpha,
                ..rgb(0x4f8aff)
            }
        });
        // box-shadow: 0 8px 24px, without the part under the box, as CSS has it.
        let shadow = drawn(160 + 80, 80 + 80, |x, y| {
            let (x, y) = (x - 40.0, y - 40.0);
            let under = blurred_box(x, y, 160.0, 80.0, 12.0, 0.0);
            let shade = blurred_box(x, y - 8.0, 160.0, 80.0, 12.0, 12.0);
            Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.6 * shade * (1.0 - under),
            }
        });
        let turns = (0..RING_STEPS).map(|step| {
            frame(80, 80, |x, y| {
                let (x, y) = (x - 40.0, y - 40.0);
                let far = x.hypot(y);
                let inside = (40.5 - far).clamp(0.0, 1.0) * ((far - 33.5) / 0.5).clamp(0.0, 1.0);
                let turn = (x.atan2(-y) / TAU - step as f32 / RING_STEPS as f32).rem_euclid(1.0);
                Rgba {
                    a: inside * ((turn - 0.25) / 0.75).max(0.0),
                    ..rgb(0xf0f0f0)
                }
            })
        });
        let ring = Arc::new(RenderImage::new(turns.collect::<Vec<_>>()));
        let label = "A label that comes into focus";
        let unfocused = [1.5, 5.0].map(|by| blurred(label, rgb(0xf0f0f0), by, cx));
        let began = Instant::now();
        let rows = [6.0, 12.0].map(|by| {
            let row =
                |&(text, color): &(&str, u32)| blurred(text, saturated(rgb(color), 1.4), by, cx);
            ROWS.iter().map(row).collect()
        });
        eprintln!("{:?} for one blurred line", began.elapsed() / 8);
        Self {
            glow,
            ring,
            unfocused,
            rows,
            shadow,
            motion,
            started: Instant::now(),
            frames: Cell::new(0),
        }
    }

    fn paint(&self, window: &mut Window) {
        let white = rgb(0xf0f0f0);
        let plain = move |_: f32| Hsla::from(white);
        let sentence = "Fleetify keeps every agent in view";
        let (medium, semibold) = (FontWeight::MEDIUM, FontWeight::SEMIBOLD);
        for line in [
            Line::new(sentence, 20., 20.),
            Line::new(sentence, 20., 44.).styled(18., semibold, -0.025),
            Line::new("SESSIONS WAITING FOR YOU", 20., 70.).styled(11., semibold, 0.08),
            Line::new("Weight 500 looks like this", 380., 20.).styled(13., medium, 0.),
            Line::new("Weight 600 looks like this", 380., 44.).styled(13., semibold, 0.),
            // For the mask below.
            Line::new("The first line of a chat", 20., 240.),
            Line::new("the second line of it", 20., 260.),
            Line::new("and a third that fades", 20., 280.),
        ] {
            line.paint(plain, window);
        }

        // A see-through box with a shadow.
        window.paint_quad(fill(at(0., 100., 200., 120.), rgb(0x8a8a90)));
        let around = at(20. - 40., 120. - 40., 240., 160.);
        window
            .paint_image(
                around,
                around,
                Corners::default(),
                self.shadow.clone(),
                0,
                false,
            )
            .expect("the image has a first frame");
        window.paint_quad(fill(at(20., 120., 160., 80.), rgba(0x28282c80)).corner_radii(px(12.)));

        // Inset shadows: GPUI's own. Its blur radius is the deviation of the
        // Gaussian, which is half of CSS's.
        let inner = at(220., 120., 160., 80.);
        window.paint_quad(fill(inner, rgb(0x26262a)).corner_radii(px(12.)));
        window.paint_inset_shadows(
            inner,
            Corners::all(px(12.)),
            &[
                BoxShadow::new(px(0.), px(0.), rgba(0xffffff40).into())
                    .blur_radius(px(14. / 2.))
                    .inset(),
                BoxShadow::new(px(0.), px(1.), rgba(0xffffff1f).into()).inset(),
            ],
        );

        // A radial gradient, drawn once; it may move and fade freely.
        let glow = at(420., 120., 160., 80.);
        let seconds = self.started.elapsed().as_secs_f32();
        let glow = if self.motion == Motion::Glow {
            glow + point(px(20.0 * (seconds * 2.0).sin()), px(0.))
        } else {
            glow
        };
        window
            .paint_image(glow, glow, Corners::default(), self.glow.clone(), 0, false)
            .expect("the image has a first frame");

        // A conic gradient in a ring that spins: one image for each step of a turn.
        let step = if self.motion == Motion::Glow {
            (seconds * RING_STEPS as f32) as usize % RING_STEPS
        } else {
            0
        };
        let ring = at(640., 120., 80., 80.);
        window
            .paint_image(
                ring,
                ring,
                Corners::default(),
                self.ring.clone(),
                step,
                false,
            )
            .expect("the image has a frame for each step");

        // A mask that fades an edge: the background over the text, as a gradient.
        window.paint_quad(fill(
            at(20., 252., 180., 48.),
            gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(Rgba { a: 0.0, ..PAGE }, 0.),
                gpui::linear_color_stop(PAGE, 1.),
            ),
        ));
        // A mask that moves over text: each glyph in the colour it has there.
        let sheen = move |along: f32| {
            let shine = (1.0 - (along / 143.0 - 0.5).abs() / 0.12).clamp(0.0, 1.0);
            mix(rgb(0x6a6a70), white, shine)
        };
        Line::new("Thinking about the plan", 220., 240.).paint(sheen, window);

        for (nth, image) in self.unfocused.iter().enumerate() {
            let y = 240. + 30. * nth as f32;
            let around = at(420. - SPREAD, y - SPREAD, 480., 100.);
            window
                .paint_image(around, around, Corners::default(), image.clone(), 0, false)
                .expect("the image has a first frame");
        }

        // Frosted panels over a chat: the panel hides the rows, draws them again
        // blurred, and puts its own tint on top.
        for (x, y) in [(20., 330.), (460., 330.), (20., 440.)] {
            for (nth, &(text, color)) in ROWS.iter().enumerate() {
                Line::new(text, x, y + 20. * nth as f32).paint(|_| rgb(color).into(), window);
            }
        }
        let header = (
            at(20., 330., 400., 44.),
            px(0.),
            (20., 330.),
            rgba(0x141416a8),
        );
        let panel = (
            at(480., 340., 200., 60.),
            px(14.),
            (460., 330.),
            rgba(0x1e1e229e),
        );
        for ((bounds, radius, (x, y), tint), rows) in [header, panel].into_iter().zip(&self.rows) {
            window.paint_quad(fill(bounds, saturated(PAGE, 1.4)).corner_radii(radius));
            for (nth, row) in rows.iter().enumerate() {
                let row_at = at(x - SPREAD, y + 20. * nth as f32 - SPREAD, 480., 100.);
                window
                    .paint_image(bounds, row_at, Corners::all(radius), row.clone(), 0, false)
                    .expect("the image has a first frame");
            }
            window.paint_quad(fill(bounds, tint).corner_radii(radius));
        }

        if self.motion == Motion::Stream {
            let words = "agents write their answers one word at a time and the window follows ";
            let shown = (seconds * 60.0) as usize * 3;
            for row in 0..24 {
                let end = shown.saturating_sub(row * 40) % words.len();
                let text: String = words.chars().cycle().skip(end).take(60).collect();
                let run = TextRun {
                    len: text.len(),
                    font: font(FAMILY),
                    color: white.into(),
                    ..TextRun::default()
                };
                let line = window
                    .text_system()
                    .shape_line(text.into(), px(13.), &[run], None);
                for run in &line.runs {
                    for glyph in run.glyphs.iter() {
                        let start = point(px(460.), px(300. + 11. * row as f32));
                        let placed = start + glyph.position;
                        window
                            .paint_glyph(placed, run.font_id, glyph.id, px(13.), white.into())
                            .expect("the glyph was shaped with this font");
                    }
                }
            }
        }
        if self.motion != Motion::None {
            let frames = self.frames.get() + 1;
            self.frames.set(frames);
            if frames.is_multiple_of(60) {
                eprintln!("{:.1} frames a second", frames as f32 / seconds);
            }
            window.request_animation_frame();
        }
    }
}

struct View(std::rc::Rc<Effects>);

impl Render for View {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let effects = self.0.clone();
        div()
            .size_full()
            .bg(PAGE)
            .child(canvas(|_, _, _| {}, move |_, (), window, _| effects.paint(window)).size_full())
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let fonts = PathBuf::from(args.next().expect("the folder with Geist's fonts"));
    let motion = match args.next().as_deref() {
        Some("glow") => Motion::Glow,
        Some("stream") => Motion::Stream,
        _ => Motion::None,
    };
    gpui_platform::application()
        .with_assets(Fonts(fonts.clone()))
        .run(move |cx: &mut App| {
            let files = ["400", "500", "600"].map(|weight| {
                let file = fonts.join(format!("Geist-{weight}.ttf"));
                std::fs::read(file).expect("a font file").into()
            });
            // As the picture to compare with has it: no coloured edges.
            cx.set_text_rendering_mode(TextRenderingMode::Grayscale);
            cx.text_system()
                .add_fonts(files.into())
                .expect("fonts GPUI reads");
            let bounds = Bounds::new(Point::default(), size(px(900.), px(560.)));
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..WindowOptions::default()
            };
            cx.open_window(options, move |_, cx| {
                let effects = Effects::new(motion, cx);
                cx.new(|_| View(effects.into()))
            })
            .detach_and_log_err(cx);
        });
}
