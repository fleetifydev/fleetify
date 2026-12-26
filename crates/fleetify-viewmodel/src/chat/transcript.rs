//! A chat at a moment: its messages, the turn that runs, and what waits for
//! the user.

use std::sync::Arc;

use fleetify_client::protocol::{
    AgentModel, AttachedServer, DispatchPhase, Question, RuntimeState, SlashCommand,
};
use indexmap::IndexMap;
use serde::Serialize;
use serde_json::Value;

use super::live::Live;
use super::message::{Block, Image, Message, Role};
use super::orders::Context;
use crate::clock;
use crate::observe::{list, ListChange, Snapshot};

/// A chat at a moment. Times are Unix milliseconds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transcript {
    pub messages: Arc<Vec<Arc<Message>>>,
    /// What of the stored messages is here.
    pub history: History,
    /// The turn that runs, from the moment its message is sent.
    pub turn: Turn,
    /// The answer so far, once it is being written. It becomes a message when
    /// the turn ends.
    pub answer: Arc<Vec<Arc<Block>>>,
    /// What the agent thinks right now.
    pub thinking: Arc<String>,
    /// The tools that run, by the call's ID, in the order they started.
    pub calls: Arc<IndexMap<String, ToolCall>>,
    /// The latest tool calls of the session, oldest first.
    pub steps: Arc<Vec<Arc<Step>>>,
    pub permission: Option<Arc<PermissionRequest>>,
    pub questions: Option<Arc<QuestionRequest>>,
    /// The agents this one started, in that order, and the sessions it gave
    /// work to.
    pub subagents: Arc<Vec<Arc<Subagent>>>,
    /// The one looked at.
    pub subagent: Option<String>,
    /// What the sessions given work do, until each is done.
    pub dispatches: Arc<IndexMap<String, Dispatch>>,
    pub compaction: Option<Arc<Compaction>>,
    /// How full the agent said the chat's context is, for an agent that does.
    pub context: Option<Context>,
    /// What the agent goes through at the moment, where it says so.
    pub live: Option<Live>,
    pub container: Option<Arc<Container>>,
    /// The models the agent lists as it runs, for one that does.
    pub models: Option<Arc<AgentModels>>,
    /// The slash commands it lists.
    pub commands: Arc<Vec<SlashCommand>>,
    /// A message that was refused, for the composer to have back.
    pub draft: Option<Arc<Draft>>,
    /// What the session's runtime says it does. `None` until it is followed.
    pub runtime: Option<RuntimeState>,
    /// Whether what the session does reaches the app.
    pub linked: bool,
}

/// What of the stored messages is in a [`Transcript`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    /// Whether the newest have been asked for and came, or couldn't. Until
    /// then a chat without messages is not empty but unknown.
    pub loaded: bool,
    /// Whether there may be older ones.
    pub older: bool,
    pub loading_older: bool,
    /// Why the newest aren't here.
    pub trouble: Option<Arc<str>>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            loaded: false,
            older: true,
            loading_older: false,
            trouble: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Turn {
    pub running: bool,
    /// Whether its agent is up.
    pub agent_ready: bool,
    pub since: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolCall {
    pub name: String,
    pub input: Value,
}

/// A tool call, with how it went.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub id: String,
    pub tool_id: String,
    pub name: String,
    pub input: Value,
    #[serde(rename = "startedAt")]
    pub started_at: i64,
    #[serde(rename = "endedAt")]
    pub ended_at: Option<i64>,
    pub status: StepStatus,
    pub output: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Completed,
    Errored,
}

/// The question of whether a tool may run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PermissionRequest {
    pub id: String,
    pub tool_name: String,
    pub tool_description: Option<String>,
    /// What it would do, in one line.
    pub command: String,
    /// The attached server it would run on.
    pub server: Option<AttachedServer>,
    pub input: Value,
    /// Whether "Always allow" is offered.
    pub can_always_allow: bool,
    #[serde(rename = "requestedAt")]
    pub requested_at: i64,
}

/// An agent's questions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuestionRequest {
    pub id: String,
    pub questions: Vec<Question>,
}

/// An agent that works for the chat's own.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subagent {
    /// Of a session given work, that session's ID.
    pub id: String,
    /// The tool call that started it.
    pub tool_use_id: Option<String>,
    pub description: String,
    /// What kind of agent it is, or the session's name.
    pub task_type: Option<String>,
    /// What kind of task: `local_bash` for a command left running. `None` for
    /// a session given work.
    pub kind: Option<String>,
    pub status: SubagentStatus,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    #[serde(flatten)]
    pub usage: SubagentUsage,
    pub last_tool_name: Option<String>,
    /// What it answered.
    pub summary: Option<String>,
    /// What it did.
    pub content: Vec<Arc<Block>>,
    /// What it writes right now.
    pub streaming_text: String,
    pub streaming_thinking: String,
    #[serde(rename = "activeToolCalls")]
    pub calls: IndexMap<String, ToolCall>,
}

