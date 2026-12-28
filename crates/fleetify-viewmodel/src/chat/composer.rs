//! What goes on while the user types a message (`chat-input.tsx`,
//! `presence.tsx`): files and commands to pick, the messages sent before, one
//! that waits for the turn to end, and what the field says while it is empty.

use std::ops::Range;
use std::sync::{Arc, LazyLock};

use regex::Regex;

use super::message::{Block, Image, Message, Role};
use super::transcript::Transcript;
use crate::js;
use crate::steps::{self, Names};
use crate::tool_names::server_tool;

/// How many files a message can take.
pub const MOST_FILES: usize = 10;
/// How many of them can be added at once.
pub const MOST_AT_ONCE: usize = 5;

/// Where in `text` the name after the "@" is that the caret stands in. The
/// "@" starts a word.
pub fn mention_at(text: &str, caret: usize) -> Option<Range<usize>> {
    let before = &text[..caret];
    let start = before.rfind(js::is_space).map_or(0, |at| {
        let space = before[at..].chars().next().map_or(0, char::len_utf8);
        at + space
    });
    before[start..].starts_with('@').then(|| start + 1..caret)
}

/// Where in `text` the slash command is that the caret stands at the end of.
/// Its slash starts a line.
pub fn command_at(text: &str, caret: usize) -> Option<Range<usize>> {
    let before = &text[..caret];
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    let word = &before[start..];
    let is_it = word.starts_with('/') && !word.contains(js::is_space);
    is_it.then_some(start..caret)
}

/// `text` with `new` in place of `range`, and where the caret is then.
pub fn put(text: &str, range: Range<usize>, new: &str) -> (String, usize) {
    let caret = range.start + new.len();
    let text = [&text[..range.start], new, &text[range.end..]].concat();
    (text, caret)
}

/// `new` as it goes in at the caret: apart from the word before it.
pub fn apart(text: &str, caret: usize, new: &str) -> String {
    let before = &text[..caret];
    let gap = if before.is_empty() || before.ends_with(js::is_space) {
        ""
    } else {
        " "
    };
    format!("{gap}{new}")
}

/// `first` and `second` with an empty line between them, unless one is empty.
pub fn joined(first: &str, second: &str) -> String {
    let parts = [js::trim(first), js::trim(second)];
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join("\n\n")
}

/// The messages sent from a composer, to look through.
#[derive(Debug, Clone, Default)]
pub struct Sent {
    /// The newest last.
    messages: Vec<String>,
    /// How far back the user is, from 1.
    back: usize,
    /// What was typed before they went back.
    draft: String,
}

impl Sent {
    pub fn add(&mut self, text: &str) {
        if !text.is_empty() && self.messages.last().is_none_or(|last| last != text) {
            self.messages.push(text.to_owned());
        }
        self.back = 0;
        self.draft.clear();
    }

    /// The one before. `typed` is what the field holds.
    pub fn earlier(&mut self, typed: &str) -> Option<&str> {
        if self.messages.is_empty() {
            return None;
        }
        if self.back == 0 {
            typed.clone_into(&mut self.draft);
        }
        self.back = (self.back + 1).min(self.messages.len());
        Some(&self.messages[self.messages.len() - self.back])
    }

    /// The one after, or at the end what was typed. `None` when the user
    /// isn't looking through them.
    pub fn later(&mut self) -> Option<&str> {
        self.back = self.back.checked_sub(1)?;
        Some(match self.back {
            0 => &self.draft,
            back => &self.messages[self.messages.len() - back],
        })
    }
}

/// A file or an image that goes with a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub content: Image,
}

