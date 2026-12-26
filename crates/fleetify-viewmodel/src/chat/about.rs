//! What opens from the mark next to the field (`presence.tsx`): what the agent
//! did in this chat, how often the user was here lately, and what to ask next.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use fleetify_client::protocol::Session;
use regex::Regex;
use serde_json::Value;

use super::message::{Block, Message, Role};
use super::reading::compact_summary;
use super::transcript::Transcript;
use crate::clock;
use crate::routines::Zone;
use crate::steps::{self, icon, Line, Names};

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;
/// How many days the row shows, today last.
const DAYS: i64 = 14;

/// How often the user was here lately.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "PresenceCardLately")
)]
pub struct Lately {
    /// How much went on in each of the last 14 days, today last: from 0, for
    /// nothing, to 4.
    pub days: Vec<u8>,
    /// How many days in a row it is by now.
    pub streak: u32,
    /// The sessions, their projects and the messages of the last 7 days.
    pub sessions: u32,
    pub projects: u32,
    pub prompts: u32,
    /// All sessions there are.
    pub all: u32,
}

impl Lately {
    /// Counts `sessions`, and `prompted`: when the user wrote, in the chats
    /// that were open.
    pub fn of<'a>(
        sessions: impl IntoIterator<Item = &'a Session>,
        prompted: &[i64],
        now: i64,
        zone: Zone,
    ) -> Self {
        let day = |at: i64| (at + zone(at)).div_euclid(DAY);
        let a_week_ago = now - 7 * DAY;
        let mut on: HashMap<i64, u32> = HashMap::new();
        let mut lately = Self::default();
        let mut projects = HashSet::new();
        for session in sessions {
            lately.all += 1;
            let accessed = session.last_accessed.as_deref();
            let times = [Some(&*session.created_at), accessed];
            let times = times.map(|time| time.and_then(clock::parse));
            for time in times.into_iter().flatten() {
                *on.entry(day(time)).or_default() += 1;
            }
            if times.into_iter().flatten().any(|time| time >= a_week_ago) {
                lately.sessions += 1;
                if !session.project_path.is_empty() {
                    projects.insert(&*session.project_path);
                }
            }
        }
        lately.projects = projects.len() as u32;
        for time in prompted {
            *on.entry(day(*time)).or_default() += 1;
            lately.prompts += u32::from(*time >= a_week_ago);
        }
        let count = |back: i64| on.get(&(day(now) - back)).copied().unwrap_or_default();
        // Today may not have started yet.
        let first = i64::from(count(0) == 0);
        lately.streak = (first..365).take_while(|back| count(*back) > 0).count() as u32;
        let counts: Vec<_> = (0..DAYS).rev().map(count).collect();
        let most = counts.iter().copied().max().unwrap_or_default().max(1);
        lately.days = counts
            .into_iter()
            .map(|count| (count * 4).div_ceil(most) as u8)
            .collect();
        lately
    }
}

/// What the card says the agent is at, where the field says `says`.
pub fn says<'a>(chat: &Transcript, says: &'a str) -> &'a str {
    // There the field asks for an answer.
    if chat.permission.is_none() && chat.questions.is_some() {
        return "I have a question for you.";
    }
    says
}

/// A number of this chat, with what belongs to it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "PresenceCardTile")
)]
pub struct Tile {
    pub name: String,
    pub value: String,
    pub more: Option<String>,
    /// Whether `more` is nothing good.
    pub is_bad: bool,
}

/// A file, and how often the agent read or changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "PresenceCardFile")
)]
pub struct Touched {
    pub file: String,
    pub times: u32,
}

/// Something the agent did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "PresenceCardStep")
)]
pub struct Did {
    /// The icon's name in Lucide.
    pub icon: String,
    pub line: String,
}

/// What the agent did in a chat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "uniffi",
    derive(uniffi::Record),
    uniffi(name = "PresenceCardWork")
)]
pub struct Work {
    pub tiles: Vec<Tile>,
    /// The files it touched most.
    pub touched: Vec<Touched>,
    /// The last things it did, the last one first.
    pub recent: Vec<Did>,
    /// What could be asked next.
    pub ideas: Vec<String>,
    /// How often the user wrote.
    pub prompts: u32,
}

/// What else the card knows of the chat.
#[derive(Clone, Copy)]
pub struct About<'a> {
    /// How full its context is, in percent. 0 when that isn't known.
    pub context: u64,
    /// When its session was made. None for one that isn't started yet.
    pub created_at: Option<&'a str>,
    pub now: i64,
    pub names: Names<'a>,
}