impl Subagent {
    /// What it did, as a chat of its own.
    pub fn transcript(&self) -> Transcript {
        let mut shown = Transcript {
            history: History {
                loaded: true,
                ..History::default()
            },
            ..Transcript::default()
        };
        if self.status == SubagentStatus::Running {
            let mut answer = self.content.clone();
            if !self.streaming_text.is_empty() {
                let text = self.streaming_text.clone();
                answer.push(Arc::new(Block::Text { text }));
            }
            shown.answer = Arc::new(answer);
            shown.thinking = Arc::new(self.streaming_thinking.clone());
            shown.calls = Arc::new(self.calls.clone());
            shown.turn = Turn {
                running: true,
                agent_ready: true,
                since: Some(self.started_at),
            };
        } else if !self.content.is_empty() {
            let content = self.content.iter().map(|block| (**block).clone());
            shown.messages = Arc::new(vec![Arc::new(Message {
                id: format!("agent-{}", self.id),
                role: Role::Assistant,
                content: content.collect(),
                model: None,
                cost_usd: None,
                usage: None,
                duration_ms: None,
                timestamp: clock::text(self.ended_at.unwrap_or(self.started_at)),
            })]);
        }
        shown
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    Running,
    Completed,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentUsage {
    pub total_tokens: u64,
    pub tool_uses: u64,
    pub duration_ms: u64,
}

/// What a session given work does right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dispatch {
    pub text: String,
    pub thinking: String,
    pub last_tool: Option<String>,
    pub started_at: i64,
    pub updated_at: i64,
    pub errored: bool,
    pub phase: Option<DispatchPhase>,
    /// Whether the session had to be started for it.
    pub auto_woken: bool,
}

/// The conversation being made shorter.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Compaction {
    pub state: CompactionState,
    pub provider: String,
    /// `/compact` or `/compress`.
    pub command: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    /// How much is done, of 100.
    pub pct: f64,
    pub phase: String,
    pub pre_chars: Option<u64>,
    pub post_chars: Option<u64>,
    pub pre_message_count: Option<u64>,
    pub compact_at: Option<String>,
    pub model: Option<String>,
    pub trigger: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionState {
    Running,
    Done,
}

/// The container a session runs in, while it is made ready.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Container {
    pub step: String,
    pub detail: String,
    /// How much of the step is done, from 0 to 1, when it is known.
    pub pct: Option<f64>,
    pub started_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentModels {
    pub models: Vec<AgentModel>,
    pub current: String,
}

/// A message that wasn't sent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Draft {
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
}

/// One thing that changed in a chat.
#[derive(Debug, Clone)]
pub enum TranscriptChange {
    Messages(ListChange<Arc<Message>>),
    History(History),
    Turn(Turn),
    /// Text to add to the answer's last block, which is text.
    AnswerText(String),
    Answer(ListChange<Arc<Block>>),
    /// Text to add to the thinking.
    ThinkingText(String),
    Thinking(Arc<String>),
    Calls(Arc<IndexMap<String, ToolCall>>),
    Steps(ListChange<Arc<Step>>),
    Permission(Option<Arc<PermissionRequest>>),
    Questions(Option<Arc<QuestionRequest>>),
    Subagents(ListChange<Arc<Subagent>>),
    Subagent(Option<String>),
    Dispatches(Arc<IndexMap<String, Dispatch>>),
    Compaction(Option<Arc<Compaction>>),
    Context(Option<Context>),
    Live(Option<Live>),
    Container(Option<Arc<Container>>),
    Models(Option<Arc<AgentModels>>),
    Commands(Arc<Vec<SlashCommand>>),
    Draft(Option<Arc<Draft>>),
    Runtime(Option<RuntimeState>),
    Linked(bool),
}

impl Snapshot for Transcript {
    type Change = TranscriptChange;

