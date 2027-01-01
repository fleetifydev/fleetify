//! The installed session backends, and the IDs of their sessions.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use fleetify_session_runtime::LogPos;
use futures_util::stream::{BoxStream, StreamExt};
use serde_json::{json, Value};

use super::display_only::MARK;
use super::{
    BackendCommand, BackendError, BackendSession, BackendStatus, CommandAck, CommandKind,
    MessagesPage, SessionBackend, SessionCapabilities, StartRequest,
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

/// How long a backend has to offer its choices or take a command.
const WRITE_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a backend has to start a session.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// How long what a backend last said a session may do counts without asking
/// it again.
const CAPABILITIES_FRESH: Duration = Duration::from_secs(30);

/// How long a command a backend took is remembered ([`SessionBackends::took`]):
/// longer than the longest a command the renderer sends lives (600 s), plus
/// the hour the session runtime keeps its own past their expiry. A retry
/// within it is answered as a duplicate even after its expiry.
const TAKEN_KEPT: Duration = Duration::from_secs(600 + 3600);

/// The most commands remembered as taken at once; past it, the oldest goes.
const MAX_TAKEN: usize = 4096;

/// The longest repository, agent, mode or model ID a start or a model switch
/// names, in bytes.
pub const MAX_CHOICE_ID_LEN: usize = 200;

/// The longest title a start gives a session, in characters.
pub const MAX_TITLE_CHARS: usize = 200;

/// Whether `id` names a session of another backend rather than a local one:
/// it holds the [`SEPARATOR`]. True whether or not an installed backend has
/// it, so a route can turn it away without asking any.
pub fn is_backend_session_id(id: &str) -> bool {
    id.contains(SEPARATOR)
}

/// Whether `id` may name a session a start asks for
/// ([`StartRequest::session_id`]): a UUID v4, lowercase and hyphenated.
pub fn is_start_session_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|uuid| {
        uuid.get_version() == Some(uuid::Version::Random) && uuid.hyphenated().to_string() == id
    })
}

/// Whether `id` can be a choice's ([`super::Choice::id`]): not empty, without
/// control characters, and at most [`MAX_CHOICE_ID_LEN`] bytes.
pub fn is_choice_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_CHOICE_ID_LEN && !id.chars().any(char::is_control)
}

