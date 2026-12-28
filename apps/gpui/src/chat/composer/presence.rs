//! The mark next to the field that says what the agent is at
//! (`chat/presence.tsx`): three lines that breathe, stir with the keys, and
//! go in and out while it works.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fleetify_tokens::CubicBezier;
use fleetify_viewmodel::chat::composer::Presence;
use gpui::{
    canvas, div, point, prelude::*, px, size, Animation, AnimationExt as _, App, Bounds,
    ContentMask, Context, Hsla, MouseButton, Pixels, SharedString, Size, TextStyleRefinement,
    TransformationMatrix, Window,
};

use super::{noted, Composer};
use crate::theme::{curve, Palette};
use crate::ui::button::{faded, pressable, soft_ring};
use crate::ui::icon::paint_svg;
use crate::ui::motion::Hover;
use crate::ui::tooltip::titled;

const SIZE: Size<f32> = Size {
    width: 18.0,
    height: 18.0,
};
/// The lines' heights, lengths and opacities, on a grid of 24.
const LINES: [(f32, f32, f32); 3] = [(4.0, 18.0, 1.0), (10.5, 11.0, 0.8), (17.0, 7.0, 0.6)];
const LEFT: f32 = 3.0;

pub(super) const EASE_IN_OUT: CubicBezier = CubicBezier {
    x1: 0.42,
    y1: 0.0,
    x2: 0.58,
    y2: 1.0,
};
/// It goes a little too far and comes back.
const SPRING: CubicBezier = CubicBezier {
    x1: 0.3,
    y1: 1.3,
    x2: 0.5,
    y2: 1.0,
};

/// How far each line reaches out when a key is pressed, for how long, and how
/// long it takes there and back.
const STIRS: [f32; 3] = [1.08, 1.3, 1.5];
const OUT: f32 = 0.08;
const STAYS: f32 = 0.14;
const BACK: f32 = 0.3;

/// Lines that go in and out for as long as the agent is at something.
struct Wave {
    period: f32,
    /// How long after the one before each line follows.
    delay: f32,
    /// The length each starts from, and has half way.
    lengths: (f32, f32),
    /// How often it has to be drawn: the slow one moves less.
    fps: f32,
}

fn wave(presence: Presence) -> Option<Wave> {
    let works = |period| Wave {
        period,
        delay: 0.15,
        lengths: (0.55, 1.0),
        fps: 60.0,
    };
    Some(match presence {
        Presence::Idle => Wave {
            period: 3.8,
            delay: 0.25,
            lengths: (1.0, 0.78),
            fps: 20.0,
        },
        Presence::Thinks => works(1.3),
        Presence::Works => works(0.75),
        Presence::Asks => works(1.8),
        Presence::Listens | Presence::Done => return None,
    })
}

/// The lines settle, one after the other, when a turn is done.
const SETTLES: f32 = 0.6;
const SETTLE_DELAY: f32 = 0.06;

/// Where the mark goes.
#[derive(Clone, Default)]
pub struct Place(Rc<Cell<Option<Placed>>>);

#[derive(Clone, Copy)]
struct Placed {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    color: Hsla,
}

impl Place {
    /// Leaves room for the mark, and notes where that is and in which colour.
    pub fn keep(&self, room: Size<f32>) -> impl IntoElement {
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
        .w(px(room.width))
        .h(px(room.height))
    }

    /// Draws there, in that colour.
    pub fn draw(
        &self,
        draw: impl FnOnce(Bounds<Pixels>, Hsla, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let place = self.0.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                let Some(at) = place.get() else { return };
                window.with_content_mask(Some(at.mask), |window| {
                    draw(at.bounds, at.color, window, cx);
                });
            },
        )
    }
}

/// The mark. It goes over the composer, not into it: it moves all the time,
/// and each of its frames draws the view it is in anew.
pub struct Mark {
    place: Place,
    presence: Presence,
    since: Instant,
    /// When a key was last pressed, and how far out the lines were then.
    stirred: Option<(Instant, f32)>,
    /// How often that was, for an animation of its own each time.
    stirs: usize,
}

impl Mark {
    pub fn new(place: Place) -> Self {
        Self {
            place,
            presence: Presence::default(),
            since: Instant::now(),
            stirred: None,
            stirs: 0,
        }
    }

    pub fn show(&mut self, presence: Presence, cx: &mut Context<Self>) {
        if self.presence != presence {
            self.presence = presence;
            self.since = Instant::now();
            cx.notify();
        }
    }

    /// A key was pressed in the field.
    pub fn stir(&mut self, cx: &mut Context<Self>) {
        self.stirred = Some((Instant::now(), self.stir_now()));
        self.stirs += 1;
        cx.notify();
    }

    fn stir_now(&self) -> f32 {
        let Some((at, from)) = self.stirred else {
            return 0.0;
        };
        stir_after(at.elapsed().as_secs_f32(), from)
    }
}

/// How far out the lines are, `passed` seconds after a key that found them at
/// `from`.
fn stir_after(passed: f32, from: f32) -> f32 {
    if passed < OUT {
        return from + (1.0 - from) * passed / OUT;
    }
    let back = ((passed - STAYS) / BACK).clamp(0.0, 1.0);
    1.0 - curve(SPRING)(back)
}