    fn changes_to(&self, next: &Self) -> Vec<TranscriptChange> {
        use TranscriptChange as Change;

        let mut changes = Vec::new();
        if !Arc::ptr_eq(&self.messages, &next.messages) {
            let messages = list::changes(&self.messages, &next.messages, |m| m.id.clone());
            changes.extend(messages.into_iter().map(Change::Messages));
        }
        if !Arc::ptr_eq(&self.answer, &next.answer) {
            answer_changes(&self.answer, &next.answer, &mut changes);
        }
        if !Arc::ptr_eq(&self.thinking, &next.thinking) && self.thinking != next.thinking {
            changes.push(match next.thinking.strip_prefix(self.thinking.as_str()) {
                Some(more) if !self.thinking.is_empty() => Change::ThinkingText(more.to_owned()),
                _ => Change::Thinking(next.thinking.clone()),
            });
        }
        if !Arc::ptr_eq(&self.steps, &next.steps) {
            let steps = list::changes(&self.steps, &next.steps, |step| step.id.clone());
            changes.extend(steps.into_iter().map(Change::Steps));
        }
        if !Arc::ptr_eq(&self.subagents, &next.subagents) {
            let subagents = list::changes(&self.subagents, &next.subagents, |s| s.id.clone());
            changes.extend(subagents.into_iter().map(Change::Subagents));
        }

        /// The changes of what is replaced whole.
        macro_rules! replaced {
            ($($field:ident: $change:ident),+ $(,)?) => {$(
                if self.$field != next.$field {
                    changes.push(Change::$change(next.$field.clone()));
                }
            )+};
        }
        replaced! {
            history: History,
            turn: Turn,
            calls: Calls,
            permission: Permission,
            questions: Questions,
            subagent: Subagent,
            dispatches: Dispatches,
            compaction: Compaction,
            context: Context,
            live: Live,
            container: Container,
            models: Models,
            commands: Commands,
            draft: Draft,
            runtime: Runtime,
            linked: Linked,
        }
        changes
    }

    fn apply(&mut self, change: TranscriptChange) {
        use TranscriptChange as Change;

        match change {
            Change::Messages(change) => change.apply(Arc::make_mut(&mut self.messages)),
            Change::History(history) => self.history = history,
            Change::Turn(turn) => self.turn = turn,
            Change::AnswerText(more) => {
                let last = Arc::make_mut(&mut self.answer).last_mut();
                if let Some(Block::Text { text }) = last.map(Arc::make_mut) {
                    text.push_str(&more);
                }
            }
            Change::Answer(change) => change.apply(Arc::make_mut(&mut self.answer)),
            Change::ThinkingText(more) => Arc::make_mut(&mut self.thinking).push_str(&more),
            Change::Thinking(thinking) => self.thinking = thinking,
            Change::Calls(calls) => self.calls = calls,
            Change::Steps(change) => change.apply(Arc::make_mut(&mut self.steps)),
            Change::Permission(permission) => self.permission = permission,
            Change::Questions(questions) => self.questions = questions,
            Change::Subagents(change) => change.apply(Arc::make_mut(&mut self.subagents)),
            Change::Subagent(subagent) => self.subagent = subagent,
            Change::Dispatches(dispatches) => self.dispatches = dispatches,
            Change::Compaction(compaction) => self.compaction = compaction,
            Change::Context(context) => self.context = context,
            Change::Live(live) => self.live = live,
            Change::Container(container) => self.container = container,
            Change::Models(models) => self.models = models,
            Change::Commands(commands) => self.commands = commands,
            Change::Draft(draft) => self.draft = draft,
            Change::Runtime(runtime) => self.runtime = runtime,
            Change::Linked(linked) => self.linked = linked,
        }
    }
}

/// What turns the answer `old` into `new`. An answer grows at its end, and a
/// block of it changes in place: there is nothing to tell one from another by
/// but its place.
fn answer_changes(old: &[Arc<Block>], new: &[Arc<Block>], changes: &mut Vec<TranscriptChange>) {
    let last = old.len().checked_sub(1);
    for (at, (a, b)) in old.iter().zip(new).enumerate() {
        if Arc::ptr_eq(a, b) || a == b {
            continue;
        }
        let more = match (&**a, &**b) {
            (Block::Text { text: had }, Block::Text { text }) if Some(at) == last => {
                text.strip_prefix(had.as_str())
            }
            _ => None,
        };
        changes.push(match more {
            Some(more) => TranscriptChange::AnswerText(more.to_owned()),
            None => TranscriptChange::Answer(ListChange::Updated {
                at,
                item: b.clone(),
            }),
        });
    }
    if old.len() != new.len() {
        let at = old.len().min(new.len());
        changes.push(TranscriptChange::Answer(ListChange::Spliced {
            at,
            removed: old.len() - at,
            items: new[at..].to_vec(),
        }));
    }
}

impl Transcript {
    /// The answer's text so far, without what is between.
    pub fn answer_text(&self) -> String {
        self.answer
            .iter()
            .filter_map(|block| block.text())
            .collect()
    }
}
