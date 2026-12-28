//! How a terminal is drawn: each letter in its cell.

use fleetify_content::terminal::{Frame, Ink, Line, Run, Shape, Theme};
use gpui::{
    canvas, fill, font, outline, point, prelude::*, px, rgb, size, App, BorderStyle, Bounds,
    CursorStyle, ElementInputHandler, Entity, Font, FontFeatures, FontStyle, FontWeight, Hitbox,
    HitboxBehavior, Hsla, MouseMoveEvent, MouseUpEvent, Pixels, SharedString, StrikethroughStyle,
    TextRun, UnderlineStyle, Window,
};

use super::{Cell, TerminalView};
use crate::assets::mono;
use crate::theme::{hsla, palette};

/// How high a line is, of its letters.
const LINE: f32 = 1.32;

fn face(cx: &App) -> Font {
    Font {
        features: FontFeatures::disable_ligatures(),
        ..font(mono(cx))
    }
}

/// How big a letter is, in whole pixels of the screen from line to line.
fn cell(letters: f32, window: &Window, cx: &App) -> Cell {
    let text = window.text_system();
    let face = text.resolve_font(&face(cx));
    let (size, scale) = (px(letters), window.scale_factor());
    let width = text.advance(face, size, 'W');
    let width = width.map_or(px(letters * 0.6), |advance| advance.width);
    // The web rounds what is above the letters' line, and what is below it.
    let high = text.ascent(face, size).round() + text.descent(face, size).abs().round();
    let high = (f32::from(high) * scale).ceil() * LINE;
    Cell {
        width: width.max(px(1.0)),
        height: px((high.floor() / scale).max(1.0)),
    }
}

/// The colours that a frame is drawn in.
struct Inks {
    theme: Theme,
    ground: Hsla,
}

impl Inks {
    fn of(&self, ink: Ink) -> Hsla {
        match ink {
            Ink::Text => rgb(self.theme.text).into(),
            Ink::Ground => self.ground,
            Ink::Of { number } => rgb(self.theme.own[usize::from(number % 16)]).into(),
            Ink::Rgb { hex } => rgb(hex).into(),
        }
    }
}

/// The letters of `view`, which take all the room there is.
pub fn letters(view: Entity<TerminalView>) -> impl IntoElement {
    let own = view.clone();
    canvas(
        move |whole, window, cx| {
            let cell = cell(view.read(cx).letters, window, cx);
            view.update(cx, |view, cx| view.fit(whole, cell, window, cx));
            window.insert_hitbox(whole, HitboxBehavior::Normal)
        },
        move |whole, over, window, cx| {
            listen(&own, &over, window);
            let focus = own.read(cx).focus.clone();
            window.handle_input(&focus, ElementInputHandler::new(whole, own.clone()), cx);
            own.update(cx, |view, cx| view.paint(&over, window, cx));
        },
    )
    .size_full()
}

/// Follows the pointer, also outside once it is pressed.
fn listen(view: &Entity<TerminalView>, over: &Hitbox, window: &mut Window) {
    let (of, hitbox) = (view.clone(), over.clone());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.bubble() {
            let is_over = hitbox.is_hovered(window);
            of.update(cx, |view, cx| {
                view.moved(event.position, event.modifiers, is_over, window, cx);
            });
        }
    });
    let of = view.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() {
            of.update(cx, |view, cx| {
                view.released(event.position, event.modifiers, event.click_count, cx);
            });
        }
    });
}

impl TerminalView {
    /// Where `width` letters are, from this place on.
    pub(super) fn bounds(&self, row: u32, column: u32, width: u32) -> Bounds<Pixels> {
        let Cell {
            width: wide,
            height,
        } = self.cell;
        let from = point(wide * column as f32, height * row as f32);
        Bounds::new(self.area.origin + from, size(wide * width as f32, height))
    }

    fn paint(&mut self, over: &Hitbox, window: &mut Window, cx: &mut App) {
        let Some(frame) = self.frame() else { return };
        let palette = palette(window, cx);
        let inks = Inks {
            theme: Theme::of(palette.pick(true, false)),
            ground: hsla(palette.theme.color.surface.card),
        };
        window.set_cursor_style(
            if self.link.is_some() {
                CursorStyle::PointingHand
            } else {
                CursorStyle::IBeam
            },
            over,
        );
        for (row, line) in frame.lines.iter().enumerate() {
            self.paint_ground(row as u32, line, &inks, window);
            for run in &line.runs {
                self.paint_run(row as u32, run, inks.of(run.ink), window, cx);
            }
        }
        if let Some(link) = &self.link {
            let width = (link.end - link.start) as u32;
            let at = self.bounds(link.row as u32, link.start as u32, width);
            let line = Bounds::from_corners(
                at.bottom_left() - point(px(0.0), px(3.0)),
                at.bottom_right() - point(px(0.0), px(2.0)),
            );
            window.paint_quad(fill(line, inks.of(Ink::Text)));
        }
        self.paint_cursor(&frame, &inks, window, cx);
    }

