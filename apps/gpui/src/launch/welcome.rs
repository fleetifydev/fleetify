//! The sign-in screen (`onboarding/welcome-screen.tsx`): what Fleetify is, the
//! button to sign in, and what it works with.
//!
//! As the app starts, Fleetify's mark comes in alone, large and in the middle.
//! It rests a moment, then dissolves towards the user, and the page fades in
//! behind it, one part after the other.

use std::sync::Arc;
use std::time::{Duration, Instant};

use fleetify_tokens::motion::easing;
use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::account::{
    ACCEPTS, PROMISE, SIGNING_IN, SIGN_IN, WHAT_IT_DOES, WORKS_WITH,
};
use gpui::{
    div, linear_color_stop, linear_gradient, prelude::*, px, relative, size, svg, App, Bounds,
    BoxShadow, Context, Div, Entity, FontWeight, Hsla, MouseButton, MouseUpEvent, RenderImage,
    Rgba, Stateful, Window,
};
use gpui_base::motion::transition;
use image::{Frame, GrayImage, RgbaImage};

use super::backdrop::{light, paint, painted};
use super::drag::Drag;
use super::spring::Spring;
use super::{Launch, LEAVES};
use crate::assets::{system_ui, Icon, FAMILY};
use crate::state::open_page;
use crate::theme::{cast, curve, hsla, palette, Palette};
use crate::ui::button::{is_ringed, own_focus, pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::logo::logo;
use crate::ui::mark::loader;
use crate::ui::motion::{over, Hover};
use crate::ui::text::{balanced, label, paragraph};

/// How wide the hero is at most, and the line of what it does.
const HERO: f32 = 340.0;
const LINE: f32 = 300.0;
/// How wide an error is at most.
const ERROR: f32 = 360.0;
const ERROR_COLOR: u32 = 0xef_44_44;

/// After a sign-out the page comes in as one.
const WAITS: Duration = Duration::from_millis(60);
const COMES: Duration = Duration::from_millis(700);
const COMES_CURVE: CubicBezier = CubicBezier {
    x1: 0.16,
    y1: 1.0,
    x2: 0.3,
    y2: 1.0,
};
const COMES_UP: f32 = 8.0;

/// The parts of the page, in the order that they come in.
const PARTS: usize = 5;

pub struct Welcome {
    launch: Entity<Launch>,
    /// The launch's motion, until it is over.
    opening: Option<Opening>,
    /// When the page began to come in.
    since: Option<Instant>,
    /// When it began to go.
    leaves: Option<Instant>,
    drag: Drag,
    /// The button is held down.
    is_pressed: bool,
}

impl Welcome {
    pub fn new(
        launch: Entity<Launch>,
        is_launch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&launch, |this, launch, cx| {
            let is_leaving = launch.read(cx).is_leaving;
            if is_leaving != this.leaves.is_some() {
                this.leaves = is_leaving.then(Instant::now);
            }
            cx.notify();
        })
        .detach();
        let moves = !cx.reduce_motion();
        let palette = palette(window, cx);
        let now = Instant::now();
        Self {
            launch,
            opening: (is_launch && moves).then(|| Opening::new(palette)),
            // Without motion it is there at once.
            since: Some(if moves { now } else { now - WAITS - COMES }),
            leaves: None,
            drag: Drag::default(),
            is_pressed: false,
        }
    }

    /// How much of each part shows in this frame, and how far it is below its
    /// place.
    fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) -> ([f32; PARTS], f32) {
        if let Some(leaves) = self.leaves {
            let time = leaves.elapsed().as_secs_f32() / LEAVES.as_secs_f32();
            if time < 1.0 {
                window.request_animation_frame();
            }
            let gone = if cx.reduce_motion() {
                0.0
            } else {
                curve(easing::LEAVE)(time.min(1.0))
            };
            return ([1.0 - gone; PARTS], 0.0);
        }
        if let Some(opening) = &mut self.opening {
            let time = opening.time();
            if time < opening.ends {
                window.request_animation_frame();
                return (opening.parts(time), 0.0);
            }
            let done = self.opening.take();
            for image in done.into_iter().flat_map(Opening::into_images) {
                cx.drop_image(image, Some(&mut *window));
            }
            self.since = None;
        }
        let Some(since) = self.since else {
            return ([1.0; PARTS], 0.0);
        };
        let time = since.elapsed().saturating_sub(WAITS).as_secs_f32() / COMES.as_secs_f32();
        if time >= 1.0 {
            self.since = None;
        } else {
            window.request_animation_frame();
        }
        let come = curve(COMES_CURVE)(time.min(1.0));
        ([come; PARTS], COMES_UP * (1.0 - come))
    }

    /// The one thing to do here: a capsule of light on the dark, and a dark one
    /// on a light theme (`.welcome-cta`).
    fn button(
        &self,
        is_busy: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        /// How much smaller the capsule is while it is pressed.
        const GIVES: f32 = 0.035;
        const WIDTH: f32 = 196.0;
        const HEIGHT: f32 = 40.0;
        let hover = Hover::of("hover", window, cx);
        let is_down = self.is_pressed && !is_busy;
        let brightness = match (is_busy, is_down, hover.is_on(cx)) {
            (false, true, _) => 0.95,
            (false, false, true) => 1.05,
            _ => 1.0,
        };
        let brightens = over(Duration::from_millis(180), easing::EASE);
        let brightness = transition("brightness", brightness, brightens, window, cx);
        let gives = over(Duration::from_millis(220), easing::GLIDE);
        let gives = transition(
            "gives",
            if is_down { GIVES } else { 0.0 },
            gives,
            window,
            cx,
        );
        let focus = own_focus("focus", window, cx);
        let lit = |color: u32| -> Hsla {
            let color = gpui::rgb(color);
            let part = |part: f32| (part * brightness).min(1.0);
            Rgba {
                r: part(color.r),
                g: part(color.g),
                b: part(color.b),
                a: 1.0,
            }
            .into()
        };
        let (white, black) = (gpui::white(), gpui::black());
        let inside = |color: Hsla, down: f32| BoxShadow {
            inset: true,
            ..cast(color, [0.0, down], 0.0, 0.0)
        };
        let capsule = div()
            .absolute()
            .top(px(HEIGHT * gives / 2.0))
            .bottom(px(HEIGHT * gives / 2.0))
            .left(relative(gives / 2.0))
            .right(relative(gives / 2.0))
            .rounded_full();
        let (capsule, text) = if is_busy {
            let edge = BoxShadow {
                inset: true,
                ..cast(palette.fg(0.08), [0.0, 0.0], 0.0, 1.0)
            };
            let faint = palette.fg(palette.pick(0.07, 0.05));
            let text = hsla(palette.theme.color.text.page_tertiary);
            (capsule.bg(faint).shadow(vec![edge]), text)
        } else {
            let (from, to) = palette.pick((0xff_ff_ff, 0xeb_eb_ef), (0x2c_2c_2e, 0x1c_1c_1e));
            let fill = linear_gradient(
                180.0,
                linear_color_stop(lit(from), 0.0),
                linear_color_stop(lit(to), 1.0),
            );
            let top = inside(white.opacity(palette.pick(0.9, 0.14)), 1.0);
            let shadows = if is_ringed(&focus, window, cx) {
                let brand = hsla(palette.theme.color.brand).opacity(0.55);
                let edge = palette.pick(black.opacity(0.2), white.opacity(0.6));
                vec![
                    cast(brand, [0.0, 0.0], 0.0, 4.0),
                    cast(edge, [0.0, 0.0], 0.0, 1.0),
                    top,
                ]
            } else {
                let far = black.opacity(palette.pick(0.7, 0.45));
                let near = black.opacity(palette.pick(0.35, 0.25));
                let bottom = palette.dark.then(|| inside(black.opacity(0.07), -1.0));
                let outside = [
                    cast(far, [0.0, 8.0], 22.0, -10.0),
                    cast(near, [0.0, 1.0], 2.0, 0.0),
                ];
                outside.into_iter().chain(bottom).chain([top]).collect()
            };
            let text = lit(palette.pick(0x0b_0b_0c, 0xff_ff_ff));
            (capsule.bg(fill).shadow(shadows), text)
        };
        let says = if is_busy { SIGNING_IN } else { SIGN_IN };
        pressable("sign-in", says)
            .track_focus(&focus)
            .relative()
            .occlude()
            .justify_center()
            .gap(px(7.0))
            .h(px(HEIGHT))
            .min_w(px(WIDTH))
            .px(px(24.0))
            .text_size(px(14.0))
            .line_height(relative(1.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(text)
            .when(is_busy, |button| button.cursor_default())
            .on_hover(hover.listen())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.is_pressed = true;
                    cx.notify();
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::let_go))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::let_go))
            .on_click(cx.listener(|this, _, _, cx| {
                this.launch.update(cx, Launch::sign_in);
            }))
            .child(capsule)
            .children(is_busy.then(|| loader(13.0, text)))
            .child(div().relative().child(label(says).spacing(-0.012)))
    }

    fn let_go(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.is_pressed) {
            cx.notify();
        }
    }

    /// Why the last sign-in didn't work.
    fn error(&self, cx: &App) -> Option<Div> {
        let error = self.launch.read(cx).error.clone()?;
        let red = Hsla::from(gpui::rgb(ERROR_COLOR));
        let says = div()
            .text_size(px(12.5))
            .line_height(relative(1.5))
            .text_left()
            .child(paragraph(error));
        Some(
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .mt(px(14.0))
                .max_w(px(ERROR))
                .text_color(red)
                .child(div().flex_none().child(icon(Icon::CircleAlert, 13.0)))
                .child(says),
        )
    }
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(window, cx);
        let ([lockup, promise, line, button, foot], below) = self.shown(window, cx);
        let text = &palette.theme.color.text;
        let is_busy = self.launch.read(cx).is_busy;
        let mark = self.opening.as_ref().map(Opening::mark);
        let font = system_ui(cx);
        let what_it_does = {
            let font = gpui::font(font.clone());
            balanced(WHAT_IT_DOES, &font, 12.5, LINE, window).ceil()
        };
        let hero = div()
            .flex()
            .flex_1()
            .min_h_0()
            .flex_col()
            .items_center()
            .justify_center()
            .text_center()
            .w_full()
            .max_w(px(HERO))
            .pb(px(36.0))
            .child(
                self::lockup(Lockup::LARGE, palette)
                    .mb(px(22.0))
                    .opacity(lockup),
            )
            .child(
                div()
                    .opacity(promise)
                    .text_size(px(15.0))
                    .line_height(relative(1.4))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(text.page).opacity(0.88))
                    .child(label(PROMISE).spacing(-0.01)),
            )
            .child(
                div()
                    .opacity(line)
                    .mt(px(6.0))
                    .w(px(what_it_does))
                    .text_size(px(12.5))
                    .line_height(relative(1.55))
                    .text_color(hsla(text.page_secondary))
                    .child(paragraph(WHAT_IT_DOES).within(px(what_it_does))),
            )
            .child(
                div()
                    .opacity(button)
                    .flex()
                    .flex_col()
                    .items_center()
                    .mt(px(28.0))
                    .child(self.button(is_busy, palette, window, cx))
                    .children(self.error(cx)),
            );
        self.drag
            .by(div().id("welcome"))
            .absolute()
            .top(px(below))
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(56.0))
            .px(px(40.0))
            .pb(px(24.0))
            .font_family(font)
            .children(mark)
            .child(hero)
            .child(self::foot(palette, window, cx).opacity(foot))
    }
}

