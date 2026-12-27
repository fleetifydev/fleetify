//! The small parts of Fleet's panel.

use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;

use fleetify_tokens::motion::easing;
use fleetify_viewmodel::fleet::panel::{Standing, State};
use gpui::{
    div, prelude::*, px, svg, Animation, AnimationExt as _, AnyElement, App, Div, FontWeight, Hsla,
    SharedString, TimedTransformation, Transformation, Window,
};

use crate::assets::{mono, Icon};
use crate::fleet::{colored, AMBER, GREEN, RED};
use crate::settings::parts::{line, strong_line};
use crate::theme::{curve, Palette};
use crate::ui::button::{pressable, ringed};
use crate::ui::icon::icon;
use crate::ui::text::label;

const TURNS: Duration = Duration::from_millis(1400);
const WAITS: Duration = Duration::from_millis(1800);
/// The second of the two bars comes this much later, of [`WAITS`].
const LATER: f32 = 0.25 / 1.8;
/// How many heights the bars have on their way.
const HEIGHTS: usize = 13;

/// How everything in the panel is drawn.
#[derive(Clone)]
pub struct Kit {
    pub palette: Palette,
    pub mono: SharedString,
    /// How wide the panel is within its borders.
    pub room: f32,
}

impl Kit {
    pub fn new(palette: Palette, room: f32, cx: &App) -> Self {
        Self {
            palette,
            mono: mono(cx),
            room,
        }
    }

    /// A part of the panel, with a line under it.
    pub fn part(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .py(px(10.0))
            .px(px(14.0))
            .border_b_1()
            .border_color(line(self.palette))
    }

    /// The name of a part, and how many there are in it.
    pub fn heading(&self, name: &str, count: usize) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pt(px(10.0))
            .pb(px(7.0))
            .px(px(14.0))
            .child(self.capitals(name))
            .children((count > 0).then(|| {
                div()
                    .text_size(px(10.0))
                    .text_color(self.palette.dim())
                    .child(label(count.to_string()).tabular())
            }))
    }

    pub fn capitals(&self, name: &str) -> Div {
        div()
            .text_size(px(10.0))
            .font_weight(FontWeight::BOLD)
            .text_color(self.palette.ghost())
            .child(label(name.to_uppercase()).spacing(0.08))
    }

    /// What stands at the end of a session's line: how it stands.
    pub fn word(&self, state: State) -> Div {
        div()
            .flex_none()
            .text_size(px(9.5))
            .font_weight(FontWeight::BOLD)
            .text_color(tone(state.standing, self.palette))
            .child(label(state.word).spacing(0.06))
    }

    /// The head of a part that opens and closes.
    pub fn fold(
        &self,
        name: &'static str,
        sign: Icon,
        count: usize,
        is_open: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<Div> {
        let palette = self.palette;
        let turn = if is_open {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        };
        ringed(pressable(name, name), name, 0.0, window, cx)
            .gap(px(8.0))
            .w_full()
            .child(
                div()
                    .text_color(colored(crate::fleet::BLUE))
                    .child(icon(sign, 12.0).stroke(2.2)),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.high())
                    .child(label(name)),
            )
            .children((count > 0).then(|| {
                div()
                    .text_size(px(10.0))
                    .text_color(palette.ghost())
                    .child(label(count.to_string()).tabular())
            }))
            .child(div().text_color(palette.ghost()).child(icon(turn, 11.0)))
    }
}

fn tone(standing: Standing, palette: Palette) -> Hsla {
    match standing {
        Standing::Starting | Standing::Running => colored(GREEN),
        Standing::Waiting => colored(AMBER),
        Standing::Failed => colored(RED),
        Standing::Idle => palette.dim(),
    }
}