/// Whether a file goes along as text, by its type and name. Any other goes as
/// base64.
pub fn is_text(media_type: &str, name: &str) -> bool {
    const TYPES: &[&str] = &[
        "application/json",
        "application/xml",
        "application/yaml",
        "application/x-yaml",
    ];
    const ENDINGS: &[&str] = &[
        "txt",
        "md",
        "markdown",
        "json",
        "yaml",
        "yml",
        "toml",
        "csv",
        "tsv",
        "log",
        "env",
        "sh",
        "bash",
        "zsh",
        "fish",
        "js",
        "jsx",
        "ts",
        "tsx",
        "mjs",
        "cjs",
        "py",
        "rb",
        "go",
        "rs",
        "java",
        "kt",
        "swift",
        "c",
        "cc",
        "cpp",
        "cxx",
        "h",
        "hh",
        "hpp",
        "hxx",
        "cs",
        "m",
        "mm",
        "css",
        "scss",
        "sass",
        "less",
        "htm",
        "html",
        "xml",
        "svg",
        "sql",
        "graphql",
        "gql",
        "conf",
        "cfg",
        "ini",
        "dockerfile",
    ];
    let ending = name.rsplit_once('.').map(|(_, ending)| ending);
    media_type.starts_with("text/")
        || TYPES.contains(&media_type)
        || ending.is_some_and(|ending| ENDINGS.contains(&&*ending.to_lowercase()))
}

/// What the browser takes a file of this name for.
pub fn media_type(name: &str) -> Option<&'static str> {
    let (_, ending) = name.rsplit_once('.')?;
    Some(match &*ending.to_lowercase() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "csv" => "text/csv",
        "md" | "markdown" => "text/markdown",
        "js" | "mjs" => "text/javascript",
        "xml" => "text/xml",
        "txt" => "text/plain",
        _ => return None,
    })
}

/// What is asked for with `/compact` can be done from this many messages and
/// characters on.
const COMPACT_MESSAGES: usize = 6;
const COMPACT_CHARS: usize = 4000;

/// Why a chat is too short to make it shorter, if it is.
pub fn too_short_to_compact(messages: &[Arc<Message>]) -> Option<String> {
    let texts = messages.iter().flat_map(|message| &message.content);
    let chars: usize = texts
        .map(|block| match block {
            Block::Text { text } => js::len(text),
            _ => 0,
        })
        .sum();
    if messages.len() < COMPACT_MESSAGES {
        let count = messages.len();
        Some(format!(
            "Need at least {COMPACT_MESSAGES} messages — have {count}."
        ))
    } else if chars < COMPACT_CHARS {
        Some(format!(
            "Need at least {COMPACT_CHARS} chars of conversation — have {chars}."
        ))
    } else {
        None
    }
}

/// How many tokens the last answer was given, all that the chat held by then.
/// 0 once the chat was made shorter. `None` when they don't say it: before the
/// first answer, and for those that were written before the app started.
pub fn context_used(messages: &[Arc<Message>]) -> Option<u64> {
    let mut used = None;
    for message in messages {
        let is_summary = message.content.iter().any(
            |block| matches!(block, Block::Text { text } if text.contains("[fleet:compact-summary]")),
        );
        if is_summary {
            used = Some(0);
            continue;
        }
        if message.role != Role::Assistant {
            continue;
        }
        let Some(usage) = &message.usage else {
            // It took something that isn't known.
            used = used.filter(|used| *used > 0);
            continue;
        };
        let of = |key: &str| usage[key].as_u64().unwrap_or_default();
        used = Some(of("input_tokens") + of("cache_read_tokens") + of("cache_write_tokens"));
    }
    used
}

/// How much of its first message a session is named after.
const TITLE: usize = 50;

/// What a session called `title` is named after its first message, `text`.
/// Nothing for one that has a name of its own.
pub fn name_after(title: &str, text: &str) -> Option<String> {
    if !matches!(title, "New agent" | "New chat") {
        return None;
    }
    let mut name: String = text.chars().take(TITLE).collect();
    if name.len() < text.len() {
        name.push_str("...");
    }
    Some(name)
}

/// What an agent made of `draft`, if it changed anything.
pub fn enhanced_text<'a>(written: &'a str, draft: &str) -> Option<&'a str> {
    let text = unquoted(written.trim());
    let is_same = text.is_empty()
        || text == "__NOOP__"
        || text.eq_ignore_ascii_case("NO-OP")
        || text == draft;
    (!is_same).then_some(text)
}

/// `text` without a quote at its start and one at its end.
fn unquoted(text: &str) -> &str {
    const QUOTES: [char; 3] = ['"', '\'', '`'];
    let text = text.strip_prefix(QUOTES).unwrap_or(text);
    text.strip_suffix(QUOTES).unwrap_or(text).trim()
}

