//! A terminal: a program's screen, and what the user does with it.

use std::time::Duration;

use fleetify_content::terminal::{
    caret, Button, Frame, Held, Key, Place, Press, Reach, Size, Theme,
};
use fleetify_host::terminal::{Agent, Job, Purpose, Standing, Terminal};
use tokio::sync::{watch, Mutex, Notify};

use crate::Core;

/// What a terminal on a server is for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalJob {
    /// The user's shell there.
    Shell,
    /// The sign-in of the agent `id`, which the user knows by `name`.
    SignIn { id: String, name: String },
    /// Its install.
    Install { id: String, name: String },
}

impl From<TerminalJob> for Job {
    fn from(job: TerminalJob) -> Self {
        match job {
            TerminalJob::Shell => Self::Shell,
            TerminalJob::SignIn { id, name } => Self::SignIn(Agent { id, name }),
            TerminalJob::Install { id, name } => Self::Install(Agent { id, name }),
        }
    }
}

/// What a terminal on `server` is called.
#[uniffi::export]
pub fn terminal_title(job: TerminalJob, server: &str) -> String {
    Job::from(job).title(server)
}

/// How a terminal looks. The ground is that of the surface it is on.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TerminalTheme {
    pub text: u32,
    pub cursor: u32,
    /// The letter under the cursor.
    pub on_cursor: u32,
    /// What lies over selected letters, and how strong it is, up to 1.
    pub selection: u32,
    pub selection_strength: f32,
    /// The 16 that programs name by number.
    pub own: Vec<u32>,
}

#[uniffi::export]
pub fn terminal_theme(is_dark: bool) -> TerminalTheme {
    let theme = Theme::of(is_dark);
    TerminalTheme {
        text: theme.text,
        cursor: theme.cursor,
        on_cursor: theme.on_cursor,
        selection: theme.selection,
        selection_strength: f32::from(theme.selection_strength) / 100.0,
        own: theme.own.into(),
    }
}

/// How much of the cursor shows, this long after something last changed.
#[uniffi::export]
pub fn terminal_caret(milliseconds: u64) -> f32 {
    caret(Duration::from_millis(milliseconds))
}

/// How many letters fit beside each other, and how many lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalSize {
    pub columns: usize,
    pub rows: usize,
}

impl From<TerminalSize> for Size {
    fn from(size: TerminalSize) -> Self {
        Self {
            columns: size.columns,
            rows: size.rows,
        }
    }
}

/// A place on the screen, from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalPlace {
    pub column: usize,
    pub row: usize,
    /// In the right half of the letter there.
    pub is_right: bool,
}

impl From<TerminalPlace> for Place {
    fn from(place: TerminalPlace) -> Self {
        Self {
            column: place.column,
            row: place.row,
            is_right: place.is_right,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalButton {
    Left,
    Middle,
    Right,
}

/// What the mouse did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TerminalPress {
    Down { button: TerminalButton },
    Up { button: TerminalButton },
    Move { button: Option<TerminalButton> },
}

impl From<TerminalButton> for Button {
    fn from(button: TerminalButton) -> Self {
        match button {
            TerminalButton::Left => Self::Left,
            TerminalButton::Middle => Self::Middle,
            TerminalButton::Right => Self::Right,
        }
    }
}

impl From<TerminalPress> for Press {
    fn from(press: TerminalPress) -> Self {
        match press {
            TerminalPress::Down { button } => Self::Down(button.into()),
            TerminalPress::Up { button } => Self::Up(button.into()),
            TerminalPress::Move { button } => Self::Move(button.map(Into::into)),
        }
    }
}

/// How a program ended. It has no code if it couldn't start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TerminalEnd {
    pub code: Option<i64>,
}

/// A web address, and the columns that it takes of its line.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalLink {
    pub address: String,
    pub start: usize,
    pub end: usize,
}

/// A terminal. Its program ends with it.
#[derive(uniffi::Object)]
pub struct TerminalScreen {
    terminal: Terminal,
    /// Held by whoever waits for the next change.
    changes: Mutex<watch::Receiver<u64>>,
    closed: Notify,
}