#[derive(Default)]
struct Sums<'a> {
    prompts: u32,
    replies: u32,
    steps: u32,
    failed: u32,
    commands: u32,
    tests: u32,
    agents: u32,
    changed: HashSet<&'a str>,
    /// In the order they were first touched.
    touched: Vec<(&'a str, u32)>,
    added: usize,
    removed: usize,
    worked: i64,
    longest: i64,
    thought: i64,
    tokens_in: u64,
    tokens_out: u64,
    cached: u64,
}

impl Work {
    pub fn of(messages: &[Arc<Message>], about: About<'_>) -> Self {
        let mut sums = Sums::default();
        let mut calls = Vec::new();
        for message in messages {
            match message.role {
                Role::User => sums.prompts += 1,
                Role::Assistant => sums.add(message, &mut calls, about.names),
                Role::System => {}
            }
        }
        sums.time(messages);
        let recent = calls.iter().rev().take(3).map(|(tool, kind, input)| Did {
            icon: icon(tool, *kind, input).to_owned(),
            line: Line::of(tool, input, about.names).summary(),
        });
        let recent = recent.collect();
        let last = match (sums.prompts, sums.changed.len()) {
            (0, _) => "What can you do here?",
            (_, 0) => "What should we do next?",
            _ => "Review what you changed",
        };
        let first = match sums.prompts {
            0 => [
                "Look around this project and tell me what it does",
                "Find something worth fixing",
            ],
            _ => ["Continue where we left off", "What did we change so far?"],
        };
        let tiles = sums.tiles(about);
        let mut touched = sums.touched;
        touched.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
        let touched = touched.into_iter().take(3).map(|(file, times)| Touched {
            file: file.to_owned(),
            times,
        });
        Self {
            tiles,
            touched: touched.collect(),
            recent,
            ideas: first.into_iter().chain([last]).map(str::to_owned).collect(),
            prompts: sums.prompts,
        }
    }

    /// Something to be glad about.
    pub fn milestone(&self, lately: &Lately) -> String {
        if lately.streak >= 2 {
            return format!("{} days in a row with Fleetify", lately.streak);
        }
        if self.prompts >= 10 {
            return format!("{} prompts in this chat", self.prompts);
        }
        if lately.all > 1 {
            return format!("{} sessions since you started", lately.all);
        }
        "Your first session together".to_owned()
    }
}

type Call<'a> = (&'a str, Option<&'a str>, &'a Value);

impl<'a> Sums<'a> {
    /// Counts a message of the agent's.
    fn add(&mut self, message: &'a Message, calls: &mut Vec<Call<'a>>, names: Names<'_>) {
        self.replies += 1;
        let took = message.duration_ms.unwrap_or_default();
        self.worked += took;
        self.longest = self.longest.max(took);
        if let Some(usage) = &message.usage {
            let of = |key: &str| usage[key].as_u64().unwrap_or_default();
            self.cached = self.cached.max(of("cache_read_tokens"));
            if compact_summary(message).is_none() {
                self.tokens_in += of("input_tokens");
                self.tokens_out += of("output_tokens");
            }
        }
        for block in &message.content {
            match block {
                Block::Thinking { duration_ms, .. } => {
                    self.thought += duration_ms.unwrap_or_default();
                }
                Block::ToolResult { is_error, .. } => self.failed += u32::from(*is_error),
                Block::ToolUse {
                    tool_name,
                    tool_kind,
                    input,
                    ..
                } => {
                    self.call(tool_name, input, names);
                    calls.push((tool_name, tool_kind.as_deref(), input));
                }
                _ => {}
            }
        }
    }

