//! What the agent of a session remembers
//! (`workspace/panes/memories-view.tsx`): the notes that Fleetify keeps for the
//! project, the agent's own, and the files with its instructions.

use std::sync::LazyLock;

use fleetify_client::protocol::{AgentMemory, InstructionFile, MemoryFile, ProjectNote};
use regex::Regex;

use crate::clock;
use crate::steps::shorten_paths;

/// From more of them on they can be searched.
const FEW: usize = 4;
pub const TITLE_HINT: &str = "Title";
pub const TEXT_HINT: &str = "What should the agent remember?";
pub const SEARCH_HINT: &str = "Search memories";
pub const NOTHING: &str = "Nothing remembered yet";
pub const NOTHING_TEXT: &str = "Notes the agent saves, its own memory files and the project's \
                                CLAUDE.md or AGENTS.md show up here.";
const TOO_LONG: &str = "Too long to edit here. Open the file to change it.";

/// What is known of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Memories {
    /// `None` until they were read once.
    pub notes: Option<Vec<ProjectNote>>,
    pub agent: AgentMemory,
    pub is_loading: bool,
    /// What didn't work, in words for the user.
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MemoryKind {
    /// Kept by Fleetify, with a title.
    Note,
    /// The agent's own.
    Own,
    Instructions,
}

/// The colour of the word beside a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MemoryTone {
    Plain,
    Amber,
    Blue,
    Green,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MemoryCard {
    pub kind: MemoryKind,
    /// The note's ID, or the file's path.
    pub key: String,
    pub title: String,
    /// A word beside that.
    pub tag: Option<String>,
    pub tone: MemoryTone,
    /// What a closed card shows of the text.
    pub peek: Option<String>,
    /// Who saved it, where and when.
    pub about: String,
    /// All of it, to read and to edit. It is Markdown but for a note's.
    pub text: String,
    /// What stands under the text.
    pub under: Option<String>,
    pub can_edit: bool,
    pub can_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MemorySection {
    pub title: String,
    pub hint: Option<String>,
    pub cards: Vec<MemoryCard>,
}

/// What shows of them while they are searched for something.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MemoriesLook {
    pub sections: Vec<MemorySection>,
    /// They were read once.
    pub is_read: bool,
    pub is_loading: bool,
    /// There is nothing at all.
    pub is_empty: bool,
    pub can_search: bool,
    pub trouble: Option<String>,
    /// Says that nothing matches the search.
    pub no_match: Option<String>,
}

impl Memories {
    pub fn look(&self, query: &str, now: i64) -> MemoriesLook {
        let total = self.notes.as_ref().map_or(0, Vec::len)
            + self.agent.entries.len()
            + self.agent.instructions.len();
        // Few of them have no field to search in.
        let can_search = total > FEW;
        let query = if can_search { query.trim() } else { "" };
        let searched = query.to_lowercase();
        let has = |texts: &[&str]| {
            let mut texts = texts.iter();
            searched.is_empty() || texts.any(|text| text.to_lowercase().contains(&searched))
        };
        let notes = self.notes.iter().flatten();
        let notes = notes.filter(|note| has(&[&note.title, &note.content]));
        let notes: Vec<_> = notes.map(|note| of_note(note, now)).collect();
        let own = self.agent.entries.iter().filter(|file| {
            let description = file.description.as_deref().unwrap_or_default();
            let kind = file.kind.as_deref().unwrap_or_default();
            has(&[&file.name, description, &file.body, kind])
        });
        let own: Vec<_> = own.map(|file| of_own(file, now)).collect();
        let files = self.agent.instructions.iter();
        let files = files.filter(|file| has(&[&file.path, &file.content]));
        let files: Vec<_> = files.map(|file| of_instructions(file, now)).collect();
        let sections = [
            (
                "Saved in Fleetify",
                Some(
                    "Shared by this project’s sessions. The agent saves here with remember, and \
                     you can too."
                        .to_owned(),
                ),
                notes,
            ),
            (
                "Claude’s memory",
                self.agent.memory_dir.as_deref().map(shorten_paths),
                own,
            ),
            (
                "Instructions",
                Some("The files the agent reads before it starts.".to_owned()),
                files,
            ),
        ];
        let sections: Vec<_> = sections
            .into_iter()
            .filter(|(_, _, cards)| !cards.is_empty())
            .map(|(title, hint, cards)| MemorySection {
                title: title.to_owned(),
                hint,
                cards,
            })
            .collect();
        let has_no_match = !searched.is_empty() && sections.is_empty() && total > 0;
        MemoriesLook {
            is_read: self.notes.is_some(),
            is_loading: self.is_loading,
            is_empty: self.notes.is_some() && total == 0,
            can_search,
            trouble: self.trouble.clone(),
            no_match: has_no_match.then(|| format!("Nothing matches “{}”", query)),
            sections,
        }
    }
}

