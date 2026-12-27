//! What an open card on the map tells of its session (`fleet-cards.tsx`,
//! `card-timeline.ts`): what it needs or what broke, what it is after, how far
//! it is, and its work as a tree. Each thing the user asked is a turn, and a
//! turn branches into the steps the agent took and what it answered.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use super::face::{
    age, ask_line, calls, changed, deed, first_line, has_text, is_plan, kind, last_said, path,
    running, target, texts, verb, Call, Kind, Lines,
};
use super::text::plain;
use crate::chat::{
    Block, PermissionRequest, QuestionRequest, Role, StepStatus, Subagent, SubagentStatus,
    Transcript,
};
use crate::{clock, js};

/// How many turns are shown until the earlier ones are asked for.
pub const LATEST: usize = 3;
/// How many files and sub-agents have a row.
const ROWS: usize = 8;
/// Of an edit, how many lines are shown that it took out and that it put in.
const OUT: usize = 8;
const IN: usize = 12;

/// An open card's body. Worked out anew when its chat changes; what changes
/// with the time alone is asked for with the time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Work {
    pub asks: Asks,
    pub broke: Broke,
    /// The first thing the user asked.
    pub goal: Option<String>,
    pub steps: usize,
    pub failed: usize,
    /// How many files it changed, and by how much in all.
    pub files_changed: usize,
    pub lines: Lines,
    pub plan: Vec<Todo>,
    pub subagents: Vec<Helper>,
    /// Oldest first.
    pub turns: Vec<Turn>,
    /// The latest first.
    pub files: Vec<File>,
    /// Whether its messages are still being read.
    pub is_loading: bool,
    /// Whether the agent writes an answer or thinks.
    pub is_writing: bool,
    /// What it wrote of the answer so far.
    pub writes: String,
    now: Option<(String, Option<i64>)>,
}

/// What a session needs from the user.
#[derive(Debug, Clone, PartialEq)]
pub enum Asks {
    Permission {
        request: Arc<PermissionRequest>,
        /// "Allow this agent to run a shell command?"
        question: String,
    },
    Questions(Arc<QuestionRequest>),
    /// It waits for a reply, to this.
    Reply(String),
}

impl Default for Asks {
    fn default() -> Self {
        Self::Reply("The agent is waiting for your reply.".to_owned())
    }
}

/// The step that broke, and why.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Broke {
    pub verb: Option<String>,
    pub target: String,
    pub why: String,
}

/// A step of the agent's plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    pub is_done: bool,
    pub is_now: bool,
}

/// A sub-agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    pub id: String,
    pub name: String,
    pub does: String,
    pub is_running: bool,
    pub has_failed: bool,
    started_at: i64,
    took: u64,
}

impl Helper {
    fn of(subagent: &Subagent) -> Self {
        let is_running = subagent.status == SubagentStatus::Running;
        let steps = subagent.usage.tool_uses;
        let does = match (&subagent.summary, &subagent.last_tool_name) {
            (_, Some(tool)) if is_running => format!("{} · {}", verb(tool), counted(steps, "step")),
            _ if is_running => counted(steps, "step"),
            (Some(summary), _) if !summary.is_empty() => first_line(summary).to_owned(),
            _ => format!("{steps} steps"),
        };
        Self {
            id: subagent.id.clone(),
            name: match subagent.description.as_str() {
                "" => "Sub-agent".to_owned(),
                name => name.to_owned(),
            },
            does,
            is_running,
            has_failed: subagent.status == SubagentStatus::Failed,
            started_at: subagent.started_at,
            took: subagent.usage.duration_ms,
        }
    }

    /// How long it runs at `now`, or ran.
    pub fn time(&self, now: i64) -> String {
        match self.took {
            _ if self.is_running => running(now - self.started_at),
            0 => String::new(),
            took => running(i64::try_from(took).unwrap_or(i64::MAX)),
        }
    }
}

/// A thing the user asked, and what came of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub id: String,
    pub ask: String,
    /// Steps and replies in the order they came, without those that only
    /// write the plan.
    pub items: Vec<Item>,
    pub has_failed: bool,
    pub is_live: bool,
    has_replies: bool,
    at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Step(Box<Step>),
    Reply(Reply),
}

