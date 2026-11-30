//! The runtime's tests that drive whole sessions through a [`Supervisor`](crate::Supervisor).

use serde_json::{json, Value};

use crate::PromptSpec;

mod recovery;
mod subscriptions;
mod turns;

/// A `message_delta` stream chunk of `text`.
fn delta(text: &str) -> Value {
    json!({"type":"message_delta","delta":{"type":"text","text":text}})
}

/// A turn's closing `status` frame.
fn done() -> Value {
    json!({"type":"status","status":"done"})
}

/// Whether `f` is the `runtime_state` frame of `state`.
fn is_state(f: &Value, state: &str) -> bool {
    f["type"] == "runtime_state" && f["state"] == state
}

/// A permission prompt for running `command` in Bash.
fn bash(command: &str) -> PromptSpec {
    let mut fields = serde_json::Map::new();
    fields.insert("command".into(), json!(command));
    PromptSpec {
        wire_type: "tool_permission_request".into(),
        id: None,
        tool_name: "Bash".into(),
        fields,
        subject: json!({"command": command}),
        auto_key: Some("Bash".into()),
    }
}
