//! A closed card's face: what the map says of a session, and how much of that
//! a card has room for (`fleet-cards.tsx`, `card-face.tsx`).
//!
//! A card has one size on the map, so the map never moves as the camera zooms.
//! Its text is drawn at a size that reads about the same at any zoom
//! ([`text_size`]), so the closer the camera, the more lines of it the card
//! holds ([`Room`]). The title is always at the top and the model and branch
//! at the foot; between them is what the agent does, then as much as fits,
//! most telling first. Zooming in only adds.

use std::collections::HashMap;

use fleetify_client::protocol::{Attachment, ServerState, Session, SessionMetrics};
use serde_json::Value;

use super::layout::NodeState;
use super::text::{model_name, plain};
use crate::chat::{Block, Message, Role, StepStatus, Transcript};
use crate::remote::{standing, Servers};
use crate::settings::providers::Tone;
use crate::{clock, js};

/// After this long without a word, out of a tool and not waiting for the user,
/// an agent that works may be stuck. Milliseconds.
pub(super) const QUIET: f64 = 120_000.0;

// ── How much fits ──

/// The size a card's text is read at, and the least and most it is drawn at on
/// the map, px.
const READ_AT: f64 = 13.0;
const TEXT_MIN: f64 = 6.0;
const TEXT_MAX: f64 = 22.0;

/// The size a card's text is drawn at on the map while the camera is at
/// `zoom`: about the same on screen up to what a card has room for as the
/// camera draws back, and only a little larger as it comes closer. In quarters
/// of a pixel, so that the text is laid out anew only when it really changes.
pub fn text_size(zoom: f64) -> f64 {
    let size = READ_AT * zoom.max(1.0).powf(0.15) / zoom;
    (size.clamp(TEXT_MIN, TEXT_MAX) * 4.0).round() / 4.0
}

/// What a card holds beyond its title, its line and its foot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Room {
    /// With detail rows: how many, or further lines of what it does.
    pub rows: usize,
    /// Without any: how many further lines of what it does.
    pub lines: usize,
}

impl Room {
    /// The room of a face with its text at `text` px in `height` px.
    pub fn of(text: f64, height: f64) -> Self {
        // In units of the text's size: the title, the gap, a line of what it
        // does, the least gap above the foot and the foot; the least gap over
        // the detail rows; a detail row; a further line.
        const BASE: f64 = 1.3 + 0.12 + 1.118 + 0.3 + 1.053;
        const GAP: f64 = 0.25;
        const ROW: f64 = 1.12;
        const LINE: f64 = 1.118;
        let free = height / text - BASE;
        let whole = |count: f64| (count + 1e-6).floor().max(0.0) as usize;
        Self {
            rows: whole((free - GAP) / ROW),
            lines: whole(free / LINE),
        }
    }

    /// How wide the face is, in units of its text's size: the card grows both
    /// ways as the camera comes closer.
    fn width(self) -> f64 {
        match self.rows {
            0 => 17.0,
            rows => 18.9 + 4.87 * rows as f64,
        }
    }
}

// ── What a chat tells ──

/// What an agent did, as far as its card tells it. Worked out anew when its
/// chat changes; what changes with the time alone is [`Face::of`]'s.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Activity {
    /// The first thing the user asked, on one line.
    ask: Option<String>,
    /// What it needs, what broke, what it does and what it came back with.
    needs: String,
    failed: String,
    works: String,
    /// Since when the step it is at runs.
    step_since: Option<i64>,
    done: Option<String>,
    /// Since when its turn runs, or the first of its steps that do.
    since: Option<i64>,
    plan: Vec<PlanStep>,
    ticks: Vec<Tick>,
    /// Newest first.
    steps: Vec<StepDone>,
    files: Vec<FileRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlanStep {
    pub is_done: bool,
    pub is_now: bool,
    is_next: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StepDone {
    verb: String,
    target: String,
    /// `None` where it isn't known.
    at: Option<i64>,
    is_error: bool,
}

/// A file it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FileRow {
    path: String,
    name: String,
    lines: Lines,
}

/// Lines written and lines taken out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lines {
    pub added: u64,
    pub removed: u64,
}

impl std::ops::AddAssign for Lines {
    fn add_assign(&mut self, more: Self) {
        self.added += more.added;
        self.removed += more.removed;
    }
}

/// A tool call, as a tick of the strip of steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tick {
    pub kind: TickKind,
    pub is_error: bool,
    pub is_live: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickKind {
    Edit,
    Run,
    Read,
}

/// A tool call, live or from the saved messages.
pub(super) struct Call<'a> {
    pub name: &'a str,
    pub input: &'a Value,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub status: StepStatus,
    pub output: Option<&'a str>,
}

