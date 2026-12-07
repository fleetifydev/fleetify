//! The installed session backends, and the IDs of their sessions.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use fleetify_session_runtime::LogPos;
use futures_util::stream::{BoxStream, StreamExt};
use serde_json::{json, Value};

use super::display_only::MARK;
use super::{
    BackendError, BackendSession, BackendStatus, MessagesPage, SessionBackend, SessionCapabilities,
};

/// What joins a backend's ID and its session's ID into the one ID the routes
/// and the renderer use. Local session IDs are UUIDs, so never hold it.
pub const SEPARATOR: char = '~';

/// The longest backend ID ([`SessionBackend::id`]), in bytes.
pub const MAX_BACKEND_ID_LEN: usize = 32;

/// The longest session ID within a backend ([`BackendSession::id`]), in
/// bytes.
pub const MAX_SESSION_ID_LEN: usize = 200;

/// How long a backend has to list its sessions.
const LIST_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a backend has to answer for a session's history or frames.
const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// Whether `id` names a session of another backend rather than a local one:
/// it holds the [`SEPARATOR`]. True whether or not an installed backend has
/// it, so a route can turn it away without asking any.
pub fn is_backend_session_id(id: &str) -> bool {
    id.contains(SEPARATOR)
}

/// Middleware over the API routes. A `/sessions/{id}/…` request whose `{id}`
/// is a backend session's answers 404 before any handler runs, so nothing
/// reads the database or acts on it: viewed marks, routing, memory, diff,
/// start, stop, archive and the rest. The one exception is
/// `GET /sessions/{id}/messages`, which reads the backend's history. A local
/// ID passes untouched.
pub async fn local_session_routes_only(req: Request, next: Next) -> Response {
    if let Some(rest) = backend_session_route(req.uri().path()) {
        let reads_history = req.method() == Method::GET && rest == "/messages";
        if !reads_history {
            return (StatusCode::NOT_FOUND, "Session not found").into_response();
        }
    }
    next.run(req).await
}

/// For `/sessions/{id}{rest}`, under `/api` or not, whose `{id}` names a
/// backend session: `rest`.
fn backend_session_route(path: &str) -> Option<&str> {
    let path = path.strip_prefix("/api").unwrap_or(path);
    let after = path.strip_prefix("/sessions/")?;
    let (id, rest) = after.split_at(after.find('/').unwrap_or(after.len()));
    names_backend_session(id).then_some(rest)
}

/// Whether a path segment, once decoded, holds the [`SEPARATOR`]: as it is,
/// or percent-encoded (`%7E`).
pub(super) fn names_backend_session(segment: &str) -> bool {
    is_backend_session_id(segment)
        || segment
            .as_bytes()
            .windows(3)
            .any(|w| w[0] == b'%' && w[1] == b'7' && w[2].eq_ignore_ascii_case(&b'e'))
}

/// A backend session's ID, split into its backend's ID and its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendSessionId<'a> {
    pub backend: &'a str,
    pub session: &'a str,
}

impl<'a> BackendSessionId<'a> {
    /// `id` split at its first [`SEPARATOR`], when both halves are valid: a
    /// backend ID as [`SessionBackend::id`] describes it, then a session ID as
    /// [`BackendSession::id`] does (which may hold the separator itself).
    pub fn parse(id: &'a str) -> Option<Self> {
        let (backend, session) = id.split_once(SEPARATOR)?;
        (is_valid_backend_id(backend) && is_valid_session_id(session))
            .then_some(Self { backend, session })
    }
}

impl fmt::Display for BackendSessionId<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{SEPARATOR}{}", self.backend, self.session)
    }
}

fn is_valid_backend_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_BACKEND_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn is_valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SESSION_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// The session backends this app runs with: none in this repository's build.
/// Cheap to clone; every clone sees the same backends.
#[derive(Clone, Default)]
pub struct SessionBackends {
    all: Arc<[Arc<dyn SessionBackend>]>,
}

impl SessionBackends {
    /// The registry of `backends`, in that order. A backend whose ID is
    /// invalid, or the same as an earlier one's, is left out, with a warning.
    pub fn new(backends: Vec<Arc<dyn SessionBackend>>) -> Self {
        let mut seen = HashSet::new();
        let all: Vec<_> = backends
            .into_iter()
            .filter(|backend| {
                let id = backend.id();
                if !is_valid_backend_id(id) {
                    tracing::warn!(target: "session_backends", "a session backend with an invalid ID is left out");
                    return false;
                }
                if !seen.insert(id.to_owned()) {
                    tracing::warn!(target: "session_backends", backend = id, "a second session backend with the same ID is left out");
                    return false;
                }
                true
            })
            .collect();
        Self { all: all.into() }
    }