/// The bars of Fleetify's mark on a grid of 24: how far down, how wide, and how
/// strong. They start at `LEFT`.
const BARS: [(f32, f32, f32); 3] = [(4.0, 18.0, 1.0), (10.5, 11.0, 0.85), (17.0, 7.0, 0.7)];
const LEFT: f32 = 3.0;
const RADIUS: f32 = 1.5;

/// How large the parts of the lockup are.
#[derive(Clone, Copy)]
pub struct Lockup {
    pub mark: f32,
    name: f32,
    gap: f32,
    /// How much lower a browser puts the name than GPUI.
    lower: f32,
}

impl Lockup {
    /// The sign-in screen's.
    const LARGE: Self = Self {
        mark: 26.0,
        name: 22.0,
        gap: 9.0,
        lower: 0.0,
    };
    /// The set-up's.
    pub const SMALL: Self = Self {
        mark: 18.0,
        name: 15.0,
        gap: 9.0,
        lower: 2.0,
    };

    /// The one of Fleet's map (`fleet/wires.rs`).
    pub const MAP: Self = Self {
        mark: 30.0,
        name: 21.0,
        gap: 9.0,
        lower: 0.0,
    };

    /// This one, `along` the way to be `other`.
    pub fn towards(self, other: Self, along: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * along;
        Self {
            mark: mix(self.mark, other.mark),
            name: mix(self.name, other.name),
            gap: mix(self.gap, other.gap),
            lower: mix(self.lower, other.lower),
        }
    }

