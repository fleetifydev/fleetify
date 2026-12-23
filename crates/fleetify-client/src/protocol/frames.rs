//! The frames of the sessions socket.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// How long a message is good for. One the backend gets later is refused
/// rather than run.
pub const SEND_TTL_MS: u64 = 600_000;
/// How long an interrupt is good for.
pub const INTERRUPT_TTL_MS: u64 = 30_000;

/// The time as the wire has it: Unix milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// A position in a session's log of events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogPos {
    pub epoch: u64,
    pub seq: u64,
}

/// A frame to the backend about the connection itself.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamFrame {
    /// Follow these sessions, each from the position in `resume` if it has
    /// one there. Following a session again starts its stream over.
    Subscribe {
        session_ids: Vec<String>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        resume: BTreeMap<String, LogPos>,
    },
    Unsubscribe {
        session_ids: Vec<String>,
    },
}

/// What a session is told to do.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// A message from the user. It waits while a turn runs.
    Send { message: String },
    /// End the turn, keeping the session's agent.
    #[serde(rename = "abort")]
    Interrupt,
}

/// A command as it is written. The backend carries out each `command_id`
/// once, and none after `expires_at`, so one whose fate is unknown can be
/// written again.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommandFrame {
    #[serde(flatten)]
    pub command: Command,
    pub session_id: String,
    pub command_id: String,
    /// Unix milliseconds.
    pub expires_at: u64,
}

/// A frame from the backend.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// `None` when it is about the connection.
    pub session_id: Option<String>,
    /// Its place in the session's log. A frame that isn't logged has none.
    pub seq: Option<u64>,
    pub event: Event,
}

/// What a [`Frame`] says.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// The first frame of a subscription (`init`), or of one the backend
    /// started over (`resync`). The frames after it continue from its
    /// position.
    #[serde(skip)]
    Attached(Attach),
    /// A command was taken, from this window or another.
    CommandAccepted {
        command_id: String,
        /// `send`, `interrupt`, `stop`, `answer` or `control`.
        kind: Option<String>,
        /// Whether it waits for the turn that runs.
        #[serde(default)]
        queued: bool,
        /// A send's message.
        text: Option<String>,
        /// Whether the backend had it already, and so did nothing now.
        #[serde(default)]
        duplicate: bool,
    },
    CommandRejected {
        command_id: String,
        reason: RejectReason,
    },
    /// A stop cancelled a send that was waiting.
    SendCancelled { command_id: String },
    /// A prompt was answered, or closed without an answer.
    PromptResolved {
        id: Option<String>,
        #[serde(default)]
        cancelled: bool,
    },
    RuntimeState {
        state: RuntimeState,
        /// For a failed session: where it failed.
        stage: Option<String>,
        reason: Option<String>,
    },
    /// The backend writes nothing more of the session until it is followed
    /// again.
    SubscriptionEnded,
    Error {
        error: String,
        /// The command that failed, when it was one.
        command_id: Option<String>,
    },
    /// `running` as a turn starts, `done` as it ends.
    Status {
        status: String,
        /// Whether another turn follows at once.
        #[serde(default)]
        continues: bool,
    },
    /// The agent's process is up.
    #[serde(rename = "init")]
    AgentStarted {
        claude_session_id: Option<String>,
        model: String,
        tools_count: u64,
    },
    /// Text of the answer, to add to what came before.
    MessageDelta { delta: TextDelta },
    /// Text of the agent's thinking, to add to what came before.
    Thinking { text: String },
    ToolStart {
        tool_id: String,
        name: String,
        #[serde(default)]
        input: Value,
    },
    ToolUpdate {
        tool_id: String,
        #[serde(default)]
        input: Value,
    },
    ToolEnd {
        tool_id: String,
        output: String,
        #[serde(default)]
        is_error: bool,
    },
    Cost {
        #[serde(default)]
        usage: Value,
        cost_usd: f64,
        model: String,
        #[serde(default)]
        continues: bool,
    },
    /// Any other frame, whole, or one of the above in a shape this client
    /// doesn't know.
    #[serde(skip)]
    Other { kind: String, fields: Value },
}

/// Where a subscription starts.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Attach {
    #[serde(flatten)]
    pub position: LogPos,
    pub state: RuntimeState,
    /// Whether it continues from the position it was asked to resume from.
    /// If not, what was shown of the session may be out of date, and a turn
    /// that runs is replayed from its start.
    pub resumed: bool,
    /// The turn that runs.
    pub turn: Option<Turn>,
}

/// A turn in flight.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Turn {
    /// The send that started it.
    pub command_id: Option<String>,
    /// What the backend notes about it: the IDs of the messages it is
    /// writing.
    #[serde(default)]
    pub meta: Value,
}

/// The text of a [`Event::MessageDelta`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TextDelta {
    pub text: String,
}

/// What a session's runtime is doing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeState {
    Queued,
    Preparing,
    Running,
    WaitingApproval,
    Idle,
    Parked,
    Interrupted,
    Capped,
    Stopped,
    Failed,
    Archived,
    /// One this client doesn't know.
    #[serde(untagged)]
    Other(String),
}

/// Why a command wasn't carried out.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectReason {
    Expired,
    StaleOwner,
    UnknownPrompt,
    DigestMismatch,
    NotReady,
    Empty,
    Unsupported,
    /// One this client doesn't know.
    #[serde(untagged)]
    Other(String),
}

impl Frame {
    /// Reads a frame. Only text that isn't a JSON object fails.
    pub fn parse(text: &str) -> Result<Self, serde_json::Error> {
        let fields: Map<String, Value> = serde_json::from_str(text)?;
        let word = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_owned);
        let kind = word("type").unwrap_or_default();
        let session_id = word("session_id");
        let seq = fields.get("seq").and_then(Value::as_u64);
        // Two frames are called `init`: a subscription's first one, which has
        // an epoch, and the agent's own.
        let attach =
            kind == "resync" || (kind == "init" && fields.get("epoch").is_some_and(Value::is_u64));
        let fields = Value::Object(fields);
        let event = if attach {
            Attach::deserialize(&fields).map(Event::Attached)
        } else {
            Event::deserialize(&fields)
        };
        Ok(Self {
            session_id,
            seq,
            event: event.unwrap_or(Event::Other { kind, fields }),
        })
    }
}
