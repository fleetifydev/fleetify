//! The payloads the actor logs, and the frames its subscribers get for them.
//!
//! Every frame made from a record carries the session's ID and the record's
//! `seq`. A record's payload is what the log keeps; its frame is what a
//! subscriber sees, which for an answer to a prompt leaves the answer out.

use serde_json::{json, Map, Value};

use crate::log::{Record, RecordKind};
use crate::state::{FailStage, SessionState};
use crate::supervisor::Attach;

/// A `Command` record's payload: `{"command_id","kind","queued"}`, plus
/// `"text"` for a send.
pub(crate) fn command_payload(
    command_id: &str,
    kind: &str,
    queued: bool,
    text: Option<&str>,
) -> Value {
    let mut payload = json!({"command_id": command_id, "kind": kind, "queued": queued});
    if let Some(text) = text {
        payload["text"] = Value::from(text);
    }
    payload
}

/// A `Decision` record's payload. `prompt_id` is `None` for an automatic
/// answer to a prompt that came with no ID.
pub(crate) fn decision_payload(
    prompt_id: Option<&str>,
    digest: &str,
    answer: Value,
    auto: bool,
) -> Value {
    json!({"prompt_id": prompt_id, "digest": digest, "answer": answer, "auto": auto})
}

/// A `State` record's payload: `{"state","stage","reason"}`.
pub(crate) fn state_payload(
    state: SessionState,
    stage: Option<FailStage>,
    reason: Option<&str>,
) -> Value {
    json!({"state": state.as_str(), "stage": stage.map(FailStage::as_str), "reason": reason})
}

/// The frame a subscriber gets for `record`, or `None` for a record no frame
/// shows: an automatic answer to a prompt.
pub(crate) fn record_frame(session_id: &str, record: &Record) -> Option<Value> {
    let p = &record.payload;
    let mut frame = match record.kind {
        RecordKind::Chunk | RecordKind::Frame | RecordKind::Prompt => p.clone(),
        RecordKind::Command => {
            let mut frame = json!({
                "type": "command_accepted",
                "command_id": p["command_id"],
                "kind": p["kind"],
                "queued": p["queued"],
            });
            if let Some(text) = p.get("text") {
                frame["text"] = text.clone();
            }
            frame
        }
        RecordKind::Decision if p["auto"] == true => return None,
        RecordKind::Decision => json!({"type": "prompt_resolved", "id": p["prompt_id"]}),
        RecordKind::State => json!({
            "type": "runtime_state",
            "state": p["state"],
            "stage": p["stage"],
            "reason": p["reason"],
        }),
    };
    if let Value::Object(map) = &mut frame {
        map.entry("session_id")
            .or_insert_with(|| Value::from(session_id));
        map.insert("seq".into(), Value::from(record.pos.seq));
    }
    Some(frame)
}

/// An attach as its frame: `type` is `"init"` (which also carries `"model":
/// "pending"`) or `"resync"`. Its `seq` is the position the frames after it
/// continue from.
pub(crate) fn attach_frame(kind: &str, session_id: &str, attach: &Attach) -> Value {
    let mut frame = Map::new();
    frame.insert("type".into(), Value::from(kind));
    frame.insert("session_id".into(), Value::from(session_id));
    if kind == "init" {
        frame.insert("model".into(), Value::from("pending"));
    }
    frame.insert("epoch".into(), Value::from(attach.pos.epoch));
    frame.insert("seq".into(), Value::from(attach.pos.seq));
    frame.insert("state".into(), Value::from(attach.state.as_str()));
    frame.insert("resumed".into(), Value::from(attach.resumed));
    let turn = attach.turn.as_ref().map_or(
        Value::Null,
        |turn| json!({"command_id": turn.command_id, "meta": turn.meta}),
    );
    frame.insert("turn".into(), turn);
    Value::Object(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::LogPos;
    use crate::supervisor::TurnView;

    fn record(kind: RecordKind, payload: Value) -> Record {
        Record {
            pos: LogPos { epoch: 2, seq: 7 },
            kind,
            payload,
            at_ms: 1,
            hash: String::new(),
        }
    }

    #[test]
    fn a_frame_keeps_its_own_session_id_and_gets_the_seq() {
        let own = record(RecordKind::Frame, json!({"type":"x","session_id":"other"}));
        let bare = record(RecordKind::Chunk, json!({"type":"thinking","text":"t"}));
        assert_eq!(
            record_frame("s1", &own).unwrap(),
            json!({"type":"x","session_id":"other","seq":7})
        );
        assert_eq!(
            record_frame("s1", &bare).unwrap(),
            json!({"type":"thinking","text":"t","session_id":"s1","seq":7})
        );
    }

    #[test]
    fn records_render_as_the_wire_table_says() {
        let send = record(
            RecordKind::Command,
            command_payload("c1", "send", true, Some("hi")),
        );
        let stop = record(
            RecordKind::Command,
            command_payload("x1", "stop", false, None),
        );
        let asked = record(
            RecordKind::Decision,
            decision_payload(Some("p1"), "d", json!({"approved": true}), false),
        );
        let auto = record(
            RecordKind::Decision,
            decision_payload(None, "d", json!({"approved": true}), true),
        );
        let failed = record(
            RecordKind::State,
            state_payload(SessionState::Failed, Some(FailStage::Agent), Some("boom")),
        );
        assert_eq!(
            record_frame("s1", &send).unwrap(),
            json!({"type":"command_accepted","command_id":"c1","kind":"send","queued":true,
                   "text":"hi","session_id":"s1","seq":7})
        );
        assert!(record_frame("s1", &stop).unwrap().get("text").is_none());
        assert_eq!(
            record_frame("s1", &asked).unwrap(),
            json!({"type":"prompt_resolved","id":"p1","session_id":"s1","seq":7}),
            "the answer stays in the log"
        );
        assert_eq!(record_frame("s1", &auto), None);
        assert_eq!(
            record_frame("s1", &failed).unwrap(),
            json!({"type":"runtime_state","state":"failed","stage":"agent","reason":"boom",
                   "session_id":"s1","seq":7})
        );
    }

    #[test]
    fn an_attach_renders_as_init_or_resync() {
        let attach = Attach {
            pos: LogPos { epoch: 3, seq: 9 },
            state: SessionState::Running,
            resumed: false,
            turn: Some(TurnView {
                command_id: Some("c1".into()),
                meta: json!({"m": 1}),
            }),
        };
        assert_eq!(
            attach_frame("init", "s1", &attach),
            json!({"type":"init","session_id":"s1","model":"pending","epoch":3,"seq":9,
                   "state":"running","resumed":false,"turn":{"command_id":"c1","meta":{"m":1}}})
        );
        let resync = attach_frame(
            "resync",
            "s1",
            &Attach {
                turn: None,
                ..attach
            },
        );
        assert!(resync.get("model").is_none());
        assert!(resync["turn"].is_null());
    }
}
