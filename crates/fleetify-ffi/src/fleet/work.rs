//! What an open card of Fleet's map tells of its session, under its face. What
//! only shows once the user opens it is asked for by then.

use fleetify_client::protocol::Question;
use fleetify_viewmodel::chat::asking::Form;
use fleetify_viewmodel::chat::StepStatus;
use fleetify_viewmodel::fleet::answer::{quick_replies, Told};
use fleetify_viewmodel::fleet::face::{Kind, Lines};
use fleetify_viewmodel::fleet::layout::NodeState;
use fleetify_viewmodel::fleet::work::{
    since, Asks, Came, File, Helped, Helper, Hunk, Item, Step, Todo, Turn, Work,
};

use super::card::{FleetLines, FleetPlanStep};
use super::state::{counted, FleetStanding};

/// The body of an open card, by the time that it was made.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetWork {
    /// The session's.
    pub id: String,
    pub standing: FleetStanding,
    /// What it needs from the user, while it waits.
    pub asks: Option<FleetAsks>,
    /// What broke, after it failed.
    pub broke: Option<FleetBroke>,
    /// The first thing the user asked.
    pub goal: Option<String>,
    pub steps: u32,
    pub failed: u32,
    pub files_changed: u32,
    /// What came and went in all of them.
    pub lines: FleetLines,
    /// "started 3h 5m ago".
    pub started: String,
    /// What it does right now.
    pub doing: Option<String>,
    /// Nothing below is known yet.
    pub is_loading: bool,
    pub plan: Vec<FleetTodo>,
    pub helpers: Vec<FleetHelper>,
    pub helper_count: u32,
    /// Oldest first: all of them, or the latest.
    pub turns: Vec<FleetWorkTurn>,
    pub turn_count: u32,
    /// How many turns stay out until they are asked for.
    pub earlier: u32,
    pub shows_earlier: bool,
    /// What the agent writes of its answer, once it does.
    pub writes: Option<String>,
    /// The latest first.
    pub files: Vec<FleetFile>,
    pub file_count: u32,
    /// It can be stopped.
    pub is_busy: bool,
    pub replies: Vec<FleetQuickReply>,
}

/// What a session needs from the user.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetAsks {
    Permission {
        request_id: String,
        tool: String,
        /// "Allow this agent to run a shell command?"
        question: String,
        /// Empty when the prompt doesn't say.
        command: String,
        can_always_allow: bool,
    },
    Questions {
        form: FleetForm,
    },
    /// It waits for a reply, to this.
    Reply {
        text: String,
    },
}

/// An agent's questions, with the answers so far.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetForm {
    pub request_id: String,
    pub questions: Vec<FleetQuestion>,
    /// Every question has an answer.
    pub is_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetQuestion {
    pub text: String,
    pub is_multiple: bool,
    pub options: Vec<FleetOption>,
    /// The user may answer in their own words.
    pub takes_own: bool,
    /// What the field for them shows while it is empty.
    pub hint: String,
    pub own: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetOption {
    pub label: String,
    pub about: Option<String>,
    pub is_picked: bool,
}

/// The step that broke, and why.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetBroke {
    pub verb: Option<String>,
    /// Empty where nothing is known of it.
    pub target: String,
    pub why: String,
}

/// A step of the agent's plan.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetTodo {
    pub text: String,
    pub standing: FleetPlanStep,
}

/// A sub-agent.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetHelper {
    pub id: String,
    pub name: String,
    pub does: String,
    pub time: String,
    pub is_running: bool,
    pub has_failed: bool,
}

/// A thing the user asked, and what came of it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetWorkTurn {
    pub id: String,
    pub ask: String,
    /// "working", "4 steps".
    pub note: String,
    /// How long ago it was asked.
    pub time: String,
    pub has_failed: bool,
    pub is_live: bool,
    /// How many of its items came before those that are here.
    pub hidden: u32,
    pub items: Vec<FleetItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetItem {
    Step { step: FleetStep },
    Reply { reply: FleetReply },
}

/// What the agent said.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetReply {
    pub id: String,
    pub text: String,
    /// A part of it shows until it is opened.
    pub is_long: bool,
}

/// A tool call of a turn.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetStep {
    pub id: String,
    pub kind: FleetStepKind,
    pub verb: String,
    pub target: String,
    /// The same in full.
    pub whole: String,
    pub standing: FleetStepStanding,
    /// How long it took, where that is known.
    pub time: String,
    /// What a sub-agent did for it.
    pub helped: Option<FleetHelped>,
}

/// What a tool does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetStepKind {
    Read,
    Edit,
    Run,
    Search,
    Web,
    Agent,
    Plan,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetStepStanding {
    Running,
    Done,
    Failed,
}