#[uniffi::export]
impl Core {
    /// Opens a terminal on the server `id`, which the user calls `name`.
    /// `ground` is the colour of the surface that it is on.
    pub fn server_terminal(
        &self,
        id: String,
        name: String,
        job: TerminalJob,
        size: TerminalSize,
        is_dark: bool,
        ground: u32,
    ) -> TerminalScreen {
        let purpose = Purpose::Server {
            id,
            name,
            job: job.into(),
        };
        let colors = Theme::of(is_dark).colors(ground);
        let runtime = self.link.handle().clone();
        let terminal = Terminal::open(purpose, size.into(), colors, runtime);
        TerminalScreen {
            changes: Mutex::new(terminal.watch()),
            terminal,
            closed: Notify::new(),
        }
    }
}

#[uniffi::export]
impl TerminalScreen {
    /// Returns once something changed. False when it is closed.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.changed() => changed.is_ok(),
        }
    }

    /// Ends the program, and the wait for the next change.
    pub fn close(&self) {
        self.terminal.end();
        self.closed.notify_one();
    }

    /// The code that its program ended with, once it has.
    pub fn ended(&self) -> Option<TerminalEnd> {
        match self.terminal.standing() {
            Standing::Ended(code) => Some(TerminalEnd { code }),
            Standing::Starting | Standing::Running => None,
        }
    }

    /// What shows of it now.
    pub fn frame(&self) -> Frame {
        self.terminal.look(|screen| screen.frame())
    }

    pub fn resize(&self, size: TerminalSize) {
        self.terminal.resize(size.into());
    }

    /// Hands a key to the program. Whether it means anything to it.
    pub fn key(&self, key: &Key, held: Held) -> bool {
        self.terminal.type_in(|screen| screen.key(key, held))
    }

    /// Hands typed text to the program.
    pub fn write(&self, text: String) {
        self.terminal.type_in(|_| Some(text.into_bytes()));
    }

    pub fn paste(&self, text: &str) {
        self.terminal.type_in(|screen| Some(screen.paste(text)));
    }

    /// The terminal has the keyboard now, or lost it.
    pub fn focus(&self, has: bool) {
        self.terminal.send(|screen| screen.focus(has));
    }

    /// Selects at `place`: letters, or whole words after a second click and
    /// whole lines after a third.
    pub fn select(&self, place: TerminalPlace, clicks: usize) {
        let reach = match clicks % 3 {
            1 => Reach::Letters,
            2 => Reach::Words,
            _ => Reach::Lines,
        };
        self.terminal
            .change(|screen| screen.select(place.into(), reach));
    }

    /// Has the selection go to `place`, after the screen went `scroll` lines up.
    pub fn select_to(&self, place: TerminalPlace, scroll: i32) {
        self.terminal.change(|screen| {
            if scroll != 0 {
                screen.scroll(scroll);
            }
            screen.select_to(place.into());
        });
    }

    pub fn select_all(&self) {
        self.terminal.change(|screen| screen.select_all());
    }

    pub fn select_none(&self) {
        self.terminal.change(|screen| screen.select_none());
    }

    /// What is selected, if anything is.
    pub fn selected(&self) -> Option<String> {
        self.terminal.look(|screen| screen.selected())
    }

    /// Clears all but the line that the cursor is on.
    pub fn clear(&self) {
        self.terminal.change(|screen| screen.clear());
    }

    /// Goes to how far down it is: 0 at the oldest line, 1 at the end.
    pub fn scroll_to(&self, part: f32) {
        self.terminal.change(|screen| screen.scroll_to(part));
    }

    /// The wheel turned by `lines`, up where that is positive. It is the
    /// program's where that has the mouse, unless `is_users`. Whether the screen
    /// scrolled instead.
    pub fn wheel(&self, lines: i32, place: TerminalPlace, held: Held, is_users: bool) -> bool {
        self.terminal.wheel(lines, place.into(), held, is_users)
    }

    /// Whether the program has the mouse for itself.
    pub fn takes_mouse(&self) -> bool {
        self.terminal.look(|screen| screen.takes_mouse())
    }

    /// Hands to the program what the mouse did, if it asked for that.
    pub fn mouse(&self, press: TerminalPress, place: TerminalPlace, held: Held) {
        self.terminal
            .send(|screen| screen.mouse(press.into(), place.into(), held));
    }

    /// The web address at `place`.
    pub fn link(&self, place: TerminalPlace) -> Option<TerminalLink> {
        let link = self.terminal.look(|screen| screen.link(place.into()));
        link.map(|(address, columns)| TerminalLink {
            address,
            start: columns.start,
            end: columns.end,
        })
    }
}
