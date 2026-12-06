//! Content another session backend returned, which this app may show and
//! never keep or send anywhere.
//!
//! [`DisplayOnly`] wraps it from the moment a backend hands it over. It has
//! no `Deref`, no `Serialize` and no way to take the content back out: the
//! one thing it turns into is the JSON the renderer gets, and only this
//! module does that, marking each session, message and frame with
//! `"display_only": true`.

use std::fmt;

use serde_json::{Map, Value};

use crate::models::message::Message;

/// Content a session backend returned (a title, a history, a frame): it may
/// be shown, and never kept or sent anywhere. Its `Debug` shows no content.
#[derive(Clone)]
pub struct DisplayOnly<T>(T);

impl<T> DisplayOnly<T> {
    /// Wraps what a backend returns.
    pub fn new(content: T) -> Self {
        Self(content)
    }
}

impl<T> fmt::Debug for DisplayOnly<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DisplayOnly(..)")
    }
}

/// The key that marks what came from another backend on the wire.
pub(super) const MARK: &str = "display_only";

impl DisplayOnly<String> {
    /// A title, as the session listing carries it.
    pub(super) fn into_wire_title(self) -> Value {
        Value::String(self.0)
    }
}

impl DisplayOnly<Vec<Message>> {
    /// The history as `GET /api/sessions/{id}/messages` answers it: each
    /// message with the session's full ID and the mark.
    pub(super) fn into_wire_messages(self, session_id: &str) -> Value {
        let rows = self
            .0
            .into_iter()
            .filter_map(|message| match serde_json::to_value(message) {
                Ok(Value::Object(fields)) => Some(Value::Object(marked(fields, session_id))),
                _ => None,
            })
            .collect();
        Value::Array(rows)
    }
}

impl DisplayOnly<Value> {
    /// A frame as `/ws/sessions` writes it, with the session's full ID and
    /// the mark. `None` for a frame that isn't a JSON object, which no
    /// window could read.
    pub(super) fn into_wire_frame(self, session_id: &str) -> Option<Value> {
        match self.0 {
            Value::Object(fields) => Some(Value::Object(marked(fields, session_id))),
            _ => None,
        }
    }
}

/// `fields` with `session_id` set to `session_id`, whatever the backend put
/// there, and the mark.
fn marked(mut fields: Map<String, Value>, session_id: &str) -> Map<String, Value> {
    fields.insert("session_id".to_owned(), Value::from(session_id));
    fields.insert(MARK.to_owned(), Value::Bool(true));
    fields
}
