//! Small helpers for the stream loops.

use super::*;

/// Accumulate consecutive text/thinking deltas into one block (parity with
/// the `_parts` accumulation that collapses to a single block on persist).
pub(super) fn push_text(content: &mut Vec<Value>, kind: &str, chunk: &str) {
    if let Some(last) = content.last_mut() {
        if last.get("type").and_then(|x| x.as_str()) == Some(kind) {
            // Append in place instead of cloning the whole accumulated string
            // and reallocating it on every delta (was O(n) per chunk → O(n²)
            // per turn). String::push_str is amortized O(chunk) — this sits on
            // the hottest, most-concurrent path under a 20-agent fleet.
            if let Some(Value::String(s)) = last.get_mut("text") {
                s.push_str(chunk);
                return;
            }
        }
    }
    content.push(json!({"type": kind, "text": chunk}));
}

/// Opens a provider's sign-in URL (`AuthRequired`) in the browser. False
/// when that failed, so the renderer's info card shows the link to click
/// instead. The URL comes from the provider CLI's output: `open_external`
/// refuses anything but a clean web or email link.
pub(super) fn open_auth_url(provider: &str, url: &str) -> bool {
    match crate::open_external::open_url(url) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!(
                provider = %provider,
                url = %url,
                error = %e,
                "open browser for auth URL failed; renderer falls back to clickable link"
            );
            false
        }
    }
}
