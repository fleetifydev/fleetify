//! What Fleet's panel shows, as Swift gets it.

use fleetify_client::protocol::UserMemory;
use fleetify_desktop::system::time_of_day;
use fleetify_viewmodel::fleet::panel::ask::{Answered, Questions};
use fleetify_viewmodel::fleet::panel::memory::Memory;
use fleetify_viewmodel::fleet::panel::{
    About, Deed, Figures, LogLine, News, Page, Place, Remark, RouterLine, Row, Spent, Standing,
};

use crate::fleet::state::counted;

/// The panel at one moment.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetPanelLook {
    pub figures: FleetFigures,
    /// An agent works that this app can stop.
    pub can_stop: bool,
    /// Nobody touched some of the sessions for a day.
    pub can_archive: bool,
    /// Fleet does something by itself, and so can be asked.
    pub has_fleet: bool,
    pub remarks: Vec<FleetRemark>,
    pub router: Vec<FleetRouterLine>,
    pub rows: Vec<FleetPanelRow>,
    pub news: Vec<FleetNews>,
    /// The session that is open over all of that.
    pub page: Option<FleetSessionPage>,
    pub questions: FleetAsked,
    pub memory: FleetMemory,
}

/// The figures at its top. Every agent is active, idle, or waits.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetFigures {
    pub agents: u32,
    pub active: u32,
    pub idle: u32,
    /// Those that wait for the user in another app.
    pub pending: u32,
    pub spent: String,
    pub tokens: String,
}

impl From<Figures> for FleetFigures {
    fn from(figures: Figures) -> Self {
        Self {
            agents: counted(figures.agents),
            active: counted(figures.active),
            idle: counted(figures.idle),
            pending: counted(figures.pending),
            spent: figures.spent,
            tokens: figures.tokens,
        }
    }
}

/// Something that the user may want to look at.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetRemark {
    pub about: FleetRemarkAbout,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetRemarkAbout {
    /// Sessions that nobody touched for a day.
    Untouched,
    /// Sessions that wait for the user, and the first of them.
    Waiting { id: String },
    /// Sessions that work in one folder.
    Shared,
}

impl From<Remark> for FleetRemark {
    fn from(remark: Remark) -> Self {
        Self {
            about: match remark.about {
                About::Untouched => FleetRemarkAbout::Untouched,
                About::Waiting(id) => FleetRemarkAbout::Waiting { id },
                About::Shared => FleetRemarkAbout::Shared,
            },
            text: remark.text,
        }
    }
}

/// A line of what the routers do.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetRouterLine {
    pub label: String,
    pub text: String,
    /// The router's own pick failed, and the model is another.
    pub fell_back: bool,
}

impl From<RouterLine> for FleetRouterLine {
    fn from(line: RouterLine) -> Self {
        Self {
            label: line.label.to_owned(),
            text: line.text,
            fell_back: line.fell_back,
        }
    }
}

/// How a session stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetPanelStanding {
    Starting,
    Running,
    /// For the user.
    Waiting,
    Failed,
    Idle,
}

impl From<Standing> for FleetPanelStanding {
    fn from(standing: Standing) -> Self {
        match standing {
            Standing::Starting => Self::Starting,
            Standing::Running => Self::Running,
            Standing::Waiting => Self::Waiting,
            Standing::Failed => Self::Failed,
            Standing::Idle => Self::Idle,
        }
    }
}

/// Where a session is open, or came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetPanelPlace {
    Terminal,
    Background,
}

/// A session in the panel.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetPanelRow {
    pub id: String,
    pub title: String,
    /// Its agent, or `auto`. Empty when that isn't known.
    pub tool: String,
    pub standing: FleetPanelStanding,
    /// The word for that.
    pub word: String,
    pub place: Option<FleetPanelPlace>,
    /// It is Fleet's own.
    pub is_fleets: bool,
    pub cost: String,
    pub project: Option<String>,
    pub model: Option<String>,
    pub messages: u64,
    pub ago: String,
}

impl FleetPanelRow {
    pub(super) fn of(row: Row, fleet: Option<&str>) -> Self {
        Self {
            is_fleets: fleet == Some(&*row.id),
            id: row.id,
            title: row.title,
            tool: row.tool,
            standing: row.state.standing.into(),
            word: row.state.word.to_owned(),
            place: row.place.map(|place| match place {
                Place::Terminal => FleetPanelPlace::Terminal,
                Place::Background => FleetPanelPlace::Background,
            }),
            cost: row.cost,
            project: row.project,
            model: row.model,
            messages: row.messages,
            ago: row.ago,
        }
    }
}

/// Something that happened lately in one of the sessions.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetNews {
    pub id: String,
    pub ago: String,
    pub title: String,
    pub verb: String,
    pub what: String,
    pub failed: bool,
    pub is_command: bool,
}

impl From<News> for FleetNews {
    fn from(news: News) -> Self {
        Self {
            id: news.id,
            ago: news.ago,
            title: news.title,
            verb: news.verb,
            what: news.what,
            failed: news.failed,
            is_command: news.is_command,
        }
    }
}

/// Everything that the panel says of one session.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetSessionPage {
    pub row: FleetPanelRow,
    /// Its project, its model and so on, in one line.
    pub facts: String,
    /// Its agent and model are picked for it.
    pub is_auto: bool,
    /// What it may do and how it is set.
    pub limits: Vec<FleetNamed>,
    pub spent: Option<FleetSpent>,
    pub branch: Option<FleetOwnBranch>,
    pub tasks: Vec<FleetTask>,
    pub calls: Option<FleetCalls>,
    /// The files that it edited, or only read.
    pub files: Vec<FleetNamed>,
    /// What was kept in its memory. The names may be empty.
    pub notes: Vec<FleetNamed>,
    pub log: Vec<FleetLogLine>,
    /// This app runs a turn on it, which it can stop.
    pub is_running: bool,
    /// That turn is being stopped.
    pub is_stopping: bool,
}