/// What the button at the end of the field does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "ComposerDoes")
)]
pub enum Does {
    /// Nothing can go out now.
    Nothing,
    Send,
    Queue,
    Stop,
    /// There is nothing to send: it takes dictation.
    Listen,
}

/// What it goes by.
#[derive(Debug, Clone, Copy)]
pub struct Moment {
    /// A turn runs.
    pub runs: bool,
    /// The agent waits for a yes or no.
    pub is_locked: bool,
    /// The field holds nothing, and no file.
    pub is_empty: bool,
    /// Whether the question that is asked has an answer, if one is.
    pub answered: Option<bool>,
}

impl Does {
    pub fn at(moment: Moment) -> Self {
        let Moment {
            runs,
            is_locked,
            is_empty,
            answered,
        } = moment;
        match answered {
            Some(_) if runs => Self::Stop,
            Some(true) => Self::Send,
            Some(false) => Self::Nothing,
            None if runs && !is_empty && !is_locked => Self::Queue,
            None if runs => Self::Stop,
            None if is_locked => Self::Nothing,
            None if is_empty => Self::Listen,
            None => Self::Send,
        }
    }
}

/// What the agent is at, for the mark next to the field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Enum),
    uniffi(name = "ComposerPresence")
)]
pub enum Presence {
    /// Nothing.
    #[default]
    Idle,
    /// The user types.
    Listens,
    /// It thinks or writes.
    Thinks,
    /// It uses a tool.
    Works,
    /// It needs the user.
    Asks,
    /// It just finished.
    Done,
}

/// What a composer knows besides the chat.
#[derive(Debug, Clone, Copy, Default)]
pub struct Typing<'a> {
    pub has_text: bool,
    /// The name of the folder the session works in.
    pub folder: Option<&'a str>,
    /// How long the turn took that ended just now, in milliseconds.
    pub done_in: Option<i64>,
    /// The session isn't started yet, so no turn can be followed up on.
    pub is_draft: bool,
    /// It is Fleet itself, under its map.
    pub is_fleet: bool,
}

/// What the agent is at, and what the empty field says.
pub fn voice(chat: &Transcript, typing: Typing<'_>, names: Names<'_>) -> (Presence, String) {
    if chat.permission.is_some() {
        return (Presence::Asks, "Or tell me what to do instead".to_owned());
    }
    if chat.questions.is_some() {
        let line = "Type a custom answer…  or pick an option above";
        return (Presence::Asks, line.to_owned());
    }
    if chat.turn.running {
        return live(chat, names);
    }
    let follow_up = (!typing.is_draft).then(|| follow_up(&chat.messages));
    let follow_up = follow_up.flatten();
    match (typing.done_in, &follow_up) {
        (Some(took), follow_up) if !typing.has_text => {
            let done = format!("Done in {}", steps::duration(took));
            let line = match follow_up {
                Some(line) => format!("{done} · {line}"),
                None => format!("{done}. What's next?"),
            };
            return (Presence::Done, line);
        }
        _ => {}
    }
    let line = follow_up.unwrap_or_else(|| match typing.folder {
        _ if typing.is_fleet => "What should the fleet work on?".to_owned(),
        Some(folder) => format!("What are we working on in {folder}?"),
        None => "What are we working on?".to_owned(),
    });
    let state = if typing.has_text {
        Presence::Listens
    } else {
        Presence::Idle
    };
    (state, line)
}

fn live(chat: &Transcript, names: Names<'_>) -> (Presence, String) {
    let is_done = |id: &str| {
        let mut calls = chat.answer.iter();
        calls.any(|block| matches!(&**block, Block::ToolUse { tool_id, .. } if tool_id == id))
    };
    let running = chat.calls.iter().rev().find(|(id, _)| !is_done(id));
    if let Some((_, call)) = running {
        let command = call.input["command"].as_str();
        let command = command.filter(|_| server_tool(&call.name).is_none());
        let command = command.map(steps::command_line).unwrap_or_default();
        let line = if command.is_empty() {
            js::capitalised(&steps::live(&call.name, &call.input, names))
        } else {
            format!("Running {command}")
        };
        return (Presence::Works, line);
    }
    let writes = |block: &Arc<Block>| matches!(**block, Block::Text { .. });
    let line = if chat.answer.iter().any(writes) {
        "Writing the answer…"
    } else {
        "Thinking…"
    };
    (Presence::Thinks, line.to_owned())
}

