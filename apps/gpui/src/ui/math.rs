//! Formulas, as `fleetify_content::math` sets them, drawn with KaTeX's fonts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use fleetify_content::math::{
    typeset, ForeignSize, Formula, MathFont, MathMark, MathPiece, MathStep, STROKE,
};
use gpui::{
    fill, point, px, rgba, size, App, Bounds, FontStyle, FontWeight, Hsla, PathBuilder, Pixels,
    Point, Window,
};

use crate::assets::serif;
use crate::ui::text::Setting;

/// How many formulas are kept. A page is drawn more often than it changes.
const MOST: usize = 500;

type Known = HashMap<(bool, String), Option<Rc<Formula>>>;

thread_local! {
    static KNOWN: RefCell<Known> = RefCell::default();
}

/// The formula that `tex` is, in a block of its own or in a line. `None` if it
/// can't be read.
pub fn formula(tex: &str, is_block: bool, window: &Window, cx: &App) -> Option<Rc<Formula>> {
    let key = (is_block, tex.to_owned());
    if let Some(known) = KNOWN.with_borrow(|known| known.get(&key).cloned()) {
        return known;
    }
    let mut set = typeset(tex, is_block, &HashMap::new());
    if let Some(first) = set.as_ref().filter(|set| !set.foreign.is_empty()) {
        let foreign = first.foreign.iter();
        let foreign = foreign.map(|letter| (letter.clone(), size_of(letter, window, cx)));
        set = typeset(tex, is_block, &foreign.collect());
    }
    let set = set.map(Rc::new);
    KNOWN.with_borrow_mut(|known| {
        if known.len() >= MOST {
            known.clear();
        }
        known.insert(key, set.clone());
    });
    set
}

/// How large a letter is that KaTeX's fonts lack. A browser goes by how high
/// their "M" is.
fn size_of(letter: &str, window: &Window, cx: &App) -> ForeignSize {
    const EM: Pixels = px(100.0);
    let set = lettering(MathFont::Text, EM, window, cx).set(letter, window);
    ForeignSize {
        width: set.width / EM,
        above: 0.683,
        below: 0.0,
    }
}

/// How the letters of `font` are set.
fn lettering(font: MathFont, size: Pixels, window: &Window, cx: &App) -> Setting {
    let mut setting = Setting::here(0.0, false, window);
    setting.run.font.family = font.name().map_or_else(|| serif(cx), Into::into);
    setting.run.font.weight = FontWeight::NORMAL;
    setting.run.font.style = FontStyle::Normal;
    setting.size = size;
    setting
}

/// Draws `piece` from `at`, its left edge on the baseline, in `color` where it
/// has none of its own.
pub fn paint(
    piece: &MathPiece,
    at: Point<Pixels>,
    em: Pixels,
    color: Hsla,
    window: &mut Window,
    cx: &App,
) {
    let place = |x: f32, y: f32| at + point(em * x, em * y);
    let ink = |own: &Option<u32>| own.map_or(color, |own| rgba(own).into());
    for mark in &piece.marks {
        match mark {
            MathMark::Letter {
                letter,
                font,
                x,
                y,
                size,
                color,
            } => {
                let mut setting = lettering(*font, em * *size, window, cx);
                setting.run.color = ink(color);
                let set = setting.set(letter, window);
                setting.paint(&set.glyphs, place(*x, *y), window);
            }
            MathMark::Bar {
                x,
                y,
                width,
                height,
                color,
            } => {
                let bounds = bar(place(*x, *y), em * *width, em * *height, window);
                window.paint_quad(fill(bounds, ink(color)));
            }
            MathMark::Shape {
                steps,
                is_filled,
                color,
            } => {
                let mut path = match is_filled {
                    true => PathBuilder::fill(),
                    false => PathBuilder::stroke(px(STROKE)),
                };
                for step in steps {
                    match *step {
                        MathStep::Move { x, y } => path.move_to(place(x, y)),
                        MathStep::Line { x, y } => path.line_to(place(x, y)),
                        MathStep::Quad {
                            control_x,
                            control_y,
                            x,
                            y,
                        } => path.curve_to(place(x, y), place(control_x, control_y)),
                        MathStep::Cubic {
                            first_x,
                            first_y,
                            second_x,
                            second_y,
                            x,
                            y,
                        } => path.cubic_bezier_to(
                            place(x, y),
                            place(first_x, first_y),
                            place(second_x, second_y),
                        ),
                        MathStep::Close => path.close(),
                    }
                }
                // One without an area has nothing to draw.
                if let Ok(path) = path.build() {
                    window.paint_path(path, ink(color));
                }
            }
        }
    }
}

/// A line of a formula as a browser draws a border: at least a pixel thick, and
/// on whole pixels of the screen, so that it is sharp.
fn bar(at: Point<Pixels>, width: Pixels, height: Pixels, window: &Window) -> Bounds<Pixels> {
    let scale = window.scale_factor();
    let snapped = |length: Pixels| px((f32::from(length) * scale).round() / scale);
    let thick = |length: Pixels| snapped(length.max(px(1.0)));
    Bounds::new(
        point(at.x, snapped(at.y)),
        size(width.max(px(1.0)), thick(height)),
    )
}
