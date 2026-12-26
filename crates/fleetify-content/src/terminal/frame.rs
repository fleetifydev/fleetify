//! What shows of a screen, ready to be drawn.

use std::ops::Range;
use std::sync::LazyLock;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line as Row, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use regex::Regex;

use super::{Place, Screen};

/// A colour. The theme has the first three kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum), uniffi(name = "TerminalInk"))]
pub enum Ink {
    /// The text's own.
    Text,
    /// The ground's.
    Ground,
    /// One of 16: black, red, green, yellow, blue, magenta, cyan and white, then
    /// the same brighter.
    Of {
        number: u8,
    },
    Rgb {
        hex: u32,
    },
}

/// Letters that look the same, one beside the other.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "TerminalRun")
)]
pub struct Run {
    /// Where it starts, and how many letters of the usual width it takes.
    pub column: u32,
    pub width: u32,
    pub text: String,
    pub ink: Ink,
    pub ground: Ink,
    pub is_bold: bool,
    pub is_dim: bool,
    pub is_slanted: bool,
    pub is_underlined: bool,
    pub is_struck: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "TerminalLine")
)]
pub struct Line {
    pub runs: Vec<Run>,
    /// What of it is selected: from the first of these columns up to the second.
    pub selected: Option<Columns>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "TerminalColumns")
)]
pub struct Columns {
    pub start: u32,
    pub end: u32,
}

/// How the cursor looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "TerminalCursorShape")
)]
pub enum Shape {
    Block,
    Underline,
    Beam,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "TerminalCursor")
)]
pub struct Cursor {
    pub column: u32,
    pub row: u32,
    /// How many letters of the usual width it is wide.
    pub width: u32,
    pub shape: Shape,
    /// The letter under it.
    pub letter: String,
}

/// What shows of a screen at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "TerminalFrame")
)]
pub struct Frame {
    pub columns: u32,
    pub rows: u32,
    pub lines: Vec<Line>,
    /// None while it is hidden, or out of what shows.
    pub cursor: Option<Cursor>,
    /// How many lines there are above the first that shows, and in all.
    pub above: u32,
    pub total: u32,
}

/// How many letters before and after the pointer an address is looked for in.
const REACH: usize = 2048;

/// How letters look.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    ink: Ink,
    ground: Ink,
    flags: Flags,
}

const SHOWN: Flags = Flags::BOLD
    .union(Flags::DIM)
    .union(Flags::ITALIC)
    .union(Flags::STRIKEOUT)
    .union(Flags::ALL_UNDERLINES);

impl Look {
    fn of(cell: &Cell) -> Self {
        let (mut ink, mut ground) = (ink_of(cell.fg), ink_of(cell.bg));
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut ink, &mut ground);
        }
        if cell.flags.contains(Flags::HIDDEN) {
            ink = ground;
        }
        Self {
            ink,
            ground,
            flags: cell.flags.intersection(SHOWN),
        }
    }

    fn is_plain(self) -> bool {
        self.ground == Ink::Ground
            && !self
                .flags
                .intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
    }

    fn run(self, column: usize, width: usize, text: String) -> Run {
        let has = |flag| self.flags.intersects(flag);
        Run {
            column: column as u32,
            width: width as u32,
            text,
            ink: self.ink,
            ground: self.ground,
            is_bold: has(Flags::BOLD),
            is_dim: has(Flags::DIM),
            is_slanted: has(Flags::ITALIC),
            is_underlined: has(Flags::ALL_UNDERLINES),
            is_struck: has(Flags::STRIKEOUT),
        }
    }
}