    /// Whether no backend is installed.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// The installed backends, in the order they were given.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<dyn SessionBackend>> {
        self.all.iter()
    }

    /// The backend a session ID belongs to, and the session's ID in it.
    /// `None` for a local ID, a malformed one, or one whose backend isn't
    /// installed.
    pub fn resolve<'a>(&self, id: &'a str) -> Option<(Arc<dyn SessionBackend>, &'a str)> {
        let parsed = BackendSessionId::parse(id)?;
        self.all
            .iter()
            .find(|backend| backend.id() == parsed.backend)
            .map(|backend| (Arc::clone(backend), parsed.session))
    }

    /// One page of the history of the backend session `id`, as
    /// `GET /api/sessions/{id}/messages` answers it.
    pub async fn messages(&self, id: &str, page: MessagesPage) -> Result<Value, BackendError> {
        let (backend, session) = self.resolve(id).ok_or(BackendError::NotFound)?;
        let read = tokio::time::timeout(READ_TIMEOUT, backend.messages(session, page)).await;
        let history = settled(backend.id(), "messages", read)?;
        Ok(history.into_wire_messages(id))
    }

    /// The frames of the backend session `id` from after `from`, as
    /// `/ws/sessions` writes them.
    pub async fn subscribe(
        &self,
        id: &str,
        from: Option<LogPos>,
    ) -> Result<BoxStream<'static, Value>, BackendError> {
        let (backend, session) = self.resolve(id).ok_or(BackendError::NotFound)?;
        let read = tokio::time::timeout(READ_TIMEOUT, backend.subscribe(session, from)).await;
        let frames = settled(backend.id(), "subscribe", read)?;
        let id = id.to_owned();
        Ok(frames
            .filter_map(move |frame| std::future::ready(frame.into_wire_frame(&id)))
            .boxed())
    }

    /// Each backend with its status and its sessions, newest first, as
    /// `GET /api/session-backends` answers.
    pub async fn listing(&self) -> Value {
        let entries = futures_util::future::join_all(
            self.all.iter().map(|backend| listing_of(backend.as_ref())),
        )
        .await;
        Value::Array(entries)
    }
}

impl fmt::Debug for SessionBackends {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.all.iter().map(|backend| backend.id()))
            .finish()
    }
}

/// What a backend's call came to, within its time. A failure is logged here,
/// by its kind only.
fn settled<T>(
    backend: &str,
    call: &'static str,
    read: Result<Result<T, BackendError>, tokio::time::error::Elapsed>,
) -> Result<T, BackendError> {
    match read {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(BackendError::NotFound)) => Err(BackendError::NotFound),
        Ok(Err(e)) => {
            tracing::warn!(target: "session_backends", backend, call, error = %e, "a session backend failed");
            Err(e)
        }
        Err(_) => {
            tracing::warn!(target: "session_backends", backend, call, "a session backend didn't answer in time");
            Err(BackendError::Unreachable)
        }
    }
}

/// One backend's entry in the listing. A backend that can't list its
/// sessions shows none, and as unreachable, with the reason its status gave
/// if it was unreachable already.
async fn listing_of(backend: &dyn SessionBackend) -> Value {
    let mut status = backend.status();
    let listed = tokio::time::timeout(LIST_TIMEOUT, backend.list()).await;
    let mut sessions = match settled(backend.id(), "list", listed) {
        Ok(sessions) => sessions,
        Err(_) => {
            if !matches!(status, BackendStatus::Unreachable { .. }) {
                status = BackendStatus::Unreachable { reason: None };
            }
            Vec::new()
        }
    };
    sessions.retain(|session| is_valid_session_id(&session.id));
    sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
    let id = backend.id();
    let sessions: Vec<Value> = sessions
        .into_iter()
        .map(|session| session_entry(id, session))
        .collect();
    json!({
        "id": id,
        "label": backend.label(),
        "status": status,
        "sessions": sessions,
    })
}

/// What the app serves for a backend's session, whatever its backend says
/// it may do. Its routes other than history answer 404
/// ([`local_session_routes_only`]), so it has no files or memory, and the
/// socket refuses every command for it, so it can't be written to,
/// answered or steered by Fleet.
const SERVED: SessionCapabilities = SessionCapabilities::NONE;

/// `listed` cut to what the app serves ([`SERVED`]).
fn served(listed: SessionCapabilities) -> SessionCapabilities {
    SessionCapabilities {
        compose: listed.compose && SERVED.compose,
        answer: listed.answer && SERVED.answer,
        files: listed.files && SERVED.files,
        fleet: listed.fleet && SERVED.fleet,
        memory: listed.memory && SERVED.memory,
    }
}

/// A session as the listing carries it, under its full ID, with its
/// capabilities cut to what the app serves.
fn session_entry(backend: &str, session: BackendSession) -> Value {
    let id = BackendSessionId {
        backend,
        session: &session.id,
    }
    .to_string();
    json!({
        "id": id,
        "title": session.title.into_wire_title(),
        "agent": session.agent,
        "state": session.state,
        "updated_at": session.updated_at.to_rfc3339(),
        "capabilities": served(session.capabilities),
        MARK: true,
    })
}