fn ago(at: Option<i64>, now: i64) -> Option<String> {
    let ago = clock::ago(now - at?);
    Some(if ago == "now" {
        "just now".to_owned()
    } else {
        format!("{ago} ago")
    })
}

fn joined(parts: impl IntoIterator<Item = Option<String>>) -> String {
    let parts = parts.into_iter().flatten().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(" · ")
}

fn of_note(note: &ProjectNote, now: i64) -> MemoryCard {
    let who = match &*note.created_by {
        "agent" => "Agent",
        "user" => "You",
        name => name,
    };
    MemoryCard {
        kind: MemoryKind::Note,
        key: note.id.clone(),
        title: note.title.clone(),
        tag: note.from_other_session.then(|| "Other session".to_owned()),
        tone: MemoryTone::Plain,
        peek: Some(note.content.clone()),
        about: joined([
            Some(who.to_owned()),
            ago(clock::parse(&note.created_at), now),
        ]),
        text: note.content.clone(),
        under: None,
        can_edit: true,
        can_delete: true,
    }
}

fn of_own(file: &MemoryFile, now: i64) -> MemoryCard {
    let description = file.description.as_deref().filter(|text| !text.is_empty());
    let kind = file.kind.as_deref().filter(|kind| !kind.is_empty());
    let too_long = file.truncated.then(|| TOO_LONG.to_owned());
    MemoryCard {
        kind: MemoryKind::Own,
        key: file.path.clone(),
        title: description.unwrap_or(&file.name).to_owned(),
        tag: kind.map(str::to_owned),
        tone: match kind {
            Some("feedback") => MemoryTone::Amber,
            Some("user") => MemoryTone::Blue,
            Some("reference") => MemoryTone::Green,
            _ => MemoryTone::Plain,
        },
        peek: None,
        about: joined([Some(file.file.clone()), ago(file.modified, now)]),
        text: file.body.clone(),
        under: Some(joined([Some(shorten_paths(&file.path)), too_long])),
        can_edit: !file.truncated,
        can_delete: true,
    }
}

fn of_instructions(file: &InstructionFile, now: i64) -> MemoryCard {
    let is_users = file.scope == "user";
    let mut parts = file.path.rsplit(['/', '\\']);
    let name = parts.next().filter(|name| !name.is_empty());
    let name = name.unwrap_or(&file.path);
    let is_inside = name == "CLAUDE.md" && parts.next() == Some(".claude") && !is_users;
    let lines = if file.content.is_empty() {
        0
    } else {
        file.content.split('\n').count()
    };
    let s = if lines == 1 { "" } else { "s" };
    MemoryCard {
        kind: MemoryKind::Instructions,
        key: file.path.clone(),
        title: if is_inside {
            ".claude/CLAUDE.md".to_owned()
        } else {
            name.to_owned()
        },
        tag: Some(
            if is_users {
                "All projects"
            } else {
                "This project"
            }
            .to_owned(),
        ),
        tone: if is_users {
            MemoryTone::Blue
        } else {
            MemoryTone::Plain
        },
        peek: None,
        about: joined([
            Some(shorten_paths(&file.path)),
            Some(format!("{lines} line{s}")),
            ago(file.modified, now),
        ]),
        text: file.content.clone(),
        under: file.truncated.then(|| TOO_LONG.to_owned()),
        can_edit: !file.truncated,
        can_delete: false,
    }
}

/// The file of one of the agent's notes with another text. What stands before
/// that stays.
pub fn with_body(file: &str, body: &str) -> String {
    static FRONT: LazyLock<Regex> = LazyLock::new(|| {
        let front = Regex::new(r"\A---\r?\n[\s\S]*?\r?\n---\r?\n?");
        front.expect("a constant pattern is valid")
    });
    let front = FRONT.find(file).map_or("", |front| front.as_str());
    let ends = if front.is_empty() || front.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    format!("{front}{ends}{}\n", body.trim_end())
}

/// The list of the agent's notes without the one in `file`, or nothing if it
/// isn't in there.
pub fn without_note(index: &str, file: &str) -> Option<String> {
    let link = format!("({file})");
    let kept: Vec<_> = index
        .split('\n')
        .filter(|line| !line.contains(&link))
        .collect();
    let kept = kept.join("\n");
    (kept != index).then_some(kept)
}
