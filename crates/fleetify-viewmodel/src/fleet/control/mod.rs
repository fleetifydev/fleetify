//! The control centre: the island opened (`fleet/fleet-island-panel.tsx`).
//!
//! It is one list at a time with the picked row's details beside it, and what
//! can be done to that under them. [`Fleet`] says what a section lists, what a
//! search finds and what a row's details are, as plain parts for a screen to
//! draw.

mod about;
pub mod desk;
mod detail;
pub mod find;
mod perf;

use std::collections::BTreeMap;

use fleetify_client::protocol::{KeyCheck, McpServer, McpStatus, Metrics, Session, WindowStatus};
use serde_json::Value;

pub use self::about::{About, Now, Progress};
pub use self::detail::{context_bar, Controls};
use self::find::{Command, Findable, Order, SessionOrder};
pub use self::perf::Since;
use super::face::agent_name;
use super::feed::Trail;
use super::layout::{NodeState, TreeSession};
use super::map::CameraMode;
use super::text::model_name;
use super::turn::FleetMode;
use crate::agents::models::effort_label;
use crate::agents::Agent as Catalogued;
use crate::chat::orders::Context;
use crate::chat::{Live, Transcript};
use crate::usage::{percent, plan_name, provider_name, window_name, Account, Usage};
use crate::{clock, js};

/// How long nobody used a session that counts as idle, ms.
const IDLE: i64 = 24 * 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "FleetDeskSection")
)]
pub enum Section {
    Overview,
    Agents,
    Projects,
    Performance,
    Providers,
    Settings,
    System,
}

impl Section {
    pub const ALL: [Self; 7] = [
        Self::Overview,
        Self::Agents,
        Self::Projects,
        Self::Performance,
        Self::Providers,
        Self::Settings,
        Self::System,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Agents => "Agents",
            Self::Projects => "Projects",
            Self::Performance => "Performance",
            Self::Providers => "Providers",
            Self::Settings => "Settings",
            Self::System => "System",
        }
    }

    /// The one that is `steps` further, round and round.
    pub fn step(self, steps: isize) -> Self {
        let count = Self::ALL.len() as isize;
        let at = Self::ALL.iter().position(|section| *section == self);
        let at = at.unwrap_or(0) as isize + steps;
        Self::ALL[at.rem_euclid(count) as usize]
    }

    /// What it says while it lists nothing.
    pub fn nothing(self) -> &'static str {
        match self {
            Self::System => "Nothing to show yet",
            Self::Performance => "Reading the figures…",
            _ => "Nothing here",
        }
    }
}

// ── What it is made from ──

/// The fleet at a moment, and what it runs on.
pub struct Fleet<'a> {
    /// In Unix milliseconds.
    pub now: i64,
    /// Writes a time as the user's clock has it: "Thu 14:30".
    pub clock: &'a dyn Fn(i64) -> String,
    pub agents: Vec<Agent<'a>>,
    pub usage: &'a Usage,
    /// How the agents perform, and when that was read. `None` until it is.
    pub metrics: Option<(&'a Metrics, i64)>,
    pub since: Since,
    pub servers: &'a [McpServer],
    /// How each provider answers with its key. `None` until they are asked.
    pub keys: Option<&'a BTreeMap<String, KeyCheck>>,
    pub camera: CameraMode,
    /// How much Fleet does with a message on its own.
    pub mode: FleetMode,
    /// What a new session starts with: its effort, and its provider and model.
    pub effort: Option<&'a str>,
    pub model: Option<(&'a str, &'a str)>,
    pub rules: Rules<'a>,
    /// The pull request of the picked project's branch.
    pub pull: Option<&'a Pull>,
    /// The agents that there are, and whether they may run without asking.
    pub catalogue: &'a [Catalogued],
    pub bypass_allowed: bool,
}

/// A session on the map.
#[derive(Clone, Copy)]
pub struct Agent<'a> {
    pub session: &'a Session,
    pub state: NodeState,
    /// Empty for a session without one.
    pub project: &'a str,
    pub about: &'a About,
    /// When its last message came.
    pub at: Option<i64>,
    pub live: Option<&'a Live>,
    pub context: Option<Context>,
}

/// `FLEET.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rules<'a> {
    Reading,
    /// It isn't taken for an empty file, which could be written over.
    Unreadable,
    Read {
        text: &'a str,
        /// The user wrote something else, which isn't saved.
        is_changed: bool,
    },
}

/// A pull request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pull {
    pub number: u64,
    pub is_draft: bool,
    /// `OPEN`, `MERGED` or `CLOSED`.
    pub state: String,
    pub head: String,
    pub base: String,
    pub checks: Checks,
    pub has_conflicts: bool,
    pub comments: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checks {
    pub total: u64,
    pub passing: u64,
    pub failing: u64,
    pub pending: u64,
}

impl Pull {
    /// The pull request in what GitHub was found to say of a branch.
    pub fn of(status: &Value) -> Option<Self> {
        if status["ok"] != true {
            return None;
        }
        let pull = &status["pr"];
        let text = |of: &str| pull[of].as_str().unwrap_or_default().to_owned();
        let count = |of: &Value| of.as_u64().unwrap_or_default();
        let checks = &pull["checks"];
        Some(Self {
            number: pull["number"].as_u64()?,
            is_draft: pull["isDraft"] == true,
            state: text("state"),
            head: text("headRefName"),
            base: text("baseRefName"),
            checks: Checks {
                total: count(&checks["total"]),
                passing: count(&checks["passing"]),
                failing: count(&checks["failing"]),
                pending: count(&checks["pending"]),
            },
            has_conflicts: pull["mergeable"] == "CONFLICTING",
            comments: count(&pull["commentsCount"]),
        })
    }
}