impl Screen {
    pub fn frame(&self) -> Frame {
        let grid = self.term.grid();
        let above = grid.display_offset();
        let content = self.term.renderable_content();
        let selected = content.selection;
        let lines = (0..self.size.rows).map(|row| {
            let row = Row(row as i32 - above as i32);
            let columns = selected.and_then(|range| {
                if row < range.start.line || row > range.end.line {
                    return None;
                }
                let start = if row == range.start.line || range.is_block {
                    range.start.column.0
                } else {
                    0
                };
                let end = if row == range.end.line || range.is_block {
                    range.end.column.0 + 1
                } else {
                    self.size.columns
                };
                Some(Columns {
                    start: start as u32,
                    end: end as u32,
                })
            });
            Line {
                runs: self.runs(row),
                selected: columns,
            }
        });
        let cursor = content.cursor;
        let row = cursor.point.line.0 + above as i32;
        let shape = match cursor.shape {
            CursorShape::Hidden => None,
            CursorShape::Underline => Some(Shape::Underline),
            CursorShape::Beam => Some(Shape::Beam),
            CursorShape::Block | CursorShape::HollowBlock => Some(Shape::Block),
        };
        let shape = shape.filter(|_| {
            self.has(TermMode::SHOW_CURSOR) && (0..self.size.rows as i32).contains(&row)
        });
        let cell = &grid[cursor.point];
        Frame {
            columns: self.size.columns as u32,
            rows: self.size.rows as u32,
            lines: lines.collect(),
            cursor: shape.map(|shape| Cursor {
                column: cursor.point.column.0 as u32,
                row: row as u32,
                width: if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                },
                shape,
                letter: letters(cell),
            }),
            above: (grid.history_size() - above) as u32,
            total: grid.total_lines() as u32,
        }
    }

    /// The letters of a line. What a font may give another width than the usual
    /// one stands alone, so that the rest stays in its columns.
    fn runs(&self, row: Row) -> Vec<Run> {
        let cells = &self.term.grid()[row];
        let mut runs: Vec<Run> = Vec::new();
        let mut open: Option<(Look, usize, String)> = None;
        let close = |open: &mut Option<(Look, usize, String)>, runs: &mut Vec<Run>| {
            let Some((look, column, mut text)) = open.take() else {
                return;
            };
            if look.is_plain() {
                let kept = text.trim_end_matches(' ').len();
                text.truncate(kept);
            }
            let width = text.chars().count();
            if !text.is_empty() {
                runs.push(look.run(column, width, text));
            }
        };
        for column in 0..self.size.columns {
            let cell = &cells[Column(column)];
            let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let look = Look::of(cell);
            let letter = if cell.flags.intersects(spacer) || cell.c.is_control() {
                ' '
            } else {
                cell.c
            };
            let is_usual = letter.is_ascii() && cell.zerowidth().is_none();
            if !is_usual {
                close(&mut open, &mut runs);
                let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                runs.push(look.run(column, width, letters(cell)));
                continue;
            }
            match &mut open {
                Some((had, _, text)) if *had == look => text.push(letter),
                _ => {
                    close(&mut open, &mut runs);
                    open = Some((look, column, letter.to_string()));
                }
            }
        }
        close(&mut open, &mut runs);
        runs
    }

    /// The web address at `place`, with the columns of its line that it takes:
    /// one the program named, or one that is written there.
    pub fn link(&self, place: Place) -> Option<(String, Range<usize>)> {
        static WEB: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"https?://[^\s"'<>\\^`{|}]*[^\s"':,.!?{}|\\^~\[\]`()<>]"#)
                .expect("a valid pattern")
        });
        let (point, _) = self.at(place);
        let grid = self.term.grid();
        let named = |column: usize| grid[point.line][Column(column)].hyperlink();
        if let Some(link) = named(point.column.0) {
            let is_it = |column: &usize| named(*column).as_ref() == Some(&link);
            let start = (0..point.column.0).rev().take_while(is_it).last();
            let end = (point.column.0..self.size.columns).take_while(is_it).last();
            let start = start.unwrap_or(point.column.0);
            let end = end.map_or(point.column.0 + 1, |end| end + 1);
            let is_web = link.uri().starts_with("https://") || link.uri().starts_with("http://");
            return is_web.then(|| (link.uri().to_owned(), start..end));
        }
        // An address can go on over several lines, but the pointer moves often.
        let rows = (REACH / self.size.columns).max(1) as i32;
        let first = Point::new(point.line - rows, Column(0));
        let last = Point::new(point.line + rows, grid.last_column());
        let start = self.term.line_search_left(point).max(first);
        let end = self.term.line_search_right(point).min(last);
        let mut text = String::new();
        let mut places = Vec::new();
        let mut now = start;
        loop {
            let cell = &grid[now];
            if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                text.push(cell.c);
                places.push((text.len(), now));
            }
            if now >= end {
                break;
            }
            now = if now.column.0 + 1 < self.size.columns {
                Point::new(now.line, now.column + 1)
            } else {
                Point::new(now.line + 1, Column(0))
            };
        }
        let found = WEB.find_iter(&text).find(|found| {
            let within = |(to, _): &&(usize, Point)| *to > found.start() && *to <= found.end();
            places.iter().filter(within).any(|(_, at)| *at == point)
        })?;
        let here = places
            .iter()
            .filter(|(to, at)| *to > found.start() && *to <= found.end() && at.line == point.line)
            .map(|(_, at)| at.column.0);
        let (first, last) = (here.clone().min()?, here.max()?);
        Some((found.as_str().to_owned(), first..last + 1))
    }
}

fn letters(cell: &Cell) -> String {
    let more = cell.zerowidth().unwrap_or_default();
    std::iter::once(cell.c)
        .chain(more.iter().copied())
        .collect()
}

fn ink_of(color: Color) -> Ink {
    match color {
        Color::Spec(rgb) => Ink::Rgb {
            hex: u32::from_be_bytes([0, rgb.r, rgb.g, rgb.b]),
        },
        Color::Indexed(number @ 0..16) => Ink::Of { number },
        Color::Indexed(number) => Ink::Rgb {
            hex: indexed(number),
        },
        Color::Named(name) => match name {
            NamedColor::Background => Ink::Ground,
            name if (name as usize) < 16 => Ink::Of { number: name as u8 },
            name if (name as usize) >= NamedColor::DimBlack as usize
                && (name as usize) <= NamedColor::DimWhite as usize =>
            {
                Ink::Of {
                    number: (name as usize - NamedColor::DimBlack as usize) as u8,
                }
            }
            _ => Ink::Text,
        },
    }
}

/// The colours from 16 on: a cube of 6 by 6 by 6, then 24 greys.
fn indexed(number: u8) -> u32 {
    if number >= 232 {
        let grey = u32::from(number - 232) * 10 + 8;
        return grey << 16 | grey << 8 | grey;
    }
    let number = u32::from(number - 16);
    let part = |of: u32| if of == 0 { 0 } else { of * 40 + 55 };
    part(number / 36) << 16 | part(number / 6 % 6) << 8 | part(number % 6)
}
