//! What the UI hears about connections: where each one stands and which ssh
//! prompts are waiting for the user, sent as [`RemoteEvent`]s.

use serde::Serialize;

use super::errors::ErrorKind;
use super::prompts::PromptRequest;

/// Where a connection stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnState {
    Disconnected,
    Connecting,
    /// Connecting, and ssh is waiting for the user to answer `prompt_id`.
    NeedsYou {
        prompt_id: String,
    },
    /// `latency_ms`: the last measured round trip, none before the first;
    /// `since`: when it connected (RFC 3339).
    Connected {
        latency_ms: Option<u32>,
        since: String,
    },
    /// The last connect failed. `message` is for the user, `detail` is the
    /// end of ssh's stderr for a "Details" view.
    Error {
        error: ErrorKind,
        message: String,
        detail: String,
    },
}

/// A change the UI shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RemoteEvent {
    /// Connection `id` is now in `state`.
    State { id: String, state: ConnState },
    /// ssh asked something; the UI asks the user.
    Prompt { prompt: PromptRequest },
    /// Prompt `id` was answered, cancelled or abandoned: close its dialog.
    PromptClosed { id: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::remote::prompts::PromptKind;
    use serde_json::json;

    #[test]
    fn states_and_events_serialize_for_the_ui() {
        let cases = [
            (
                RemoteEvent::State {
                    id: "c1".into(),
                    state: ConnState::Disconnected,
                },
                json!({"type": "state", "id": "c1", "state": {"kind": "disconnected"}}),
            ),
            (
                RemoteEvent::State {
                    id: "c1".into(),
                    state: ConnState::Connecting,
                },
                json!({"type": "state", "id": "c1", "state": {"kind": "connecting"}}),
            ),
            (
                RemoteEvent::State {
                    id: "c1".into(),
                    state: ConnState::NeedsYou {
                        prompt_id: "p1".into(),
                    },
                },
                json!({"type": "state", "id": "c1", "state": {"kind": "needs_you", "prompt_id": "p1"}}),
            ),
            (
                RemoteEvent::State {
                    id: "c1".into(),
                    state: ConnState::Connected {
                        latency_ms: Some(42),
                        since: "2026-11-29T10:00:00+00:00".into(),
                    },
                },
                json!({"type": "state", "id": "c1", "state": {
                    "kind": "connected", "latency_ms": 42, "since": "2026-11-29T10:00:00+00:00"
                }}),
            ),
            (
                RemoteEvent::State {
                    id: "c1".into(),
                    state: ConnState::Error {
                        error: ErrorKind::AuthFailed,
                        message: "staging refused the sign-in.".into(),
                        detail: "Permission denied (publickey).".into(),
                    },
                },
                json!({"type": "state", "id": "c1", "state": {
                    "kind": "error",
                    "error": "auth_failed",
                    "message": "staging refused the sign-in.",
                    "detail": "Permission denied (publickey)."
                }}),
            ),
            (
                RemoteEvent::Prompt {
                    prompt: PromptRequest {
                        id: "p1".into(),
                        connection_id: "c1".into(),
                        kind: PromptKind::HostKey {
                            fingerprint: Some("SHA256:abc".into()),
                        },
                        text: "Are you sure (yes/no)? ".into(),
                        interactive: true,
                    },
                },
                json!({"type": "prompt", "prompt": {
                    "id": "p1",
                    "connection_id": "c1",
                    "kind": {"kind": "host_key", "fingerprint": "SHA256:abc"},
                    "text": "Are you sure (yes/no)? ",
                    "interactive": true
                }}),
            ),
            (
                RemoteEvent::PromptClosed { id: "p1".into() },
                json!({"type": "prompt_closed", "id": "p1"}),
            ),
        ];
        for (event, expected) in cases {
            assert_eq!(serde_json::to_value(&event).unwrap(), expected, "{event:?}");
        }
    }
}