impl Activity {
    pub fn of(chat: &Transcript) -> Self {
        let calls = calls(chat);
        let running = calls
            .iter()
            .rfind(|call| call.status == StepStatus::Running);
        let first_running = calls.iter().find(|call| call.status == StepStatus::Running);
        let says = last_said(chat);
        let first_line = says.as_deref().map(first_line).filter(|s| !s.is_empty());
        let or_else = |otherwise: &str| first_line.unwrap_or(otherwise).to_owned();

        let needs = if let Some(asked) = &chat.permission {
            match asked.command.as_str() {
                "" => format!("Wants to {}", deed(&asked.tool_name)),
                command => format!("Wants to run {command}"),
            }
        } else {
            let asked = chat.questions.as_ref().and_then(|q| q.questions.first());
            let question = asked.map(|q| q.question.as_str()).filter(|q| !q.is_empty());
            question.map_or_else(|| or_else("Waiting for your reply"), str::to_owned)
        };
        let broke = calls
            .iter()
            .rfind(|call| call.status == StepStatus::Errored);
        let failed = match broke {
            Some(call) => {
                let why = call.output.map(self::first_line).filter(|s| !s.is_empty());
                let why = why.unwrap_or("failed");
                format!("{} {} · {why}", verb(call.name), target(call.input))
            }
            None => or_else("Stopped with an error"),
        };
        let works = match (running, chat.calls.last()) {
            (Some(call), _) => format!("{} {}", verb(call.name), target(call.input)),
            (None, Some((_, call))) => format!("{} {}", verb(&call.name), target(&call.input)),
            (None, None) if chat.answer.iter().any(|b| has_text(b)) => "Writing".to_owned(),
            (None, None) => "Thinking".to_owned(),
        };
        let steps = calls.iter().filter(|call| !is_plan(call.name));
        let over = steps
            .clone()
            .filter(|call| call.status != StepStatus::Running);
        Self {
            ask: chat
                .messages
                .iter()
                .filter(|message| message.role == Role::User)
                .map(|message| texts(&message.content))
                .find(|text| !text.is_empty())
                .map(|text| ask_line(&text)),
            needs,
            failed,
            works,
            step_since: running.map(|call| call.started_at),
            done: first_line.map(str::to_owned),
            since: chat
                .turn
                .since
                .or_else(|| first_running.map(|call| call.started_at)),
            plan: plan(&calls),
            ticks: steps
                .map(|call| Tick {
                    kind: match kind(call.name) {
                        Kind::Edit => TickKind::Edit,
                        Kind::Run | Kind::Agent | Kind::Web => TickKind::Run,
                        _ => TickKind::Read,
                    },
                    is_error: call.status == StepStatus::Errored,
                    is_live: call.status == StepStatus::Running,
                })
                .collect(),
            steps: over
                .rev()
                .take(8)
                .map(|call| StepDone {
                    verb: did(call.name),
                    target: target(call.input),
                    at: Some(call.ended_at.unwrap_or(call.started_at)).filter(|at| *at != 0),
                    is_error: call.status == StepStatus::Errored,
                })
                .collect(),
            files: files(&calls),
        }
    }
}

/// The session's steps: the live ones where this run of the app saw any, else
/// those of its saved messages.
pub(super) fn calls(chat: &Transcript) -> Vec<Call<'_>> {
    if !chat.steps.is_empty() {
        let steps = chat.steps.iter().map(|step| Call {
            name: &step.name,
            input: &step.input,
            started_at: step.started_at,
            ended_at: step.ended_at,
            status: step.status,
            output: step.output.as_deref(),
        });
        return steps.collect();
    }
    let blocks = || chat.messages.iter().flat_map(|m| &m.content);
    let results: HashMap<&str, (&str, bool)> = blocks()
        .filter_map(|block| match block {
            Block::ToolResult {
                tool_id,
                output,
                is_error,
            } => Some((tool_id.as_str(), (output.as_str(), *is_error))),
            _ => None,
        })
        .collect();
    let mut calls = Vec::new();
    for message in chat.messages.iter() {
        let at = clock::parse(&message.timestamp).unwrap_or(0);
        for block in &message.content {
            let Block::ToolUse {
                tool_id,
                tool_name,
                input,
                ..
            } = block
            else {
                continue;
            };
            let result = results.get(tool_id.as_str());
            calls.push(Call {
                name: tool_name,
                input,
                started_at: at,
                ended_at: Some(at),
                status: match result {
                    Some((_, true)) => StepStatus::Errored,
                    _ => StepStatus::Completed,
                },
                output: result.map(|(output, _)| *output),
            });
        }
    }
    calls
}

/// What a tool does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Read,
    Edit,
    Run,
    Search,
    Web,
    Agent,
    Plan,
    Other,
}