/// How a session stands, in a box of `across` px (`StatusRing`).
pub fn ring(standing: Standing, across: f32, palette: Palette, cx: &App) -> AnyElement {
    let within = (across * 0.66).round().max(8.0);
    let circle = || div().size(px(within)).rounded(px(within / 2.0)).border_1();
    let sign = match standing {
        Standing::Starting => turning(within, palette.low()).into_any_element(),
        Standing::Running => turning(within, palette.high()).into_any_element(),
        Standing::Waiting => bars((across * 0.55).round(), cx),
        Standing::Failed => {
            let red = colored(RED);
            let fill = red.opacity(f32::from(0x22_u8) / 255.0);
            circle().border_color(red).bg(fill).into_any_element()
        }
        Standing::Idle => circle()
            .border_color(strong_line(palette))
            .into_any_element(),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(across))
        // Half a pixel at its sides goes to the left one.
        .when(across % 2.0 > 0.0, |ring| ring.pl(px(1.0)))
        .child(sign)
        .into_any_element()
}

/// A ring that fades away behind its head, as a conic gradient makes it.
fn turning(across: f32, color: Hsla) -> impl IntoElement {
    static RING: OnceLock<String> = OnceLock::new();
    /// How many pieces it is made of, each a little stronger, from a quarter
    /// of the way on.
    const PIECES: u8 = 27;
    let ring = RING.get_or_init(|| {
        let from = |nth: u8| {
            let angle = (90.0 + 270.0 * f32::from(nth) / f32::from(PIECES)).to_radians();
            (8.0 + 7.25 * angle.sin(), 8.0 - 7.25 * angle.cos())
        };
        let mut pieces = String::new();
        for nth in 0..PIECES {
            let ((x, y), (to_x, to_y)) = (from(nth), from(nth + 1));
            let there = (f32::from(nth) + 0.5) / f32::from(PIECES);
            let _ = write!(
                pieces,
                r##"<path d="M{x:.3} {y:.3}A7.25 7.25 0 0 1 {to_x:.3} {to_y:.3}" stroke="#000" stroke-width="1.5" stroke-opacity="{there:.3}"/>"##
            );
        }
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16" fill="none">{pieces}</svg>"#
        )
    });
    svg()
        .data(ring.as_bytes())
        .flex_none()
        .size(px(across))
        .text_color(color)
        .with_timed_transformation(TimedTransformation::rotation(
            TURNS,
            Transformation::default(),
        ))
}

/// Two bars that breathe one after the other.
fn bars(height: f32, cx: &App) -> AnyElement {
    let both = div().flex().items_center().gap(px(2.0));
    let bar = move |time: f32| {
        let along = curve(easing::EASE_IN_OUT);
        // There and back, each half along the curve.
        let half = 1.0 - (2.0 * time - 1.0).abs();
        let there = if time < 0.5 {
            along(half)
        } else {
            1.0 - along(1.0 - half)
        };
        svg()
            .data(bar_of(0.7 + 0.3 * there).as_bytes())
            .flex_none()
            .w(px(2.0))
            .h(px(height))
            .text_color(colored(AMBER).opacity(0.4 + 0.6 * there))
    };
    if cx.reduce_motion() {
        return both.child(bar(0.0)).child(bar(0.0)).into_any_element();
    }
    let waits = Animation::new(WAITS).repeat().with_max_fps(20.0);
    both.with_animation("waits", waits, move |both, time| {
        both.child(bar(time))
            .child(bar((time - LATER).rem_euclid(1.0)))
    })
    .into_any_element()
}

/// A bar with this share of its height, from the few that there are.
fn bar_of(share: f32) -> &'static str {
    static BARS: OnceLock<[String; HEIGHTS]> = OnceLock::new();
    let of = |nth: usize| 0.7 + 0.3 * nth as f32 / (HEIGHTS - 1) as f32;
    let bars = BARS.get_or_init(|| {
        std::array::from_fn(|nth| {
            let height = 12.0 * of(nth);
            let top = (12.0 - height) / 2.0;
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="12" viewBox="0 0 4 12" preserveAspectRatio="none"><rect y="{top:.2}" width="4" height="{height:.2}" rx="2" fill="#000"/></svg>"##
            )
        })
    });
    let nth = ((share - 0.7) / 0.3 * (HEIGHTS - 1) as f32).round();
    &bars[(nth.max(0.0) as usize).min(HEIGHTS - 1)]
}
