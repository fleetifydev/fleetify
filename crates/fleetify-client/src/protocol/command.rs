//! What a session is told to do.

use serde::{Deserialize, Serialize};

/// How long a message is good for. One the backend gets later is refused
/// rather than run.
pub const SEND_TTL_MS: u64 = 600_000;
/// How long any other command is good for.
pub const CONTROL_TTL_MS: u64 = 30_000;

/// What a session is told to do.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// A message from the user. It waits while a turn runs.
    Send(Send),
    /// End the turn, keeping the session's agent.
    #[serde(rename = "abort")]
    Interrupt,
    /// The answer to a permission prompt.
    PermissionResponse {
        id: String,
        approved: bool,
        /// Whether it holds for every such request from now on.
        always: bool,
        /// The prompt's own, so that the answer goes to no other request.
        #[serde(skip_serializing_if = "Option::is_none")]
        digest: Option<String>,
        /// The prompt's own, when `always`: what the answer covers.
        #[serde(skip_serializing_if = "Option::is_none")]
        always_key: Option<String>,
        /// Why it was denied. Only a session another backend runs takes it.
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// The answer to an agent's questions.
    #[serde(rename = "ask_user_question_response")]
    QuestionResponse {
        id: String,
        /// `false` when the user skipped them.
        answered: bool,
        answers: Vec<Answer>,
        #[serde(skip_serializing_if = "Option::is_none")]
        digest: Option<String>,
    },
    /// Another model, for an agent that lists its models as it runs.
    ModelSwitch { model: String },
    /// Another value of an agent's own option (`effort`, `mode`, …).
    ConfigSwitch { config_id: String, value: String },
    /// The code a provider's sign-in page gave the user.
    AuthCode { code: String },
}

impl Command {
    /// How long it is good for.
    pub fn ttl_ms(&self) -> u64 {
        match self {
            Self::Send(_) => SEND_TTL_MS,
            _ => CONTROL_TTL_MS,
        }
    }

    /// Whether it answers a prompt.
    pub fn is_answer(&self) -> bool {
        matches!(
            self,
            Self::PermissionResponse { .. } | Self::QuestionResponse { .. }
        )
    }
}

/// A message and what goes with it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Send {
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<SentImage>,
    /// What a message to Fleet carries beside its text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fleet_turn: Option<FleetTurn>,
    /// Whether it was sent before, and waited for a sign-in.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub resumed: bool,
}

/// An image in a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SentImage {
    pub media_type: String,
    /// In base64.
    pub data: String,
}

/// What Fleet is told with a message. The backend writes it into the text
/// Fleet gets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetTurn {
    /// Whether Fleet may act on its own.
    pub auto_mode: bool,
    /// The sessions Fleet may give work to.
    pub roster: Vec<RosterSession>,
    /// Those open in another app, for Fleet to know of and no more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elsewhere: Vec<SessionElsewhere>,
}

/// A session Fleet may give work to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterSession {
    pub title: String,
    pub id: String,
    /// Its folder's name, `none` without one.
    pub project: String,
    /// `idle` without one.
    pub status: String,
}

/// A session open in another app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionElsewhere {
    pub id: String,
    pub tool: String,
    pub title: String,
    /// Empty when it isn't known.
    pub project_path: String,
    /// `working`, `waiting` or `idle`.
    pub state: String,
    pub where_open: String,
    pub last_activity: Option<String>,
}

/// The answer to one question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    pub question: String,
    /// The options picked, or the user's own words.
    pub selected: Vec<String>,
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