// ── What it shows ──

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub title: String,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// What it is of. No other row of the list has the same.
    pub about: Subject,
    pub sign: Sign,
    pub title: String,
    pub sub: String,
    pub meta: String,
    pub tone: Tone,
    pub is_danger: bool,
    pub acts: Vec<Act>,
    /// What Enter does, rather than the first of `acts`.
    pub primary: Option<Deed>,
    /// What a double click does.
    pub dive: Option<Deed>,
}

impl Row {
    fn new(about: Subject, sign: Sign, title: impl Into<String>) -> Self {
        Self {
            about,
            sign,
            title: title.into(),
            sub: String::new(),
            meta: String::new(),
            tone: Tone::Plain,
            is_danger: false,
            acts: Vec::new(),
            primary: None,
            dive: None,
        }
    }

    fn answers(&self, query: &str) -> bool {
        let has = |text: &str| text.to_lowercase().contains(query);
        has(&self.title) || has(&self.sub)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Glance,
    /// Something to do with every agent.
    Fleet(Errand),
    Agent(String),
    Project(String),
    /// The turn that a session runs.
    Turn(String),
    /// How the fleet, an agent or a model performs.
    Whole,
    Tool(String),
    Model(String),
    /// A provider and its account.
    Account(String, String),
    Setting(Setting),
    Server(String),
    Key(String),
    Command(Order),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Errand {
    New,
    Message,
    Stop,
    Archive,
    Fit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Setting {
    Mode,
    Camera,
    Rules,
    Effort,
    Model,
}

/// The icon of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sign {
    State(NodeState),
    /// The logo of an agent.
    Tool(String),
    /// Fleetify's mark.
    Fleet,
    Errand(Errand),
    Setting(Setting),
    /// Any setting, at the head of its details.
    Settings,
    Project,
    Model,
    Server,
    Key,
    Command,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "FleetDeskTone")
)]
pub enum Tone {
    #[default]
    Plain,
    /// It goes on.
    Active,
    Warning,
    Bad,
}

impl Tone {
    fn warning_if(is_warning: bool) -> Self {
        if is_warning {
            Self::Warning
        } else {
            Self::Plain
        }
    }

    fn of_state(state: NodeState) -> Self {
        match state {
            NodeState::Needs => Self::Warning,
            NodeState::Failed => Self::Bad,
            NodeState::Working => Self::Active,
            NodeState::Done => Self::Plain,
        }
    }

    fn of_window(status: &WindowStatus) -> Self {
        match status {
            WindowStatus::Limited => Self::Bad,
            WindowStatus::Warning => Self::Warning,
            WindowStatus::Ok => Self::Plain,
        }
    }
}

/// A button under the details.
#[derive(Debug, Clone, PartialEq)]
pub struct Act {
    pub label: String,
    /// The key that does the same. `⌘` is the system's own command key.
    pub key: Option<&'static str>,
    pub look: ActLook,
    /// It wants a second press.
    pub asks: bool,
    pub does: Deed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "FleetDeskActLook")
)]
pub enum ActLook {
    #[default]
    Plain,
    Primary,
    Danger,
}

impl Act {
    fn new(label: impl Into<String>, does: Deed) -> Self {
        Self {
            label: label.into(),
            key: None,
            look: ActLook::Plain,
            asks: false,
            does,
        }
    }

    fn key(self, key: &'static str) -> Self {
        Self {
            key: Some(key),
            ..self
        }
    }

    fn primary_if(self, is_primary: bool) -> Self {
        let look = if is_primary {
            ActLook::Primary
        } else {
            self.look
        };
        Self { look, ..self }
    }

    fn danger(self) -> Self {
        Self {
            look: ActLook::Danger,
            asks: true,
            ..self
        }
    }
}

/// What a button does.
#[derive(Debug, Clone, PartialEq)]
pub enum Deed {
    /// Shows a session on the map, or opens its chat.
    Go(String),
    Dive(String),
    /// Opens the composer to write to a session.
    Write(String),
    Allow {
        id: String,
        always: bool,
    },
    Deny(String),
    Answer {
        id: String,
        label: String,
    },
    Session {
        id: String,
        order: SessionOrder,
    },
    Stop(Vec<String>),
    Archive(Vec<String>),
    ShowProject(String),
    /// Opens the composer for a new session, in a folder.
    New(Option<String>),
    MessageAll,
    Fit,
    ShowFeed,
    Since(Since),
    CheckSignIn,
    OpenAccounts,
    OpenProviders,
    Mode(FleetMode),
    Follow(bool),
    SaveRules,
    Effort(&'static str),
    CheckServer(String),
    CheckKeys,
    Run(Order),
}

impl Deed {
    /// Whether two buttons of a row are the same one. What it is about can
    /// change meanwhile, such as which agents are at work.
    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Stop(_), Self::Stop(_)) | (Self::Archive(_), Self::Archive(_)) => true,
            (Self::Session { order, .. }, Self::Session { order: other, .. }) => {
                let pins = |order: &SessionOrder| matches!(order, SessionOrder::Pin(_));
                order == other || (pins(order) && pins(other))
            }
            _ => self == other,
        }
    }

    /// Whether the control centre closes first.
    pub fn closes(&self) -> bool {
        match self {
            Self::Go(_)
            | Self::Dive(_)
            | Self::Write(_)
            | Self::ShowProject(_)
            | Self::New(_)
            | Self::MessageAll
            | Self::Fit
            | Self::ShowFeed
            | Self::OpenAccounts
            | Self::OpenProviders
            | Self::Run(_) => true,
            Self::Allow { .. }
            | Self::Deny(_)
            | Self::Answer { .. }
            | Self::Session { .. }
            | Self::Stop(_)
            | Self::Archive(_)
            | Self::Since(_)
            | Self::CheckSignIn
            | Self::Mode(_)
            | Self::Follow(_)
            | Self::SaveRules
            | Self::Effort(_)
            | Self::CheckServer(_)
            | Self::CheckKeys => false,
        }
    }
}