pub(super) fn kind(tool: &str) -> Kind {
    #[rustfmt::skip]
    const KINDS: [(Kind, &[&str]); 7] = [
        (Kind::Read, &["read", "notebookread", "view"]),
        (Kind::Edit, &["edit", "multiedit", "write", "notebookedit", "str_replace", "create"]),
        (Kind::Run, &["bash", "shell", "exec", "run", "terminal"]),
        (Kind::Search, &["grep", "glob", "ls", "search", "find"]),
        (Kind::Web, &["webfetch", "websearch", "fetch", "browse"]),
        (Kind::Agent, &["task", "agent", "dispatch"]),
        (Kind::Plan, &["todowrite", "todo"]),
    ];
    let tool = tool.to_lowercase();
    let known = KINDS
        .iter()
        .find(|(_, starts)| starts.iter().any(|start| tool.starts_with(start)));
    known.map_or(Kind::Other, |(kind, _)| *kind)
}

/// A step under way: "Editing".
pub(super) fn verb(tool: &str) -> &str {
    match kind(tool) {
        Kind::Read => "Reading",
        Kind::Edit => "Editing",
        Kind::Run => "Running",
        Kind::Search => "Searching",
        Kind::Web => "Browsing",
        Kind::Agent => "Delegating",
        Kind::Plan => "Planning",
        Kind::Other => tool,
    }
}

/// The same once it is over: "Edited".
fn did(tool: &str) -> String {
    let did = match kind(tool) {
        Kind::Read => "Read",
        Kind::Edit => "Edited",
        Kind::Run => "Ran",
        Kind::Search => "Searched",
        Kind::Web => "Fetched",
        Kind::Agent => "Delegated",
        Kind::Plan => "Planned",
        Kind::Other => tool,
    };
    did.to_owned()
}

/// What a tool asks to do.
pub(super) fn deed(tool: &str) -> String {
    let deed = match tool {
        "Bash" | "PowerShell" => "run a shell command",
        "Read" => "read a file",
        "Write" => "create a new file",
        "Edit" => "edit a file",
        "MultiEdit" => "edit multiple files",
        "Glob" => "search for files",
        "Grep" => "search the code",
        "Agent" => "dispatch a sub-agent",
        "WebFetch" => "fetch a URL",
        "WebSearch" => "search the web",
        "NotebookEdit" => "edit a notebook",
        tool => return tool.to_lowercase(),
    };
    deed.to_owned()
}

pub(super) fn is_plan(tool: &str) -> bool {
    tool.eq_ignore_ascii_case("todowrite")
}

/// The file a tool works on, where it says one.
pub(super) fn path(input: &Value) -> Option<&str> {
    let keys = ["file_path", "path", "notebook_path"];
    let mut given = keys.iter().map(|key| &input[*key]);
    given.find(|value| !value.is_null())?.as_str()
}

pub(super) fn file_name(path: &str) -> &str {
    let mut parts = path.split('/');
    parts.rfind(|part| !part.is_empty()).unwrap_or(path)
}

/// What a tool works on, short: a file's name, a command, a pattern.
pub(super) fn target(input: &Value) -> String {
    if let Some(path) = path(input) {
        return file_name(path).to_owned();
    }
    let keys = ["command", "pattern", "url", "query", "description"];
    let mut given = keys.iter().filter_map(|key| input[*key].as_str());
    match given.find(|text| !js::trim(text).is_empty()) {
        Some(text) if js::len(text) > 46 => format!("{}…", js::head(text, 45)),
        Some(text) => text.to_owned(),
        None => String::new(),
    }
}

/// The files it changed, the latest first.
pub(super) fn files(calls: &[Call]) -> Vec<FileRow> {
    let mut files: Vec<FileRow> = Vec::new();
    for call in calls.iter().rev() {
        if kind(call.name) != Kind::Edit || call.status == StepStatus::Errored {
            continue;
        }
        let Some(path) = path(call.input) else {
            continue;
        };
        let lines = changed(call.input);
        match files.iter_mut().find(|file| file.path == path) {
            Some(file) => file.lines += lines,
            None => files.push(FileRow {
                path: path.to_owned(),
                name: file_name(path).to_owned(),
                lines,
            }),
        }
    }
    files
}

/// The lines a file tool puts in and takes out, by its input.
pub(super) fn changed(input: &Value) -> Lines {
    let count = |text: &Value| match text.as_str() {
        None | Some("") => 0,
        Some(text) => text.split('\n').count() as u64,
    };
    let edit = |edit: &Value| Lines {
        added: count(&edit["new_string"]),
        removed: count(&edit["old_string"]),
    };
    if let Some(edits) = input["edits"].as_array() {
        let mut all = Lines::default();
        for one in edits {
            all += edit(one);
        }
        all
    } else if input["content"].is_string() {
        Lines {
            added: count(&input["content"]),
            removed: 0,
        }
    } else {
        edit(input)
    }
}

