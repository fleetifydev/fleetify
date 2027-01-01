//! Session backends: sessions kept somewhere other than this app's database,
//! which the app lists, shows and follows, and, where a backend allows it,
//! starts, writes to and steers.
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
//!   ([`SessionBackends::subscribe`]), and hands its send, interrupt,
//!   prompt-answer and model-switch frames to the backend as commands
//!   ([`SessionBackends::command`]) when the session's capabilities allow
//!   them; it refuses every other command;
//! - `POST /api/sessions/{id}/stop` stops it through its backend, and every
//!   other `/api/sessions/{id}/…` route answers 404 before its handler runs
//!   ([`local_session_routes_only`]);
//! - `GET /api/session-backends` lists each backend with its status and its
//!   sessions ([`SessionBackends::listing`]), and
//!   `GET /api/session-backends/{backend}/choices` and
//!   `POST /api/session-backends/{backend}/sessions` offer and start a new
//!   one ([`SessionBackends::choices`], [`SessionBackends::start`]).
//!
//! What a backend returns is [`DisplayOnly`]: it may be shown, and never kept
//! or sent anywhere ([`display_only`]). What the person writes for one of its
//! sessions (a message, a title, a reason for a denial) goes to the backend
//! and nowhere else: not to this app's database, its outboxes, a helper
//! model, memory or the intelligence, and not to the log.

use std::fmt;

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
    is_backend_session_id, is_choice_id, is_start_session_id, local_session_routes_only,
    BackendSessionId, SessionBackends, MAX_BACKEND_ID_LEN, MAX_CHOICE_ID_LEN, MAX_SESSION_ID_LEN,
    MAX_TITLE_CHARS, SEPARATOR,
};

/// Another place sessions live, which the app shows, and writes to where the
/// backend allows it.
///
/// Its sessions are addressed in the routes and the renderer as
/// `<id()>~<session id>`; the methods take the session's own ID. Every
/// method that hands back content hands it back [`DisplayOnly`].
///
/// [`describe`](Self::describe), [`start`](Self::start) and
/// [`command`](Self::command) have default bodies that answer
/// [`BackendError::Unsupported`]: a backend that only shows its sessions
/// implements the rest.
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
    /// A `model_changed` (`{"type":"model_changed","model"}`) says which
    /// model the session's next turn runs on, once that changed.
    /// When the stream ends, the window is told, and subscribes again from
    /// the last frame it has.
    async fn subscribe(
        &self,
        session: &str,
        from: Option<LogPos>,
    ) -> Result<FrameStream, BackendError>;

    /// The choices a new session on this backend offers: where it works,
    /// which agent runs it, in which mode and on which model, and, when the
    /// backend counts them, how many sessions it can run. A session that is
    /// already there switches among its agent's models.
    async fn describe(&self) -> Result<DisplayOnly<BackendChoices>, BackendError> {
        Err(BackendError::Unsupported)
    }

    /// Starts the session `request` describes, with the choices
    /// [`describe`](Self::describe) offered, and answers it as
    /// [`list`](Self::list) would.
    ///
    /// `request.session_id` is a UUID v4 the window made once for this
    /// session, and sends again when it retries: a start whose ID names a
    /// session started before answers that session, and starts nothing
    /// more. The first message comes after, as a [`CommandKind::Send`].
    async fn start(&self, _request: StartRequest) -> Result<BackendSession, BackendError> {
        Err(BackendError::Unsupported)
    }

    /// Carries out `command` on `session`, once: a command whose
    /// [`BackendCommand::command_id`] the backend has seen before answers
    /// [`CommandAck::Duplicate`] and is carried out no more.
    ///
    /// The app asks only for what the session's capabilities allow:
    /// [`SessionCapabilities::compose`] for a send, an interrupt or a stop,
    /// [`SessionCapabilities::answer`] for an answer,
    /// [`SessionCapabilities::model`] for a model switch. What comes of the
    /// command (its `command_accepted`, the turn it starts, the prompt it
    /// resolves) arrives as frames on the session's subscription, as for a
    /// local session.
    async fn command(
        &self,
        _session: &str,
        _command: BackendCommand,
    ) -> Result<CommandAck, BackendError> {
        Err(BackendError::Unsupported)
    }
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
    /// The model its next turn runs on, by its [`Choice::id`] among the
    /// agent's models, when the backend says.
    pub model: Option<String>,
    pub state: SessionState,
    pub updated_at: DateTime<Utc>,
    pub capabilities: SessionCapabilities,
}

/// What the app may do with a session. A local session may do all of it
/// ([`SessionCapabilities::LOCAL`]); a backend's session, what its backend
/// says, of what the app serves for one (`compose`, `answer` and `model`). The
/// renderer hides what a session can't do, and the app refuses it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct SessionCapabilities {
    /// Sending it messages, interrupting its turn and stopping it.
    pub compose: bool,
    /// Answering its prompts.
    pub answer: bool,
    /// Switching the model its next turns run on.
    pub model: bool,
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
        model: true,
        files: true,
        fleet: true,
        memory: true,
    };

    /// Nothing: the session is only shown.
    pub const NONE: Self = Self {
        compose: false,
        answer: false,
        model: false,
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

/// The choices a new session on a backend offers ([`SessionBackend::describe`]).
/// Every list is in the order the picker shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BackendChoices {
    /// Where a session can work.
    pub repositories: Vec<Choice>,
    /// The agents that can run it, each with its modes and models.
    pub agents: Vec<AgentChoice>,
    /// How many sessions the backend can run, when it counts them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capacity: Option<Capacity>,
}

