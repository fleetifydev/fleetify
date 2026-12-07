//! Session backends: sessions kept somewhere other than this app's database,
//! which the app lists, shows and follows read-only.
//!
//! A backend implements [`SessionBackend`]. Whoever starts the backend passes
//! its session backends in (`ServeOptions::session_backends`, none in this
//! repository's build), and they live in `AppState` as one
//! [`SessionBackends`] registry.
//!
//! Local sessions never pass through here: they keep their own routes and code
//! paths. The seam is consulted only for a session ID that belongs to another
//! backend, `<backend id>~<session id>` ([`BackendSessionId`]). A local ID is a
//! UUID and never holds a `~`. For such an ID:
//!
//! - `GET /api/sessions/{id}/messages` answers with the backend's history
//!   ([`SessionBackends::messages`]);
//! - `/ws/sessions` follows it with the backend's frames
//!   ([`SessionBackends::subscribe`]) and refuses every command;
//! - every other `/api/sessions/{id}/…` route answers 404 before its handler
//!   runs ([`local_session_routes_only`]);
//! - `GET /api/session-backends` lists each backend with its status and its
//!   sessions ([`SessionBackends::listing`]).
//!
//! What a backend returns is [`DisplayOnly`]: it may be shown, and never kept
//! or sent anywhere ([`display_only`]).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fleetify_session_runtime::{LogPos, SessionState};
use futures_util::stream::BoxStream;
use serde::Serialize;
use serde_json::Value;

use crate::models::message::Message;

pub mod display_only;
mod registry;

pub use display_only::{refuse_display_only_requests, refuses, DisplayOnly, Sink, Taken};
pub use registry::{
    is_backend_session_id, local_session_routes_only, BackendSessionId, SessionBackends,
    MAX_BACKEND_ID_LEN, MAX_SESSION_ID_LEN, SEPARATOR,
};

/// Another place sessions live, which the app shows read-only.
///
/// Its sessions are addressed in the routes and the renderer as
/// `<id()>~<session id>`; the methods take the session's own ID. Every
/// method that hands back content hands it back [`DisplayOnly`].
#[async_trait]
pub trait SessionBackend: Send + Sync + 'static {
    /// A short, stable slug naming this backend in session IDs and routes:
    /// lowercase ASCII letters, digits and `-`, at most
    /// [`MAX_BACKEND_ID_LEN`] bytes. The registry leaves out a backend whose
    /// ID isn't one, or is another backend's.
    fn id(&self) -> &str;

    /// The name the sidebar shows over this backend's sessions.
    fn label(&self) -> &str;

    /// Whether the backend can be reached now. Asked on every listing, so it
    /// answers from what the backend already knows, without a request of its
    /// own.
    fn status(&self) -> BackendStatus;

    /// The backend's sessions.
    async fn list(&self) -> Result<Vec<BackendSession>, BackendError>;

    /// One page of `session`'s history, oldest first, in the shape
    /// `GET /api/sessions/{id}/messages` answers for a local session (the
    /// message rows of [`Message`]): the newest `page.limit` messages, or
    /// with `page.before` the newest `page.limit` older than that timestamp.
    /// Each message's `session_id` may be the backend's own: the answer
    /// carries the session's full ID instead.
    async fn messages(
        &self,
        session: &str,
        page: MessagesPage,
    ) -> Result<DisplayOnly<Vec<Message>>, BackendError>;

    /// `session`'s frames, in the shape `/ws/sessions` sends for a local
    /// session, from the position after `from`.
    ///
    /// The first frame is an `init`: `{"type":"init","model":"pending",
    /// "epoch","seq","state","resumed","turn"}`. With `resumed: true` it
    /// continues from `from`, and the frames after it follow; with `false`
    /// the window starts over from its position. Every later frame carries
    /// its `seq`; a `resync` (an `init` without `model`) starts over again.
    /// `session_id` may be left out or be the backend's own: each frame
    /// carries the session's full ID instead, and `"display_only": true`.
    /// When the stream ends, the window is told, and subscribes again from
    /// the last frame it has.
    async fn subscribe(
        &self,
        session: &str,
        from: Option<LogPos>,
    ) -> Result<FrameStream, BackendError>;
}

/// A session's frames, as a backend sends them ([`SessionBackend::subscribe`]).
pub type FrameStream = BoxStream<'static, DisplayOnly<Value>>;

/// Whether a backend can be reached, with a reason when it can't.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BackendStatus {
    Connected,
    Connecting,
    /// `reason`, when there is one, is plain text for the person, without
    /// any session's content.
    Unreachable {
        reason: Option<String>,
    },
}

/// One session of a backend, as the sidebar lists it.
#[derive(Debug, Clone)]
pub struct BackendSession {
    /// The session's ID in its backend: not empty, at most
    /// [`MAX_SESSION_ID_LEN`] bytes, of the characters a URL carries as they
    /// are (ASCII letters and digits, `-`, `.`, `_` and `~`). The registry
    /// leaves out a session whose ID isn't one.
    pub id: String,
    pub title: DisplayOnly<String>,
    /// The agent it runs, by the tool name a local session's `tool` holds.
    pub agent: String,
    pub state: SessionState,
    pub updated_at: DateTime<Utc>,
    pub capabilities: SessionCapabilities,
}

/// What the app may do with a session. A local session may do all of it
/// ([`SessionCapabilities::LOCAL`]); a backend's session, what its backend
/// says. The renderer hides what a session can't do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SessionCapabilities {
    /// Sending it messages.
    pub compose: bool,
    /// Answering its prompts.
    pub answer: bool,
    /// Its git, diff, pull request and file panels.
    pub files: bool,
    /// Fleet seeing or steering it.
    pub fleet: bool,
    /// Its memory.
    pub memory: bool,
}

impl SessionCapabilities {
    /// A local session's: everything.
    pub const LOCAL: Self = Self {
        compose: true,
        answer: true,
        files: true,
        fleet: true,
        memory: true,
    };

    /// Nothing: the session is only shown.
    pub const NONE: Self = Self {
        compose: false,
        answer: false,
        files: false,
        fleet: false,
        memory: false,
    };
}

/// Which page of a session's history to read ([`SessionBackend::messages`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagesPage {
    /// How many messages, 1 to 200.
    pub limit: u32,
    /// Only messages older than this timestamp, when set.
    pub before: Option<String>,
}

/// Why a backend couldn't answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BackendError {
    /// The backend has no such session.
    #[error("no such session")]
    NotFound,
    /// The backend can't be reached now.
    #[error("the backend can't be reached")]
    Unreachable,
    /// Anything else. The text goes to the log, so it never holds a
    /// session's content.
    #[error("{0}")]
    Failed(String),
}