/// Something with a name, and what there is to say of it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetNamed {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetSpent {
    /// With its budget, if it has one.
    pub cost: String,
    /// The share of its budget that is spent.
    pub of_budget: Option<f64>,
    pub input: String,
    pub output: String,
    /// The share of what it read that came from the cache, in percent.
    pub cached: u32,
    /// How many tokens those are, unless none.
    pub reused: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetOwnBranch {
    pub name: String,
    /// Its agent can go on with the conversation.
    pub is_resumable: bool,
}

/// One of the tasks that an agent works through.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetTask {
    pub text: String,
    pub is_done: bool,
    /// The agent is at it.
    pub is_on: bool,
}

/// How often an agent called its tools.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetCalls {
    pub all: u64,
    pub read: u64,
    pub edit: u64,
    pub shell: u64,
    pub web: u64,
}

/// What kind of thing an agent did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetLogKind {
    Edit,
    Read,
    Command,
    Fetch,
    Error,
    Question,
    /// On an attached server.
    Server,
    Other,
}

impl From<Deed> for FleetLogKind {
    fn from(deed: Deed) -> Self {
        match deed {
            Deed::Edit => Self::Edit,
            Deed::Read => Self::Read,
            Deed::Command => Self::Command,
            Deed::Fetch => Self::Fetch,
            Deed::Error => Self::Error,
            Deed::Question => Self::Question,
            Deed::Server => Self::Server,
            Deed::Other => Self::Other,
        }
    }
}

/// Something that an agent did.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetLogLine {
    pub id: String,
    /// The time of day. Empty when it isn't known.
    pub at: String,
    pub kind: FleetLogKind,
    pub text: String,
    /// What came out of it. Empty when nothing did.
    pub output: String,
}

impl From<LogLine> for FleetLogLine {
    fn from(line: LogLine) -> Self {
        Self {
            id: line.id,
            at: line.at.map_or_else(String::new, time_of_day),
            kind: line.deed.into(),
            text: line.text,
            output: line.output,
        }
    }
}

impl From<Spent> for FleetSpent {
    fn from(spent: Spent) -> Self {
        Self {
            cost: spent.cost,
            of_budget: spent.of_budget.map(Into::into),
            input: spent.input,
            output: spent.output,
            cached: spent.cached,
            reused: spent.reused,
        }
    }
}

impl FleetSessionPage {
    pub(super) fn of(page: Page, fleet: Option<&str>, is_running: bool, is_stopping: bool) -> Self {
        let named = |name: String, text: String| FleetNamed { name, text };
        let limits = page.limits.into_iter();
        let files = page.files.into_iter();
        let notes = page.notes.into_iter();
        let tasks = page.tasks.into_iter().map(|task| FleetTask {
            text: task.text,
            is_done: task.is_done,
            is_on: task.is_on,
        });
        Self {
            row: FleetPanelRow::of(page.row, fleet),
            facts: page.facts,
            is_auto: page.is_auto,
            limits: limits
                .map(|(name, text)| named(name.to_owned(), text))
                .collect(),
            spent: page.spent.map(Into::into),
            branch: page.branch.map(|branch| FleetOwnBranch {
                name: branch.name,
                is_resumable: branch.resumable,
            }),
            tasks: tasks.collect(),
            calls: page.calls.map(|calls| FleetCalls {
                all: calls.all,
                read: calls.read,
                edit: calls.edit,
                shell: calls.shell,
                web: calls.web,
            }),
            files: files.map(|file| named(file.path, file.used)).collect(),
            notes: notes.map(|(name, text)| named(name, text)).collect(),
            log: page.log.into_iter().map(Into::into).collect(),
            is_running,
            is_stopping,
        }
    }
}

/// What Fleet was asked in the panel.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetAsked {
    /// Newest first.
    pub answers: Vec<FleetAnswered>,
    /// An answer is on its way.
    pub is_asking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetAnswered {
    pub question: String,
    pub answer: String,
}

impl From<&Questions> for FleetAsked {
    fn from(questions: &Questions) -> Self {
        let answers = questions.answers().iter();
        let answers = answers.map(|Answered { question, answer }| FleetAnswered {
            question: question.clone(),
            answer: answer.clone(),
        });
        Self {
            answers: answers.collect(),
            is_asking: questions.is_asking(),
        }
    }
}

/// What Fleet keeps about the user.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetMemory {
    /// `None` until it was read.
    pub kept: Option<Vec<FleetKept>>,
    /// What is said instead of it, when there is none to show.
    pub instead: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetKept {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub content: String,
    /// Fleet learned it by itself.
    pub is_learned: bool,
}

impl From<&UserMemory> for FleetKept {
    fn from(one: &UserMemory) -> Self {
        Self {
            id: one.id.clone(),
            kind: one.kind.clone(),
            title: one.title.clone(),
            content: one.content.clone(),
            is_learned: one.source == "auto",
        }
    }
}

impl From<&Memory> for FleetMemory {
    fn from(memory: &Memory) -> Self {
        let kept = memory.kept();
        Self {
            kept: kept.map(|kept| kept.iter().map(Into::into).collect()),
            instead: memory.instead().map(str::to_owned),
        }
    }
}