/// Middleware over the API routes. A `/sessions/{id}/…` request whose `{id}`
/// is a backend session's answers 404 before any handler runs, so nothing
/// reads the database or acts on it: viewed marks, routing, memory, diff,
/// start, archive and the rest. The two exceptions go to the session's
/// backend: `GET /sessions/{id}/messages`, which reads its history, and
/// `POST /sessions/{id}/stop`, which stops it. A local ID passes untouched.
pub async fn local_session_routes_only(req: Request, next: Next) -> Response {
    if let Some(rest) = backend_session_route(req.uri().path()) {
        let method = req.method();
        let through_backend = (method == Method::GET && rest == "/messages")
            || (method == Method::POST && rest == "/stop");
        if !through_backend {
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
    /// What each backend session may do, by its full ID, cut to what the app
    /// serves ([`served`]): as its backend listed it, or answered its start.
    known: Arc<Mutex<HashMap<String, Known>>>,
    /// The commands a backend took, by the session's full ID and the
    /// command's ID, and when ([`SessionBackends::took`]).
    taken: Arc<Mutex<HashMap<(String, String), Instant>>>,
}

/// What a backend session may do, and when its backend said so.
#[derive(Debug, Clone, Copy)]
struct Known {
    capabilities: SessionCapabilities,
    at: Instant,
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
        Self {
            all: all.into(),
            known: Arc::default(),
            taken: Arc::default(),
        }
    }

    /// Whether no backend is installed.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// The installed backends, in the order they were given.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<dyn SessionBackend>> {
        self.all.iter()
    }

    /// The installed backend with the ID `id`.
    fn backend(&self, id: &str) -> Option<Arc<dyn SessionBackend>> {
        self.all
            .iter()
            .find(|backend| backend.id() == id)
            .map(Arc::clone)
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
            self.all
                .iter()
                .map(|backend| self.listing_of(backend.as_ref())),
        )
        .await;
        Value::Array(entries)
    }

    /// The choices a new session on the backend `backend` offers, as
    /// `GET /api/session-backends/{backend}/choices` answers them.
    ///
    /// # Errors
    ///
    /// [`BackendError::NotFound`] when no installed backend has that ID, and
    /// whatever [`SessionBackend::describe`] fails with; a backend that
    /// doesn't answer in time is [`BackendError::Unreachable`].
    pub async fn choices(&self, backend: &str) -> Result<Value, BackendError> {
        let backend = self.backend(backend).ok_or(BackendError::NotFound)?;
        let asked = tokio::time::timeout(WRITE_TIMEOUT, backend.describe()).await;
        Ok(settled(backend.id(), "describe", asked)?.into_wire_choices())
    }

    /// Starts a session on the backend `backend`, and answers its entry as
    /// the listing carries it. The caller has checked `request`: its
    /// session ID ([`is_start_session_id`]), its choices' IDs (not empty, at
    /// most [`MAX_CHOICE_ID_LEN`] bytes) and its title (at most
    /// [`MAX_TITLE_CHARS`]).
    ///
    /// # Errors
    ///
    /// [`BackendError::NotFound`] when no installed backend has that ID, and
    /// whatever [`SessionBackend::start`] fails with; a backend that doesn't
    /// answer in time is [`BackendError::Unreachable`], and one that answers
    /// a session with an invalid ID [`BackendError::Failed`].
    pub async fn start(&self, backend: &str, request: StartRequest) -> Result<Value, BackendError> {
        let backend = self.backend(backend).ok_or(BackendError::NotFound)?;
        let asked = tokio::time::timeout(START_TIMEOUT, backend.start(request)).await;
        let session = settled(backend.id(), "start", asked)?;
        let id = backend.id();
        if !is_valid_session_id(&session.id) {
            tracing::warn!(target: "session_backends", backend = id, "a session backend started a session with an invalid ID");
            return Err(BackendError::Failed(
                "the started session's ID is invalid".to_owned(),
            ));
        }
        self.remember(id, std::slice::from_ref(&session), false);
        Ok(session_entry(id, session))
    }

    /// Hands `command` to the backend of the session `id`, once it has
    /// checked the command against what the session may do: a send, an
    /// interrupt or a stop needs [`SessionCapabilities::compose`], an answer
    /// [`SessionCapabilities::answer`], a model switch
    /// [`SessionCapabilities::model`], as the backend last said within
    /// [`CAPABILITIES_FRESH`] (or says when listed again now), cut to what
    /// the app serves. A command the backend answers is noted as taken
    /// ([`took`](Self::took)).
    ///
    /// # Errors
    ///
    /// [`BackendError::NotFound`] when no installed backend has the session;
    /// [`BackendError::Unsupported`] when its capabilities don't allow the
    /// command, which the backend is then never asked; and whatever
    /// [`SessionBackend::list`] or [`SessionBackend::command`] fails with. A
    /// backend that doesn't answer in time is [`BackendError::Unreachable`].
    pub async fn command(
        &self,
        id: &str,
        command: BackendCommand,
    ) -> Result<CommandAck, BackendError> {
        let (backend, session) = self.resolve(id).ok_or(BackendError::NotFound)?;
        let capabilities = self.capabilities(backend.as_ref(), id).await?;
        if !allows(capabilities, &command.kind) {
            tracing::warn!(target: "session_backends", backend = backend.id(), "refused a command the session's capabilities don't allow");
            return Err(BackendError::Unsupported);
        }
        let command_id = command.command_id.clone();
        let asked = tokio::time::timeout(WRITE_TIMEOUT, backend.command(session, command)).await;
        let ack = settled(backend.id(), "command", asked)?;
        self.note_taken(id, command_id);
        Ok(ack)
    }

    /// Whether the backend of the session `id` took the command
    /// `command_id` ([`command`](Self::command) answered it) within the
    /// last [`TAKEN_KEPT`]. A command sent again, after its expiry too, is
    /// then a duplicate, which the caller can answer without asking the
    /// backend; one it never took is not.
    ///
    /// Kept in memory only: after the app starts again, only the backend
    /// knows.
    pub fn took(&self, id: &str, command_id: &str) -> bool {
        let key = (id.to_owned(), command_id.to_owned());
        self.taken()
            .get(&key)
            .is_some_and(|at| at.elapsed() < TAKEN_KEPT)
    }

    /// Notes that the backend of the session `id` took the command
    /// `command_id`. Entries older than [`TAKEN_KEPT`] go; at
    /// [`MAX_TAKEN`], the oldest goes too.
    fn note_taken(&self, id: &str, command_id: String) {
        let now = Instant::now();
        let mut taken = self.taken();
        taken.retain(|_, at| now.duration_since(*at) < TAKEN_KEPT);
        if taken.len() >= MAX_TAKEN {
            let oldest = taken
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                taken.remove(&oldest);
            }
        }
        taken.insert((id.to_owned(), command_id), now);
    }

    /// The table of the commands backends took. A panic elsewhere while it
    /// was held leaves it as it was: each entry is whole.
    fn taken(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Instant>> {
        self.taken.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the backend session `id` of `backend` may do, cut to what the
    /// app serves: as its backend said within [`CAPABILITIES_FRESH`], or
    /// else as it lists the session now.
    async fn capabilities(
        &self,
        backend: &dyn SessionBackend,
        id: &str,
    ) -> Result<SessionCapabilities, BackendError> {
        let fresh = |known: &HashMap<String, Known>| {
            known
                .get(id)
                .filter(|k| k.at.elapsed() < CAPABILITIES_FRESH)
                .map(|k| k.capabilities)
        };
        // Each guard goes at the end of its statement: none is held over
        // the listing's await.
        let cached = fresh(&self.known());
        if let Some(capabilities) = cached {
            return Ok(capabilities);
        }
        self.list_of(backend).await?;
        let listed = fresh(&self.known());
        listed.ok_or(BackendError::NotFound)
    }

    /// The table of what each backend session may do. A panic elsewhere
    /// while it was held leaves it as it was: each entry is whole.
    fn known(&self) -> std::sync::MutexGuard<'_, HashMap<String, Known>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes what each of `sessions`, of the backend `backend`, may do. With
    /// `whole`, they are every session the backend has: an earlier entry of
    /// that backend's that isn't among them goes, unless it is newer than
    /// [`CAPABILITIES_FRESH`] (a session started since, which the backend
    /// may not list yet).
    fn remember(&self, backend: &str, sessions: &[BackendSession], whole: bool) {
        let now = Instant::now();
        let mut known = self.known();
        if whole {
            known.retain(|id, k| {
                BackendSessionId::parse(id).is_none_or(|parsed| parsed.backend != backend)
                    || now.duration_since(k.at) < CAPABILITIES_FRESH
            });
        }
        for session in sessions {
            let id = BackendSessionId {
                backend,
                session: &session.id,
            }
            .to_string();
            known.insert(
                id,
                Known {
                    capabilities: served(session.capabilities),
                    at: now,
                },
            );
        }
    }

    /// `backend`'s sessions, with an invalid ID left out, within
    /// [`LIST_TIMEOUT`]; what each may do is noted.
    async fn list_of(
        &self,
        backend: &dyn SessionBackend,
    ) -> Result<Vec<BackendSession>, BackendError> {
        let listed = tokio::time::timeout(LIST_TIMEOUT, backend.list()).await;
        let mut sessions = settled(backend.id(), "list", listed)?;
        sessions.retain(|session| is_valid_session_id(&session.id));
        self.remember(backend.id(), &sessions, true);
        Ok(sessions)
    }

    /// One backend's entry in the listing. A backend that can't list its
    /// sessions shows none, and as unreachable, with the reason its status
    /// gave if it was unreachable already.
    async fn listing_of(&self, backend: &dyn SessionBackend) -> Value {
        let mut status = backend.status();
        let mut sessions = match self.list_of(backend).await {
            Ok(sessions) => sessions,
            Err(_) => {
                if !matches!(status, BackendStatus::Unreachable { .. }) {
                    status = BackendStatus::Unreachable { reason: None };
                }
                Vec::new()
            }
        };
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
}

/// Whether a session that may do `capabilities` may be sent a command of
/// `kind`.
fn allows(capabilities: SessionCapabilities, kind: &CommandKind) -> bool {
    match kind {
        CommandKind::Send { .. } | CommandKind::Interrupt | CommandKind::Stop => {
            capabilities.compose
        }
        CommandKind::Answer { .. } => capabilities.answer,
        CommandKind::SwitchModel { .. } => capabilities.model,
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
/// by its kind only; an answer the backend meant (no such session, not done
/// there, turned down, clashing) isn't one.
fn settled<T>(
    backend: &str,
    call: &'static str,
    read: Result<Result<T, BackendError>, tokio::time::error::Elapsed>,
) -> Result<T, BackendError> {
    match read {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(
            e @ (BackendError::NotFound
            | BackendError::Unsupported
            | BackendError::Refused(_)
            | BackendError::Conflict),
        )) => Err(e),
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

/// What the app serves for a backend's session, whatever its backend says
/// it may do: writing to it, interrupting and stopping it (`compose`),
/// answering its prompts (`answer`) and switching its model (`model`), each
/// when its backend says so. Its
/// routes other than history and stop answer 404
/// ([`local_session_routes_only`]), so it has no files or memory, and
/// nothing of it reaches Fleet.
const SERVED: SessionCapabilities = SessionCapabilities {
    compose: true,
    answer: true,
    model: true,
    files: false,
    fleet: false,
    memory: false,
};

/// `listed` cut to what the app serves ([`SERVED`]).
fn served(listed: SessionCapabilities) -> SessionCapabilities {
    SessionCapabilities {
        compose: listed.compose && SERVED.compose,
        answer: listed.answer && SERVED.answer,
        model: listed.model && SERVED.model,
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
        "model": session.model,
        "state": session.state,
        "updated_at": session.updated_at.to_rfc3339(),
        "capabilities": served(session.capabilities),
        MARK: true,
    })
}