/// The agent's plan, from the last time it wrote one.
pub(super) fn plan(calls: &[Call]) -> Vec<PlanStep> {
    let written = |call: &&Call| is_plan(call.name) && call.input["todos"].is_array();
    let Some(todos) = calls.iter().rfind(written) else {
        return Vec::new();
    };
    let todos = todos.input["todos"].as_array().into_iter().flatten();
    let steps = todos.filter_map(|todo| {
        let content = todo["content"].as_str()?;
        let status = todo["status"].as_str().unwrap_or_default();
        let is_now = status == "in_progress";
        let active = todo["activeForm"].as_str().filter(|text| !text.is_empty());
        Some(PlanStep {
            is_done: status == "completed",
            is_now,
            is_next: status == "pending",
            text: active.filter(|_| is_now).unwrap_or(content).to_owned(),
        })
    });
    steps.collect()
}

pub(super) fn has_text(block: &Block) -> bool {
    block.text().is_some_and(|text| !text.is_empty())
}

/// The texts of a message.
pub(super) fn texts(blocks: &[Block]) -> String {
    let texts: Vec<_> = blocks.iter().filter_map(Block::text).collect();
    js::trim(&texts.join(" ")).to_owned()
}

/// What an agent's message ends on: the text after its last step. A whole turn
/// is one message, whose opening ("Let me look at…") comes first. Where the
/// turn ended on a step, the last text before that.
fn closing(blocks: &[Block]) -> String {
    let mut tail: Vec<&str> = Vec::new();
    for block in blocks.iter().rev() {
        match block {
            Block::Text { text } => tail.push(text),
            Block::Thinking { .. } => {}
            _ if tail.iter().any(|text| !js::trim(text).is_empty()) => break,
            _ => {}
        }
    }
    tail.reverse();
    js::trim(&tail.join(" ")).to_owned()
}

pub(super) fn last_said(chat: &Transcript) -> Option<String> {
    let of_agent = |message: &&std::sync::Arc<Message>| message.role == Role::Assistant;
    let messages = chat.messages.iter().rev().filter(of_agent);
    let mut said = messages.map(|message| closing(&message.content));
    said.find(|text| !text.is_empty())
}

pub(super) fn first_line(text: &str) -> &str {
    let mut lines = text.split('\n').map(js::trim);
    lines.find(|line| !line.is_empty()).unwrap_or_default()
}

/// A request on one line, without markdown's marks and what can't be seen.
pub(super) fn ask_line(ask: &str) -> String {
    let shown = |c: char| {
        let is_hidden = c.is_control()
            || matches!(c, '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{180e}'
                | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
                | '\u{e000}'..='\u{f8ff}' | '\u{feff}' | '\u{fff9}'..='\u{fffd}'
                | '\u{e0000}'..);
        if is_hidden || js::is_space(c) {
            ' '
        } else {
            c
        }
    };
    let clean: String = plain(ask).chars().map(shown).collect();
    let words: Vec<_> = clean.split(' ').filter(|word| !word.is_empty()).collect();
    let clean = words.join(" ");
    if clean.chars().any(char::is_alphanumeric) {
        clean
    } else {
        "Sent an attachment".to_owned()
    }
}

/// Whether a request only says again what the title says.
fn is_said_by(ask: &str, title: &str) -> bool {
    let letters = |text: &str| -> String {
        let text = text.to_lowercase();
        text.chars().filter(|c| c.is_alphanumeric()).collect()
    };
    let title = letters(title);
    !title.is_empty() && letters(ask).starts_with(&title)
}

// ── The face ──

/// Of the height that a closed card has for its face, what its text may count on.
pub const ROOM: f64 = 86.0;

/// The size of the text on the face of an open card, px of the map.
pub const OPEN_TEXT: f64 = 14.0;
/// The space over and under what a face says, px of the map.
pub const FACE_PADDING: f64 = 12.0;

/// What a card says of its session at a moment.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub state: NodeState,
    pub title: String,
    /// How long it has worked, or how long ago it last moved.
    pub time: String,
    /// What it needs, what broke, what it does or what it came back with.
    pub doing: Option<String>,
    /// The model, or the agent where that is unknown, and the branch.
    facts: Vec<String>,
    /// What it changed in all, and in how many files.
    pub changed: Option<(usize, Lines)>,
    /// The servers it works on.
    pub servers: Vec<FaceServer>,
    asked: Option<String>,
    plan: Vec<PlanStep>,
    ticks: Vec<Tick>,
    steps: Vec<Row>,
    files: Vec<(String, Lines)>,
    performance: Performance,
}

/// A server an agent works on, for its card's foot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceServer {
    pub name: String,
    pub tone: Tone,
    /// For its tooltip.
    pub about: String,
}

/// How a session gets on.
#[derive(Debug, Clone, Default, PartialEq)]
struct Performance {
    turns: Vec<TurnBar>,
    /// How many it finished in all, and how many of them failed.
    count: u32,
    failed: u32,
    usual: Option<f64>,
    pace: Option<TurnPace>,
    tokens: Option<String>,
    speed: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TurnPace {
    active: f64,
    quiet: f64,
    usual: Option<f64>,
    long: Option<f64>,
}

/// A finished turn, as a bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnBar {
    /// Of the strip's height, up to 1.
    pub height: f64,
    pub end: TurnEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    Well,
    Failed,
    Stopped,
}

