//! How a desktop service tells the UI that something happened.

use serde_json::Value;

/// Where the services' events go. The app decides what to do with them: the
/// Tauri app broadcasts each to its webview under the same name.
pub trait EventSink: Send + Sync {
    /// Sends `payload` as `event`. Best effort: an event nobody listens to, or
    /// that can't be delivered, is dropped.
    fn emit(&self, event: &str, payload: Value);
}