/// A part of a row's details.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Head {
        sign: Sign,
        title: String,
        chip: Option<Chip>,
        /// The key that does it on the map.
        key: Option<String>,
    },
    Facts(Vec<Fact>),
    Text {
        text: String,
        look: Text,
    },
    Code {
        text: String,
        is_bad: bool,
    },
    Stats(Vec<Stat>),
    /// How many agents are in each state.
    States([(NodeState, usize); 4]),
    Bar(Bar),
    /// How much of a plan is done, from 0 to 1.
    Progress(f64),
    Split(Vec<Share>),
    /// Where a turn has got, with marks at its usual time and at the one that
    /// nine turns in ten stay under. From 0 to 1.
    Pace {
        at: f64,
        usual: Option<f64>,
        long: Option<f64>,
        is_slow: bool,
    },
    /// What was used of a model.
    Model {
        name: String,
        figures: Vec<String>,
    },
    Servers(Vec<Server>),
    Agents(Vec<Mini>),
    Choices(Vec<Choice>),
    /// Where `FLEET.md` is edited.
    Rules,
    /// How a session's agent works, to change it.
    Controls(Box<Controls>),
    Part(Part),
}

impl Block {
    fn text(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            look: Text::Plain,
        }
    }

    fn dim(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            look: Text::Dim,
        }
    }

    /// `None` without any.
    fn facts(facts: impl IntoIterator<Item = Fact>) -> Option<Self> {
        let facts: Vec<_> = facts.into_iter().collect();
        (!facts.is_empty()).then_some(Self::Facts(facts))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "FleetDeskWords")
)]
pub enum Text {
    /// At most four lines of it.
    Plain,
    /// At most two, in the background.
    Dim,
    Warning,
    Bad,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub text: String,
    pub is_bad: bool,
}

impl Fact {
    fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_bad: false,
        }
    }

    fn bad(text: impl Into<String>) -> Self {
        Self {
            is_bad: true,
            ..Self::new(text)
        }
    }
}

/// Blocks under a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub kind: PartKind,
    pub label: Option<Label>,
    pub blocks: Vec<Block>,
}

impl Part {
    fn new(kind: PartKind, label: Label, blocks: Vec<Block>) -> Self {
        Self {
            kind,
            label: Some(label),
            blocks,
        }
    }
}

/// How its blocks stand to each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "FleetDeskPartKind")
)]
pub enum PartKind {
    /// One under the other.
    Plain,
    /// With room between them.
    Spaced,
    /// The same, and close under the name.
    Tight,
    /// Where the time went.
    Split,
    /// An account's windows.
    Windows,
    /// A plan's limits.
    Limits,
    /// Details on their own.
    Sheet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub text: String,
    pub tone: Tone,
    pub notes: Vec<Fact>,
}

impl Label {
    fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone: Tone::Plain,
            notes: Vec::new(),
        }
    }

    fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(Fact::new(note));
        self
    }

    fn bad_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(Fact::bad(note));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    pub label: String,
    pub value: String,
    pub note: String,
    pub tone: Tone,
    /// What it says under the pointer.
    pub title: Option<String>,
}

impl Stat {
    fn new(label: impl Into<String>, value: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            note: note.into(),
            tone: Tone::Plain,
            title: None,
        }
    }
}

/// How much of something is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    pub name: String,
    /// It is the name of the part too.
    pub is_named: bool,
    /// In percent.
    pub share: u32,
    pub value: String,
    pub note: String,
    pub tone: Tone,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub by: Took,
    pub name: &'static str,
    /// From 0 to 1.
    pub share: f64,
    pub time: String,
}

/// What took time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "FleetDeskTook")
)]
pub enum Took {
    Model,
    Tools,
    Waiting,
}

/// An MCP server that a session runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub status: String,
    /// `None` while it isn't known.
    pub is_up: Option<bool>,
}

/// An agent in the details of something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mini {
    pub id: String,
    pub state: NodeState,
    pub title: String,
    pub sub: String,
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub label: &'static str,
    /// What it means, in a few words.
    pub hint: Option<&'static str>,
    pub is_on: bool,
}

// ── Words ──

pub(super) fn state_name(state: NodeState) -> &'static str {
    match state {
        NodeState::Needs => "Needs you",
        NodeState::Failed => "Failed",
        NodeState::Working => "Working",
        NodeState::Done => "Done",
    }
}

/// The states, the most urgent first.
const STATES: [NodeState; 4] = [
    NodeState::Needs,
    NodeState::Failed,
    NodeState::Working,
    NodeState::Done,
];