impl Turn {
    fn new(id: String, ask: Option<&str>, at: i64) -> Self {
        Self {
            id: format!("t-{id}"),
            ask: ask.map_or_else(|| "Started on its own".to_owned(), ask_line),
            items: Vec::new(),
            has_failed: false,
            is_live: false,
            has_replies: false,
            at,
        }
    }

    fn steps(&self) -> impl Iterator<Item = &Step> {
        self.items.iter().filter_map(|item| match item {
            Item::Step(step) => Some(&**step),
            Item::Reply(_) => None,
        })
    }

    /// What it says at its right: that it goes on, or how much it took.
    pub fn note(&self) -> String {
        let steps = self.steps().count();
        match (self.is_live, steps, self.has_failed) {
            (true, ..) => "working".to_owned(),
            (false, 0, _) if self.has_replies => "answered".to_owned(),
            (false, 0, _) => String::new(),
            (false, _, true) => format!("{} · a failure", counted(steps as u64, "step")),
            (false, _, false) => counted(steps as u64, "step"),
        }
    }

    /// How long ago it was asked.
    pub fn time(&self, now: i64) -> String {
        match self.at {
            0 => String::new(),
            at => age(now - at),
        }
    }

    /// What of it is shown, after how many earlier items.
    pub fn shown(&self) -> (usize, &[Item]) {
        const MOST: usize = 10;
        const LAST: usize = 8;
        let hidden = match self.items.len() {
            count if count > MOST => count - LAST,
            _ => 0,
        };
        (hidden, &self.items[hidden..])
    }
}

/// What the agent said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The message's.
    pub id: String,
    pub text: String,
    /// Whether it is shown in part until it is opened.
    pub is_long: bool,
}

/// A tool call of a turn.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: String,
    pub kind: Kind,
    /// "Reading", or "Sub-agent" where it started one.
    pub verb: String,
    pub target: String,
    /// The same in full: a whole path, a whole command.
    pub whole: String,
    pub status: StepStatus,
    pub came: Came,
    pub helped: Option<Helped>,
    started_at: i64,
    ended_at: Option<i64>,
}

impl Step {
    /// How long it took, where that is known.
    pub fn time(&self) -> String {
        match self.ended_at {
            Some(ended_at) if ended_at != self.started_at => running(ended_at - self.started_at),
            _ => String::new(),
        }
    }
}

/// What came of a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Came {
    Text(String),
    Changes(Vec<Hunk>),
}

/// What a sub-agent did for the step that started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helped {
    /// Its latest calls.
    pub calls: Vec<HelpedCall>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpedCall {
    pub kind: Kind,
    pub verb: String,
    pub target: String,
}

/// A place in a file that was changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hunk {
    pub removed: Vec<String>,
    pub added: Vec<String>,
    /// How many more lines were added than are here.
    pub more: usize,
}

/// A file it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub name: String,
    pub lines: Lines,
    pub hunks: Vec<Hunk>,
}

impl Work {
    /// Before anything of the chat was read.
    pub fn loading() -> Self {
        Self {
            is_loading: true,
            ..Self::default()
        }
    }

    pub fn of(chat: &Transcript) -> Self {
        let calls = calls(chat);
        let steps = || calls.iter().filter(|call| !is_plan(call.name));
        let has_failed = |call: &&Call| call.status == StepStatus::Errored;
        let says = last_said(chat);
        let plan = plan(&calls);
        let is_writing =
            !chat.thinking.is_empty() || chat.answer.iter().any(|block| has_text(block));
        let files = files(&calls);
        let mut lines = Lines::default();
        for file in &files {
            lines += file.lines;
        }
        let runs = steps().rfind(|call| call.status == StepStatus::Running);
        let mut subagents: Vec<_> = chat.subagents.iter().collect();
        subagents.sort_by_key(|one| {
            let is_over = one.status != SubagentStatus::Running;
            (is_over, std::cmp::Reverse(one.started_at))
        });
        let goal = chat.messages.iter().filter(|m| m.role == Role::User);
        let goal = goal.map(|message| texts(&message.content));
        let history = &chat.history;
        Self {
            asks: asks(chat, says.as_deref()),
            broke: broke(calls.iter().rfind(has_failed), says.as_deref()),
            goal: goal
                .into_iter()
                .find(|text| !text.is_empty())
                .map(|text| ask_line(&text)),
            steps: steps().count(),
            failed: steps().filter(has_failed).count(),
            files_changed: files.len(),
            lines,
            now: match runs {
                Some(call) => Some((
                    format!("{} {}", verb(call.name), target(call.input)),
                    Some(call.started_at),
                )),
                None => {
                    let step = plan.iter().find(|step| step.is_now);
                    step.map(|step| (step.text.clone(), None))
                }
            },
            plan,
            subagents: subagents.into_iter().map(|one| Helper::of(one)).collect(),
            turns: turns(chat, is_writing),
            files,
            is_loading: !history.loaded && history.trouble.is_none() && chat.messages.is_empty(),
            is_writing,
            writes: {
                let texts: Vec<_> = chat.answer.iter().filter_map(|b| b.text()).collect();
                plain(js::trim(&texts.join("\n")))
            },
        }
    }

