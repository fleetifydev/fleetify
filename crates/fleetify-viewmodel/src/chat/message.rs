//! A chat's messages and what they are made of.

pub use fleetify_client::protocol::Attachment;
use fleetify_client::protocol::{AgentMessage, Artifact, LoginKind, Message as Stored, SpawnForm};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// One message, as the chat shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub content: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// The tokens it used, where it was written while the app looked on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
    /// How long it took to write, likewise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    /// When, in RFC 3339.
    pub timestamp: String,
}

/// Who a message is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    /// The app itself.
    System,
}

/// A part of a message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    /// Markdown.
    Text {
        text: String,
    },
    Thinking {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<i64>,
    },
    ToolUse {
        tool_id: String,
        tool_name: String,
        /// `read`, `edit`, `execute`, … where the agent says it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_kind: Option<String>,
        #[serde(default)]
        input: Value,
    },
    ToolResult {
        tool_id: String,
        output: String,
        #[serde(default)]
        is_error: bool,
    },
    Image(Image),
    /// The pages an answer rests on.
    Citations {
        items: Vec<Page>,
    },
    /// Work given to another session, still running.
    DispatchPending {
        agent_id: String,
        agent_name: String,
        #[serde(default)]
        task: String,
    },
    /// How it ended.
    DispatchResult {
        agent_id: String,
        #[serde(default)]
        agent_name: String,
        #[serde(default)]
        task: String,
        #[serde(default)]
        success: bool,
        #[serde(default)]
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_path: Option<String>,
    },
    /// The agent of a session given work asks whether a tool may run.
    DispatchPermission {
        request_id: String,
        agent_id: String,
        #[serde(default)]
        agent_name: String,
        #[serde(default)]
        tool_name: String,
        #[serde(default)]
        command: String,
        status: Decision,
    },
    /// It has something to say.
    AgentReport {
        agent_id: String,
        #[serde(default)]
        agent_name: String,
        message: String,
        level: ReportLevel,
    },
    Artifact(Artifact),
    /// Fleet wants to make a session.
    SpawnForm(Box<SpawnForm>),
    /// What one of the app's own slash commands answers.
    ResourceCard {
        card_kind: String,
        #[serde(default)]
        data: Value,
    },
    /// A sign-in the agent waits for.
    AuthRequired {
        provider: String,
        url: String,
        #[serde(default)]
        opened_in_browser: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        signed_in: bool,
    },
    CliLogin(CliLogin),
    RemoteRefusal(RefusalCard),
    /// One this version doesn't know.
    #[serde(untagged)]
    Other(Value),
}

/// An image in a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    pub media_type: String,
    /// In base64.
    pub data: String,
    /// A `data:` URL to draw in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A page an answer rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    pub kind: PageKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageKind {
    Citation,
    SearchResult,
}

/// What became of a permission asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Pending,
    Approved,
    Denied,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportLevel {
    Info,
    Warn,
    Error,
}

/// The card that signs an agent in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliLogin {
    pub provider: String,
    pub session_id: String,
    /// The account to sign in. `None` for the system's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    /// What the agent said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// How. `None` when the app can't do it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_kind: Option<LoginKind>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub signed_in: bool,
    /// `false` when no message was left to send again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed: Option<bool>,
}

/// The card for a turn on a server that didn't start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusalCard {
    pub reason: String,
    pub message: String,
    /// The fixes it offers.
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub connection_id: String,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub provider_id: Option<String>,
    pub session_id: String,
    /// Whether it was found fixed since.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ready: bool,
}

/// How the ID starts of what the app answers a command with, and of the command
/// itself as the chat shows it.
pub(super) const NOTE: &str = "note-";

/// How the ID of a message only the app has starts: an error, a sign-in, a
/// welcome, a warning and the attempt it answers. The backend stores none.
const OWN_IDS: [&str; 7] = [
    "error-",
    "auth-required-",
    "cli-login-",
    "welcome-",
    "warn-",
    "attempt-",
    NOTE,
];

impl Message {
    /// Whether only the app has it, so that no page of stored messages holds
    /// it.
    pub fn is_own(&self) -> bool {
        OWN_IDS.iter().any(|start| self.id.starts_with(start))
    }

    /// Whether the app says it in answer to one of its own commands.
    pub(super) fn is_note(&self) -> bool {
        self.id.starts_with(NOTE)
    }

    /// Its first text, empty without one.
    pub fn first_text(&self) -> &str {
        let text = self.content.iter().find_map(Block::text);
        text.unwrap_or_default()
    }

    /// Whether `self` and `other` are one message that shows the same.
    pub(super) fn shows_as(&self, other: &Self) -> bool {
        self.id == other.id
            && self.cost_usd == other.cost_usd
            && self.duration_ms == other.duration_ms
            && self.content == other.content
            && self.usage == other.usage
    }

    /// A stored message.
    pub(super) fn stored(row: Stored) -> Self {
        Self {
            id: row.id,
            role: Role::named(&row.role),
            content: blocks(&row.content),
            model: row.model,
            cost_usd: Some(row.cost_usd),
            usage: None,
            duration_ms: None,
            timestamp: row.timestamp,
        }
    }

    /// A message as its agent kept it.
    pub(super) fn kept_by_agent(row: AgentMessage) -> Self {
        let block = |block: Value| Block::deserialize(&block).unwrap_or(Block::Other(block));
        Self {
            id: row.id,
            role: Role::named(&row.role),
            content: row.content.into_iter().map(block).collect(),
            model: row.model,
            cost_usd: None,
            usage: None,
            duration_ms: None,
            timestamp: row.timestamp,
        }
    }
}

impl Role {
    fn named(name: &str) -> Self {
        match name {
            "user" => Self::User,
            "assistant" => Self::Assistant,
            _ => Self::System,
        }
    }
}

impl Block {
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { text } => Some(text),
            _ => None,
        }
    }

    pub(super) fn of_text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }
}

/// The blocks a stored message's text holds. Text that isn't a list of them
/// is one block of text.
fn blocks(content: &str) -> Vec<Block> {
    serde_json::from_str(content).unwrap_or_else(|_| vec![Block::of_text(content)])
}

/// `input` with the fields of `patch` over its own.
pub(super) fn patched(input: &mut Value, patch: &Map<String, Value>) {
    if !input.is_object() {
        *input = Value::Object(Map::new());
    }
    if let Value::Object(fields) = input {
        fields.extend(
            patch
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );
    }
}