    fn call(&mut self, tool: &str, input: &'a Value, names: Names<'_>) {
        static TESTS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\btest|jest|vitest|pytest").expect("a valid pattern")
        });
        self.steps += 1;
        let path = input["file_path"].as_str().or(input["path"].as_str());
        let file = path.and_then(|path| path.rsplit(['/', '\\']).next());
        let file = file.filter(|file| !file.is_empty());
        if let Some(file) = file {
            match self.touched.iter_mut().find(|(known, _)| *known == file) {
                Some((_, times)) => *times += 1,
                None => self.touched.push((file, 1)),
            }
        }
        match (&*tool.to_lowercase(), file) {
            (
                "edit" | "multiedit" | "write" | "notebookedit" | "apply_patch"
                | "str_replace_editor" | "create_file",
                Some(file),
            ) => {
                self.changed.insert(file);
                let line = Line::of(tool, input, names);
                self.added += line.added.unwrap_or_default();
                self.removed += line.removed.unwrap_or_default();
            }
            ("bash" | "shell" | "powershell" | "exec_command", _) => {
                self.commands += 1;
                let command = steps::text_of(&input["command"]);
                self.tests += u32::from(TESTS.is_match(&command));
            }
            ("task" | "agent" | "dispatch_to_agent", _) => self.agents += 1,
            _ => {}
        }
    }

    /// Finds how long the agent worked by when it was written to and when it
    /// answered last: most messages don't say how long they took.
    fn time(&mut self, messages: &[Arc<Message>]) {
        let (mut whole, mut longest) = (0, 0);
        let mut turn: Option<(i64, i64)> = None;
        let mut end = |turn: Option<(i64, i64)>| {
            let took = turn.map_or(0, |(from, to)| (to - from).max(0));
            whole += took;
            longest = longest.max(took);
        };
        for message in messages {
            let Some(at) = clock::parse(&message.timestamp) else {
                continue;
            };
            match (message.role, &mut turn) {
                (Role::User, _) => end(turn.replace((at, at))),
                (Role::Assistant, Some((_, to))) => *to = at,
                _ => {}
            }
        }
        end(turn);
        self.worked = self.worked.max(whole);
        self.longest = self.longest.max(longest);
    }

    fn tiles(&self, about: About<'_>) -> Vec<Tile> {
        const SECOND: i64 = 1000;
        let mut tiles = Vec::new();
        let mut tile = |name: &str, value: String, more: Option<String>| {
            tiles.push(Tile {
                name: name.to_owned(),
                value,
                more,
                is_bad: false,
            });
        };
        let some = |count: u32, what: &str| {
            let s = if count == 1 { "" } else { "s" };
            (count > 0).then(|| format!("{count} {what}{s}"))
        };
        let replies = (self.replies > 0).then(|| format!("{} replies", self.replies));
        tile("Prompts", self.prompts.to_string(), replies);
        let went = match (self.failed, self.steps) {
            (0, 0) => None,
            (0, _) => Some("none failed".to_owned()),
            (failed, _) => Some(format!("{failed} failed")),
        };
        tile("Steps", self.steps.to_string(), went);
        let lines = (self.added > 0 || self.removed > 0)
            .then(|| format!("+{} −{}", self.added, self.removed));
        tile("Files changed", self.changed.len().to_string(), lines);
        if self.commands > 0 {
            let tests = some(self.tests, "test run");
            tile("Commands", self.commands.to_string(), tests);
        }
        if self.worked >= SECOND {
            let each = match self.prompts {
                0 => 0,
                prompts => self.worked / i64::from(prompts),
            };
            let each = (each >= SECOND).then(|| format!("~{} each", steps::duration(each)));
            tile("Working time", steps::duration(self.worked), each);
        }
        if self.longest >= SECOND {
            let thought =
                (self.thought > 0).then(|| format!("{} thinking", steps::duration(self.thought)));
            tile("Longest turn", steps::duration(self.longest), thought);
        }
        if self.tokens_in + self.tokens_out > 0 {
            let written =
                (self.tokens_out > 0).then(|| format!("{} written", tokens(self.tokens_out)));
            tile("Tokens", tokens(self.tokens_in + self.tokens_out), written);
        }
        if about.context > 0 {
            let cached = (self.cached > 0).then(|| format!("{} cached", tokens(self.cached)));
            tile("Context", format!("{}%", about.context), cached);
        }
        if let Some(made) = about.created_at.and_then(clock::parse) {
            let agents = some(self.agents, "sub-agent");
            tile("Together", since(about.now - made), agents);
        }
        if self.failed > 0 {
            tiles[1].is_bad = true;
        }
        tiles
    }
}

/// How long a session has been there: "4m", "3h 5m", "12d".
fn since(elapsed: i64) -> String {
    let minutes = (elapsed + MINUTE / 2).div_euclid(MINUTE).max(0);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours @ 1..24, minutes) => format!("{hours}h {minutes}m"),
        (hours, _) => format!("{}d", hours / 24),
    }
}

fn tokens(count: u64) -> String {
    match count {
        0..1000 => count.to_string(),
        1000..1_000_000 => format!("{:.1}k", count as f64 / 1e3),
        _ => format!("{:.1}M", count as f64 / 1e6),
    }
}
