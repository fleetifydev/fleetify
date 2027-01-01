//! How a desktop service tells the UI that something happened.

use serde_json::Value;

/// Where the services' events go. The app decides what to do with them.
pub trait EventSink: Send + Sync {
    /// Sends `payload` as `event`. Best effort: an event nobody listens to, or
    /// that can't be delivered, is dropped.
    fn emit(&self, event: &str, payload: Value);
}
