//! The frames of the sessions socket.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::chat::{
    count, maybe_count, readable, AgentModel, Compacted, DispatchPhase, DispatchResult,
    DispatchStream, ExternalOpen, LoginKind, PermissionPrompt, QuestionPrompt, RemoteRefusal,
    SlashCommand, SpawnForm,
};
use super::usage::{AgentSetup, Billing, PlanWindow, RoutedTurn, TurnReport};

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
    SendCancelled {
        command_id: String,
    },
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
    /// Text of the answer, to add to what came before. As in each frame that
    /// has one, `parent_task_id` is the subagent's that it comes from.
    MessageDelta {
        delta: TextDelta,
        parent_task_id: Option<String>,
    },
    /// Text of the agent's thinking, to add to what came before.
    Thinking {
        text: String,
        parent_task_id: Option<String>,
    },
    ToolStart {
        tool_id: String,
        name: String,
        /// `read`, `edit`, `execute`, … where the agent says it.
        tool_kind: Option<String>,
        #[serde(default)]
        input: Value,
        parent_task_id: Option<String>,
    },
    ToolUpdate {
        tool_id: String,
        #[serde(default)]
        input: Value,
        parent_task_id: Option<String>,
    },
    ToolEnd {
        tool_id: String,
        #[serde(default)]
        output: String,
        #[serde(default)]
        is_error: bool,
        parent_task_id: Option<String>,
    },
    SubagentStart {
        task_id: String,
        /// The tool call that started it.
        tool_use_id: Option<String>,
        description: Option<String>,
        /// What kind of agent it is.
        task_type: Option<String>,
        /// What kind of task: `local_bash` for a command left running.
        kind: Option<String>,
    },
    SubagentProgress {
        task_id: String,
        #[serde(default, deserialize_with = "count")]
        total_tokens: u64,
        #[serde(default, deserialize_with = "count")]
        tool_uses: u64,
        #[serde(default, deserialize_with = "count")]
        duration_ms: u64,
        last_tool_name: Option<String>,
    },
    SubagentEnd {
        task_id: String,
        /// `completed`, `failed` or `stopped`.
        status: Option<String>,
        summary: Option<String>,
        #[serde(default, deserialize_with = "maybe_count")]
        total_tokens: Option<u64>,
        #[serde(default, deserialize_with = "maybe_count")]
        tool_uses: Option<u64>,
        #[serde(default, deserialize_with = "maybe_count")]
        duration_ms: Option<u64>,
    },
    /// A page the answer rests on.
    Citation {
        url: String,
        title: Option<String>,
        snippet: Option<String>,
    },
    /// A page the agent's search found.
    SearchResult {
        url: String,
        title: String,
        snippet: Option<String>,
        date: Option<String>,
    },
    /// The models the agent has now.
    AvailableModelsUpdate {
        #[serde(default, deserialize_with = "readable")]
        models: Vec<AgentModel>,
        #[serde(default)]
        current_model: String,
    },
    /// The slash commands the agent has now.
    SlashCommandsUpdate {
        #[serde(default, deserialize_with = "readable")]
        commands: Vec<SlashCommand>,
    },
    /// The container a session runs in is being made ready.
    ContainerSetup {
        step: Option<String>,
        detail: Option<String>,
        /// How much of the step is done, when it is known.
        pct: Option<f64>,
    },
    /// It is ready, or failed.
    ContainerSetupDone {
        error: Option<String>,
    },
    /// The conversation is being made shorter.
    CompactionStatus {
        provider: Option<String>,
        command: Option<String>,
    },
    CompactionProgress {
        #[serde(default)]
        pct: f64,
        #[serde(default)]
        phase: String,
    },
    CompactionDone(Box<Compacted>),
    /// The agent waits for the user to sign in on the page at `url`.
    AuthRequired {
        provider: String,
        url: String,
        #[serde(default)]
        opened_in_browser: bool,
    },
    /// The agent isn't signed in, so its turn didn't run.
    LoginRequired {
        provider: String,
        /// What the agent said.
        detail: Option<String>,
        /// The account to sign in. `None` for the system's own.
        account_id: Option<String>,
        login_kind: Option<LoginKind>,
    },
    RemoteRefusal(RemoteRefusal),
    ExternalOpen(ExternalOpen),
    /// The stored messages changed outside a turn: a terminal wrote to them.
    TranscriptImported,
    /// A CLI agent asks whether a tool may run.
    ToolPermissionRequest(PermissionPrompt),
    /// One of Fleetify's own agents does.
    PermissionRequest(PermissionPrompt),
    AskUserQuestion(QuestionPrompt),
    /// Work was given to another session.
    DispatchAck {
        target_id: String,
        #[serde(default)]
        task: String,
        /// Whether the chat shows it as a tool call already.
        #[serde(default)]
        tool_card: bool,
    },
    DispatchProgress {
        target_id: String,
        phase: Option<DispatchPhase>,
        /// Whether the session had to be started for it.
        #[serde(default)]
        auto_woken: bool,
    },
    DispatchStream(DispatchStream),
    DispatchResult(DispatchResult),
    /// Another session gave this one work.
    DispatchIncoming {
        text: String,
        timestamp: Option<String>,
    },
    /// The agent of a session given work asks whether a tool may run.
    DispatchPermissionRequest {
        request_id: String,
        agent_id: String,
        #[serde(default)]
        agent_name: String,
        #[serde(default)]
        tool_name: String,
        #[serde(default)]
        command: String,
    },
    DispatchPermissionResolved {
        request_id: String,
        #[serde(default)]
        approved: bool,
    },
    /// Fleet wants to make a session.
    SpawnForm(Box<SpawnForm>),
    /// Fleet got the histories it asked for.
    AgentContextInjected {
        #[serde(default)]
        session_ids: Vec<String>,
        #[serde(default)]
        continues: bool,
    },
    /// The session got the results of the work it gave out.
    AgentResultsInjected {
        #[serde(default, deserialize_with = "count")]
        count: u64,
        /// What the user had asked for.
        request: Option<String>,
    },
    /// The session got a message from another agent.
    AgentMessageInjected {
        #[serde(default)]
        message_id: String,
        text: String,
    },
    /// The agent of a session given work has something to say.
    AgentReport {
        agent_id: String,
        #[serde(default)]
        agent_name: String,
        #[serde(default)]
        message: String,
        /// `info`, `warn` or `error`.
        level: Option<String>,
    },
    /// The draft sent to be written better.
    EnhanceDone {
        text: Option<String>,
    },
    Cost {
        #[serde(default)]
        usage: Value,
        cost_usd: f64,
        model: String,
        #[serde(default)]
        continues: bool,
    },
    /// How many of the model's tokens the chat takes now, as the agent says.
    Context {
        used: u64,
        window: u64,
    },
    /// How the session's agent is paid for, and how much of its plan is used.
    Usage {
        /// The agent as [`AgentAccount::provider`] names it.
        #[serde(default)]
        provider: Option<String>,
        #[serde(default)]
        billing: Option<Billing>,
        #[serde(default)]
        plan: Option<String>,
        #[serde(default, deserialize_with = "readable")]
        windows: Vec<PlanWindow>,
    },
    /// What the session's agent runs with.
    Env {
        env: AgentSetup,
    },
    /// How a turn that is over went.
    TurnStats(TurnReport),
    /// What a session on "Auto" runs its turn with.
    Routed(RoutedTurn),
    /// What the agent goes through right now: a retry, a shortening of the
    /// chat, another model, a long thought.
    Live {
        kind: String,
        #[serde(default)]
        detail: Value,
    },
    /// Any other frame, whole, or one of the above in a shape this client
    /// doesn't know.
    #[serde(skip)]
    Other {
        kind: String,
        fields: Value,
    },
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