/// What a [`Face`] is made from.
pub struct Told<'a> {
    pub session: &'a Session,
    pub state: NodeState,
    pub activity: &'a Activity,
    pub metrics: Option<&'a SessionMetrics>,
    /// When the metrics were read.
    pub read_at: i64,
    pub servers: Vec<FaceServer>,
}

impl Face {
    /// How high the face of an open card is, px of the map: its title, a line
    /// of what it does, and its foot.
    pub fn open_height(&self) -> f64 {
        let doing = self.doing.as_ref().map_or(0.0, |_| 0.12 + 1.118);
        2.0 * FACE_PADDING + (1.3 + doing + 0.3 + 1.053) * OPEN_TEXT
    }

    /// The face at `now`, in Unix milliseconds.
    pub fn of(told: Told<'_>, now: i64) -> Self {
        let Told {
            session,
            state,
            activity,
            metrics,
            read_at,
            servers,
        } = told;
        let is_working = state == NodeState::Working;
        let created = clock::parse(&session.created_at);
        let doing = match state {
            NodeState::Needs => Some(activity.needs.clone()),
            NodeState::Failed => Some(activity.failed.clone()),
            NodeState::Working => Some(match activity.step_since {
                Some(since) => format!("{} · {}", activity.works, running(now - since)),
                None => activity.works.clone(),
            }),
            NodeState::Done => activity.done.clone(),
        };
        let time = if is_working {
            let since = activity.since.or(created);
            since.map_or_else(String::new, |since| running(now - since))
        } else {
            let last = session.last_accessed.as_deref().and_then(clock::parse);
            last.or(created)
                .map_or_else(String::new, |at| age(now - at))
        };
        let title = match session.title.as_str() {
            "" => "Untitled",
            title => title,
        };
        let model = model_name(session.model_name.as_deref().unwrap_or_default());
        let agent = match model.as_str() {
            "" => agent_name(&session.tool).to_owned(),
            _ => model,
        };
        let branch = session.worktree_branch.clone().unwrap_or_default();
        let mut lines = Lines::default();
        for file in &activity.files {
            lines += file.lines;
        }
        let steps = activity.steps.iter().map(|step| Row {
            label: Some(step.verb.clone()),
            value: step.target.clone(),
            note: step.at.map_or_else(String::new, |at| age(now - at)).into(),
            tone: if step.is_error {
                RowTone::Failed
            } else {
                RowTone::Plain
            },
            ..Row::default()
        });
        Self {
            state,
            title: title.to_owned(),
            time,
            doing: doing.map(|line| plain(&line)).filter(|s| !s.is_empty()),
            facts: [agent, branch]
                .into_iter()
                .filter(|fact| !fact.is_empty())
                .collect(),
            changed: (!activity.files.is_empty()).then_some((activity.files.len(), lines)),
            servers,
            asked: activity.ask.clone().filter(|ask| !is_said_by(ask, title)),
            plan: activity.plan.clone(),
            ticks: activity.ticks.clone(),
            steps: steps.collect(),
            files: activity
                .files
                .iter()
                .map(|file| (file.name.clone(), file.lines))
                .collect(),
            performance: metrics.map_or_else(Performance::default, |metrics| {
                Performance::of(metrics, read_at, now, is_working)
            }),
        }
    }