fn urgency(state: NodeState) -> usize {
    let at = STATES.iter().position(|of| *of == state);
    at.unwrap_or(STATES.len())
}

/// "1 agent", "2 agents".
fn counted(count: usize, what: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {what}{s}")
}

/// A count of tokens: "980", "12k", "1.2M", "12M".
fn tokens(count: u64) -> String {
    match count {
        10_000_000.. => format!("{:.0}M", count as f64 / 1_000_000.0),
        _ => super::face::short(count),
    }
}

/// The parts that aren't empty, as one line.
fn joined<const N: usize>(parts: [String; N]) -> String {
    let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(" · ")
}

fn when(is_so: bool, text: impl FnOnce() -> String) -> String {
    if is_so {
        text()
    } else {
        String::new()
    }
}

/// The levels that a new session can start with.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "extra_high", "max"];

// ── The rows ──

/// The sessions in a folder.
struct Project<'a> {
    name: &'a str,
    path: &'a str,
    agents: Vec<Agent<'a>>,
}

impl Project<'_> {
    fn count(&self, state: NodeState) -> usize {
        self.agents.iter().filter(|a| a.state == state).count()
    }

    /// The state of the most urgent of its sessions.
    fn state(&self) -> NodeState {
        let urgent = self.agents.iter().map(|agent| agent.state);
        urgent
            .min_by_key(|s| urgency(*s))
            .unwrap_or(NodeState::Done)
    }
}

impl<'a> Agent<'a> {
    /// A session as the map has it, with its `chat` as far as that is read.
    pub fn new(
        session: &'a Session,
        of: &'a TreeSession,
        about: &'a About,
        chat: Option<(&'a Transcript, &Trail)>,
    ) -> Self {
        let last = chat.and_then(|(_, trail)| trail.last_at);
        Self {
            session,
            state: of.state,
            project: match session.project_path.as_str() {
                "" => "",
                _ => &of.project,
            },
            about,
            at: last.or(Some(of.created_at)),
            live: chat.and_then(|(shown, _)| shown.live.as_ref()),
            context: chat.and_then(|(shown, _)| shown.context),
        }
    }

    fn title(&self) -> &'a str {
        match self.session.title.as_str() {
            "" => "Session",
            title => title,
        }
    }

    /// The project's name, for one without a folder too.
    fn home(&self) -> &'a str {
        match self.project {
            "" => "No project",
            project => project,
        }
    }

    fn model(&self) -> String {
        model_name(self.session.model_name.as_deref().unwrap_or_default())
    }
}

impl<'a> Fleet<'a> {
    fn ago(&self, at: Option<i64>) -> String {
        at.map_or_else(String::new, |at| super::feed::ago(self.now, at))
    }

    fn count(&self, state: NodeState) -> usize {
        self.agents.iter().filter(|a| a.state == state).count()
    }

