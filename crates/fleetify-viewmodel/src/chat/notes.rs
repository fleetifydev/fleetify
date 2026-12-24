//! Input the app itself gave an agent. It is stored as a message of the
//! user's behind a hidden marker, and the chat shows it as what it is: the
//! histories Fleet read, the results of work given out, or a message from
//! another agent.

use std::sync::LazyLock;

use regex::Regex;

use super::message::{Message, Role};
use crate::js;

const HISTORY_MARKER: &str = "[fleet:agent-history]";
const RESULTS_MARKER: &str = "[fleet:agent-results]";
const MESSAGE_MARKER: &str = "[fleet:agent-message]";

/// Input of the app's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// The histories of this many agents.
    Histories {
        count: usize,
    },
    /// The results of this many agents.
    Results {
        count: usize,
        /// What the user had asked for.
        request: Option<String>,
    },
    Message(AgentMessage),
}

/// A message from another agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentMessage {
    /// The session it came from.
    pub from_id: Option<String>,
    /// Its title at the time.
    pub from_title: String,
    pub body: String,
}

impl Input {
    /// What `text` is, unless somebody said it.
    pub fn read(text: &str) -> Option<Self> {
        if let Some(rest) = text.strip_prefix(MESSAGE_MARKER) {
            return Some(Self::Message(AgentMessage::read(rest)));
        }
        if text.starts_with(RESULTS_MARKER) {
            return Some(Self::Results {
                count: lines_starting(text, &["[AGENT RESULT: "]),
                request: requested(text),
            });
        }
        // Before there was a marker, such a message began with a history.
        let histories = [
            HISTORY_MARKER,
            "[AGENT HISTORY:",
            "[No messages found for agent ",
        ];
        histories
            .iter()
            .any(|start| text.starts_with(start))
            .then(|| Self::Histories {
                count: lines_starting(
                    text,
                    &[
                        "[AGENT HISTORY:",
                        "[No messages found for agent ",
                        "[No agent ",
                    ],
                ),
            })
    }

    /// The input `message` is, if it is any.
    pub fn of(message: &Message) -> Option<Self> {
        (message.role == Role::User)
            .then(|| Self::read(message.first_text()))
            .flatten()
    }

    /// The line the chat shows in its place. A message from an agent shows as
    /// a message.
    pub fn note(&self) -> Option<String> {
        match self {
            Self::Histories { count: 0 } => Some("Read agent history".to_owned()),
            Self::Histories { count: 1 } => Some("Read 1 agent's history".to_owned()),
            Self::Histories { count } => Some(format!("Read {count} agents' history")),
            Self::Results { count, request } => {
                let who = match count {
                    1 => "1 agent reported back".to_owned(),
                    count => format!("{count} agents reported back"),
                };
                let Some(request) = request else {
                    return Some(who);
                };
                if js::len(request) > 60 {
                    let start = js::trim_end(js::head(request, 60));
                    Some(format!("{who} on “{start}…”"))
                } else {
                    Some(format!("{who} on “{request}”"))
                }
            }
            Self::Message(_) => None,
        }
    }
}

impl AgentMessage {
    /// Reads what follows the marker.
    fn read(rest: &str) -> Self {
        static FROM: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r#"^A message from "(.*)", another of the user's agents \(session ([^)\s]+)\)\."#,
            )
            .expect("a fixed pattern")
        });
        let rest = rest.strip_prefix('\n').unwrap_or(rest);
        let (head, body) = rest.split_once('\n').unwrap_or((rest, ""));
        let nameless = "Another agent";
        match FROM.captures(head) {
            Some(from) => Self {
                from_id: Some(from[2].to_owned()),
                from_title: match &from[1] {
                    "" => nameless.to_owned(),
                    title => title.to_owned(),
                },
                body: js::trim(body).to_owned(),
            },
            None => Self {
                from_id: None,
                from_title: nameless.to_owned(),
                body: js::trim(rest).to_owned(),
            },
        }
    }
}

/// Whether `message` is from another agent.
pub(super) fn is_from_agent(message: &Message) -> bool {
    message.role == Role::User && message.first_text().starts_with(MESSAGE_MARKER)
}

/// What stands for the histories of `session_ids` until the stored message is
/// there.
pub(super) fn histories(session_ids: &[String]) -> String {
    let mut text = HISTORY_MARKER.to_owned();
    for id in session_ids {
        text.push_str(&format!(
            "\n[AGENT HISTORY: session {}...]",
            js::head(id, 8)
        ));
    }
    text
}

/// What stands for `count` results likewise.
pub(super) fn results(count: u64, request: Option<&str>) -> String {
    let mut text = RESULTS_MARKER.to_owned();
    let request = request.and_then(|request| request.split('\n').next());
    if let Some(line) = request.map(js::trim).filter(|line| !line.is_empty()) {
        text.push_str("\n\nThe user's request:\n");
        text.push_str(line);
    }
    // Nobody gives out more work at a time.
    for _ in 0..count.min(1_000) {
        text.push_str("\n[AGENT RESULT: …]");
    }
    text
}

/// How many of `text`'s lines start with one of `starts`.
fn lines_starting(text: &str, starts: &[&str]) -> usize {
    text.split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .filter(|line| starts.iter().any(|start| line.starts_with(start)))
        .count()
}

/// What the user had asked for, as the results quote it.
fn requested(text: &str) -> Option<String> {
    let (_, after) = text.split_once("\nThe user's request:\n")?;
    let line = js::trim(after.split('\n').next()?);
    (!line.is_empty()).then(|| line.to_owned())
}