    /// What of the face is shown in `room`, most telling first: a second line
    /// for a question, a failure or a result, the plan, how the turn gets on,
    /// the strip of steps, that of the turns, what was asked, a second line of
    /// what it does, its tokens and speed, then the latest steps and the files
    /// it changed, and what is left for the line, up to what it needs.
    pub fn fitted(&self, room: Room) -> Fitted {
        let mut left = room.rows;
        let mut take = |wanted: bool| {
            let fits = wanted && left > 0;
            left -= usize::from(fits);
            fits
        };
        // About as many characters go on a line.
        let across = ((room.width() - 2.2) * 2.2).max(8.0);
        let need = self.doing.as_ref().map_or(1, |line| {
            (js::len(line) as f64 / across).ceil().min(4.0) as usize
        });
        // What it asks, what broke and what it came back with are what the
        // card is for. What it does is one short line, and its plan says more.
        let is_urgent = self.state != NodeState::Working;
        let performance = &self.performance;
        let mut lines = 1 + usize::from(take(is_urgent && need > 1));
        let plan = take(!self.plan.is_empty());
        let pace = performance
            .pace
            .filter(|pace| !is_urgent && (pace.usual.is_some() || pace.quiet >= QUIET));
        let pace = pace.filter(|_| take(true));
        let ticks = take(self.ticks.len() > 1);
        // One turn is no rhythm yet.
        let turns = take(performance.turns.len() > 1);
        let asked = self.asked.as_ref().filter(|_| take(true));
        lines += usize::from(take(!is_urgent && need > 1));
        let tokens = performance.tokens.as_ref().filter(|_| take(true));
        let speed = performance.speed.as_ref().filter(|_| take(true));

        let (all_steps, all_files) = (self.steps.len(), self.files.len());
        let is_beside = left > 0 && all_steps > 0 && all_files > 0 && room.width() >= 38.0;
        let steps = all_steps.min(left);
        let files = if is_beside {
            let files = all_files.min(left);
            left -= steps.max(files);
            files
        } else {
            left -= steps;
            let files = all_files.min(left);
            left -= files;
            files
        };
        let more = left.min(need.saturating_sub(lines));
        lines += more;

        let mut rows = Vec::new();
        rows.extend(asked.map(|asked| Row::new("Asked", asked)));
        rows.extend(plan.then(|| self.plan_row()));
        rows.extend(pace.map(pace_row));
        rows.extend(ticks.then(|| Row {
            label: Some("Steps".to_owned()),
            graphic: Some(Graphic::Ticks(
                self.ticks[self.ticks.len().saturating_sub(40)..].to_vec(),
            )),
            note: self.ticks.len().to_string().into(),
            ..Row::default()
        }));
        rows.extend(turns.then(|| self.turns_row()));
        rows.extend(tokens.map(|tokens| Row::new("Tokens", tokens)));
        rows.extend(speed.map(|speed| Row::new("Speed", speed)));
        let steps = self.steps[..steps].to_vec();
        let file = |at: usize, (name, lines): &(String, Lines)| Row {
            label: (!is_beside).then(|| if at == 0 { "Files" } else { "" }.to_owned()),
            value: name.clone(),
            note: Note::Lines(*lines),
            ..Row::default()
        };
        let files = self.files[..files].iter().enumerate();
        let files: Vec<_> = files.map(|(at, one)| file(at, one)).collect();
        let beside = if is_beside {
            Some((steps, files))
        } else {
            rows.extend(steps);
            rows.extend(files);
            None
        };
        // With no detail row at all, the line has the whole room.
        if rows.is_empty() && beside.is_none() {
            lines = lines.max(need.min(1 + room.lines));
        }
        let mut facts = self.facts.join(" · ");
        // The plan's count is at the foot until the plan has a row.
        if !self.plan.is_empty() && !plan {
            let separator = if facts.is_empty() { "" } else { " · " };
            facts = format!("{facts}{separator}{} steps", self.plan_count());
        }
        Fitted {
            lines,
            rows,
            beside,
            facts,
        }
    }

    fn plan_count(&self) -> String {
        let done = self.plan.iter().filter(|step| step.is_done).count();
        format!("{done}/{}", self.plan.len())
    }

    fn plan_row(&self) -> Row {
        let mut steps = self.plan.iter();
        let now = self.plan.iter().position(|step| step.is_now);
        let at = now
            .and_then(|at| self.plan.get(at))
            .or_else(|| steps.find(|step| step.is_next));
        let done = self.plan.iter().filter(|step| step.is_done).count();
        // So many segments still read as steps.
        let graphic = if self.plan.len() <= 14 {
            let of_plan = self.plan.iter().enumerate();
            Graphic::Plan(
                of_plan
                    .map(|(at, step)| match step.is_done {
                        true => Segment::Done,
                        false if Some(at) == now => Segment::Now,
                        false => Segment::Open,
                    })
                    .collect(),
            )
        } else {
            Graphic::Share(done as f64 / self.plan.len() as f64)
        };
        Row {
            label: Some("Plan".to_owned()),
            graphic: Some(graphic),
            value: at.map_or("Every step done", |step| &step.text).to_owned(),
            note: self.plan_count().into(),
            ..Row::default()
        }
    }

    fn turns_row(&self) -> Row {
        let Performance {
            turns,
            count,
            failed,
            usual,
            ..
        } = &self.performance;
        Row {
            label: Some("Turns".to_owned()),
            graphic: Some(Graphic::Turns(turns.clone())),
            value: match usual {
                Some(usual) => format!("{count}, usually {}", span(*usual)),
                None => count.to_string(),
            },
            note: match failed {
                0 => Note::default(),
                failed => Note::Bad(format!("{failed} failed")),
            },
            ..Row::default()
        }
    }
}