impl Render for Mark {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let place = self.place.clone();
        let over = div().absolute();
        let drawn = move |lengths: [f32; 3]| {
            place.draw(move |bounds, color, window, cx| {
                let colored = TextStyleRefinement {
                    color: Some(color),
                    ..Default::default()
                };
                window.with_text_style(Some(colored), |window| {
                    paint(bounds, lengths, window, cx);
                });
            })
        };
        let stir = STAYS + BACK;
        if let Some((at, from)) = self.stirred {
            if at.elapsed().as_secs_f32() < stir {
                let animation = Animation::new(Duration::from_secs_f32(stir));
                let id = ("stir", self.stirs);
                return over
                    .with_animation(id, animation, move |over, time| {
                        let out = stir_after(time * stir, from);
                        over.child(drawn(STIRS.map(|far| 1.0 + (far - 1.0) * out)))
                    })
                    .into_any_element();
            }
        }
        if let Some(wave) = wave(self.presence) {
            let along = curve(EASE_IN_OUT);
            let animation = Animation::new(Duration::from_secs_f32(wave.period))
                .repeat()
                .with_max_fps(wave.fps);
            let id = ("wave", self.presence as usize);
            return over
                .with_animation(id, animation, move |over, time| {
                    let (rest, turned) = wave.lengths;
                    let lengths = [0.0, 1.0, 2.0].map(|nth| {
                        let time = (time - nth * wave.delay / wave.period).rem_euclid(1.0);
                        let way = if time < 0.5 { time } else { 1.0 - time };
                        // Each half is eased on its own, there and back alike.
                        rest + (turned - rest) * along(way * 2.0)
                    });
                    over.child(drawn(lengths))
                })
                .into_any_element();
        }
        let whole = SETTLES + 2.0 * SETTLE_DELAY;
        if self.presence == Presence::Done && self.since.elapsed().as_secs_f32() < whole {
            let along = curve(SPRING);
            let animation = Animation::new(Duration::from_secs_f32(whole));
            return over
                .with_animation("settle", animation, move |over, time| {
                    let lengths = [0.0, 1.0, 2.0].map(|nth| {
                        let passed = time * whole - nth * SETTLE_DELAY;
                        0.55 + 0.45 * along((passed / SETTLES).clamp(0.0, 1.0))
                    });
                    over.child(drawn(lengths))
                })
                .into_any_element();
        }
        over.child(drawn([1.0; 3])).into_any_element()
    }
}

fn paint(bounds: Bounds<Pixels>, lengths: [f32; 3], window: &mut Window, cx: &mut App) {
    let scale = window.scale_factor();
    let grid = bounds.size.width / 24.0;
    for (nth, ((top, long, opacity), length)) in LINES.into_iter().zip(lengths).enumerate() {
        let line = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect x="{LEFT}" y="{top}" width="{long}" height="3" rx="1.5" fill="#000"/></svg>"##
        );
        let left = point(bounds.left() + grid * LEFT, bounds.top()).scale(scale);
        let scaled = TransformationMatrix::unit()
            .translate(left)
            .scale(size(length, 1.0))
            .translate(left.map(|along| along * -1.0));
        let name = SharedString::from(format!("presence-line-{nth}"));
        let color = window.text_style().color.opacity(opacity);
        let faint = TextStyleRefinement {
            color: Some(color),
            ..Default::default()
        };
        window.with_text_style(Some(faint), |window| {
            paint_svg(bounds, name, Some(line.as_bytes()), scaled, window, cx);
        });
    }
}

/// The mark's button. What the agent does and did, in a card, isn't here yet.
impl Composer {
    /// The button before the field, which opens what the agent does and did.
    pub(super) fn presence(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const TITLE: &str = "The agent: what it's doing and has done";
        let is_open = self.is_card_open();
        let button = window.with_id("presence", |window| {
            let hover = Hover::of("hover", window, cx);
            let on = is_open || hover.is_on(cx);
            let color = match (self.says.0, on) {
                (Presence::Asks, _) => gpui::rgb(0xe2_ac_48).into(),
                (_, true) => palette.high(),
                (_, false) => palette.med(),
            };
            let color = faded("color", color, Duration::from_millis(400), window, cx);
            let wash = palette.fg(if on { 0.07 } else { 0.0 });
            let wash = faded("wash", wash, Duration::from_millis(150), window, cx);
            let button = pressable("presence", TITLE);
            // With the card open, its name would lie over it.
            let button = if is_open {
                button
            } else {
                titled(button, TITLE)
            };
            soft_ring(button, 7.0, palette, window, cx)
                .justify_center()
                .size(px(28.0))
                .rounded(px(7.0))
                .bg(wash)
                .text_color(color)
                .on_hover(hover.listen())
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_card(cx)))
                .child(self.place.keep(SIZE))
        });
        div()
            .relative()
            .flex_none()
            .mb(px(2.0))
            .children(is_open.then(|| noted(&self.opener)))
            .child(button)
    }
}
