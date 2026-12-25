//! Whether a key is still held down. X11 repeats a key without saying so.

use std::time::{Duration, Instant};

use gpui::{KeyDownEvent, KeyUpEvent};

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
    pub fn pressed(&mut self, event: &KeyDownEvent) {
        let key = &event.keystroke.key;
        let is_down = self.let_go.is_none_or(|at| at.elapsed() < AGAIN);
        self.is_repeated = event.is_held || (is_down && self.key == *key);
        self.key.clone_from(key);
        self.let_go = None;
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
