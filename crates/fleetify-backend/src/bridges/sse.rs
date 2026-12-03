//! Server-sent-event framing shared by the HTTP bridges (OpenAI-compatible
//! chat, the tool-calling adapter, Perplexity).

use serde_json::Value;

/// Where the next complete event in `buf` ends: the index of its blank-line
/// separator and the separator's length. Both LF-LF and CRLF-CRLF framing
/// are valid SSE; matching LF-LF alone left a CRLF-framed stream buffered
/// until the end and then discarded, an empty reply with no error.
pub fn next_event_end(buf: &[u8]) -> Option<(usize, usize)> {
    let lf = buf.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2));
    let crlf = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| (i, 4));
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// The message of an error a provider sends inside a 200 stream
/// (`{"error": {"message": "..."}}`, or `{"error": "..."}`). Ignored, it
/// left the user with an empty or cut-off reply and no reason.
pub fn inband_error(payload: &Value) -> Option<String> {
    let error = payload.get("error")?;
    if error.is_null() {
        return None;
    }
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| error.to_string());
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn events_end_at_a_blank_line_in_either_framing() {
        assert_eq!(next_event_end(b"data: a\n\ndata: b"), Some((7, 2)));
        assert_eq!(next_event_end(b"data: a\r\n\r\ndata: b"), Some((7, 4)));
        assert_eq!(next_event_end(b"data: partial"), None);
    }

    #[test]
    fn an_in_band_error_yields_its_message() {
        assert_eq!(
            inband_error(&json!({"error": {"message": "model not found", "code": 404}})),
            Some("model not found".to_string())
        );
        assert_eq!(
            inband_error(&json!({"error": "overloaded"})),
            Some("overloaded".into())
        );
        assert_eq!(inband_error(&json!({"choices": []})), None);
        assert_eq!(inband_error(&json!({"error": null})), None);
    }
}