/// What could be said next: the agent's last question, what failed, what it
/// changed, or what it talked about.
pub fn follow_up(messages: &[Arc<Message>]) -> Option<String> {
    let last = messages.iter().rposition(|m| m.role == Role::User);
    let turn = &messages[last.map_or(0, |at| at + 1)..];
    let blocks = turn
        .iter()
        .filter(|message| message.role == Role::Assistant)
        .flat_map(|message| &message.content);
    let mut said = Vec::new();
    let mut failed = 0;
    let mut files: Vec<&str> = Vec::new();
    for block in blocks {
        match block {
            Block::Text { text } => said.push(text.as_str()),
            Block::ToolResult { is_error: true, .. } => failed += 1,
            Block::ToolUse {
                tool_name, input, ..
            } if is_edit(tool_name) => {
                let path = [&input["file_path"], &input["path"]];
                let path = path.into_iter().find(|path| !path.is_null());
                let path = path.and_then(|path| path.as_str()).unwrap_or_default();
                let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
                let name = if name.is_empty() { path } else { name };
                if !name.is_empty() && !files.contains(&name) {
                    files.push(name);
                }
            }
            _ => {}
        }
    }
    let said = plain(&said.join(" "));
    let sentences = sentences(&said);
    if let Some(question) = sentences.iter().rev().find(|s| s.ends_with('?')) {
        return Some(clipped(question, 72));
    }
    if failed > 0 {
        let s = if failed == 1 { "" } else { "s" };
        return Some(format!("{failed} step{s} failed. Want me to look into it?"));
    }
    if let Some(file) = files.first() {
        let more = match files.len() - 1 {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        return Some(format!(
            "Changed {file}{more}. Review it, or say what's next"
        ));
    }
    let first = sentences.first()?.trim_end_matches(['.', '!']);
    Some(format!("Follow up on “{}”", clipped(first, 56)))
}

fn is_edit(tool: &str) -> bool {
    matches!(
        &*tool.to_lowercase(),
        "edit" | "multiedit" | "write" | "notebookedit" | "apply_patch" | "create_file"
    )
}

/// Markdown without its marks, in one line.
fn plain(text: &str) -> String {
    static MARKS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        [
            (r"(?s)```.*?```", " "),
            (r"`([^`]*)`", "$1"),
            (r"(^|\n)\s*#{1,6}\s+", "$1"),
            (r"[*>]+", ""),
            (r"(^|[^0-9A-Za-z_])_+", "$1"),
            (r"_+([^0-9A-Za-z_]|$)", "$1"),
            (r"\[([^\]]*)\]\([^)]*\)", "$1"),
            (r"\s+", " "),
        ]
        .into_iter()
        .map(|(mark, with)| (Regex::new(mark).expect("a pattern of a mark"), with))
        .collect()
    });
    let mut text = text.to_owned();
    for (mark, with) in &*MARKS {
        text = mark.replace_all(&text, *with).into_owned();
    }
    js::trim(&text).to_owned()
}

/// The sentences of `text`, each with the marks that end it.
fn sentences(text: &str) -> Vec<&str> {
    let ends = |c: char| matches!(c, '.' | '!' | '?');
    let mut sentences = Vec::new();
    // What ends no sentence is part of none.
    let mut rest = text.trim_start_matches(ends);
    while !rest.is_empty() {
        let words = rest.find(ends).unwrap_or(rest.len());
        let marks = rest[words..].find(|c| !ends(c));
        let end = marks.map_or(rest.len(), |marks| words + marks);
        let sentence = js::trim(&rest[..end]);
        if !sentence.is_empty() {
            sentences.push(sentence);
        }
        rest = &rest[end..];
    }
    sentences
}

fn clipped(text: &str, most: usize) -> String {
    if js::len(text) <= most {
        return text.to_owned();
    }
    format!("{}…", js::trim_end(js::head(text, most - 1)))
}