/// The turn that runs against what is usual for it.
fn pace_row(pace: TurnPace) -> Row {
    let TurnPace {
        active,
        quiet,
        usual,
        long,
    } = pace;
    let is_still = quiet >= QUIET;
    let is_over = long.is_some_and(|long| active > long);
    let ratio = usual
        .filter(|usual| *usual > 0.0)
        .map(|usual| active / usual);
    let value = match ratio {
        _ if is_still => format!("Nothing for {}", span(quiet)),
        None => String::new(),
        Some(ratio) if ratio < 1.0 => "Within its usual".to_owned(),
        Some(ratio) if ratio < 1.5 => "Past its usual".to_owned(),
        Some(ratio) if ratio < 10.0 => format!("{ratio:.1}× its usual"),
        Some(ratio) => format!("{}× its usual", ratio.round()),
    };
    let longest = long.or(usual).unwrap_or(active) * 1.15;
    let scale = longest.max(usual.unwrap_or(0.0) * 1.5).max(active).max(1.0);
    Row {
        label: Some("Pace".to_owned()),
        graphic: usual.map(|usual| Graphic::Pace {
            at: (active / scale).clamp(0.0, 1.0),
            usual: (usual / scale).clamp(0.0, 1.0),
            is_over: is_over || is_still,
        }),
        value,
        note: usual
            .map_or_else(String::new, |usual| format!("usually {}", span(usual)))
            .into(),
        tone: if is_still || is_over {
            RowTone::Warning
        } else {
            RowTone::Plain
        },
    }
}

impl Performance {
    fn of(metrics: &SessionMetrics, read_at: i64, now: i64, is_working: bool) -> Self {
        let summary = &metrics.summary;
        let total = summary.tokens.map_or(0, |tokens| tokens.total());
        let cached = summary.cache_hit.filter(|share| *share > 0.0);
        let tokens = [
            Some(format!("{} tokens", short(total))),
            cached.map(|share| format!("{}% from cache", (share * 100.0).round())),
        ];
        let writes = summary.output_tps.filter(|rate| *rate > 0.0);
        let speed = [
            summary
                .ttft_ms
                .map(|first| format!("{} to first word", span(first.p50))),
            writes.map(|rate| format!("{} tokens/s", rate.round())),
        ];
        let joined = |parts: [Option<String>; 2]| {
            let parts: Vec<_> = parts.into_iter().flatten().collect();
            Some(parts.join(" · ")).filter(|text| !text.is_empty())
        };
        // Between two readings the turn goes on.
        let gone = (now - read_at).max(0) as f64;
        let live = metrics.live.as_ref().filter(|_| is_working);
        let pace = live.map(|live| TurnPace {
            active: live.active_ms + if live.waiting { 0.0 } else { gone },
            quiet: match live.in_tool || live.waiting {
                true => 0.0,
                false => live.quiet_ms + gone,
            },
            usual: metrics.pace.map(|pace| pace.usual_ms),
            long: metrics.pace.map(|pace| pace.long_ms),
        });
        let recent = &metrics.recent[metrics.recent.len().saturating_sub(16)..];
        let longest = recent
            .iter()
            .filter_map(|turn| turn.active_ms)
            .fold(1.0, f64::max);
        let turns = recent.iter().map(|turn| TurnBar {
            // By the square root, so that a short one still shows.
            height: (turn.active_ms.unwrap_or(0.0) / longest)
                .max(0.0)
                .sqrt()
                .max(0.2),
            end: match turn.outcome.as_deref() {
                Some("error" | "timeout") => TurnEnd::Failed,
                Some("stopped") => TurnEnd::Stopped,
                _ => TurnEnd::Well,
            },
        });
        Self {
            turns: turns.collect(),
            count: summary.turns,
            failed: summary.outcomes.error + summary.outcomes.timeout,
            usual: summary.turn_ms.map(|turn| turn.p50),
            pace,
            tokens: joined(tokens).filter(|_| total > 0),
            speed: joined(speed),
        }
    }
}

/// What of a [`Face`] is shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Fitted {
    /// How many lines what it does may take.
    pub lines: usize,
    pub rows: Vec<Row>,
    /// Under them, its latest steps beside the files it changed.
    pub beside: Option<(Vec<Row>, Vec<Row>)>,
    /// The quiet line at the foot.
    pub facts: String,
}

/// A detail row.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    /// `None` in a column without labels, and empty under a row that says it.
    pub label: Option<String>,
    pub graphic: Option<Graphic>,
    pub value: String,
    pub note: Note,
    pub tone: RowTone,
}

impl Row {
    fn new(label: &str, value: &str) -> Self {
        Self {
            label: Some(label.to_owned()),
            value: value.to_owned(),
            ..Self::default()
        }
    }
}

/// What a row ends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// Nothing where it is empty.
    Plain(String),
    Bad(String),
    Lines(Lines),
}

impl Default for Note {
    fn default() -> Self {
        Self::Plain(String::new())
    }
}

