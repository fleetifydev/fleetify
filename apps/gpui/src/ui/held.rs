//! Whether a key is still held down. X11 repeats a key without saying so, the
//! other systems say it.

use std::time::{Duration, Instant};

use gpui::{KeyUpEvent, Keystroke};

/// A key that is let go and pressed again within this is held: a repeat can
/// come as both.
const AGAIN: Duration = Duration::from_millis(20);

/// The key that was pressed last.
#[derive(Default)]
pub struct Held {
    key: String,
    let_go: Option<Instant>,
    is_repeated: bool,
}

impl Held {
    pub fn pressed(&mut self, stroke: &Keystroke) {
        let key = &stroke.key;
        let is_down = self.let_go.is_none_or(|at| at.elapsed() < AGAIN);
        // macOS doesn't tell when a key is let go that was pressed with Command.
        self.is_repeated = cfg!(target_os = "linux") && is_down && self.key == *key;
        self.key.clone_from(key);
        self.let_go = None;
    }

    /// The system says that the last press only repeats the one before.
    pub fn repeats(&mut self) {
        self.is_repeated = true;
    }

    pub fn let_go(&mut self, event: &KeyUpEvent) {
        if self.key == event.keystroke.key {
            self.let_go = Some(Instant::now());
        }
    }

    /// Whether the last press only repeats the one before.
    pub fn is_repeated(&self) -> bool {
        self.is_repeated
    }
}
