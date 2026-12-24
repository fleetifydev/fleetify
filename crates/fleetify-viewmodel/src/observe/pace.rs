//! How often a view model publishes.

use std::time::Duration;

use tokio::time::Instant;

/// The least time between two updates: a frame at 60 Hz.
const FRAME: Duration = Duration::from_millis(16);

/// Gathers what changes within a frame into one update. The first change
/// after a quiet time goes out at once.
#[derive(Debug, Default)]
pub(crate) struct Pace {
    last: Option<Instant>,
    due: Option<Instant>,
}

impl Pace {
    /// Something changed at `now`.
    pub fn changed(&mut self, now: Instant) {
        if self.due.is_none() {
            let earliest = self.last.map_or(now, |last| last + FRAME);
            self.due = Some(earliest.max(now));
        }
    }

    /// When to publish, if anything changed since the last time.
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// It was published at `now`.
    pub fn published(&mut self, now: Instant) {
        self.due = None;
        self.last = Some(now);
    }
}
