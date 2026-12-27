//! What happened across the fleet, newest first (`activityOf` in
//! `fleet-commands.ts`).

use std::cmp::Reverse;

use super::face::{calls, is_plan, target, verb};
use super::layout::NodeState;
use crate::chat::{StepStatus, Transcript};
use crate::{clock, js};

const MOST: usize = 60;
/// How many of an agent's steps are listed, so a busy one doesn't crowd the
/// others out.
const STEPS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Needs,
    Failed,
    Done,
    Step,
    Started,
}

/// A line of the feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub session: String,
    /// In Unix milliseconds.
    pub at: i64,
    pub kind: EntryKind,
    pub text: String,
}

/// What a chat has for the feed. Worked out anew when the chat changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Trail {
    /// The latest steps, oldest first.
    steps: Vec<(i64, EntryKind, String)>,
    /// When its last message came, and the user's last.
    pub last_at: Option<i64>,
    pub asked_at: Option<i64>,
}

impl Trail {
    pub fn of(chat: &Transcript) -> Self {
        let calls = calls(chat);
        let steps = calls.iter().filter(|call| !is_plan(call.name));
        let mut steps: Vec<_> = steps
            .rev()
            .take(STEPS)
            .map(|call| {
                let text = format!("{} {}", verb(call.name), target(call.input));
                let kind = match call.status {
                    StepStatus::Errored => EntryKind::Failed,
                    _ => EntryKind::Step,
                };
                let at = call.ended_at.unwrap_or(call.started_at);
                (at, kind, js::trim(&text).to_owned())
            })
            .collect();
        steps.reverse();
        let time = |text: &str| clock::parse(text).filter(|at| *at != 0);
        let last = chat.messages.last();
        let mut asked = chat.messages.iter();
        let asked = asked.rfind(|message| message.role == crate::chat::Role::User);
        Self {
            steps,
            last_at: last.and_then(|message| time(&message.timestamp)),
            asked_at: asked.and_then(|message| time(&message.timestamp)),
        }
    }
}

/// A session, for the feed.
pub struct Source<'a> {
    pub id: &'a str,
    /// In Unix milliseconds.
    pub created_at: i64,
    pub state: NodeState,
    pub trail: Option<&'a Trail>,
}

pub fn feed<'a>(sources: impl IntoIterator<Item = Source<'a>>) -> Vec<Entry> {
    let mut entries = Vec::new();
    for source in sources {
        let mut tell = |at: i64, kind: EntryKind, text: &str| {
            entries.push(Entry {
                session: source.id.to_owned(),
                at,
                kind,
                text: text.to_owned(),
            });
        };
        tell(source.created_at, EntryKind::Started, "started");
        for (at, kind, text) in source.trail.iter().flat_map(|trail| &trail.steps) {
            tell(*at, *kind, text);
        }
        let last_at = source.trail.and_then(|trail| trail.last_at);
        match (source.state, last_at) {
            // Until its messages are here, it isn't known since when.
            (NodeState::Needs, Some(at)) => tell(at, EntryKind::Needs, "needs you"),
            (NodeState::Done, Some(at)) => tell(at, EntryKind::Done, "finished"),
            _ => {}
        }
    }
    entries.sort_by_key(|entry| Reverse(entry.at));
    entries.truncate(MOST);
    entries
}

/// How many lines came after `seen`. A step is none to call the user for.
pub fn unread(entries: &[Entry], seen: i64) -> usize {
    let is_new = |entry: &&Entry| entry.at > seen && entry.kind != EntryKind::Step;
    entries.iter().filter(is_new).count()
}

/// How long ago something was: "now", "4m", "3h", "12d".
pub fn ago(now: i64, at: i64) -> String {
    let seconds = ((now - at) as f64 / 1000.0).round().max(0.0);
    match seconds {
        ..45.0 => "now".to_owned(),
        ..3600.0 => format!("{}m", (seconds / 60.0).round()),
        ..86_400.0 => format!("{}h", (seconds / 3600.0).round()),
        _ => format!("{}d", (seconds / 86_400.0).round()),
    }
}
