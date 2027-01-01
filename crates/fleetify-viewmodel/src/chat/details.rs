//! The details of a session, beside its chat: what is in each section, as rows
//! that both apps draw.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use fleetify_client::protocol::{McpServer, McpStatus, Session};
use indexmap::IndexMap;
use regex::{Captures, Regex};
use serde_json::Value;
use url::Url;

use super::branches::Git;
use super::brands;
use super::message::{Block, Message, Role};
use super::orders::Context;
use super::programs;
use super::pulls::{Outcome, State, Status};
use super::transcript::{Subagent, SubagentStatus, Transcript};
use crate::clock;
use crate::fleet::face::agent_name;
use crate::fleet::text::model_name;
use crate::js;
use crate::workspace::browser::host_of;
use crate::workspace::tasks::Heard;

/// A path of three parts or more, and the last of them.
static LONG_PATH: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = r#"(?:~|/Users/[^/\s"']+|/home/[^/\s"']+)?(?:/[^/\s"']+){2,}/([^/\s"']+)"#;
    Regex::new(pattern).expect("the pattern is well formed")
});
/// The user's own folder, at the start of a path.
static HOME: LazyLock<Regex> = LazyLock::new(|| {
    let pattern = r"^(?:/Users/[^/]+|/home/[^/]+|[A-Za-z]:\\Users\\[^\\]+)";
    Regex::new(pattern).expect("the pattern is well formed")
});

/// How many letters of what a call was given show, and of what came back.
const MOST_GIVEN: usize = 2400;
const MOST_ANSWERED: usize = 3000;

/// What the panel is made from.
pub struct Facts<'a> {
    pub session: &'a Session,
    /// The sessions that this one started.
    pub nested: &'a [Arc<Session>],
    pub transcript: &'a Transcript,
    /// What its messages say that it did.
    pub trail: &'a Trail,
    pub context: Context,
    /// What the session's use reads as, if there is something to say.
    pub plan: &'a str,
    /// What the backend counted: `stats/bulk` of this session.
    pub totals: &'a Value,
    /// `None` until they were read.
    pub rules: Option<&'a str>,
    /// `None` until git was asked, or without a folder here.
    pub git: Option<&'a Git>,
    /// The MCP servers of the user, once they are known.
    pub connectors: Option<&'a [McpServer]>,
    /// Where the terminals of the session's folder say that a server is.
    pub served_at: Option<&'a str>,
    pub pull: Option<&'a Status>,
    /// The pull request is being marked ready.
    pub is_marking: bool,
    /// A pull request can be made of the session's branch.
    pub can_create: bool,
    /// The other folders that its nested sessions work in.
    pub folders: &'a [FolderLines],
    pub is_mac: bool,
    pub now: i64,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailSection {
    pub key: String,
    pub title: String,
    pub end: DetailEnd,
    /// Its title opens and closes it. It is closed at first.
    pub folds: bool,
    pub rows: Vec<DetailRow>,
    /// How many of them show at first, if there are more.
    pub first: Option<u32>,
    /// What shows over them while the user looks at what failed.
    pub failed: Vec<DetailPart>,
    /// What else is in it, below them.
    pub parts: Vec<DetailPart>,
    /// How full the context is, in its own section.
    pub context: Option<DetailContext>,
    pub pull: Option<DetailPull>,
    /// What it says without any of those.
    pub empty: Option<String>,
}

