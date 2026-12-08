//! The text a chat `send` frame gives the agent.

use serde_json::Value;

use super::FleetIntelligence;
use crate::session_backends::{refuses, Sink, Taken};

/// The prefix of a message re-sent after a sign-in (`[fleet:resume]` and a
/// line break), which the renderer puts before the text it sent the first
/// time.
const RESUME_PREFIX: &str = "[fleet:resume]\n";

/// The text a `send` frame gives the agent. A message to Fleet comes as the
/// user typed it, with the hub's mode, the sessions Fleet may use and those
/// open in another app as data (`fleet_turn`, [`super::FleetTurn`]):
/// `intelligence` composes its text from them. A re-send
/// after a sign-in (`resumed`) keeps its prefix in front of the composed
/// text, as the first send had it. A frame without `fleet_turn`, or a build
/// that composes nothing, gives its `message` as it is; so does one whose
/// `fleet_turn` holds a session of another backend, which never reaches the
/// intelligence.
pub fn send_text(intelligence: &dyn FleetIntelligence, frame: &Value) -> String {
    let message = frame.get("message").and_then(Value::as_str).unwrap_or("");
    let Some(turn) = frame.get("fleet_turn") else {
        return message.to_owned();
    };
    if refuses(Sink::Intelligence, Taken::Json(turn)) {
        return message.to_owned();
    }
    let resumed = frame
        .get("resumed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match message.strip_prefix(RESUME_PREFIX).filter(|_| resumed) {
        Some(rest) => match intelligence.fleet_turn_text(rest, turn) {
            Some(text) => format!("{RESUME_PREFIX}{text}"),
            None => message.to_owned(),
        },
        None => intelligence
            .fleet_turn_text(message, turn)
            .unwrap_or_else(|| message.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intelligence::BasicIntelligence;
    use serde_json::json;

    fn roster() -> Value {
        json!([{"title": "Fix login", "id": "native", "project": "native", "status": "idle"}])
    }

    #[test]
    fn a_frame_without_a_fleet_turn_gives_its_message() {
        let frame = json!({"type": "send", "session_id": "s", "message": "  hi  "});
        assert_eq!(send_text(&BasicIntelligence, &frame), "  hi  ");
        let frame = json!({"type": "send", "session_id": "s"});
        assert_eq!(send_text(&BasicIntelligence, &frame), "");
    }

    #[test]
    fn a_build_that_composes_nothing_gives_the_message_as_typed() {
        let frame = json!({"type": "send", "session_id": "s", "message": "who is free?",
                           "fleet_turn": {"auto_mode": true, "roster": roster()}});
        assert_eq!(send_text(&BasicIntelligence, &frame), "who is free?");
        let frame = json!({"type": "send", "session_id": "s",
                           "message": "[fleet:resume]\nwho is free?", "resumed": true,
                           "fleet_turn": {"auto_mode": true, "roster": roster()}});
        assert_eq!(
            send_text(&BasicIntelligence, &frame),
            "[fleet:resume]\nwho is free?"
        );
    }
}
