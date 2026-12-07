//! Content another session backend returned, which this app may show and
//! never keep or send anywhere.
//!
//! [`DisplayOnly`] wraps it from the moment a backend hands it over. It has
//! no `Deref`, no `Serialize` and no way to take the content back out: the
//! one thing it turns into is the JSON the renderer gets, and only this
//! module does that, marking each session, message and frame with
//! `"display_only": true`.
//!
//! The places that keep content or send it on refuse it:
//!
//! - where a sink's input is typed (a database row's columns, a [`Session`]
//!   row, a helper model's prompt `&str`), a `DisplayOnly` can't be passed
//!   at all;
//! - where a sink takes a session's ID, or generic JSON, it asks
//!   [`refuses`] first, which turns away anything of a backend's session and
//!   any JSON that carries the mark or names a backend's session, and logs
//!   one line without the content.
//!
//! [`Session`]: crate::models::session::Session

use std::fmt;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};

use super::registry::names_backend_session;
use super::{is_backend_session_id, BackendChoices, BackendSessionId};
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

impl DisplayOnly<BackendChoices> {
    /// The choices as `GET /api/session-backends/{backend}/choices` answers
    /// them, with the mark.
    pub(super) fn into_wire_choices(self) -> Value {
        match serde_json::to_value(self.0) {
            Ok(Value::Object(mut fields)) => {
                fields.insert(MARK.to_owned(), Value::Bool(true));
                Value::Object(fields)
            }
            _ => Value::Null,
        }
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

/// A place that keeps content or sends it on, and so refuses display-only
/// content ([`refuses`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Sink {
    /// The calls to a helper model: summaries, the prompt enhancer.
    HelperModel,
    /// Dashboard sync's outbox.
    DashboardSync,
    /// Product analytics' outbox.
    ProductAnalytics,
    /// A session's memory, and the memory sidecar's routes.
    Memory,
    /// Anything handed to the intelligence ([`crate::intelligence`]).
    Intelligence,
}

impl Sink {
    fn as_str(self) -> &'static str {
        match self {
            Self::HelperModel => "helper_model",
            Self::DashboardSync => "dashboard_sync",
            Self::ProductAnalytics => "product_analytics",
            Self::Memory => "memory",
            Self::Intelligence => "intelligence",
        }
    }
}

/// What a sink is about to take.
#[derive(Debug, Clone, Copy)]
pub enum Taken<'a> {
    /// Something of the session with this ID.
    Session(&'a str),
    /// JSON from anywhere.
    Json(&'a Value),
}

/// Whether `sink` must refuse `taken`: anything of a backend's session, or
/// JSON that carries the display-only mark or names a backend's session
/// under an ID's key (`id`, `session_id`, `local_session_id`, `sessionIds`,
/// …), or nests deeper than it is looked into. Logs one line without the
/// content when it does.
pub fn refuses(sink: Sink, taken: Taken<'_>) -> bool {
    let refused = match taken {
        Taken::Session(id) => is_backend_session_id(id),
        Taken::Json(value) => holds_display_only(value, 0),
    };
    if refused {
        log_refusal(sink);
    }
    refused
}

/// The line a refusal leaves in the log: the sink, and nothing it was
/// given.
fn log_refusal(sink: Sink) {
    tracing::warn!(target: "session_backends", sink = sink.as_str(), "refused display-only content");
}

/// How deep [`refuses`] looks into JSON. What lies deeper isn't looked at,
/// so it counts as display-only.
const MAX_DEPTH: usize = 32;

fn holds_display_only(value: &Value, depth: usize) -> bool {
    // Past the depth looked into, nothing is known of it: refused.
    if depth > MAX_DEPTH {
        return true;
    }
    match value {
        Value::Object(fields) => fields.iter().any(|(key, v)| {
            (key == MARK && *v == Value::Bool(true))
                || (is_id_key(key) && names_a_backend_session(v))
                || holds_display_only(v, depth + 1)
        }),
        Value::Array(items) => items.iter().any(|v| holds_display_only(v, depth + 1)),
        _ => false,
    }
}

/// Whether `key` holds IDs: `id`, `ids`, or one that ends in `session_id`,
/// `session_ids`, `sessionId` or `sessionIds`.
fn is_id_key(key: &str) -> bool {
    key_matches(key, "id", true)
        || key_matches(key, "ids", true)
        || key_matches(key, "sessionid", false)
        || key_matches(key, "sessionids", false)
}

/// Whether `key`, read without `_` and whatever its case, ends in `suffix`;
/// with `whole`, is `suffix`.
fn key_matches(key: &str, suffix: &str, whole: bool) -> bool {
    let mut letters = key.bytes().rev().filter(|b| *b != b'_');
    for want in suffix.bytes().rev() {
        match letters.next() {
            Some(b) if b.eq_ignore_ascii_case(&want) => {}
            _ => return false,
        }
    }
    !whole || letters.next().is_none()
}

/// Whether `v` is a backend session's ID, or a list holding one. A string
/// counts only when it parses as one ([`BackendSessionId::parse`]), so a
/// home folder written `~` never does.
fn names_a_backend_session(v: &Value) -> bool {
    let parses = |v: &Value| matches!(v, Value::String(s) if BackendSessionId::parse(s).is_some());
    match v {
        Value::Array(items) => items.iter().any(parses),
        v => parses(v),
    }
}

/// The most of a request body [`refuse_display_only_requests`] reads.
const MAX_BODY: usize = 64 * 1024 * 1024;

/// Middleware for routes whose handlers hand what they get to a sink (the
/// intelligence's): a request whose path names a backend's session, or
/// whose JSON body [`refuses`] turns away, answers 404 before the handler
/// runs. The body is read whole, up to 64 MiB (413 past that), and handed
/// on as it came.
pub async fn refuse_display_only_requests(
    State(sink): State<Sink>,
    req: Request,
    next: Next,
) -> Response {
    let (parts, body) = req.into_parts();
    let names_one = parts.uri.path().split('/').any(names_backend_session);
    if names_one {
        log_refusal(sink);
        return (StatusCode::NOT_FOUND, "Session not found").into_response();
    }
    let Ok(bytes) = to_bytes(body, MAX_BODY).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    if let Ok(json) = serde_json::from_slice::<Value>(&bytes) {
        if refuses(sink, Taken::Json(&json)) {
            return (StatusCode::NOT_FOUND, "Session not found").into_response();
        }
    }
    next.run(Request::from_parts(parts, Body::from(bytes)))
        .await
}