/// One choice: the ID a start names it by, and the name the picker shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

/// An agent a new session can run, with the modes it runs in and the models
/// it runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentChoice {
    pub id: String,
    pub label: String,
    /// The agent's tool name, as [`BackendSession::agent`] gives it for a
    /// session it runs: how a session finds its agent's models here.
    pub tool: String,
    /// The first one is the default.
    pub modes: Vec<Choice>,
    /// The first one is the default. Empty when the backend offers no
    /// choice: a start then names none.
    pub models: Vec<Choice>,
}

/// How many sessions a backend can run at once, how many run, and how many
/// wait for a free one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Capacity {
    pub slots: u32,
    pub running: u32,
    pub queued: u32,
}

/// A new session to start ([`SessionBackend::start`]).
#[derive(Clone, PartialEq, Eq)]
pub struct StartRequest {
    /// A UUID v4, lowercase and hyphenated, that the window made once for
    /// this session and sends again on a retry.
    pub session_id: String,
    /// A repository's [`Choice::id`].
    pub repository: String,
    /// An agent's [`AgentChoice::id`].
    pub agent: String,
    /// One of that agent's modes, by [`Choice::id`].
    pub mode: String,
    /// One of that agent's models, by [`Choice::id`]; none runs it on the
    /// agent's default.
    pub model: Option<String>,
    /// The title the person gave it, if any: theirs, for the backend only.
    pub title: Option<String>,
}

/// Shows no title: it's the person's, and never goes to the log.
impl fmt::Debug for StartRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StartRequest")
            .field("session_id", &self.session_id)
            .field("repository", &self.repository)
            .field("agent", &self.agent)
            .field("mode", &self.mode)
            .field("model", &self.model)
            .field("title", &self.title.as_ref().map(|_| ".."))
            .finish()
    }
}

/// A command for one of a backend's sessions ([`SessionBackend::command`]).
#[derive(Clone, PartialEq, Eq)]
pub struct BackendCommand {
    /// The ID the window gave the command. A retry carries the same one, so
    /// the backend carries it out once.
    pub command_id: String,
    pub kind: CommandKind,
}

/// Shows the command's kind, never what the person wrote.
impl fmt::Debug for BackendCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackendCommand")
            .field("command_id", &self.command_id)
            .field("kind", &self.kind)
            .finish()
    }
}

/// What a [`BackendCommand`] asks for.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CommandKind {
    /// A message from the person, as plain text, never empty. A session
    /// whose turn runs takes it after that turn ([`CommandAck::Queued`]).
    Send { text: String },
    /// Ends the turn that runs, and leaves the session open.
    Interrupt,
    /// Stops the session.
    Stop,
    /// Answers the prompt `prompt_id`. `digest` is the one its frame
    /// carried: the answer applies only to the request it was shown for.
    Answer {
        prompt_id: String,
        digest: String,
        decision: Decision,
    },
    /// Runs the session's next turns on `model`, one of its agent's models
    /// by [`Choice::id`]. The turn in flight keeps its own. The backend says
    /// so with a `model_changed` frame once it did.
    SwitchModel { model: String },
}

/// Shows the kind and the prompt's ID, never what the person wrote.
impl fmt::Debug for CommandKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Send { .. } => f.write_str("Send { .. }"),
            Self::Interrupt => f.write_str("Interrupt"),
            Self::Stop => f.write_str("Stop"),
            Self::Answer {
                prompt_id,
                decision,
                ..
            } => f
                .debug_struct("Answer")
                .field("prompt_id", prompt_id)
                .field("decision", decision)
                .finish_non_exhaustive(),
            Self::SwitchModel { model } => {
                f.debug_struct("SwitchModel").field("model", model).finish()
            }
        }
    }
}

/// The person's answer to a prompt.
#[derive(Clone, PartialEq, Eq)]
pub enum Decision {
    /// Allowed. `always` is the prompt's own always-allow key, which its
    /// frame carried as `always_key`, when the person allowed it for good:
    /// it never covers more than the request it came with.
    Allow { always: Option<String> },
    /// Denied, with the person's reason when they gave one.
    Deny { message: Option<String> },
}

/// Shows the decision, never the person's reason.
impl fmt::Debug for Decision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Allow { always } => f
                .debug_struct("Allow")
                .field("always", &always.is_some())
                .finish(),
            Self::Deny { message } => f
                .debug_struct("Deny")
                .field("message", &message.is_some())
                .finish(),
        }
    }
}

/// What a backend did with a command ([`SessionBackend::command`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAck {
    /// Taken, and carried out or under way.
    Accepted,
    /// Taken before under the same ID, and not carried out again.
    Duplicate,
    /// Taken, to be carried out after what the session does now.
    Queued,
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
    /// The backend doesn't do this, or doesn't for this session.
    #[error("the backend doesn't do that")]
    Unsupported,
    /// The backend turned the request down. The text says why, plainly, for
    /// the person: it holds no session's content.
    #[error("{0}")]
    Refused(String),
    /// The request clashes with what the backend has: a start whose ID names
    /// a session started with other choices, a command the session's state
    /// doesn't take.
    #[error("that clashes with the session's state")]
    Conflict,
    /// Anything else. The text goes to the log, so it never holds a
    /// session's content.
    #[error("{0}")]
    Failed(String),
}