    pub fn times(self, scale: f32) -> Self {
        Self {
            mark: self.mark * scale,
            name: self.name * scale,
            gap: self.gap * scale,
            lower: self.lower * scale,
        }
    }
}

/// Fleetify's mark and name (`onboarding/launch-lockup.tsx`).
pub fn lockup(size: Lockup, palette: Palette) -> Div {
    let color = hsla(palette.theme.color.text.page);
    div()
        .flex()
        .items_center()
        .gap(px(size.gap))
        .text_color(color)
        .child(
            div()
                .relative()
                .flex_none()
                .size(px(size.mark))
                .children(BARS.map(|(top, width, strength)| {
                    // The strength is the colour's: GPUI would draw what the
                    // picture itself has too strong.
                    let bar = format!(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="{LEFT}" y="{top}" width="{width}" height="3" rx="{RADIUS}"/></svg>"#
                    );
                    svg()
                        .absolute()
                        .inset_0()
                        .size(px(size.mark))
                        .data(bar.as_bytes())
                        .text_color(color.opacity(strength))
                })),
        )
        .child(
            div()
                .relative()
                .top(px(size.lower))
                .font_family(FAMILY)
                .font_weight(FontWeight::BOLD)
                .text_size(px(size.name))
                .line_height(relative(1.0))
                .child(label("Fleetify").spacing(-0.025)),
        )
}

