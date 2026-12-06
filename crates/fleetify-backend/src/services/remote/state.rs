//! What the UI hears about connections: where each one stands, which ssh
//! prompts are waiting for the user and what each server has, sent as
//! [`RemoteEvent`]s.

use serde::Serialize;

use super::errors::ErrorKind;
use super::probe::ProbeResult;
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
    /// end of ssh's stderr for a "Details" view; `retrying`: Fleetify tries
    /// again shortly on its own (a wanted connection that dropped, with a
    /// failure that may pass), so the user needn't.
    Error {
        error: ErrorKind,
        message: String,
        detail: String,
        #[serde(default)]
        retrying: bool,
    },
}

impl ConnState {
    /// Its `kind` on the wire.
    pub fn kind_name(&self) -> &'static str {
        match self {
            ConnState::Disconnected => "disconnected",
            ConnState::Connecting => "connecting",
            ConnState::NeedsYou { .. } => "needs_you",
            ConnState::Connected { .. } => "connected",
            ConnState::Error { .. } => "error",
        }
    }

    /// The kind of failure, for an Error.
    pub fn error_kind(&self) -> Option<ErrorKind> {
        match self {
            ConnState::Error { error, .. } => Some(*error),
            _ => None,
        }
    }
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
    /// Connection `id` was probed: `probe` is now its last probe.
    Probe { id: String, probe: ProbeResult },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::remote::probe::{AgentProbe, Platform};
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
                        retrying: false,
                    },
                },
                json!({"type": "state", "id": "c1", "state": {
                    "kind": "error",
                    "error": "auth_failed",
                    "message": "staging refused the sign-in.",
                    "detail": "Permission denied (publickey).",
                    "retrying": false
                }}),
            ),
            (
                RemoteEvent::State {
                    id: "c1".into(),
                    state: ConnState::Error {
                        error: ErrorKind::Unreachable,
                        message: "Can't reach staging.".into(),
                        detail: String::new(),
                        retrying: true,
                    },
                },
                json!({"type": "state", "id": "c1", "state": {
                    "kind": "error",
                    "error": "unreachable",
                    "message": "Can't reach staging.",
                    "detail": "",
                    "retrying": true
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
                        direct: false,
                    },
                },
                json!({"type": "prompt", "prompt": {
                    "id": "p1",
                    "connection_id": "c1",
                    "kind": {"kind": "host_key", "fingerprint": "SHA256:abc"},
                    "text": "Are you sure (yes/no)? ",
                    "interactive": true,
                    "direct": false
                }}),
            ),
            (
                RemoteEvent::PromptClosed { id: "p1".into() },
                json!({"type": "prompt_closed", "id": "p1"}),
            ),
            (
                RemoteEvent::Probe {
                    id: "c1".into(),
                    probe: ProbeResult {
                        platform: Platform::Posix,
                        os: "Linux Ubuntu 24.04.1 LTS".into(),
                        arch: "x86_64".into(),
                        shell: "/bin/bash".into(),
                        home: "/home/ubuntu".into(),
                        path: "/usr/local/bin:/usr/bin".into(),
                        agents: vec![
                            AgentProbe {
                                provider_id: "claude-code".into(),
                                binary: "claude".into(),
                                path: Some("/usr/local/bin/claude".into()),
                                version: Some("2.1.332 (Claude Code)".into()),
                                signed_in: Some(true),
                            },
                            AgentProbe {
                                provider_id: "opencode".into(),
                                binary: "opencode".into(),
                                path: None,
                                version: None,
                                signed_in: None,
                            },
                        ],
                        probed_at: "2026-11-29T10:00:00+00:00".into(),
                        login_noise: false,
                        windows: None,
                    },
                },
                json!({"type": "probe", "id": "c1", "probe": {
                    "platform": "posix",
                    "os": "Linux Ubuntu 24.04.1 LTS",
                    "arch": "x86_64",
                    "shell": "/bin/bash",
                    "home": "/home/ubuntu",
                    "path": "/usr/local/bin:/usr/bin",
                    "agents": [
                        {
                            "provider_id": "claude-code",
                            "binary": "claude",
                            "path": "/usr/local/bin/claude",
                            "version": "2.1.332 (Claude Code)",
                            "signed_in": true
                        },
                        {
                            "provider_id": "opencode",
                            "binary": "opencode",
                            "path": null,
                            "version": null,
                            "signed_in": null
                        }
                    ],
                    "probed_at": "2026-11-29T10:00:00+00:00"
                }}),
            ),
        ];
        for (event, expected) in cases {
            assert_eq!(serde_json::to_value(&event).unwrap(), expected, "{event:?}");
            if let RemoteEvent::State { state, .. } = &event {
                assert_eq!(expected["state"]["kind"], state.kind_name());
            }
        }
    }
}