    /// What it does at `now`.
    pub fn doing(&self, now: i64) -> Option<String> {
        self.now.as_ref().map(|(what, since)| match since {
            Some(since) => format!("{what} · {}", running(now - since)),
            None => what.clone(),
        })
    }

    /// How many steps of its plan are done.
    pub fn planned(&self) -> usize {
        self.plan.iter().filter(|step| step.is_done).count()
    }

    /// The sub-agents with a row, and how many more there are.
    pub fn helpers(&self) -> (&[Helper], usize) {
        some(&self.subagents)
    }

    /// The files with a row, and how many more there are.
    pub fn shown_files(&self) -> (&[File], usize) {
        some(&self.files)
    }

    /// The turns that are shown, `all` of them or the latest.
    pub fn shown_turns(&self, all: bool) -> &[Turn] {
        let skipped = if all {
            0
        } else {
            self.turns.len().saturating_sub(LATEST)
        };
        &self.turns[skipped..]
    }
}

/// How long ago a session was started: "3h 5m".
pub fn since(created_at: &str, now: i64) -> String {
    running(now - clock::parse(created_at).unwrap_or(now))
}

/// "1 step", "2 steps".
pub fn counted(count: u64, what: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {what}{s}")
}

fn some<T>(all: &[T]) -> (&[T], usize) {
    let shown = all.len().min(ROWS);
    (&all[..shown], all.len() - shown)
}

fn asks(chat: &Transcript, says: Option<&str>) -> Asks {
    if let Some(request) = &chat.permission {
        let told = request.tool_description.clone();
        let deed = told.unwrap_or_else(|| deed(&request.tool_name));
        return Asks::Permission {
            question: format!("Allow this agent to {deed}?"),
            request: request.clone(),
        };
    }
    if let Some(request) = &chat.questions {
        return Asks::Questions(request.clone());
    }
    says.map_or_else(Asks::default, |says| Asks::Reply(says.to_owned()))
}

fn broke(step: Option<&Call>, says: Option<&str>) -> Broke {
    let output = step.and_then(|step| step.output).map(js::trim);
    let why = output.filter(|output| !output.is_empty()).or(says);
    Broke {
        verb: step.map(|step| verb(step.name).to_owned()),
        target: step.map_or_else(String::new, |step| whole(step.input)),
        why: up_to(why.unwrap_or("Stopped with an error."), 1200),
    }
}

/// `text`, or that many UTF-16 units of it and a line that says so.
fn up_to(text: &str, units: usize) -> String {
    if js::len(text) > units {
        format!("{}\n…", js::head(text, units))
    } else {
        text.to_owned()
    }
}

/// What a tool works on, in full.
fn whole(input: &Value) -> String {
    let keys = [
        "file_path",
        "path",
        "notebook_path",
        "command",
        "pattern",
        "url",
        "query",
        "description",
    ];
    let mut given = keys.iter().filter_map(|key| input[*key].as_str());
    let text = given.find(|text| !js::trim(text).is_empty());
    text.unwrap_or_default().to_owned()
}

fn plan(calls: &[Call]) -> Vec<Todo> {
    let steps = super::face::plan(calls).into_iter();
    let steps = steps.map(|step| Todo {
        text: step.text,
        is_done: step.is_done,
        is_now: step.is_now,
    });
    steps.collect()
}