    fn sessions(&self) -> Vec<&'a Session> {
        self.agents.iter().map(|agent| agent.session).collect()
    }

    /// How many need the user, for the section's badge.
    pub fn urgent(&self) -> usize {
        self.count(NodeState::Needs) + self.count(NodeState::Failed)
    }

    /// How many servers and providers are in trouble.
    pub fn troubles(&self) -> usize {
        self.bad_servers() + self.bad_keys()
    }

    fn bad_servers(&self) -> usize {
        let is_bad = |server: &&McpServer| {
            matches!(
                server.status.status,
                McpStatus::Failed | McpStatus::AuthNeeded
            )
        };
        self.servers.iter().filter(is_bad).count()
    }

    fn bad_keys(&self) -> usize {
        let checks = self.keys.iter().flat_map(|keys| keys.values());
        let is_bad = |check: &&KeyCheck| matches!(check, KeyCheck::Failed { .. });
        checks.filter(is_bad).count()
    }

    /// The projects, those that need the user first, then the largest.
    fn projects(&self) -> Vec<Project<'a>> {
        let mut projects: Vec<Project> = Vec::new();
        for agent in &self.agents {
            let name = agent.home();
            let at = projects.iter().position(|project| project.name == name);
            let at = at.unwrap_or_else(|| {
                projects.push(Project {
                    name,
                    path: &agent.session.project_path,
                    agents: Vec::new(),
                });
                projects.len() - 1
            });
            projects[at].agents.push(*agent);
        }
        projects.sort_by_key(|project| {
            let count = std::cmp::Reverse(project.agents.len());
            (urgency(project.state()), count)
        });
        projects
    }

    /// How many projects there are, for the section's badge.
    pub fn project_count(&self) -> usize {
        self.projects().len()
    }

    /// What a section lists.
    pub fn groups(&self, section: Section) -> Vec<Group> {
        match section {
            Section::Overview => self.overview(),
            Section::Agents => self.by_state(),
            Section::Projects => {
                let projects = self.projects();
                let rows = projects.iter().map(|project| self.project_row(project));
                vec![group("Projects", rows.collect())]
            }
            Section::Performance => self.performance(),
            Section::Providers => {
                let accounts = self.usage.accounts_of(&self.sessions(), self.now);
                let rows = accounts.iter().map(|account| self.account_row(account));
                vec![group("Accounts", rows.collect())]
            }
            Section::Settings => self.settings(),
            Section::System => self.system(),
        }
    }

    /// What answers `query` of all there is.
    pub fn search(&self, query: &str, commands: Vec<Command>) -> Vec<Group> {
        let agents = self.found(query).into_iter().take(6);
        let agents = agents.filter_map(|id| Some(self.agent_row(self.agent(id)?)));
        let lowered = js::trim(query).to_lowercase();
        let of = |section, most| {
            let rows = self.groups(section).into_iter().flat_map(|g| g.rows);
            rows.filter(|row| row.answers(&lowered))
                .take(most)
                .collect()
        };
        let commands = find::matching(query, commands).into_iter().take(8);
        let groups = [
            group("Agents", agents.collect()),
            group("Projects", of(Section::Projects, 4)),
            group("Settings", of(Section::Settings, usize::MAX)),
            group("System", of(Section::System, 4)),
            group("Commands", commands.map(command_row).collect()),
        ];
        let found = groups.into_iter().filter(|group| !group.rows.is_empty());
        found.collect()
    }

    /// The sessions that answer a query, the best first.
    pub fn found(&self, query: &str) -> Vec<&'a str> {
        let models: Vec<_> = self.agents.iter().map(Agent::model).collect();
        let agents = self.agents.iter().zip(&models);
        let agents = agents.map(|(agent, model)| Findable {
            id: &agent.session.id,
            title: agent.title(),
            project: agent.home(),
            branch: agent.session.worktree_branch.as_deref().unwrap_or_default(),
            model,
            state: agent.state,
        });
        let found = find::sessions(query, agents.collect()).into_iter();
        let found = found.map(|found| found.id.to_owned()).collect::<Vec<_>>();
        let of = |id: &String| self.agent(id).map(|agent| agent.session.id.as_str());
        found.iter().filter_map(of).collect()
    }

    fn agent(&self, id: &str) -> Option<&Agent<'a>> {
        self.agents.iter().find(|agent| agent.session.id == id)
    }

    fn agent_row(&self, agent: &Agent) -> Row {
        let id = agent.session.id.clone();
        let line = agent.about.line(agent.state);
        Row {
            sub: match line.as_str() {
                "" => agent.home().to_owned(),
                _ => line,
            },
            meta: self.ago(agent.at),
            tone: Tone::of_state(agent.state),
            acts: self.agent_acts(agent),
            primary: Some(Deed::Go(id.clone())),
            dive: Some(Deed::Dive(id.clone())),
            ..Row::new(Subject::Agent(id), Sign::State(agent.state), agent.title())
        }
    }

    fn agent_acts(&self, agent: &Agent) -> Vec<Act> {
        let id = || agent.session.id.clone();
        let mut acts = Vec::new();
        let now = agent.about.now(agent.state);
        if matches!(now, Now::Wants(_)) {
            let allow = |always| Deed::Allow { id: id(), always };
            acts.extend([
                Act::new("Allow", allow(false)).primary_if(true),
                Act::new("Always allow", allow(true)),
                Act::new("Deny", Deed::Deny(id())),
            ]);
        }
        let asks = matches!(now, Now::Asks(_));
        if asks {
            for label in &agent.about.options {
                let is_first = acts.is_empty();
                let answer = Deed::Answer {
                    id: id(),
                    label: label.clone(),
                };
                acts.push(Act::new(label.clone(), answer).primary_if(is_first));
            }
        }
        let writes = if asks {
            "Answer in words"
        } else {
            "Write to it"
        };
        acts.extend(self.shows(agent));
        acts.push(Act::new(writes, Deed::Write(id())));
        let is_working = agent.state == NodeState::Working;
        let orders = SessionOrder::of(is_working, agent.session.pinned);
        acts.extend(orders.map(|order| {
            let act = Act::new(order.name(), Deed::Session { id: id(), order });
            match order {
                SessionOrder::Stop | SessionOrder::Restart => act.danger(),
                SessionOrder::Fork | SessionOrder::Pin(_) => act,
            }
        }));
        acts
    }

    fn shows(&self, agent: &Agent) -> [Act; 2] {
        let id = &agent.session.id;
        [
            Act::new("Show on the map", Deed::Go(id.clone())).key("↵"),
            Act::new("Dive in", Deed::Dive(id.clone())).key("⌘↵"),
        ]
    }

    fn overview(&self) -> Vec<Group> {
        let working: Vec<_> = self
            .agents
            .iter()
            .filter(|agent| agent.state == NodeState::Working)
            .map(|agent| agent.session.id.clone())
            .collect();
        let is_idle = |session: &&Session| {
            let last = session.last_accessed.as_deref();
            let last = clock::parse(last.unwrap_or(&session.created_at));
            last.is_some_and(|last| self.now - last > IDLE)
        };
        let idle: Vec<_> = self.sessions();
        let idle: Vec<_> = idle.into_iter().filter(is_idle).collect();
        let row = |errand, title: &str, sub: String, act: Act| Row {
            sub,
            primary: (!act.asks).then(|| act.does.clone()),
            acts: vec![act],
            ..Row::new(Subject::Fleet(errand), Sign::Errand(errand), title)
        };
        let mut rows = vec![row(
            Errand::New,
            "Start a new session",
            "Opens the composer for a new agent".to_owned(),
            Act::new("Start", Deed::New(None)),
        )];
        if !working.is_empty() {
            let count = working.len();
            rows.push(row(
                Errand::Message,
                "Message every working agent",
                format!("{count} at work: the composer will write to all of them"),
                Act::new("Write to all", Deed::MessageAll),
            ));
            rows.push(row(
                Errand::Stop,
                "Stop every agent at work",
                format!("Stops {}", counted(count, "agent")),
                Act::new("Stop all", Deed::Stop(working)).danger(),
            ));
        }
        if !idle.is_empty() {
            let ids = idle.iter().map(|session| session.id.clone()).collect();
            rows.push(row(
                Errand::Archive,
                "Archive idle agents",
                format!("{} with nothing for a day or more", idle.len()),
                Act::new("Archive", Deed::Archive(ids)).danger(),
            ));
        }
        rows.push(row(
            Errand::Fit,
            "Fit everything on the map",
            "Every agent in view".to_owned(),
            Act::new("Fit", Deed::Fit),
        ));
        let paid = self.usage.paid(self.sessions());
        let (needs, at_work) = (self.count(NodeState::Needs), self.count(NodeState::Working));
        let glance = Row {
            sub: joined([
                format!("{} agents", self.agents.len()),
                when(needs > 0, || format!("{needs} need you")),
                when(at_work > 0, || format!("{at_work} at work")),
                when(paid > 0.0, || format!("${paid:.2} paid")),
            ]),
            acts: vec![
                Act::new("Fit everything", Deed::Fit),
                Act::new("Activity", Deed::ShowFeed),
            ],
            ..Row::new(Subject::Glance, Sign::Fleet, "Fleet at a glance")
        };
        let mut waiting: Vec<_> = self.agents.iter().collect();
        waiting.retain(|agent| matches!(agent.state, NodeState::Needs | NodeState::Failed));
        waiting.sort_by_key(|agent| urgency(agent.state));
        let waiting: Vec<_> = waiting.into_iter().map(|a| self.agent_row(a)).collect();
        let mut groups = vec![group("Now", vec![glance])];
        if !waiting.is_empty() {
            groups.push(group("Waiting on you", waiting));
        }
        groups.push(group("The fleet", rows));
        groups
    }

    fn by_state(&self) -> Vec<Group> {
        let groups = STATES.into_iter().map(|state| {
            let mut agents: Vec<_> = self.agents.iter().collect();
            agents.retain(|agent| agent.state == state);
            agents.sort_by_key(|agent| std::cmp::Reverse(agent.at.unwrap_or(0)));
            let rows = agents.into_iter().map(|agent| self.agent_row(agent));
            group(state_name(state), rows.collect())
        });
        groups.filter(|group| !group.rows.is_empty()).collect()
    }

    fn project_row(&self, project: &Project) -> Row {
        let needs = project.count(NodeState::Needs);
        let working = project.count(NodeState::Working);
        let failed = project.count(NodeState::Failed);
        let state = project.state();
        let paid = self.usage.paid(project.agents.iter().map(|a| a.session));
        let name = project.name.to_owned();
        let show = Deed::ShowProject(name.clone());
        let mut acts = vec![Act::new("Show on the map", show.clone()).key("↵")];
        let path = project.path;
        // A server's folder is none of this computer.
        if !(path.is_empty() || path.starts_with("ssh://") || path.starts_with("sshrun://")) {
            let new = Deed::New(Some(path.to_owned()));
            acts.push(Act::new("New session here", new));
        }
        if working > 0 {
            let its = project.agents.iter();
            let its = its.filter(|agent| agent.state == NodeState::Working);
            let its = its.map(|agent| agent.session.id.clone()).collect();
            let label = format!("Stop its {working} at work");
            acts.push(Act::new(label, Deed::Stop(its)).danger());
        }
        Row {
            sub: joined([
                counted(project.agents.len(), "agent"),
                when(needs > 0, || format!("{needs} need you")),
                when(working > 0, || format!("{working} at work")),
                when(failed > 0, || format!("{failed} failed")),
            ]),
            meta: when(paid > 0.0, || format!("${paid:.2}")),
            tone: Tone::of_state(state),
            acts,
            primary: Some(show),
            ..Row::new(Subject::Project(name.clone()), Sign::State(state), name)
        }
    }

    fn performance(&self) -> Vec<Group> {
        let Some((metrics, read_at)) = self.metrics else {
            return Vec::new();
        };
        let gone = (self.now - read_at).max(0) as f64;
        let mut running: Vec<_> = self
            .agents
            .iter()
            .filter(|agent| agent.state == NodeState::Working)
            .filter_map(|agent| {
                let its = metrics.sessions.get(&agent.session.id)?;
                Some((agent, perf::Running::of(its, gone)?))
            })
            .collect();
        // Those that take longer than usual, or say nothing, come first.
        running.sort_by(|(_, a), (_, b)| {
            let slow = b.is_slow().cmp(&a.is_slow());
            slow.then_with(|| b.ratio().total_cmp(&a.ratio()))
        });
        let running = running.into_iter().map(|(agent, turn)| {
            let id = agent.session.id.clone();
            Row {
                sub: turn.line(),
                tone: Tone::warning_if(turn.is_slow()),
                acts: self.shows(agent).into(),
                primary: Some(Deed::Go(id.clone())),
                dive: Some(Deed::Dive(id.clone())),
                ..Row::new(Subject::Turn(id), Sign::State(agent.state), agent.title())
            }
        });
        let running: Vec<_> = running.collect();
        let windows = Since::ALL.map(|since| {
            Act::new(since.name(), Deed::Since(since)).primary_if(since == self.since)
        });
        let row = |about, sign, title, sessions, summary: &_| Row {
            sub: perf_line(summary),
            meta: counted(sessions, "session"),
            acts: windows.to_vec(),
            ..Row::new(about, sign, title)
        };
        let whole = row(
            Subject::Whole,
            Sign::Fleet,
            "The whole fleet".to_owned(),
            metrics.agents.iter().map(|group| group.sessions).sum(),
            &metrics.fleet,
        );
        let agents = metrics.agents.iter().map(|its| {
            row(
                Subject::Tool(its.key.clone()),
                Sign::Tool(its.key.clone()),
                tool_name(&its.key),
                its.sessions,
                &its.summary,
            )
        });
        let models = metrics.models.iter().map(|its| {
            row(
                Subject::Model(its.key.clone()),
                Sign::Model,
                name_of_model(&its.key),
                its.sessions,
                &its.summary,
            )
        });
        let groups = [
            group("Running now", running),
            group(self.since.chip(), vec![whole]),
            group("By agent", agents.collect()),
            group("By model", models.collect()),
        ];
        let groups = groups.into_iter().filter(|group| !group.rows.is_empty());
        groups.collect()
    }

    fn account_row(&self, account: &Account) -> Row {
        use fleetify_client::protocol::Billing;
        let limited = account
            .windows
            .iter()
            .find(|window| window.status == WindowStatus::Limited);
        let warning = account.windows.iter();
        let mut warning = warning.filter(|window| window.status == WindowStatus::Warning);
        let worst = limited.or_else(|| warning.next());
        // One in trouble, else the most used.
        let used = account.windows.iter();
        let used = used.filter(|w| w.id != "overage" && w.used.is_some());
        let most = used.reduce(|most, window| match window.used > most.used {
            true => window,
            false => most,
        });
        let window = worst.or(most).map(|window| {
            let how = match (&window.status, window.used) {
                (WindowStatus::Limited, _) => "limit reached".to_owned(),
                (_, None) => "near its limit".to_owned(),
                (_, Some(used)) => format!("{}%", percent(used)),
            };
            format!("{} {how}", window_name(window))
        });
        let paid = self.paid_on(account);
        let is_out = is_signed_out(account);
        let billing = match (account.billing, &account.plan) {
            (Some(Billing::Subscription), Some(plan)) => format!("{} plan", plan_name(plan)),
            (Some(Billing::Subscription), None) => "Subscription".to_owned(),
            (Some(Billing::Api), _) => "API key".to_owned(),
            _ => String::new(),
        };
        let line = joined([
            billing,
            window.unwrap_or_default(),
            when(paid > 0.0, || format!("${paid:.2} paid")),
        ]);
        let count = account.sessions.len();
        let about = Subject::Account(account.provider.clone(), account.account.clone());
        Row {
            sub: match line.as_str() {
                _ if is_out => "Not signed in".to_owned(),
                "" => "Signed in".to_owned(),
                _ => line,
            },
            meta: when(count > 0, || counted(count, "agent")),
            tone: match worst {
                _ if is_out => Tone::Bad,
                Some(window) => Tone::of_window(&window.status),
                None => Tone::Plain,
            },
            acts: vec![
                Act::new("Check sign-in again", Deed::CheckSignIn).primary_if(is_out),
                Act::new("Open accounts settings", Deed::OpenAccounts),
            ],
            ..Row::new(about, account_sign(account), account_name(account))
        }
    }

    /// What the sessions on an account cost, where that is paid for.
    fn paid_on(&self, account: &Account) -> f64 {
        use fleetify_client::protocol::Billing;
        match account.billing {
            Some(Billing::Api) => account.sessions.iter().map(|s| s.budget_used).sum(),
            _ => 0.0,
        }
    }

    fn effort(&self) -> &'a str {
        self.effort.unwrap_or("high")
    }

    fn model(&self) -> String {
        match self.model {
            Some((provider, model)) if !model.is_empty() => format!("{provider} · {model}"),
            _ => "Last used, else Auto".to_owned(),
        }
    }

    fn settings(&self) -> Vec<Group> {
        let row = |setting, title: &str, sub: String, acts| Row {
            sub,
            acts,
            ..Row::new(Subject::Setting(setting), Sign::Setting(setting), title)
        };
        let is_still = self.camera == CameraMode::Still;
        let camera = if is_still {
            "Still: it stays where you put it"
        } else {
            "Follows what needs you"
        };
        let (rules, save) = match self.rules {
            Rules::Reading => ("Loading…".to_owned(), None),
            Rules::Unreadable => ("Couldn't read FLEET.md".to_owned(), None),
            Rules::Read { text, is_changed } => {
                let says = match js::trim(text) {
                    "" => "None yet".to_owned(),
                    text => format!("{} lines in FLEET.md", text.split('\n').count()),
                };
                (says, Some(is_changed))
            }
        };
        let save = save.map(|is_changed| {
            let label = if is_changed { "Save" } else { "Saved" };
            let save = Act::new(label, Deed::SaveRules).key("⌘S");
            save.primary_if(is_changed)
        });
        let efforts = EFFORTS.into_iter().map(|level| {
            let is_on = level == self.effort();
            Act::new(effort_label(level), Deed::Effort(level)).primary_if(is_on)
        });
        let modes = FleetMode::ALL
            .into_iter()
            .map(|mode| Act::new(mode.name(), Deed::Mode(mode)).primary_if(mode == self.mode));
        let open = Act::new("Open Providers settings", Deed::OpenProviders);
        vec![
            group(
                "Fleet",
                vec![
                    row(
                        Setting::Mode,
                        "Fleet mode",
                        format!("{} · {}", self.mode.name(), self.mode.about()),
                        modes.collect(),
                    ),
                    row(
                        Setting::Camera,
                        "Camera",
                        camera.to_owned(),
                        vec![
                            Act::new("Follow", Deed::Follow(true)).primary_if(!is_still),
                            Act::new("Keep still", Deed::Follow(false)).primary_if(is_still),
                        ],
                    ),
                    row(
                        Setting::Rules,
                        "Fleet rules",
                        rules,
                        save.into_iter().collect(),
                    ),
                ],
            ),
            group(
                "New sessions",
                vec![
                    row(
                        Setting::Effort,
                        "Effort",
                        effort_label(self.effort()).to_owned(),
                        efforts.collect(),
                    ),
                    row(Setting::Model, "Model", self.model(), vec![open]),
                ],
            ),
        ]
    }

    fn system(&self) -> Vec<Group> {
        let servers = self.servers.iter().map(|server| {
            let probe = &server.status;
            let (sub, tone) = match probe.status {
                McpStatus::Connected => ("Connected".to_owned(), Tone::Active),
                McpStatus::AuthNeeded => ("Needs you to sign in".to_owned(), Tone::Bad),
                McpStatus::Failed => {
                    let why = probe.error.as_deref().filter(|why| !why.is_empty());
                    (why.unwrap_or("Failed").to_owned(), Tone::Bad)
                }
                McpStatus::Checking => ("Checking…".to_owned(), Tone::Plain),
                McpStatus::Unknown => ("Not checked yet".to_owned(), Tone::Plain),
            };
            let check = Deed::CheckServer(server.name.clone());
            let is_up = probe.status == McpStatus::Connected;
            Row {
                sub,
                meta: when(is_up, || format!("{} tools", probe.tool_count)),
                tone,
                acts: vec![Act::new("Check again", check).primary_if(true)],
                ..Row::new(
                    Subject::Server(server.name.clone()),
                    Sign::Server,
                    server.name.clone(),
                )
            }
        });
        let keys = self.keys.iter().flat_map(|keys| keys.iter());
        let keys = keys.map(|(provider, check)| {
            let (sub, meta, tone) = match check {
                KeyCheck::Ok { latency_ms, .. } => {
                    let took = format!("{latency_ms} ms");
                    ("Reachable".to_owned(), took, Tone::Active)
                }
                KeyCheck::NoKey => ("No key set".to_owned(), String::new(), Tone::Plain),
                KeyCheck::Failed { .. } => (detail::why_not(check), String::new(), Tone::Bad),
            };
            Row {
                sub,
                meta,
                tone,
                acts: vec![
                    Act::new("Check again", Deed::CheckKeys).primary_if(true),
                    Act::new("Open Providers settings", Deed::OpenProviders),
                ],
                ..Row::new(Subject::Key(provider.clone()), Sign::Key, provider.clone())
            }
        });
        let mut groups = vec![group("MCP servers", servers.collect())];
        let keys: Vec<_> = keys.collect();
        if !keys.is_empty() {
            groups.push(group("Provider health", keys));
        }
        groups
    }
}