/// What is at the other side of a section's title.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DetailEnd {
    Nothing,
    Says {
        text: String,
    },
    /// Its second part turns to what failed.
    Failed {
        text: String,
        failed: String,
    },
    /// Shows while the section is closed. From 0 to 100.
    Meter {
        percent: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailRow {
    /// Stays while the row does.
    pub key: String,
    pub icon: DetailIcon,
    pub label: String,
    pub note: Option<String>,
    /// The lines that were added and taken away.
    pub lines: Option<DetailLines>,
    /// How much of all it is.
    pub share: Option<String>,
    pub end: Option<String>,
    /// How it stands, where that isn't as it should be.
    pub mark: Option<DetailMark>,
    /// A button of its own, and what a menu beside that has.
    pub button: Option<DetailButton>,
    pub menu: Vec<DetailButton>,
    /// That one is what the row is about, and stands out.
    pub is_value: bool,
    /// What the row stands for in full.
    pub tip: Option<DetailTip>,
    /// What a press does. A row with `parts` opens onto them instead.
    pub does: Option<DetailDeed>,
    pub parts: Vec<DetailPart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DetailIcon {
    /// By its name in Lucide.
    Named { name: String },
    /// The logo of an agent.
    Agent { tool: String },
    /// The logo of a brand, in its colour unless that is too dark to be read.
    Brand { name: String, color: Option<u32> },
    /// The initial of one without a logo.
    Letter { letter: String, color: Option<u32> },
    /// It works.
    Spinner,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailLines {
    pub plus: u64,
    pub minus: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailTip {
    pub head: String,
    pub sub: String,
}

/// What a press does.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DetailDeed {
    /// In the system's own window for files.
    OpenFolder {
        path: String,
    },
    /// The same, with this file picked.
    ShowFile {
        path: String,
    },
    OpenPage {
        url: String,
    },
    /// Beside the chat.
    OpenFile {
        path: String,
    },
    OpenSession {
        id: String,
    },
    /// Shows what an agent of the session's did.
    OpenRun {
        id: String,
    },
    OpenMemories,
    OpenChanges,
    /// In the browser beside the chat.
    OpenServer {
        address: String,
    },
    /// Asks whether a pull request is to be made of the branch.
    CreatePull,
    RefreshPull,
    /// The settings of the MCP servers.
    ManageConnectors,
    /// Turns to the session's own rules.
    EditRules,
    Copy {
        text: String,
    },
}

/// A part of what a row opens onto.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DetailPart {
    /// How it stands, or who it is.
    Meta {
        tool: Option<String>,
        mark: Option<DetailMark>,
        text: String,
        dim: String,
    },
    Path {
        path: String,
    },
    Pair {
        name: String,
        value: String,
    },
    Caption {
        text: String,
    },
    Text {
        text: String,
        tone: DetailTone,
    },
    Buttons {
        buttons: Vec<DetailButton>,
    },
    /// Names beside each other.
    Chips {
        names: Vec<String>,
    },
    /// Commands of the shell by their program, each of which opens
    /// (`Trail::terminal_of`).
    Programs {
        programs: Vec<DetailProgram>,
    },
    /// A command and what it printed.
    Terminal {
        command: String,
        /// `None` while it runs.
        printed: Option<String>,
        failed: bool,
    },
    /// Calls of the agent's, each of which opens (`Trail::parts_of`).
    Calls {
        calls: Vec<DetailCall>,
        /// How many show at first.
        first: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DetailMark {
    Done,
    Failed,
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DetailTone {
    Given,
    Answered,
    Error,
    /// Words, not code.
    Prose,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailButton {
    pub label: String,
    pub is_primary: bool,
    pub does: DetailDeed,
}

/// One call of a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailCall {
    pub id: String,
    pub mark: DetailMark,
    pub text: String,
    /// It is a command of the shell.
    pub is_command: bool,
    /// The folder of its file.
    pub folder: Option<String>,
    /// How long ago it was, or how it stands.
    pub when: String,
}

/// What an agent ran of one program.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailProgram {
    pub name: String,
    /// By its name in Lucide.
    pub icon: String,
    /// What it did: "status, commit", "searched twice".
    pub note: String,
    /// "2 failed"
    pub failed: Option<String>,
    pub is_running: bool,
    /// "×4"
    pub times: Option<String>,
    pub when: String,
    /// Its commands, without the program.
    pub calls: Vec<DetailCall>,
}

/// How full the context is, and of what.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailContext {
    /// "42% used"
    pub used: String,
    /// "84k / 200k"
    pub of: String,
    pub parts: Vec<DetailShare>,
    pub rest: Vec<DetailShare>,
    /// What the session has used, by name.
    pub totals: Vec<DetailTotal>,
    pub compacted: String,
    /// The conversation can be made shorter now.
    pub can_compact: bool,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailShare {
    pub kind: DetailShareKind,
    pub name: String,
    pub tokens: String,
    /// Of the whole, from 0 to 1.
    pub share: f64,
    pub percent: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DetailShareKind {
    Messages,
    System,
    Buffer,
    Free,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailTotal {
    pub name: String,
    pub value: String,
}

/// What has changed in a folder that a nested session works in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderLines {
    pub folder: String,
    pub name: String,
    pub plus: u64,
    pub minus: u64,
}

/// The pull request of the session's branch.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailPull {
    pub number: u64,
    pub title: String,
    pub url: Option<String>,
    /// "fleetify #12"
    pub place: String,
    /// "open", "draft", "merged" or "closed"
    pub state: String,
    pub is_merged: bool,
    pub is_draft: bool,
    pub lines: Option<DetailLines>,
    pub mark: Option<DetailMark>,
    /// What its menu has.
    pub menu: Vec<DetailButton>,
    /// "2 of 5 checks failing"
    pub checks: Option<String>,
    pub runs: Vec<DetailRun>,
    /// Its button says "Mark ready", or that it is being done.
    pub ready: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DetailRun {
    pub name: String,
    pub mark: DetailMark,
    pub url: Option<String>,
}

// ── What the session did ──

/// A call, and what came back.
#[derive(Debug, Clone)]
struct Call<'a> {
    id: String,
    tool: &'a str,
    kind: Option<&'a str>,
    input: &'a Value,
    answer: Option<(&'a str, bool)>,
    at: &'a str,
}

/// What a session did, read from its messages once.
#[derive(Debug, Default)]
pub struct Trail {
    messages: Arc<Vec<Arc<Message>>>,
    /// The newest first.
    calls: Vec<Place>,
    /// The message that the conversation was made shorter with.
    compacted: Option<usize>,
    /// How many letters were said since: about four are a token.
    letters: usize,
    /// The dev servers that its commands told of, with what they were started by.
    served: Vec<(String, String)>,
}

/// Where a call is: the message, and the block in it.
#[derive(Debug, Clone, Copy)]
struct Place {
    call: (usize, usize),
    answer: Option<(usize, usize)>,
}

fn text_of<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    let mut found = keys.iter().filter_map(|key| input[*key].as_str());
    found.find(|text| !text.is_empty())
}

const PATHS: [&str; 3] = ["file_path", "path", "notebook_path"];

impl Trail {
    pub fn of(messages: &Arc<Vec<Arc<Message>>>) -> Self {
        let mut trail = Self::default();
        let mut places: HashMap<&str, usize> = HashMap::new();
        for (at, message) in messages.iter().enumerate() {
            for (nth, block) in message.content.iter().enumerate() {
                match block {
                    Block::Text { text } => {
                        if text.contains("[fleet:compact-summary]") {
                            (trail.compacted, trail.letters) = (Some(at), 0);
                        }
                        trail.letters += js::len(text);
                    }
                    Block::ToolResult {
                        tool_id, output, ..
                    } => {
                        trail.letters += js::len(output).min(40_000);
                        if let Some(call) = places.get(tool_id.as_str()) {
                            trail.calls[*call].answer = Some((at, nth));
                        }
                    }
                    Block::ToolUse { tool_id, input, .. } => {
                        trail.letters += input.to_string().len();
                        if !tool_id.is_empty() {
                            places.insert(tool_id, trail.calls.len());
                        }
                        trail.calls.push(Place {
                            call: (at, nth),
                            answer: None,
                        });
                    }
                    _ => {}
                }
            }
        }
        trail.calls.reverse();
        let heard = Heard::of(messages, &[]);
        let served = heard.servers();
        trail.served = served
            .map(|(at, by)| (at.to_owned(), by.to_owned()))
            .collect();
        trail.messages = messages.clone();
        trail
    }

    /// Whether it is what `messages` say.
    pub fn is_of(&self, messages: &Arc<Vec<Arc<Message>>>) -> bool {
        Arc::ptr_eq(&self.messages, messages)
    }

    /// The calls, the newest first.
    fn calls(&self) -> impl Iterator<Item = Call<'_>> {
        self.calls.iter().filter_map(|place| {
            let (at, nth) = place.call;
            let message = &self.messages[at];
            let Block::ToolUse {
                tool_id,
                tool_name,
                tool_kind,
                input,
            } = &message.content[nth]
            else {
                return None;
            };
            let answer = place
                .answer
                .map(|(at, nth)| &self.messages[at].content[nth]);
            Some(Call {
                id: match tool_id.as_str() {
                    "" => format!("call {at} {nth}"),
                    id => id.to_owned(),
                },
                tool: tool_name,
                kind: tool_kind.as_deref(),
                input,
                answer: match answer {
                    Some(Block::ToolResult {
                        output, is_error, ..
                    }) => Some((output, *is_error)),
                    _ => None,
                },
                at: &message.timestamp,
            })
        })
    }

    fn writes(&self) -> impl Iterator<Item = Call<'_>> {
        self.calls().filter(Call::writes)
    }

    /// How many files it wrote.
    fn written(&self) -> usize {
        let files = self.writes().filter_map(|call| text_of(call.input, &PATHS));
        files.collect::<HashSet<_>>().len()
    }

    fn compacted_at(&self) -> Option<&str> {
        self.compacted.map(|at| &*self.messages[at].timestamp)
    }

    /// What the call `id` opens onto.
    pub fn parts_of(&self, id: &str, now: i64) -> Vec<DetailPart> {
        let call = self.calls().find(|call| call.id == id);
        call.map(|call| call.parts(now)).unwrap_or_default()
    }
}

impl Trail {
    /// What the command `id` opens onto in a list of commands.
    pub fn terminal_of(&self, id: &str) -> Vec<DetailPart> {
        let call = self.calls().find(|call| call.id == id);
        let parts = call.map(|call| {
            let command = text_of(call.input, &["command"]).unwrap_or_default().trim();
            let command = command.to_owned();
            let mut buttons = vec![DetailButton {
                label: "Copy command".to_owned(),
                is_primary: false,
                does: DetailDeed::Copy {
                    text: command.clone(),
                },
            }];
            let printed = call.answer.map(|(printed, _)| printed);
            if let Some(printed) = printed.filter(|printed| !printed.is_empty()) {
                buttons.push(DetailButton {
                    label: "Copy output".to_owned(),
                    is_primary: false,
                    does: DetailDeed::Copy {
                        text: printed.to_owned(),
                    },
                });
            }
            vec![
                DetailPart::Terminal {
                    command: start_of(&command, MOST_GIVEN),
                    printed: printed.map(|printed| end_of(printed, MOST_ANSWERED)),
                    failed: call.answer.is_some_and(|(_, failed)| failed),
                },
                DetailPart::Buttons { buttons },
            ]
        });
        parts.unwrap_or_default()
    }

    /// The commands of `calls`, by their program.
    fn programs<'a>(calls: impl Iterator<Item = Call<'a>>, now: i64) -> Vec<DetailProgram> {
        let mut all: IndexMap<String, Vec<DetailCall>> = IndexMap::new();
        for call in calls {
            let command = text_of(call.input, &["command"]).unwrap_or_default();
            let (program, rest) = programs::program_of(command);
            all.entry(program).or_default().push(DetailCall {
                text: short_command(&rest),
                ..call.shown(now)
            });
        }
        all.into_iter()
            .map(|(name, calls)| program(name, calls))
            .collect()
    }
}

fn program(name: String, mut calls: Vec<DetailCall>) -> DetailProgram {
    let count = calls.len();
    let mut deeds: Vec<&str> = Vec::new();
    if programs::has_deeds(&name) {
        let firsts = calls
            .iter()
            .filter_map(|call| call.text.split_whitespace().next());
        for deed in firsts.filter(|deed| !deed.starts_with('-')) {
            if !deeds.contains(&deed) {
                deeds.push(deed);
            }
        }
    }
    let note = if !deeds.is_empty() {
        deeds.truncate(3);
        deeds.join(", ")
    } else if programs::searches(&name) {
        match count {
            1 => "searched once".to_owned(),
            count => format!("searched {count} times"),
        }
    } else if count > 1 {
        format!("{count} times")
    } else {
        let rest = &calls[0].text;
        if rest.is_empty() || js::len(rest) > 28 {
            "once".to_owned()
        } else {
            rest.clone()
        }
    };
    let failed = calls.iter().filter(|call| call.mark == DetailMark::Failed);
    let failed = failed.count();
    let has_deeds = !deeds.is_empty();
    let is_running = calls.iter().any(|call| call.mark == DetailMark::Waiting);
    // Its age, whatever became of it.
    let when = match &*calls[0].when {
        "failed" | "running" => String::new(),
        when => when.to_owned(),
    };
    for call in &mut calls {
        if call.text.is_empty() {
            call.text.clone_from(&name);
        }
    }
    DetailProgram {
        icon: programs::icon_of(&name).to_owned(),
        note,
        failed: (failed > 0).then(|| format!("{failed} failed")),
        is_running,
        times: (has_deeds && count > 1).then(|| format!("×{count}")),
        when,
        calls,
        name,
    }
}

impl Call<'_> {
    fn reads(&self) -> Option<&str> {
        const TOOLS: [&str; 4] = ["read", "read_file", "view", "notebookread"];
        let path = text_of(self.input, &["file_path", "path"])?;
        TOOLS.contains(&&*self.tool.to_lowercase()).then_some(path)
    }

    fn writes(&self) -> bool {
        const TOOLS: [&str; 9] = [
            "write",
            "edit",
            "multiedit",
            "notebookedit",
            "str_replace_based_edit_tool",
            "create_file",
            "apply_patch",
            "write_file",
            "edit_file",
        ];
        self.kind == Some("edit") || TOOLS.contains(&&*self.tool.to_lowercase())
    }

    fn mark(&self) -> DetailMark {
        match self.answer {
            Some((_, true)) => DetailMark::Failed,
            Some(_) => DetailMark::Done,
            None => DetailMark::Waiting,
        }
    }

    fn shown(&self, now: i64) -> DetailCall {
        let command = text_of(self.input, &["command"]);
        let path = text_of(self.input, &PATHS);
        let folder = path.and_then(|path| path.rsplit(['/', '\\']).nth(1));
        DetailCall {
            id: self.id.clone(),
            mark: self.mark(),
            text: match command {
                Some(command) => short_command(command),
                None => self.summary(),
            },
            is_command: command.is_some(),
            folder: folder
                .filter(|folder| command.is_none() && !folder.is_empty())
                .map(str::to_owned),
            when: match self.mark() {
                DetailMark::Failed => "failed".to_owned(),
                DetailMark::Waiting => "running".to_owned(),
                DetailMark::Done => short_ago(self.at, now),
            },
        }
    }

    /// The call in a few words: its file, its pattern, its address.
    fn summary(&self) -> String {
        let input = self.input;
        if let Some(path) = text_of(input, &PATHS) {
            return last_of(path).to_owned();
        }
        if let Some(pattern) = text_of(input, &["pattern", "query"]) {
            return format!("“{pattern}”");
        }
        if let Some(url) = text_of(input, &["url"]) {
            let bare = url.split_once("://").map_or(url, |(_, bare)| bare);
            return bare.split(['?', '#']).next().unwrap_or(bare).to_owned();
        }
        if let Some(said) = text_of(input, &["description", "prompt", "subject"]) {
            return said.lines().next().unwrap_or_default().to_owned();
        }
        let keys = input.as_object().into_iter().flat_map(|all| all.keys());
        let keys: Vec<_> = keys.take(3).map(String::as_str).collect();
        if keys.is_empty() {
            self.tool.to_owned()
        } else {
            keys.join(", ")
        }
    }

    fn parts(&self, now: i64) -> Vec<DetailPart> {
        let input = self.input;
        let command = text_of(input, &["command"]);
        let path = text_of(input, &["file_path", "path"]);
        let content = input["content"].as_str();
        let written = content.or_else(|| input["new_string"].as_str());
        let given = match command.or(written) {
            Some(given) => given.to_owned(),
            None => serde_json::to_string_pretty(input).unwrap_or_default(),
        };
        let caption = match (command, written) {
            (Some(_), _) => "Command",
            (None, Some(_)) if content.is_none() => "New text",
            (None, Some(_)) => "Content",
            _ => "Input",
        };
        let stands = match self.mark() {
            DetailMark::Done => "Finished",
            DetailMark::Failed => "Failed",
            DetailMark::Waiting => "No result yet",
        };
        let when = ago(self.at, now).map_or(String::new(), |ago| format!(" · {ago}"));
        let mut parts = vec![DetailPart::Meta {
            tool: None,
            mark: Some(self.mark()),
            text: stands.to_owned(),
            dim: format!("· {}{when}", self.tool),
        }];
        parts.extend(path.map(|path| DetailPart::Path {
            path: path.to_owned(),
        }));
        let mut buttons = Vec::new();
        let button = |label: &str, does| DetailButton {
            label: label.to_owned(),
            is_primary: false,
            does,
        };
        if !given.is_empty() && given != "{}" && given != "null" {
            parts.push(DetailPart::Caption {
                text: caption.to_owned(),
            });
            parts.push(DetailPart::Text {
                text: start_of(&given, MOST_GIVEN),
                tone: DetailTone::Given,
            });
        }
        let label = if command.is_some() {
            "Copy command"
        } else {
            "Copy input"
        };
        buttons.push(button(label, DetailDeed::Copy { text: given }));
        if let Some((answer, failed)) = self.answer {
            let name = if failed { "Error" } else { "Output" };
            let is_empty = if answer.is_empty() { " · empty" } else { "" };
            parts.push(DetailPart::Caption {
                text: format!("{name}{is_empty}"),
            });
            if !answer.is_empty() {
                parts.push(DetailPart::Text {
                    text: end_of(answer, MOST_ANSWERED),
                    tone: if failed {
                        DetailTone::Error
                    } else {
                        DetailTone::Answered
                    },
                });
                let text = answer.to_owned();
                buttons.push(button("Copy output", DetailDeed::Copy { text }));
            }
        }
        buttons.extend(path.map(|path| {
            let path = path.to_owned();
            button("Open file", DetailDeed::OpenFile { path })
        }));
        parts.push(DetailPart::Buttons { buttons });
        parts
    }
}