/// The agents it runs, then what signing in accepts.
fn foot(palette: Palette, window: &mut Window, cx: &mut App) -> Div {
    let text = &palette.theme.color.text;
    let logos = WORKS_WITH.map(|tool| logo(tool, 13.0));
    let agents = div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .opacity(0.75)
        .text_size(px(11.0))
        .line_height(relative(1.5))
        .child(label("Works with"))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(11.0))
                .text_color(hsla(text.page))
                .children(logos),
        )
        .child(label("& more"));
    let accepts = ACCEPTS.map(|(says, page)| {
        let Some(page) = page else {
            return label(says).into_any_element();
        };
        let line = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(2.0))
            .h(px(1.0))
            .bg(hsla(text.page_secondary));
        ringed(pressable(says, says), says, 0.0, window, cx)
            .occlude()
            .flex_none()
            .text_color(hsla(text.page_secondary))
            .child(label(says))
            .child(line)
            .on_click(move |_, _, cx| {
                open_page(page, cx);
            })
            .into_any_element()
    });
    div()
        .flex()
        .flex_none()
        .flex_col()
        .items_center()
        .gap(px(12.0))
        .text_color(hsla(text.page_tertiary))
        .child(agents)
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_center()
                .max_w(px(480.0))
                .text_size(px(10.5))
                .line_height(relative(1.5))
                .children(accepts),
        )
}

/// How large the mark is that comes in alone, and how large it goes.
const MARK: f32 = 64.0;
const MARK_FROM: f32 = 0.82;
const MARK_TO: f32 = 1.16;
/// How soft it gets, in pixels, and the room around it for that.
const SOFTEST: usize = 8;
const AROUND: f32 = 3.0 * SOFTEST as f32;
/// The breath of light behind it.
const GLOW: f32 = 520.0;
/// Seconds.
const MARK_FADES: f32 = 0.42;
const MARK_RESTS: f32 = 0.24;
const MARK_GOES: f32 = 0.3;
const PAGE_AFTER: f32 = 0.09;
const REST_AFTER: f32 = 0.07;
const APART: f32 = 0.05;
const PART_FADES: f32 = 0.52;

/// The launch's motion.
struct Opening {
    enter: Spring,
    away: Spring,
    /// When the mark begins to go, and when all is over.
    goes: f32,
    ends: f32,
    /// How many frames were drawn, and since when it runs: not from the first
    /// one, which takes longest.
    frames: usize,
    since: Option<Instant>,
    /// The mark, softer from one to the next.
    marks: Vec<Arc<RenderImage>>,
    glow: Arc<RenderImage>,
}

impl Opening {
    fn new(palette: Palette) -> Self {
        let enter = Spring::new(0.62, 0.8);
        let goes = enter.takes() * 0.6 + MARK_RESTS;
        let last = goes + PAGE_AFTER + REST_AFTER + APART * (PARTS - 2) as f32;
        let color = &palette.theme.color;
        Self {
            enter,
            away: Spring::new(0.7, 1.0),
            goes,
            ends: last + PART_FADES,
            frames: 0,
            since: None,
            marks: marks(hsla(color.text.page)),
            glow: light(hsla(color.brand), |out| {
                const HALF: f32 = 0.45;
                if out < HALF {
                    0.5 - 0.34 * out / HALF
                } else {
                    0.16 * (1.0 - out) / (1.0 - HALF)
                }
            }),
        }
    }

    /// The seconds that it runs.
    fn time(&mut self) -> f32 {
        const FIRST: usize = 2;
        self.frames += 1;
        if self.frames > FIRST {
            let since = *self.since.get_or_insert_with(Instant::now);
            since.elapsed().as_secs_f32()
        } else {
            0.0
        }
    }