/// The files it changed, each with its latest changes.
fn files(calls: &[Call]) -> Vec<File> {
    /// Of so many edits of a file, so many places each are shown.
    const EDITS: usize = 3;
    let mut files: Vec<(File, usize)> = Vec::new();
    for call in calls.iter().rev() {
        if kind(call.name) != Kind::Edit || call.status == StepStatus::Errored {
            continue;
        }
        let Some(path) = path(call.input) else {
            continue;
        };
        let at = files.iter().position(|(file, _)| file.path == path);
        let at = at.unwrap_or_else(|| {
            let file = File {
                path: path.to_owned(),
                name: super::face::file_name(path).to_owned(),
                lines: Lines::default(),
                hunks: Vec::new(),
            };
            files.push((file, 0));
            files.len() - 1
        });
        let (file, edits) = &mut files[at];
        file.lines += changed(call.input);
        if *edits < EDITS {
            file.hunks.extend(hunks(call.input));
        }
        *edits += 1;
    }
    files.into_iter().map(|(file, _)| file).collect()
}

/// The first places that a file tool changes, by its input.
fn hunks(input: &Value) -> Vec<Hunk> {
    const PLACES: usize = 2;
    fn lines(text: &Value) -> Vec<&str> {
        match text.as_str() {
            None | Some("") => Vec::new(),
            Some(text) => text.split('\n').collect(),
        }
    }
    let hunk = |removed: &Value, added: &Value| {
        let (removed, added) = (lines(removed), lines(added));
        let first = |lines: &[&str], most| {
            let lines = lines.iter().take(most);
            lines.map(|line| (*line).to_owned()).collect()
        };
        Hunk {
            removed: first(&removed, OUT),
            added: first(&added, IN),
            more: added.len().saturating_sub(IN),
        }
    };
    if let Some(edits) = input["edits"].as_array() {
        let edits = edits.iter().take(PLACES);
        edits
            .map(|edit| hunk(&edit["old_string"], &edit["new_string"]))
            .collect()
    } else if input["content"].is_string() {
        vec![hunk(&Value::Null, &input["content"])]
    } else {
        vec![hunk(&input["old_string"], &input["new_string"])]
    }
}

// ── Its turns ──

/// A tool call where it stands in the conversation.
struct Placed<'a> {
    id: &'a str,
    name: &'a str,
    input: &'a Value,
    status: StepStatus,
    output: Option<&'a str>,
    started_at: i64,
    ended_at: Option<i64>,
}

enum Part<'a> {
    Step(Placed<'a>),
    Reply { id: String, text: String },
}

struct Asked<'a> {
    turn: Turn,
    parts: Vec<Part<'a>>,
}