/// What a sub-agent did for the step that started it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetHelped {
    /// Its latest calls.
    pub calls: Vec<FleetHelpedCall>,
    /// Empty until it is done.
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetHelpedCall {
    pub kind: FleetStepKind,
    pub verb: String,
    pub target: String,
}

/// What came of a step.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetCame {
    Text { text: String },
    Changes { hunks: Vec<FleetHunk> },
}

/// A place in a file that was changed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetHunk {
    pub removed: Vec<String>,
    pub added: Vec<String>,
    /// How many more lines were added than are here.
    pub more: u32,
}

/// A file it changed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetFile {
    pub path: String,
    pub name: String,
    pub lines: FleetLines,
}

/// A message that a button sends.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetQuickReply {
    pub name: String,
    pub text: String,
}

/// The text with one space for several, as HTML shows it.
fn closed_up(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text with its own lines, as a UI draws it.
fn written(text: &str) -> String {
    text.replace('\r', "").replace('\t', "    ")
}

/// Every line counted: "+1204", "−3".
fn exact(lines: Lines) -> FleetLines {
    FleetLines {
        added: format!("+{}", lines.added),
        removed: format!("−{}", lines.removed),
    }
}

impl FleetWork {
    /// `created_at` is when the session was started, and `now` the time in Unix
    /// milliseconds.
    pub(super) fn of(
        id: &str,
        told: &Told,
        state: NodeState,
        created_at: &str,
        shows_earlier: bool,
        now: i64,
    ) -> Self {
        let work = &*told.work;
        let turns = work.shown_turns(shows_earlier);
        let is_busy = state == NodeState::Working || work.is_writing;
        let replies = if is_busy { &[] } else { quick_replies(state) };
        Self {
            id: id.to_owned(),
            standing: state.into(),
            asks: (state == NodeState::Needs).then(|| asks(work, told.form.as_ref())),
            broke: (state == NodeState::Failed).then(|| FleetBroke {
                verb: work.broke.verb.clone(),
                target: closed_up(&work.broke.target),
                why: written(&work.broke.why),
            }),
            goal: work.goal.clone(),
            steps: counted(work.steps),
            failed: counted(work.failed),
            files_changed: counted(work.files_changed),
            lines: exact(work.lines),
            started: format!("started {} ago", since(created_at, now)),
            doing: work.doing(now).map(|doing| closed_up(&doing)),
            is_loading: work.is_loading,
            plan: work.plan.iter().map(Into::into).collect(),
            helpers: {
                let (helpers, _) = work.helpers();
                let helpers = helpers.iter();
                helpers.map(|one| FleetHelper::of(one, now)).collect()
            },
            helper_count: counted(work.subagents.len()),
            turns: turns
                .iter()
                .map(|turn| FleetWorkTurn::of(turn, now))
                .collect(),
            turn_count: counted(work.turns.len()),
            earlier: counted(work.turns.len() - work.shown_turns(false).len()),
            shows_earlier,
            writes: work.is_writing.then(|| written(&work.writes)),
            files: work.shown_files().0.iter().map(Into::into).collect(),
            file_count: counted(work.files.len()),
            is_busy,
            replies: replies
                .iter()
                .map(|(name, text)| FleetQuickReply {
                    name: (*name).to_owned(),
                    text: (*text).to_owned(),
                })
                .collect(),
        }
    }
}

/// What came of a step that is on the card.
pub(super) fn came(work: &Work, step_id: &str) -> Option<FleetCame> {
    let items = work.turns.iter().flat_map(|turn| &turn.items);
    let mut steps = items.filter_map(|item| match item {
        Item::Step(step) if step.id == step_id => Some(step),
        _ => None,
    });
    Some(match &steps.next()?.came {
        Came::Text(text) => FleetCame::Text {
            text: written(text),
        },
        Came::Changes(hunks) => FleetCame::Changes {
            hunks: hunks.iter().map(Into::into).collect(),
        },
    })
}

/// The changes of a file that is on the card.
pub(super) fn changes(work: &Work, path: &str) -> Vec<FleetHunk> {
    let file = work.files.iter().find(|file| file.path == path);
    let hunks = file.map_or(&[][..], |file| &file.hunks);
    hunks.iter().map(Into::into).collect()
}

fn asks(work: &Work, form: Option<&Form>) -> FleetAsks {
    match &work.asks {
        Asks::Permission { request, question } => FleetAsks::Permission {
            request_id: request.id.clone(),
            tool: request.tool_name.clone(),
            question: question.clone(),
            command: written(&request.command),
            can_always_allow: request.can_always_allow,
        },
        Asks::Questions(request) => FleetAsks::Questions {
            form: match form {
                Some(form) => form.into(),
                None => (&Form::new(request.clone())).into(),
            },
        },
        Asks::Reply(says) => FleetAsks::Reply {
            text: written(says),
        },
    }
}

impl From<&Form> for FleetForm {
    fn from(form: &Form) -> Self {
        let questions = form.questions().iter().enumerate();
        let of = |(nth, question): (usize, &Question)| FleetQuestion {
            text: question.question.clone(),
            is_multiple: question.multi_select,
            options: question
                .options
                .iter()
                .map(|option| FleetOption {
                    label: option.label.clone(),
                    about: option.description.clone().filter(|about| !about.is_empty()),
                    is_picked: form.is_picked(nth, &option.label),
                })
                .collect(),
            takes_own: question.allow_other || question.options.is_empty(),
            hint: question.placeholder.clone().unwrap_or_else(|| {
                let hint = if question.options.is_empty() {
                    "Write your answer…"
                } else {
                    "Or write your own answer…"
                };
                hint.to_owned()
            }),
            own: form.own(nth).to_owned(),
        };
        Self {
            request_id: form.id().to_owned(),
            questions: questions.map(of).collect(),
            is_complete: form.answers().is_some(),
        }
    }
}

impl From<&Todo> for FleetTodo {
    fn from(step: &Todo) -> Self {
        Self {
            text: step.text.clone(),
            standing: match step {
                Todo { is_done: true, .. } => FleetPlanStep::Done,
                Todo { is_now: true, .. } => FleetPlanStep::Now,
                _ => FleetPlanStep::Open,
            },
        }
    }
}

impl FleetHelper {
    fn of(helper: &Helper, now: i64) -> Self {
        Self {
            id: helper.id.clone(),
            name: helper.name.clone(),
            does: helper.does.clone(),
            time: helper.time(now),
            is_running: helper.is_running,
            has_failed: helper.has_failed,
        }
    }
}

impl FleetWorkTurn {
    fn of(turn: &Turn, now: i64) -> Self {
        let (hidden, items) = turn.shown();
        Self {
            id: turn.id.clone(),
            ask: turn.ask.clone(),
            note: turn.note(),
            time: turn.time(now),
            has_failed: turn.has_failed,
            is_live: turn.is_live,
            hidden: counted(hidden),
            items: items.iter().map(Into::into).collect(),
        }
    }
}

impl From<&Item> for FleetItem {
    fn from(item: &Item) -> Self {
        match item {
            Item::Step(step) => Self::Step {
                step: (&**step).into(),
            },
            Item::Reply(reply) => Self::Reply {
                reply: FleetReply {
                    id: reply.id.clone(),
                    text: written(&reply.text),
                    is_long: reply.is_long,
                },
            },
        }
    }
}

impl From<&Step> for FleetStep {
    fn from(step: &Step) -> Self {
        Self {
            id: step.id.clone(),
            kind: step.kind.into(),
            verb: step.verb.clone(),
            target: closed_up(&step.target),
            whole: closed_up(&step.whole),
            standing: match step.status {
                StepStatus::Running => FleetStepStanding::Running,
                StepStatus::Completed => FleetStepStanding::Done,
                StepStatus::Errored => FleetStepStanding::Failed,
            },
            time: step.time(),
            helped: step.helped.as_ref().map(Into::into),
        }
    }
}

impl From<Kind> for FleetStepKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Read => Self::Read,
            Kind::Edit => Self::Edit,
            Kind::Run => Self::Run,
            Kind::Search => Self::Search,
            Kind::Web => Self::Web,
            Kind::Agent => Self::Agent,
            Kind::Plan => Self::Plan,
            Kind::Other => Self::Other,
        }
    }
}

impl From<&Helped> for FleetHelped {
    fn from(helped: &Helped) -> Self {
        let calls = helped.calls.iter().map(|call| FleetHelpedCall {
            kind: call.kind.into(),
            verb: call.verb.clone(),
            target: closed_up(&call.target),
        });
        Self {
            calls: calls.collect(),
            summary: closed_up(&helped.summary),
        }
    }
}

impl From<&Hunk> for FleetHunk {
    fn from(hunk: &Hunk) -> Self {
        /// Of a changed line, as much as fits on a card.
        const LETTERS: usize = 400;
        let lines = |lines: &[String]| {
            let lines = lines.iter().map(|line| {
                let line: String = line.chars().take(LETTERS).collect();
                written(&line)
            });
            lines.collect()
        };
        Self {
            removed: lines(&hunk.removed),
            added: lines(&hunk.added),
            more: counted(hunk.more),
        }
    }
}

impl From<&File> for FleetFile {
    fn from(file: &File) -> Self {
        Self {
            path: file.path.clone(),
            name: file.name.clone(),
            lines: exact(file.lines),
        }
    }
}