    /// What is under the letters: their own ground, and what is selected.
    fn paint_ground(&self, row: u32, line: &Line, inks: &Inks, window: &mut Window) {
        for run in line.runs.iter().filter(|run| run.ground != Ink::Ground) {
            let at = self.bounds(row, run.column, run.width);
            window.paint_quad(fill(at, inks.of(run.ground)));
        }
        if let Some(selected) = line.selected.filter(|part| part.end > part.start) {
            let at = self.bounds(row, selected.start, selected.end - selected.start);
            let strength = f32::from(inks.theme.selection_strength) / 100.0;
            let over = Hsla::from(rgb(inks.theme.selection)).opacity(strength);
            window.paint_quad(fill(at, inks.ground.blend(over)));
        }
    }

    fn paint_run(&self, row: u32, run: &Run, color: Hsla, window: &mut Window, cx: &mut App) {
        let color = if run.is_dim {
            color.opacity(0.5)
        } else {
            color
        };
        let face = Font {
            weight: if run.is_bold {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            },
            style: if run.is_slanted {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            ..face(cx)
        };
        let text = SharedString::from(run.text.clone());
        let shown = TextRun {
            len: text.len(),
            font: face,
            color,
            background_color: None,
            underline: run.is_underlined.then(|| UnderlineStyle {
                thickness: px(1.0),
                color: Some(color),
                wavy: false,
            }),
            strikethrough: run.is_struck.then(|| StrikethroughStyle {
                thickness: px(1.0),
                color: Some(color),
            }),
        };
        // Each letter in its cell, whatever the font says.
        let is_usual = text.is_ascii();
        let width = if is_usual {
            self.cell.width
        } else {
            self.cell.width * run.width as f32
        };
        let line = window
            .text_system()
            .shape_line(text, px(self.letters), &[shown], Some(width));
        let at = self.bounds(row, run.column, run.width);
        let painted = line.paint(
            at.origin,
            self.cell.height,
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
        if let Err(why) = painted {
            tracing::debug!(%why, "letters of a terminal weren't drawn");
        }
    }

    fn paint_cursor(&mut self, frame: &Frame, inks: &Inks, window: &mut Window, cx: &mut App) {
        let Some(cursor) = &frame.cursor else { return };
        let color = Hsla::from(rgb(inks.theme.cursor));
        let at = self.bounds(cursor.row, cursor.column, cursor.width);
        if !self.composed.is_empty() {
            // What is still composed stands where it will be.
            let width = self.composed.chars().count() as u32;
            window.paint_quad(fill(
                self.bounds(cursor.row, cursor.column, width),
                inks.ground,
            ));
            let run = plain_run(cursor.column, self.composed.clone(), true);
            self.paint_run(cursor.row, &run, inks.of(Ink::Text), window, cx);
            return;
        }
        if !self.focus.is_focused(window) || !window.is_window_active() {
            window.paint_quad(outline(at, color, BorderStyle::Solid));
            return;
        }
        let shown = self.caret();
        self.drawn = shown;
        let color = color.opacity(shown);
        match cursor.shape {
            Shape::Block => {
                window.paint_quad(fill(at, color).corner_radii(px(2.0)));
                let run = plain_run(cursor.column, cursor.letter.clone(), false);
                let on = Hsla::from(rgb(inks.theme.on_cursor)).opacity(shown);
                self.paint_run(cursor.row, &run, on, window, cx);
            }
            Shape::Beam => {
                let at = Bounds::new(at.origin, size(px(1.0), at.size.height));
                window.paint_quad(fill(at, color));
            }
            Shape::Underline => {
                let line = at.bottom_left() - point(px(0.0), px(1.0));
                window.paint_quad(fill(Bounds::new(line, size(at.size.width, px(1.0))), color));
            }
        }
    }
}

fn plain_run(column: u32, text: String, is_underlined: bool) -> Run {
    Run {
        column,
        width: text.chars().count() as u32,
        text,
        ink: Ink::Text,
        ground: Ink::Ground,
        is_bold: false,
        is_dim: false,
        is_slanted: false,
        is_underlined,
        is_struck: false,
    }
}