/// The turns, by the saved messages. The live steps lie over them: one that
/// runs shows as running, and one that isn't saved yet shows too.
fn turns(chat: &Transcript, is_writing: bool) -> Vec<Turn> {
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

    let mut turns: Vec<Asked> = Vec::new();
    // Where each step is.
    let mut known: HashMap<&str, (usize, usize)> = HashMap::new();
    for message in chat.messages.iter() {
        let at = clock::parse(&message.timestamp).unwrap_or(0);
        let id = message.id.clone();
        let ask = match message.role {
            Role::System => continue,
            Role::User => {
                let ask = joined(&message.content);
                // One of results only belongs to the turn that it answers.
                if ask.is_empty() {
                    continue;
                }
                Some(ask)
            }
            Role::Assistant => None,
        };
        if ask.is_some() || turns.is_empty() {
            turns.push(Asked {
                turn: Turn::new(id.clone(), ask.as_deref(), at),
                parts: Vec::new(),
            });
        }
        if ask.is_some() {
            continue;
        }
        let nth = turns.len() - 1;
        let parts = &mut turns[nth].parts;
        let mut has_replied = false;
        for block in &message.content {
            match block {
                Block::Text { text } if !has_replied && !js::trim(text).is_empty() => {
                    has_replied = true;
                    parts.push(Part::Reply {
                        id: id.clone(),
                        text: joined(&message.content),
                    });
                }
                Block::ToolUse {
                    tool_id,
                    tool_name,
                    input,
                    ..
                } if !known.contains_key(tool_id.as_str()) => {
                    known.insert(tool_id, (nth, parts.len()));
                    let result = results.get(tool_id.as_str());
                    parts.push(Part::Step(Placed {
                        id: tool_id,
                        name: tool_name,
                        input,
                        status: match result {
                            Some((_, true)) => StepStatus::Errored,
                            _ => StepStatus::Completed,
                        },
                        output: result.map(|(output, _)| *output),
                        started_at: at,
                        ended_at: Some(at),
                    }));
                }
                _ => {}
            }
        }
    }

    for step in chat.steps.iter() {
        let id = match step.tool_id.as_str() {
            "" => step.id.as_str(),
            id => id,
        };
        let live = Placed {
            id,
            name: &step.name,
            input: &step.input,
            status: step.status,
            output: step.output.as_deref(),
            started_at: step.started_at,
            ended_at: step.ended_at,
        };
        if let Some((turn, part)) = known.get(id) {
            if let Part::Step(saved) = &mut turns[*turn].parts[*part] {
                saved.status = live.status;
                saved.output = live.output.or(saved.output);
                saved.started_at = live.started_at;
                saved.ended_at = live.ended_at;
            }
            continue;
        }
        if turns.is_empty() {
            turns.push(Asked {
                turn: Turn::new(format!("live-{id}"), None, step.started_at),
                parts: Vec::new(),
            });
        }
        let nth = turns.len() - 1;
        known.insert(id, (nth, turns[nth].parts.len()));
        turns[nth].parts.push(Part::Step(live));
    }

    let started = chat.subagents.iter();
    let started = started.filter_map(|one| Some((one.tool_use_id.as_deref()?, &**one)));
    let started: HashMap<&str, &Subagent> = started.collect();
    let last = turns.len().saturating_sub(1);
    let turns = turns.into_iter().enumerate();
    turns
        .map(|(nth, Asked { mut turn, parts })| {
            let has = |status: StepStatus| {
                let mut steps = parts.iter();
                steps.any(|part| matches!(part, Part::Step(step) if step.status == status))
            };
            turn.has_failed = has(StepStatus::Errored);
            turn.is_live = has(StepStatus::Running) || (nth == last && is_writing);
            for part in parts {
                match part {
                    Part::Step(step) if is_plan(step.name) => {}
                    Part::Step(step) => {
                        let helper = started.get(step.id).copied();
                        turn.items
                            .push(Item::Step(Box::new(Step::of(&step, helper))));
                    }
                    Part::Reply { id, text } => {
                        turn.has_replies = true;
                        turn.items.push(Item::Reply(Reply {
                            id,
                            is_long: js::len(&text) > 280 || text.split('\n').count() > 4,
                            text: plain(&text),
                        }));
                    }
                }
            }
            turn
        })
        .collect()
}

/// The texts of a message, each from a line of its own.
fn joined(blocks: &[Block]) -> String {
    let texts: Vec<_> = blocks.iter().filter_map(Block::text).collect();
    js::trim(&texts.join("\n")).to_owned()
}

impl Step {
    fn of(step: &Placed, helper: Option<&Subagent>) -> Self {
        let is_edit = ["edit", "multiedit", "write"]
            .iter()
            .any(|tool| step.name.eq_ignore_ascii_case(tool));
        let short = target(step.input);
        Self {
            id: step.id.to_owned(),
            kind: kind(step.name),
            verb: match helper {
                Some(_) => "Sub-agent".to_owned(),
                None => verb(step.name).to_owned(),
            },
            target: match helper.map(|helper| helper.description.as_str()) {
                None | Some("") => short,
                Some(task) => task.to_owned(),
            },
            whole: whole(step.input),
            status: step.status,
            came: if is_edit {
                Came::Changes(hunks(step.input))
            } else {
                Came::Text(match step.output {
                    Some(output) if !output.is_empty() => up_to(output, 2000),
                    _ if step.status == StepStatus::Running => "Still running.".to_owned(),
                    _ => "No output.".to_owned(),
                })
            },
            helped: helper.and_then(Helped::of),
            started_at: step.started_at,
            ended_at: step.ended_at,
        }
    }
}

impl Helped {
    fn of(subagent: &Subagent) -> Option<Self> {
        const LAST: usize = 5;
        let calls = subagent.content.iter().filter_map(|block| match &**block {
            Block::ToolUse {
                tool_name, input, ..
            } => Some(HelpedCall {
                kind: kind(tool_name),
                verb: verb(tool_name).to_owned(),
                target: target(input),
            }),
            _ => None,
        });
        let mut calls: Vec<_> = calls.collect();
        calls.drain(..calls.len().saturating_sub(LAST));
        let summary = subagent.summary.clone().unwrap_or_default();
        let has_any = !calls.is_empty() || !summary.is_empty();
        has_any.then_some(Self { calls, summary })
    }
}