impl From<String> for Note {
    fn from(text: String) -> Self {
        Self::Plain(text)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RowTone {
    #[default]
    Plain,
    Warning,
    Failed,
}

/// What a row draws before its value. Shares are of 1.
#[derive(Debug, Clone, PartialEq)]
pub enum Graphic {
    Plan(Vec<Segment>),
    /// How much of a long plan is done.
    Share(f64),
    /// How far the turn is, and the mark of the usual one.
    Pace {
        at: f64,
        usual: f64,
        is_over: bool,
    },
    Ticks(Vec<Tick>),
    Turns(Vec<TurnBar>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Segment {
    Open,
    Now,
    Done,
}

// ── Its servers ──

/// The servers a session's agent works on: the one it runs on, else those
/// `attached` to it.
pub fn servers_of(session: &Session, attached: &[Attachment], known: &Servers) -> Vec<FaceServer> {
    let face = |name: &str, id: &str, about: &dyn Fn(&str) -> String| {
        let server = known.get(id);
        let state = server.map_or(&ServerState::Disconnected, |server| &server.state);
        let standing = standing(state);
        FaceServer {
            name: name.to_owned(),
            tone: standing.tone,
            about: about(&standing.text),
        }
    };
    if session.exec_mode == "ssh" {
        let id = session.remote_connection_id.as_deref().unwrap_or_default();
        let saved = known.get(id).map(|server| server.setup.name.as_str());
        let Some(name) = saved.or_else(|| marked_server(session)) else {
            return Vec::new();
        };
        return vec![face(name, id, &|how| format!("Runs on {name} · {how}"))];
    }
    let attached = attached.iter().map(|attachment| {
        let server = &attachment.server;
        face(&server.name, &server.connection_id, &|how| {
            format!("{} attached · {how}", server.name)
        })
    });
    attached.collect()
}

/// The server's name in the marker a session keeps in place of its folder.
fn marked_server(session: &Session) -> Option<&str> {
    let folder = session.remote_workdir.as_deref()?;
    let marker = session.project_path.strip_prefix("ssh://")?;
    let name = marker.strip_suffix(folder).filter(|_| !folder.is_empty());
    name.filter(|name| !name.is_empty())
}

// ── Words ──

/// An agent's name, as its logo's. Empty for one the app has none for.
pub(crate) fn agent_name(tool: &str) -> &'static str {
    match tool {
        "auto" => "Auto",
        "custom" => "Custom",
        "claude-code" => "Claude Code",
        "codex-cli" => "Codex",
        "grok-build" => "Grok Build",
        "ollama" => "Ollama",
        "ollama-cloud" => "Ollama Cloud",
        "kimi-code" => "Kimi Code",
        "antigravity-cli" => "Antigravity CLI",
        "antigravity-sdk" => "Antigravity SDK",
        "opencode" => "OpenCode",
        "github-copilot" => "GitHub Copilot",
        "aider" => "Aider",
        "openrouter" => "OpenRouter",
        "hermes-agent" => "Hermes Agent",
        "higgsfield" => "Higgsfield",
        "kilo-cli" => "Kilo CLI",
        "cline-cli" => "Cline",
        "qwen-code" => "Qwen Code",
        "goose" => "Goose",
        "kiro-cli" => "Kiro CLI",
        "oh-my-pi" => "oh-my-pi",
        "pi-agent" => "Pi",
        "openclaw" => "OpenClaw",
        _ => "",
    }
}

/// How long something has run: "8s", "1:24", "12m", "3h 5m", "2d".
pub(super) fn running(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    let minutes = seconds / 60;
    match seconds {
        ..60 => format!("{seconds}s"),
        60..600 => format!("{minutes}:{:02}", seconds % 60),
        _ if minutes < 60 => format!("{minutes}m"),
        _ if minutes < 1440 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => format!("{}d", minutes / 1440),
    }
}

/// How long ago something was, to the nearest: "now", "4m", "3h", "12d".
pub(super) fn age(ms: i64) -> String {
    let minutes = (ms as f64 / 60_000.0).round().max(0.0);
    match minutes {
        ..1.0 => "now".to_owned(),
        ..60.0 => format!("{minutes}m"),
        ..1440.0 => format!("{}h", (minutes / 60.0).round()),
        _ => format!("{}d", (minutes / 1440.0).round()),
    }
}

/// A time as short as it reads: "4.2s", "42s", "4:05", "1h 12m".
pub(super) fn span(ms: f64) -> String {
    let seconds = ms.max(0.0) / 1000.0;
    let minutes = (seconds / 60.0).floor() as u64;
    if seconds < 10.0 {
        format!("{seconds:.1}s")
    } else if seconds < 60.0 {
        format!("{}s", seconds.round())
    } else if minutes < 60 {
        format!("{minutes}:{:02}", (seconds % 60.0).floor())
    } else {
        format!("{}h {:02}m", minutes / 60, minutes % 60)
    }
}

/// A count as short as it reads: "980", "12k", "1.2M".
pub fn short(count: u64) -> String {
    match count {
        ..1000 => count.to_string(),
        1000..1_000_000 => format!("{}k", (count as f64 / 1000.0).round()),
        _ => format!("{:.1}M", count as f64 / 1_000_000.0),
    }
}