fn group(title: impl Into<String>, rows: Vec<Row>) -> Group {
    Group {
        title: title.into(),
        rows,
    }
}

fn command_row(command: Command) -> Row {
    let run = Act::new("Run", Deed::Run(command.order)).key("↵");
    let run = if command.is_danger {
        run.danger()
    } else {
        run.primary_if(true)
    };
    Row {
        meta: command.key.unwrap_or_default().to_owned(),
        is_danger: command.is_danger,
        acts: vec![run],
        ..Row::new(
            Subject::Command(command.order),
            Sign::Command,
            command.label,
        )
    }
}

fn perf_line(summary: &fleetify_client::protocol::TurnSummary) -> String {
    match summary.turns {
        0 => "No turn ended in this window".to_owned(),
        _ => perf::line(summary),
    }
}

fn tool_name(tool: &str) -> String {
    match agent_name(tool) {
        "" => "Custom".to_owned(),
        name => name.to_owned(),
    }
}

fn name_of_model(id: &str) -> String {
    match model_name(id) {
        _ if id == "unknown" => "Unknown model".to_owned(),
        name if name.is_empty() => id.to_owned(),
        name => name,
    }
}

fn is_signed_out(account: &Account) -> bool {
    let signed_in = |listed: &fleetify_client::protocol::AgentAccount| {
        listed.auth.as_ref().is_some_and(|auth| auth.logged_in)
    };
    account.listed.is_some_and(|listed| !signed_in(listed))
}

fn account_sign(account: &Account) -> Sign {
    let tool = match account.provider.as_str() {
        "codex" => "codex-cli",
        _ => "claude-code",
    };
    Sign::Tool(tool.to_owned())
}

fn account_name(account: &Account) -> String {
    let provider = provider_name(&account.provider);
    let label = account.listed.map(|listed| listed.label.as_str());
    let label = label.filter(|label| !matches!(*label, "" | "System"));
    match (label, account.account.as_str()) {
        (Some(label), _) => format!("{provider} · {label}"),
        (None, "system") => provider,
        (None, id) => {
            let id = id.strip_prefix("dir:").unwrap_or(id);
            format!("{provider} · {id}")
        }
    }
}
