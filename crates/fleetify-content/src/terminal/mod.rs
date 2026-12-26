//! A terminal's screen: what a program writes becomes lines of letters with
//! colours, and what the user presses what the program reads
//! (`workspace/xterm-shell.tsx`). It neither starts a program nor draws.

mod frame;
mod keys;
mod mouse;
mod theme;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line as Row, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler as _, Processor, Rgb, Timeout};

pub use frame::{Columns, Cursor, Frame, Ink, Line, Run, Shape};
pub use keys::{Held, Key};
pub use mouse::{Button, Press};
pub use theme::{caret, Theme};

/// How many lines stay above the screen.
const HISTORY: usize = 10_000;
/// The smallest a terminal gets.
const LEAST: Size = Size {
    columns: 2,
    rows: 1,
};

/// How many letters are on a line, and how many lines on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub columns: usize,
    pub rows: usize,
}

impl Size {
    fn at_least(self) -> Self {
        Self {
            columns: self.columns.max(LEAST.columns),
            rows: self.rows.max(LEAST.rows),
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// A place on the screen, from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub column: usize,
    pub row: usize,
    /// In the right half of the letter there.
    pub is_right: bool,
}

/// What a press takes along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Letters,
    Words,
    Lines,
}

/// The colours that a program can ask for: 16 of its own, then the text's, the
/// ground's and the cursor's.
pub type Colors = [u32; 19];

/// What the emulator has to say, until it is asked.
#[derive(Clone, Default)]
struct Said(Arc<Mutex<Vec<Event>>>);

impl EventListener for Said {
    fn send_event(&self, event: Event) {
        let mut said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        said.push(event);
    }
}

impl Said {
    fn take(&self) -> Vec<Event> {
        let mut said = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut said)
    }
}

/// Shows what comes in at once, also when a program asks to have it held back
/// until all is there: one that ends before that would leave the rest unseen.
#[derive(Default)]
struct AtOnce;

impl Timeout for AtOnce {
    fn set_timeout(&mut self, _: Duration) {}

    fn clear_timeout(&mut self) {}

    fn pending_timeout(&self) -> bool {
        false
    }
}

/// The screen of a terminal, with the lines above it.
pub struct Screen {
    term: Term<Said>,
    parser: Processor<AtOnce>,
    said: Said,
    size: Size,
    colors: Colors,
    title: Option<String>,
}

impl Screen {
    pub fn new(size: Size, colors: Colors) -> Self {
        let size = size.at_least();
        let said = Said::default();
        let config = Config {
            scrolling_history: HISTORY,
            // A program doesn't reach the user's clipboard, as today.
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, said.clone()),
            parser: Processor::new(),
            said,
            size,
            colors,
            title: None,
        }
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// The title that the program gave the terminal.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The colours to tell a program that asks.
    pub fn set_colors(&mut self, colors: Colors) {
        self.colors = colors;
    }

    /// Takes what the program wrote. Returns what it has to be answered.
    pub fn write(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser.advance(&mut self.term, bytes);
        let mut answer = Vec::new();
        for event in self.said.take() {
            match event {
                Event::PtyWrite(text) => answer.extend(text.into_bytes()),
                Event::ColorRequest(which, say) => {
                    // 256 and on are the text, the ground and the cursor.
                    let at = match which {
                        0..16 => which,
                        256..=258 => which - 240,
                        _ => continue,
                    };
                    let [_, r, g, b] = self.colors[at].to_be_bytes();
                    answer.extend(say(Rgb { r, g, b }).into_bytes());
                }
                Event::TextAreaSizeRequest(say) => {
                    let size = WindowSize {
                        num_lines: self.size.rows as u16,
                        num_cols: self.size.columns as u16,
                        cell_width: 0,
                        cell_height: 0,
                    };
                    answer.extend(say(size).into_bytes());
                }
                Event::Title(title) => self.title = Some(title),
                Event::ResetTitle => self.title = None,
                _ => {}
            }
        }
        answer
    }

    /// Gives it another size. False when it has that already.
    pub fn resize(&mut self, size: Size) -> bool {
        let size = size.at_least();
        if size == self.size {
            return false;
        }
        self.size = size;
        self.term.resize(size);
        true
    }

    // What shows of it

    /// Shows `lines` further up, or down where they are negative.
    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    /// Goes to how far down it is: 0 at the oldest line, 1 at the screen itself.
    pub fn scroll_to(&mut self, part: f32) {
        let above = self.term.grid().history_size();
        let to = (above as f32 * (1.0 - part.clamp(0.0, 1.0))).round() as i32;
        let now = self.term.grid().display_offset() as i32;
        self.scroll(to - now);
    }

    pub fn scroll_to_end(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    /// Clears all but the line that the cursor is on, which goes to the top.
    pub fn clear(&mut self) {
        self.term.selection = None;
        self.scroll_to_end();
        self.term.clear_screen(ClearMode::Saved);
        let cursor = self.term.grid().cursor.point;
        let above = cursor.line.0.max(0) as usize;
        if above > 0 {
            let whole = Row(0)..Row(self.size.rows as i32);
            self.term.grid_mut().scroll_up(&whole, above);
            self.term.grid_mut().cursor.point.line = Row(0);
            // What went up isn't to be seen again.
            self.term.clear_screen(ClearMode::Saved);
        }
    }

    // What is selected

    pub fn select(&mut self, place: Place, reach: Reach) {
        let kind = match reach {
            Reach::Letters => SelectionType::Simple,
            Reach::Words => SelectionType::Semantic,
            Reach::Lines => SelectionType::Lines,
        };
        let (point, side) = self.at(place);
        self.term.selection = Some(Selection::new(kind, point, side));
    }

    /// Has the selection go to `place`.
    pub fn select_to(&mut self, place: Place) {
        let (point, side) = self.at(place);
        if let Some(selection) = &mut self.term.selection {
            selection.update(point, side);
        }
    }

    pub fn select_all(&mut self) {
        let grid = self.term.grid();
        let (first, last) = (grid.topmost_line(), grid.bottommost_line());
        let start = Point::new(first, Column(0));
        let end = Point::new(last, grid.last_column());
        let mut all = Selection::new(SelectionType::Simple, start, Side::Left);
        all.update(end, Side::Right);
        self.term.selection = Some(all);
    }

    pub fn select_none(&mut self) {
        self.term.selection = None;
    }

    /// What is selected, if anything is.
    pub fn selected(&self) -> Option<String> {
        let text = self.term.selection_to_string();
        text.filter(|text| !text.is_empty())
    }

    /// All its lines, without the empty ones at its end.
    pub fn text(&self) -> String {
        let grid = self.term.grid();
        let start = Point::new(grid.topmost_line(), Column(0));
        let end = Point::new(grid.bottommost_line(), grid.last_column());
        let text = self.term.bounds_to_string(start, end);
        text.trim_end_matches('\n').to_owned()
    }

    /// Where `place` is among all lines.
    fn at(&self, place: Place) -> (Point, Side) {
        let row = place.row.min(self.size.rows - 1) as i32;
        let above = self.term.grid().display_offset() as i32;
        let column = Column(place.column.min(self.size.columns - 1));
        let side = if place.is_right {
            Side::Right
        } else {
            Side::Left
        };
        (Point::new(Row(row - above), column), side)
    }

    fn has(&self, mode: TermMode) -> bool {
        self.term.mode().intersects(mode)
    }
}