    fn parts(&self, time: f32) -> [f32; PARTS] {
        std::array::from_fn(|nth| {
            let after = match nth {
                0 => 0.0,
                _ => REST_AFTER + APART * (nth - 1) as f32,
            };
            let time = (time - self.goes - PAGE_AFTER - after) / PART_FADES;
            curve(easing::EMPHASIZED)(time.clamp(0.0, 1.0))
        })
    }

    /// The mark in the middle of the window, and the light behind it, as they
    /// are now.
    fn mark(&self) -> impl IntoElement {
        const GOES: CubicBezier = CubicBezier {
            x1: 0.33,
            y1: 0.0,
            x2: 0.67,
            y2: 1.0,
        };
        let time = self
            .since
            .map_or(0.0, |since| since.elapsed().as_secs_f32());
        let fades = curve(easing::EMPHASIZED);
        let gone = curve(GOES)(((time - self.goes) / MARK_GOES).clamp(0.0, 1.0));
        let (scale, shows) = if time < self.goes {
            (
                MARK_FROM + (1.0 - MARK_FROM) * self.enter.at(time),
                fades((time / MARK_FADES).min(1.0)),
            )
        } else {
            let away = self.away.at(time - self.goes);
            (1.0 + (MARK_TO - 1.0) * away, 1.0 - gone)
        };
        let softness = (gone * SOFTEST as f32).round() as usize;
        let mark = self.marks[softness.min(self.marks.len() - 1)].clone();
        let (glow_scale, glow_shows) = {
            const TURNS: f32 = 0.42;
            const STRONGEST: f32 = 0.38;
            let time = (time / (self.goes + 0.52)).min(1.0);
            if time < TURNS {
                let along = fades(time / TURNS);
                (0.7 + 0.3 * along, STRONGEST * along)
            } else {
                let along = curve(easing::STANDARD)((time - TURNS) / (1.0 - TURNS));
                (1.0 + 0.12 * along, STRONGEST * (1.0 - along))
            }
        };
        let centred = |image: Arc<RenderImage>, across: f32, shows: f32| {
            painted(shows, move |bounds, window| {
                let across = size(px(across), px(across));
                paint(&image, Bounds::centered_at(bounds.center(), across), window);
            })
        };
        div()
            .absolute()
            .inset_0()
            .child(centred(self.glow.clone(), GLOW * glow_scale, glow_shows))
            .child(centred(mark, (MARK + 2.0 * AROUND) * scale, shows))
    }

    fn into_images(self) -> impl Iterator<Item = Arc<RenderImage>> {
        self.marks.into_iter().chain([self.glow])
    }
}

/// Fleetify's mark in `color`, sharp first and then a pixel softer each time:
/// GPUI has no blur of its own.
fn marks(color: Hsla) -> Vec<Arc<RenderImage>> {
    /// Drawn larger than it shows, for displays of a finer scale.
    const FINE: f32 = 2.0;
    let unit = MARK * FINE / 24.0;
    let pixels = ((MARK + 2.0 * AROUND) * FINE) as u32;
    let sharp = GrayImage::from_fn(pixels, pixels, |x, y| {
        let on_grid = |pixel: u32| (pixel as f32 + 0.5 - AROUND * FINE) / unit;
        let (x, y) = (on_grid(x), on_grid(y));
        let strength = BARS.iter().map(|&(top, width, strength)| {
            // How far it is from the line in the bar's middle.
            let along = x.clamp(LEFT + RADIUS, LEFT + width - RADIUS);
            let away = (x - along).hypot(y - top - RADIUS);
            strength * ((RADIUS - away) * unit + 0.5).clamp(0.0, 1.0)
        });
        image::Luma([(strength.fold(0.0, f32::max) * 255.0).round() as u8])
    });
    let color = Rgba::from(color);
    let byte = |part: f32| (part * 255.0).round() as u8;
    let softened = |softness: usize| {
        let soft = match softness {
            0 => sharp.clone(),
            _ => image::imageops::fast_blur(&sharp, softness as f32 * FINE),
        };
        let image = RgbaImage::from_fn(pixels, pixels, |x, y| {
            let alpha = soft.get_pixel(x, y).0[0];
            // GPUI takes its images as BGRA.
            image::Rgba([byte(color.b), byte(color.g), byte(color.r), alpha])
        });
        Arc::new(RenderImage::new(vec![Frame::new(image)]))
    };
    (0..=SOFTEST).map(softened).collect()
}