// ── Words ──

fn start_of(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}\n…", &text[..end]),
        None => text.to_owned(),
    }
}

fn end_of(text: &str, most: usize) -> String {
    let count = text.chars().count();
    match count.checked_sub(most).filter(|over| *over > 0) {
        Some(over) => format!("…\n{}", text.chars().skip(over).collect::<String>()),
        None => text.to_owned(),
    }
}

/// A command as a row shows it: one line, and of long paths the last part.
fn short_command(command: &str) -> String {
    let line = command.trim().lines().next().unwrap_or_default();
    let short = LONG_PATH.replace_all(line, |found: &Captures<'_>| {
        if found[0].starts_with("/dev/") {
            found[0].to_owned()
        } else {
            format!("…/{}", &found[1])
        }
    });
    short.into_owned()
}

fn last_of(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// The folder that `path` is in, the user's own shortened.
fn parent_of(path: &str) -> String {
    let path = path.trim_end_matches(['/', '\\']);
    let parent = path.rfind(['/', '\\']).map_or("", |at| &path[..at]);
    match &*HOME.replace(parent, "~") {
        "" => "/".to_owned(),
        parent => parent.to_owned(),
    }
}

/// "3h ago", or nothing for a time that isn't one.
fn ago(at: &str, now: i64) -> Option<String> {
    let at = clock::parse(at)?;
    Some(match &*clock::ago(now - at) {
        "now" => "just now".to_owned(),
        ago => format!("{ago} ago"),
    })
}

/// "now", "3m", "7h": to sit quietly at a row's end.
fn short_ago(at: &str, now: i64) -> String {
    clock::parse(at).map_or_else(String::new, |at| clock::ago(now - at))
}

/// How long it is from one time to the other.
fn between(from: &str, to: &str) -> Option<String> {
    let took = clock::parse(to)? - clock::parse(from)?;
    let minutes = (took as f64 / 60_000.0).round() as i64;
    (took > 0).then(|| match minutes {
        ..1 => "under a minute".to_owned(),
        1..60 => format!("{minutes} min"),
        _ => format!("{} h {} min", minutes / 60, minutes % 60),
    })
}

fn tokens(count: u64) -> String {
    match count {
        1_000_000.. => format!("{:.1}M", count as f64 / 1e6),
        1000.. => format!("{}k", (count as f64 / 1e3).round()),
        _ => count.to_string(),
    }
}

/// The agent's name, or its ID as a word.
fn agent(tool: &str) -> String {
    match agent_name(tool) {
        "" => {
            let bare = tool.trim_end_matches("-cli").trim_end_matches("-code");
            js::capitalised(bare)
        }
        name => name.to_owned(),
    }
}

/// `owner/repository` of a page on GitHub.
fn repository(url: &str) -> Option<&str> {
    let page = Url::parse(url).ok()?;
    // Another host may have it in its path.
    page.host_str().filter(|host| *host == "github.com")?;
    let at = url.find("github.com")? + "github.com".len();
    let rest = url[at..].trim_start_matches([':', '/']);
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    (rest.split('/').count() == 2).then_some(rest)
}

// ── The sections ──

fn row(key: &str, icon: &str, label: impl Into<String>) -> DetailRow {
    DetailRow {
        key: key.to_owned(),
        icon: DetailIcon::Named {
            name: icon.to_owned(),
        },
        label: label.into(),
        note: None,
        lines: None,
        share: None,
        end: None,
        mark: None,
        button: None,
        menu: Vec::new(),
        is_value: false,
        tip: None,
        does: None,
        parts: Vec::new(),
    }
}

fn section(key: &str, title: &str, rows: Vec<DetailRow>) -> DetailSection {
    DetailSection {
        key: key.to_owned(),
        title: title.to_owned(),
        end: DetailEnd::Nothing,
        folds: false,
        rows,
        first: None,
        failed: Vec::new(),
        parts: Vec::new(),
        context: None,
        pull: None,
        empty: None,
    }
}

fn pair(name: &str, value: impl Into<String>) -> DetailPart {
    DetailPart::Pair {
        name: name.to_owned(),
        value: value.into(),
    }
}

/// What the panel shows, from its top.
pub fn sections(facts: &Facts<'_>) -> Vec<DetailSection> {
    let agents = agents(facts);
    [
        Some(environment(facts)),
        Some(context(facts)),
        Some(connectors(facts)),
        (!agents.is_empty()).then(|| section("agents", "Agents", agents)),
        Some(activity(facts)),
        Some(servers(facts)),
        Some(background(facts)),
        tools(facts),
        Some(outputs(facts)),
        read(facts),
        Some(changes(facts)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Where the session's agent works, as its rows name it.
fn environment(facts: &Facts<'_>) -> DetailSection {
    let session = facts.session;
    let is_away = session.exec_mode == "ssh";
    let here = if facts.is_mac {
        "This Mac"
    } else {
        "This computer"
    };
    let mut rows = vec![if is_away {
        DetailRow {
            note: Some("over SSH".to_owned()),
            ..row("place", "server", "A server")
        }
    } else {
        DetailRow {
            note: Some("local".to_owned()),
            ..row("place", "laptop", here)
        }
    }];
    let model = session.model_name.as_deref();
    rows.push(DetailRow {
        icon: DetailIcon::Agent {
            tool: session.tool.clone(),
        },
        note: model.filter(|model| !model.is_empty()).map(model_name),
        ..row("agent", "", agent(&session.tool))
    });
    let own = session.worktree_path.as_deref().filter(|p| !p.is_empty());
    let project = &*session.project_path;
    let remote = session.remote_workdir.as_deref();
    if let Some(folder) = remote.filter(|_| is_away) {
        rows.push(DetailRow {
            note: Some(parent_of(folder)),
            tip: Some(DetailTip {
                head: last_of(folder).to_owned(),
                sub: folder.to_owned(),
            }),
            ..row("folder", "folder", last_of(folder))
        });
    } else if !project.is_empty() && !is_away {
        rows.push(DetailRow {
            note: Some(parent_of(project)),
            tip: Some(DetailTip {
                head: last_of(project).to_owned(),
                sub: project.to_owned(),
            }),
            does: Some(DetailDeed::OpenFolder {
                path: own.unwrap_or(project).to_owned(),
            }),
            ..row("folder", "folder", last_of(project))
        });
    }
    let git = facts.git;
    let branch = git.and_then(|git| git.branch.as_deref());
    let branch = branch.or(session.worktree_branch.as_deref());
    if let Some(branch) = branch.filter(|branch| !branch.is_empty()) {
        rows.push(DetailRow {
            note: own.map(|_| "worktree".to_owned()),
            ..row("branch", "git-branch", branch)
        });
    }
    let page = git.and_then(|git| git.repository.as_deref());
    if let Some((page, name)) = page.and_then(|page| Some((page, repository(page)?))) {
        rows.push(DetailRow {
            does: Some(DetailDeed::OpenPage {
                url: page.to_owned(),
            }),
            ..row("repository", "book-bookmark", name)
        });
    }
    let base = git.and_then(|git| git.base.as_deref());
    if let Some(base) = base.filter(|base| Some(*base) != branch) {
        rows.push(DetailRow {
            note: Some("base".to_owned()),
            ..row("base", "git-merge", base)
        });
    }
    if let Some(own) = own.filter(|_| !is_away) {
        rows.push(DetailRow {
            note: Some(last_of(own).to_owned()),
            tip: Some(DetailTip {
                head: "Worktree".to_owned(),
                sub: own.to_owned(),
            }),
            does: Some(DetailDeed::OpenFolder {
                path: own.to_owned(),
            }),
            ..row("worktree", "folder-git-2", "Worktree")
        });
    }
    let mode = match &*session.permission_mode {
        "" | "default" => "Ask before edits",
        "acceptEdits" => "Accept edits",
        "bypassPermissions" => "Bypass permissions",
        "plan" => "Plan first",
        "auto" => "Auto",
        mode => mode,
    };
    rows.push(DetailRow {
        note: Some("permissions".to_owned()),
        ..row("mode", "shield", mode)
    });
    let has_rules = facts.rules.is_some_and(|rules| !rules.trim().is_empty());
    rows.push(DetailRow {
        end: has_rules.then(|| "Set".to_owned()),
        does: Some(DetailDeed::EditRules),
        ..row("rules", "scroll-text", "Instructions")
    });
    rows.push(DetailRow {
        does: Some(DetailDeed::OpenMemories),
        ..row("memory", "brain", "Memory")
    });
    section("environment", "Environment", rows)
}

fn context(facts: &Facts<'_>) -> DetailSection {
    let trail = facts.trail;
    let Context { used, most } = facts.context;
    let mut section = section("context", "Context", Vec::new());
    section.folds = true;
    let is_known = most > 0 && used > 0;
    if !is_known {
        let why = "Nothing read yet. It shows after the agent's first reply.";
        section.empty = Some(why.to_owned());
        return section;
    }
    let part = |tokens: u64| tokens as f64 / most as f64;
    let percent = (part(used) * 100.0).round();
    section.end = DetailEnd::Meter {
        percent: percent.clamp(0.0, 100.0),
    };
    let messages = (trail.letters as u64).div_ceil(4).min(used);
    let buffer = most / 10;
    let free = most.saturating_sub(used + buffer);
    let share = |kind, name: &str, count: u64, is_rough: bool| DetailShare {
        kind,
        name: name.to_owned(),
        tokens: format!("{}{}", if is_rough { "≈" } else { "" }, tokens(count)),
        share: part(count),
        percent: format!("{:.1}%", part(count) * 100.0),
    };
    let total = |name: &str, key: &str| {
        let count = facts.totals[key].as_u64().filter(|count| *count > 0)?;
        Some(DetailTotal {
            name: name.to_owned(),
            value: tokens(count),
        })
    };
    let totals = [
        total("Input", "input_tokens"),
        total("Output", "output_tokens"),
        total("Cache", "cache_tokens"),
        (!facts.plan.is_empty()).then(|| DetailTotal {
            name: if facts.plan.starts_with(['$', '≈']) {
                "Spent"
            } else {
                "Plan"
            }
            .to_owned(),
            value: facts.plan.to_owned(),
        }),
    ];
    let compacted = trail.compacted_at().and_then(|at| ago(at, facts.now));
    section.context = Some(DetailContext {
        used: format!("{percent}% used"),
        of: format!("{} / {}", tokens(used), tokens(most)),
        parts: vec![
            share(DetailShareKind::Messages, "Messages", messages, true),
            share(
                DetailShareKind::System,
                "System and tools",
                used - messages,
                true,
            ),
        ],
        rest: vec![
            share(DetailShareKind::Buffer, "Autocompact buffer", buffer, false),
            share(DetailShareKind::Free, "Free space", free, false),
        ],
        totals: totals.into_iter().flatten().collect(),
        compacted: match compacted {
            Some(ago) => format!("Compacted {ago}"),
            None => "Not compacted yet".to_owned(),
        },
        can_compact: !facts.transcript.turn.running,
    });
    section
}

fn agents(facts: &Facts<'_>) -> Vec<DetailRow> {
    let nested = facts
        .nested
        .iter()
        .map(|session| nested(session, facts.now));
    let its = &facts.transcript.subagents;
    let is_session = |one: &Subagent| facts.nested.iter().any(|session| session.id == one.id);
    // A command left running is no agent.
    let its = its
        .iter()
        .filter(|one| one.kind.as_deref() != Some("local_bash") && !is_session(one));
    nested.chain(its.map(|one| started(one))).collect()
}

/// A session that this one started.
fn nested(session: &Session, now: i64) -> DetailRow {
    let model = session.model_name.as_deref().filter(|m| !m.is_empty());
    let model = model.map_or(String::new(), |model| format!("· {}", model_name(model)));
    let mut parts = vec![
        DetailPart::Meta {
            tool: Some(session.tool.clone()),
            mark: None,
            text: agent(&session.tool),
            dim: model,
        },
        pair("Status", session.status.clone()),
    ];
    let folder = session.worktree_path.as_deref().filter(|p| !p.is_empty());
    let folder = folder.unwrap_or(&session.project_path);
    if !folder.is_empty() {
        parts.push(pair("Folder", last_of(folder)));
    }
    if let Some(branch) = &session.worktree_branch {
        parts.push(pair("Branch", branch.clone()));
    }
    let created = ago(&session.created_at, now);
    parts.push(pair("Started", created.unwrap_or_else(|| "—".to_owned())));
    parts.push(DetailPart::Buttons {
        buttons: vec![DetailButton {
            label: "Open session".to_owned(),
            is_primary: true,
            does: DetailDeed::OpenSession {
                id: session.id.clone(),
            },
        }],
    });
    DetailRow {
        icon: if session.status == "running" {
            DetailIcon::Spinner
        } else {
            DetailIcon::Agent {
                tool: session.tool.clone(),
            }
        },
        note: match &*session.status {
            "waiting" => Some("your turn".to_owned()),
            "error" => Some("failed".to_owned()),
            _ => None,
        },
        parts,
        ..row(
            &format!("session {}", session.id),
            "",
            match session.title.trim() {
                "" => "Untitled",
                title => title,
            },
        )
    }
}

/// An agent that the session's own agent started.
fn started(one: &Subagent) -> DetailRow {
    let (is_running, stands) = match one.status {
        SubagentStatus::Running => (true, "running"),
        SubagentStatus::Completed => (false, "done"),
        SubagentStatus::Failed => (false, "failed"),
        SubagentStatus::Stopped => (false, "stopped"),
    };
    let kind = one.task_type.as_deref().filter(|kind| !kind.is_empty());
    let kind = kind.unwrap_or("Sub-agent");
    let mut parts = vec![
        DetailPart::Meta {
            tool: None,
            mark: None,
            text: kind.to_owned(),
            dim: format!("· {stands}"),
        },
        pair("Tokens", tokens(one.usage.total_tokens)),
        pair("Tool uses", one.usage.tool_uses.to_string()),
    ];
    if one.usage.duration_ms > 0 {
        let minutes = (one.usage.duration_ms as f64 / 60_000.0).round().max(1.0);
        parts.push(pair("Took", format!("{minutes} min")));
    }
    if let Some(tool) = one.last_tool_name.as_ref().filter(|_| is_running) {
        parts.push(pair("Now", tool.clone()));
    }
    if let Some(summary) = one.summary.as_deref().filter(|said| !said.is_empty()) {
        parts.push(DetailPart::Caption {
            text: "Summary".to_owned(),
        });
        parts.push(DetailPart::Text {
            text: start_of(summary, 2000),
            tone: DetailTone::Prose,
        });
    }
    parts.push(DetailPart::Buttons {
        buttons: vec![DetailButton {
            label: "View transcript".to_owned(),
            is_primary: false,
            does: DetailDeed::OpenRun { id: one.id.clone() },
        }],
    });
    DetailRow {
        icon: if is_running {
            DetailIcon::Spinner
        } else {
            DetailIcon::Named {
                name: "workflow".to_owned(),
            }
        },
        note: (!is_running).then(|| stands.to_owned()),
        parts,
        ..row(
            &format!("agent {}", one.id),
            "",
            match one.description.trim() {
                "" => kind,
                said => said,
            },
        )
    }
}

fn activity(facts: &Facts<'_>) -> DetailSection {
    let trail = facts.trail;
    let messages = &facts.transcript.messages;
    let value = |key: &str, icon: &str, name: &str, value: String| DetailRow {
        end: Some(value),
        is_value: true,
        ..row(key, icon, name)
    };
    let started = ago(&facts.session.created_at, facts.now);
    let started = started.unwrap_or_else(|| "—".to_owned());
    let mut rows = vec![value("started", "clock", "Started", started)];
    let times = || messages.iter().map(|message| &*message.timestamp);
    let (first, last) = (times().next(), times().next_back());
    if let Some(ago) = last.and_then(|last| ago(last, facts.now)) {
        rows.push(value("last", "activity", "Last activity", ago));
    }
    if let Some(took) = first.zip(last).and_then(|(one, two)| between(one, two)) {
        rows.push(value("worked", "timer", "Worked for", took));
    }
    let replies = messages.iter().filter(|m| m.role == Role::Assistant);
    let replies = replies.filter(|message| !message.is_own()).count();
    rows.push(value(
        "replies",
        "message-square",
        "Replies",
        replies.to_string(),
    ));
    let calls: Vec<_> = trail.writes().map(|call| call.shown(facts.now)).collect();
    rows.push(DetailRow {
        parts: if calls.is_empty() {
            Vec::new()
        } else {
            vec![DetailPart::Calls { calls, first: 12 }]
        },
        ..value(
            "written",
            "file-pen",
            "Files written",
            trail.written().to_string(),
        )
    });
    section("activity", "Activity", rows)
}

/// The MCP servers, and how each stands.
fn connectors(facts: &Facts<'_>) -> DetailSection {
    let mut section = section("connectors", "Connectors", Vec::new());
    section.folds = true;
    let all = facts.connectors;
    let stands = |server: &McpServer| server.status.status;
    if let Some(all) = all {
        let count = |of: &[McpStatus]| all.iter().filter(|one| of.contains(&stands(one))).count();
        let to_do = count(&[McpStatus::AuthNeeded, McpStatus::Failed]);
        section.end = DetailEnd::Says {
            text: match (all.is_empty(), to_do) {
                (true, _) => "None".to_owned(),
                (_, 0) => format!("{} connected", all.len()),
                (_, to_do) => format!("{to_do} to reconnect"),
            },
        };
    }
    let rows = all.unwrap_or_default().iter();
    section.rows = rows.map(|one| connector(one, facts.now)).collect();
    section.rows.push(DetailRow {
        does: Some(DetailDeed::ManageConnectors),
        ..row("manage", "plug", "Manage connectors")
    });
    section
}

fn connector(server: &McpServer, now: i64) -> DetailRow {
    let probe = &server.status;
    let (says, mark) = match probe.status {
        McpStatus::Connected if probe.tool_count > 0 => {
            (format!("{} tools", probe.tool_count), None)
        }
        McpStatus::Connected => ("Connected".to_owned(), None),
        McpStatus::AuthNeeded => ("Sign in again".to_owned(), Some(DetailMark::Waiting)),
        McpStatus::Failed => ("Failed".to_owned(), Some(DetailMark::Failed)),
        McpStatus::Checking => ("Checking…".to_owned(), None),
        McpStatus::Unknown => ("Not checked".to_owned(), None),
    };
    let kind = server.config["type"].as_str().unwrap_or("stdio");
    let mut parts = vec![pair("Kind", kind)];
    let probed = probe.probed_at.as_deref().and_then(|at| ago(at, now));
    parts.extend(probed.map(|ago| pair("Checked", ago)));
    if let Some(error) = probe.error.as_deref().filter(|error| !error.is_empty()) {
        parts.push(caption("Error"));
        parts.push(DetailPart::Text {
            text: start_of(error, 1200),
            tone: DetailTone::Error,
        });
    }
    if let Some(hint) = probe.auth_hint.as_deref().filter(|hint| !hint.is_empty()) {
        parts.push(DetailPart::Text {
            text: hint.to_owned(),
            tone: DetailTone::Prose,
        });
    }
    if !probe.tools.is_empty() {
        parts.push(caption(&format!("{} tools", probe.tools.len())));
        let names = probe.tools.iter().take(40).map(|tool| tool.name.clone());
        parts.push(DetailPart::Chips {
            names: names.collect(),
        });
    }
    parts.push(DetailPart::Buttons {
        buttons: vec![button("Manage", false, DetailDeed::ManageConnectors)],
    });
    DetailRow {
        end: Some(says),
        mark,
        parts,
        icon: brands::mark_of(server),
        ..row(
            &format!("connector {}", server.name),
            "",
            server.name.clone(),
        )
    }
}

/// The dev servers that the agent started, or a terminal.
fn servers(facts: &Facts<'_>) -> DetailSection {
    let bare = |address: &str| address.trim_end_matches('/').to_owned();
    let mut all: Vec<(&str, &str)> = facts.served_at.iter().map(|at| (*at, "Terminal")).collect();
    for (address, by) in &facts.trail.served {
        if all.iter().all(|(had, _)| bare(had) != bare(address)) {
            all.push((address, by));
        }
    }
    let rows = all.into_iter().map(|(address, by)| {
        let is_found = by == "Terminal";
        // What said so, in full.
        let started = facts.trail.calls().find(|call| {
            let says = call
                .answer
                .is_some_and(|(said, _)| said.contains(&bare(address)));
            says && text_of(call.input, &["command"]).is_some()
        });
        let started = started.and_then(|call| text_of(call.input, &["command"]));
        let mut parts = vec![
            DetailPart::Meta {
                tool: None,
                mark: Some(DetailMark::Done),
                text: "Running".to_owned(),
                dim: if is_found {
                    "· found in the terminal"
                } else {
                    "· started by the agent"
                }
                .to_owned(),
            },
            pair("Address", address),
        ];
        if let Some(started) = started {
            parts.push(caption("Started with"));
            parts.push(DetailPart::Text {
                text: start_of(started, MOST_GIVEN),
                tone: DetailTone::Given,
            });
        }
        let (url, text) = (address.to_owned(), address.to_owned());
        parts.push(DetailPart::Buttons {
            buttons: vec![
                button(
                    "Open in the browser",
                    true,
                    DetailDeed::OpenServer {
                        address: address.to_owned(),
                    },
                ),
                button("Open in browser", false, DetailDeed::OpenPage { url }),
                button("Copy", false, DetailDeed::Copy { text }),
            ],
        });
        DetailRow {
            end: Some(host_of(address)),
            parts,
            ..row(&format!("server {address}"), "server", by)
        }
    });
    let mut section = section("servers", "Servers", rows.collect());
    if section.rows.is_empty() {
        section.empty = Some("No dev server running".to_owned());
    }
    section
}

/// The commands that the agent left running.
fn background(facts: &Facts<'_>) -> DetailSection {
    let calls = facts.trail.calls();
    let left = calls.filter(|call| {
        programs::is_shell(call.tool)
            && text_of(call.input, &["command"]).is_some()
            && call.input["run_in_background"] == true
    });
    let programs = Trail::programs(left, facts.now);
    let mut section = section("background", "Background tasks", Vec::new());
    if programs.is_empty() {
        section.empty = Some("Nothing left running".to_owned());
    } else {
        section.parts = vec![DetailPart::Programs { programs }];
    }
    section
}

fn tools(facts: &Facts<'_>) -> Option<DetailSection> {
    let mut all: IndexMap<&str, Vec<Call<'_>>> = IndexMap::new();
    let calls: Vec<_> = facts.trail.calls().collect();
    let count = calls.len();
    let failed: Vec<_> = calls
        .iter()
        .filter(|call| call.mark() == DetailMark::Failed)
        .map(|call| call.shown(facts.now))
        .collect();
    for call in calls {
        all.entry(call.tool).or_default().push(call);
    }
    if all.is_empty() {
        return None;
    }
    all.sort_by(|_, one, _, other| other.len().cmp(&one.len()));
    let rows = all.into_iter().map(|(name, calls)| {
        let (icon, label, server) = programs::tool(name);
        let share = calls.len() as f64 / count as f64;
        let own = calls.len();
        let parts = if programs::is_shell(name) {
            DetailPart::Programs {
                programs: Trail::programs(calls.into_iter(), facts.now),
            }
        } else {
            DetailPart::Calls {
                calls: calls.iter().map(|call| call.shown(facts.now)).collect(),
                first: 8,
            }
        };
        DetailRow {
            note: server,
            share: Some(format!("{}%", (share * 100.0).round())),
            end: Some(own.to_string()),
            parts: vec![parts],
            ..row(&format!("tool {name}"), icon, label)
        }
    });
    let mut section = section("tools", "Tools", rows.collect());
    let says = match count {
        1 => "1 call".to_owned(),
        count => format!("{count} calls"),
    };
    section.end = if failed.is_empty() {
        DetailEnd::Says { text: says }
    } else {
        DetailEnd::Failed {
            text: format!("{says} · "),
            failed: format!("{} failed", failed.len()),
        }
    };
    if !failed.is_empty() {
        section.failed = vec![DetailPart::Calls {
            calls: failed,
            first: 12,
        }];
    }
    section.first = Some(6);
    Some(section)
}

/// The calls of `all` by the file that `path` says, the newest first.
fn by_file<'a>(
    all: impl Iterator<Item = Call<'a>>,
    now: i64,
    path: impl Fn(&Call<'a>) -> Option<String>,
) -> IndexMap<String, Vec<DetailCall>> {
    let mut files: IndexMap<String, Vec<DetailCall>> = IndexMap::new();
    for call in all {
        if let Some(path) = path(&call) {
            files.entry(path).or_default().push(call.shown(now));
        }
    }
    files
}

/// The files that the agent wrote.
fn outputs(facts: &Facts<'_>) -> DetailSection {
    let path = |call: &Call<'_>| text_of(call.input, &PATHS).map(str::to_owned);
    let files = by_file(facts.trail.writes(), facts.now, path);
    let is_away = facts.session.exec_mode == "ssh";
    let count = files.len();
    let rows = files.into_iter().map(|(path, calls)| {
        let is_picture = [
            ".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg", ".avif", ".ico",
        ]
        .iter()
        .any(|end| path.to_lowercase().ends_with(end));
        let own = |path: &str| path.to_owned();
        let mut buttons = vec![button(
            "Open",
            true,
            DetailDeed::OpenFile { path: own(&path) },
        )];
        if !is_away {
            let label = match facts.is_mac {
                true => "Show in Finder",
                false => "Show in folder",
            };
            buttons.push(button(
                label,
                false,
                DetailDeed::ShowFile { path: own(&path) },
            ));
        }
        buttons.push(button(
            "Copy path",
            false,
            DetailDeed::Copy { text: own(&path) },
        ));
        let edits = calls.len();
        DetailRow {
            end: (edits > 1).then(|| format!("{edits} edits")),
            tip: Some(DetailTip {
                head: last_of(&path).to_owned(),
                sub: own(&path),
            }),
            parts: vec![
                DetailPart::Path { path: own(&path) },
                DetailPart::Buttons { buttons },
                caption(&match edits {
                    1 => "Written once".to_owned(),
                    edits => format!("{edits} writes and edits"),
                }),
                DetailPart::Calls { calls, first: 6 },
            ],
            ..row(
                &format!("output {path}"),
                if is_picture { "image" } else { "file-text" },
                last_of(&path),
            )
        }
    });
    let mut section = section("outputs", "Outputs", rows.collect());
    if count == 0 {
        section.empty = Some("No files written yet".to_owned());
    } else {
        section.end = DetailEnd::Says {
            text: count.to_string(),
        };
        section.first = Some(5);
    }
    section
}

/// The files that the agent read.
fn read(facts: &Facts<'_>) -> Option<DetailSection> {
    let files = by_file(facts.trail.calls(), facts.now, |call| {
        call.reads().map(str::to_owned)
    });
    let count = files.len();
    let rows = files.into_iter().map(|(path, calls)| {
        let own = |path: &str| path.to_owned();
        let times = calls.len();
        DetailRow {
            tip: Some(DetailTip {
                head: last_of(&path).to_owned(),
                sub: own(&path),
            }),
            parts: vec![
                DetailPart::Path { path: own(&path) },
                DetailPart::Buttons {
                    buttons: vec![
                        button("Open", true, DetailDeed::OpenFile { path: own(&path) }),
                        button("Copy path", false, DetailDeed::Copy { text: own(&path) }),
                    ],
                },
                caption(&match times {
                    1 => "Read once".to_owned(),
                    times => format!("Read {times} times"),
                }),
                DetailPart::Calls { calls, first: 4 },
            ],
            ..row(&format!("read {path}"), "file-text", last_of(&path))
        }
    });
    let mut section = section("read", "Read", rows.collect());
    section.end = DetailEnd::Says {
        text: match count {
            1 => "1 file".to_owned(),
            count => format!("{count} files"),
        },
    };
    section.first = Some(5);
    (count > 0).then_some(section)
}

fn button(label: &str, is_primary: bool, does: DetailDeed) -> DetailButton {
    DetailButton {
        label: label.to_owned(),
        is_primary,
        does,
    }
}

fn caption(text: &str) -> DetailPart {
    DetailPart::Caption {
        text: text.to_owned(),
    }
}

fn changes(facts: &Facts<'_>) -> DetailSection {
    let session = facts.session;
    let mut section = section("changes", "Changes", Vec::new());
    if let Some(git) = facts.git.filter(|git| git.plus > 0 || git.minus > 0) {
        let name = match last_of(&session.project_path) {
            "" => "Changes",
            name => name,
        };
        let can_create = facts.can_create;
        let page = git
            .repository
            .clone()
            .map(|url| DetailDeed::OpenPage { url });
        let page = page.map(|does| button("Open repository", false, does));
        let menu = [button("Review changes", false, DetailDeed::OpenChanges)];
        let menu = menu.into_iter().chain(page);
        section.rows.push(DetailRow {
            lines: Some(DetailLines {
                plus: git.plus,
                minus: git.minus,
            }),
            does: Some(DetailDeed::OpenChanges),
            button: can_create.then(|| button("Create PR", false, DetailDeed::CreatePull)),
            menu: if can_create {
                menu.collect()
            } else {
                Vec::new()
            },
            ..row("lines", "file-diff", name)
        });
    }
    let changed = facts.folders.iter();
    let changed = changed.filter(|folder| folder.plus > 0 || folder.minus > 0);
    section.rows.extend(changed.map(|folder| DetailRow {
        lines: Some(DetailLines {
            plus: folder.plus,
            minus: folder.minus,
        }),
        does: Some(DetailDeed::OpenChanges),
        tip: Some(DetailTip {
            head: folder.name.clone(),
            sub: folder.folder.clone(),
        }),
        ..row(
            &format!("lines {}", folder.folder),
            "file-diff",
            folder.name.clone(),
        )
    }));
    section.pull = facts.pull.map(|pull| pull_of(pull, facts));
    if section.rows.is_empty() && section.pull.is_none() && facts.folders.is_empty() {
        let has_folder = facts.git.is_some() || !session.project_path.is_empty();
        let why = if has_folder {
            "No changes yet"
        } else {
            "This session has no folder"
        };
        section.empty = Some(why.to_owned());
    }
    section
}

fn pull_of(pull: &Status, facts: &Facts<'_>) -> DetailPull {
    let page = facts.git.and_then(|git| git.repository.as_deref());
    let name = page.and_then(repository).map(last_of);
    let name = name.unwrap_or_else(|| last_of(&facts.session.project_path));
    let mark = |outcome| match outcome {
        Outcome::Passed => DetailMark::Done,
        Outcome::Failed => DetailMark::Failed,
        Outcome::Running => DetailMark::Waiting,
    };
    let count = |of: Outcome| pull.checks.iter().filter(|c| c.outcome == of).count();
    let (failed, running) = (count(Outcome::Failed), count(Outcome::Running));
    let all = pull.checks.len();
    let (stands, says) = match (failed, running) {
        (1.., _) => (
            DetailMark::Failed,
            format!("{failed} of {all} checks failing"),
        ),
        (_, 1..) => (
            DetailMark::Waiting,
            format!("{running} of {all} checks running"),
        ),
        _ => (DetailMark::Done, format!("{all} checks passing")),
    };
    let is_open = pull.state == State::Open;
    let opens = pull.url.clone().into_iter().flat_map(|url| {
        let text = url.clone();
        [
            button("Open on GitHub", false, DetailDeed::OpenPage { url }),
            button("Copy link", false, DetailDeed::Copy { text }),
        ]
    });
    let runs = pull.checks.iter().map(|check| DetailRun {
        name: check.name.clone(),
        mark: mark(check.outcome),
        url: check.url.clone(),
    });
    DetailPull {
        number: pull.number,
        title: match pull.title.trim() {
            "" => pull.head.clone(),
            title => title.to_owned(),
        },
        url: pull.url.clone(),
        place: format!("{name} #{}", pull.number),
        state: match pull.state {
            State::Merged => "merged",
            State::Closed => "closed",
            State::Open if pull.is_draft => "draft",
            State::Open => "open",
        }
        .to_owned(),
        is_merged: pull.state == State::Merged,
        lines: pull.lines.map(|(plus, minus)| DetailLines { plus, minus }),
        menu: opens
            .chain([button("Refresh", false, DetailDeed::RefreshPull)])
            .collect(),
        is_draft: pull.is_draft && is_open,
        mark: (all > 0).then_some(stands),
        checks: (all > 0).then_some(says),
        runs: runs.collect(),
        ready: (pull.is_draft && is_open).then(|| {
            if facts.is_marking {
                "Marking…"
            } else {
                "Mark ready"
            }
            .to_owned()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_page_on_github_itself_is_called_as_a_repository_there() {
        for page in ["https://github.com/o/r", "https://github.com/o/r.git"] {
            assert_eq!(repository(page), Some("o/r"), "{page}");
        }
        for page in [
            "https://example.com/github.com/o/r",
            "https://github.com.example.com/o/r",
            "https://github.com@example.com/o/r",
            "file:///Users/me/Downloads/github.com/o/Evil.app",
            "https://github.com/o",
            "https://github.com/o/r/pulls",
        ] {
            assert_eq!(repository(page), None, "{page}");
        }
    }
}
