//! The clock the runtime dates and expires things by.

use std::time::{SystemTime, UNIX_EPOCH};

/// Wall-clock time, in Unix milliseconds: when a record was written, and
/// whether a command has expired. A trait, so a test can set the time instead
/// of waiting for it.
pub trait Clock: Send + Sync + 'static {
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> i64;
}

/// The system's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_millis() as i64)
            .unwrap_or(0) // a system clock set before 1970
    }
}
