//! How a chat reads: its style and its view, and an agent's turn with its work
//! folded into one line (`chat-style-picker.tsx`, `message/turn-fold.tsx`).

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use fleetify_content::directives::strip_directives;
use serde::{Deserialize, Serialize};

use super::message::{Block, Message, Role};
use super::reading::compact_summary;
use crate::{clock, js, steps};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// A serif text in a narrow column.
    Reading,
    /// Every step shows where it was made.
    #[default]
    Clean,
    /// Each turn's work is in a card.
    Focused,
}

/// What shows of an agent's work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    Normal,
    /// Its thoughts are open.
    Thinking,
    /// So are its steps.
    Verbose,
    /// Neither is there.
    Summary,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reads {
    pub style: Style,
    pub view: View,
}

impl Reads {
    /// Whether each turn's work is folded into one line. The other views say
    /// themselves what shows of it.
    pub fn folds(self) -> bool {
        self.style != Style::Clean && self.view == View::Normal
    }

    pub fn opens_thoughts(self) -> bool {
        matches!(self.view, View::Thinking | View::Verbose)
    }

    pub fn opens_steps(self) -> bool {
        self.view == View::Verbose
    }

    /// Whether neither the thoughts nor the steps are there.
    pub fn is_summary(self) -> bool {
        self.view == View::Summary
    }
}

/// Some of the blocks of a message.
#[derive(Debug, Clone)]
pub struct Part {
    pub message: Arc<Message>,
    pub blocks: Range<usize>,
}

impl PartialEq for Part {
    fn eq(&self, other: &Self) -> bool {
        self.blocks == other.blocks && is_same(&self.message, &other.message)
    }
}

/// What the chat shows as one.
#[derive(Debug, Clone)]
pub enum Item {
    Message(Arc<Message>),
    Turn(Arc<Turn>),
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Message(one), Self::Message(other)) => is_same(one, other),
            (Self::Turn(one), Self::Turn(other)) => is_same(one, other),
            _ => false,
        }
    }
}

/// Most are the very same one, which is known without reading it.
fn is_same<T: PartialEq>(one: &Arc<T>, other: &Arc<T>) -> bool {
    Arc::ptr_eq(one, other) || one == other
}

/// A thought, and how many milliseconds it took.
pub type Thought = (Arc<str>, i64);

/// All that an agent did and said until the user wrote again.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    /// Stays while the turn goes on.
    pub id: Arc<str>,
    /// What is folded away.
    pub work: Vec<Part>,
    /// The last text of it. One that was stopped has none.
    pub answer: Option<Part>,
    /// Messages after that, which have no text.
    pub after: Vec<Arc<Message>>,
    /// An icon for each kind of step, by what came first.
    pub icons: Vec<&'static str>,
    pub steps: usize,
    pub failed: usize,
    /// How long it took, in milliseconds.
    pub spent: Option<i64>,
    /// What its steps did: "Read 3 files, ran a command".
    pub summary: String,
    /// What it thought on the way. The answer's message has its own.
    pub thoughts: Vec<Thought>,
}

impl Turn {
    /// The message that the turn is shown as.
    pub fn shown_as(&self) -> &Arc<Message> {
        let part = self.answer.as_ref().or(self.work.last());
        // It has steps, so there is work.
        &part.expect("a turn has work").message
    }

    /// "Worked for 42s", in two parts: the second stands out.
    pub fn worked(&self) -> (&'static str, Option<String>) {
        match self.spent {
            Some(spent) => ("Worked for", Some(steps::duration(spent))),
            None => ("Worked", None),
        }
    }

    /// "3 steps"
    pub fn counted(&self) -> String {
        let name = if self.steps == 1 { "step" } else { "steps" };
        format!("{} {name}", self.steps)
    }
}

/// `messages` as the chat shows them, each with the place of its first message.
/// A turn is folded if a step was made in it before its answer.
pub fn items(messages: &[Arc<Message>], reads: Reads) -> Vec<(usize, Item)> {
    let alone = |at: usize| (at, Item::Message(messages[at].clone()));
    if !reads.folds() {
        return (0..messages.len()).map(alone).collect();
    }
    let mut items = Vec::new();
    let mut at = 0;
    while at < messages.len() {
        if !is_agents(&messages[at]) {
            items.push(alone(at));
            at += 1;
            continue;
        }
        let its = messages[at..].iter();
        let count = its.take_while(|one| is_agents(one) || only_results(one));
        let run = at..at + count.count();
        let own = run.clone().filter(|at| is_agents(&messages[*at]));
        let own: Vec<_> = own.collect();
        match turn(messages, &own) {
            Some(turn) => items.push((at, Item::Turn(Arc::new(turn)))),
            None => items.extend(own.into_iter().map(alone)),
        }
        at = run.end;
    }
    items
}

/// The answer to a command can come while the agent works, and isn't its work.
fn is_agents(message: &Message) -> bool {
    message.role == Role::Assistant && !message.is_note() && compact_summary(message).is_none()
}

/// A conversation from a terminal keeps each result in a row of the user's. It
/// shows nothing, and doesn't end the turn.
fn only_results(message: &Message) -> bool {
    let mut blocks = message.content.iter();
    message.role == Role::User
        && !message.content.is_empty()
        && blocks.all(|block| matches!(block, Block::ToolResult { .. }))
}

fn has_text(block: &Block) -> bool {
    let text = block.text().map(strip_directives);
    text.is_some_and(|text| !js::trim(&text).is_empty())
}

/// The turn that the messages at `own` make, if there is work to fold.
fn turn(messages: &[Arc<Message>], own: &[usize]) -> Option<Turn> {
    let answer = own.iter().enumerate().rev().find_map(|(nth, at)| {
        let last = messages[*at].content.iter().rposition(has_text);
        last.map(|block| (nth, block))
    });
    let part = |at: usize, blocks: Range<usize>| Part {
        message: messages[at].clone(),
        blocks,
    };
    let whole = |at: &usize| part(*at, 0..messages[*at].content.len());
    let mut work: Vec<_> = match answer {
        Some((nth, _)) => own[..nth].iter().map(whole).collect(),
        None => own.iter().map(whole).collect(),
    };
    let whole_ones = work.len();
    if let Some((nth, block)) = answer.filter(|(_, block)| *block > 0) {
        work.push(part(own[nth], 0..block));
    }

    let blocks = || {
        work.iter()
            .flat_map(|part| &part.message.content[part.blocks.clone()])
    };
    let failed: HashSet<_> = blocks()
        .filter_map(|block| match block {
            Block::ToolResult {
                tool_id,
                is_error: true,
                ..
            } if !tool_id.is_empty() => Some(tool_id.as_str()),
            _ => None,
        })
        .collect();
    let mut icons = Vec::new();
    let mut kinds = Vec::new();
    let mut failures = 0;
    for block in blocks() {
        let Block::ToolUse {
            tool_id,
            tool_name,
            tool_kind,
            input,
        } = block
        else {
            continue;
        };
        kinds.push(steps::kind(tool_name, tool_kind.as_deref()));
        let icon = steps::icon(tool_name, tool_kind.as_deref(), input);
        if !icons.contains(&icon) {
            icons.push(icon);
        }
        failures += usize::from(failed.contains(tool_id.as_str()));
    }
    if kinds.is_empty() {
        return None;
    }
    let (steps, summary) = (kinds.len(), steps::summary(kinds));
    let first = *own.first()?;
    let thoughts = work[..whole_ones].iter();
    Some(Turn {
        id: format!("turn {}", messages[first].id).into(),
        answer: answer.map(|(nth, block)| {
            let at = own[nth];
            part(at, block..messages[at].content.len())
        }),
        after: match answer {
            Some((nth, _)) => {
                let after = own[nth + 1..].iter();
                after.map(|at| messages[*at].clone()).collect()
            }
            None => Vec::new(),
        },
        icons,
        steps,
        failed: failures,
        spent: spent(messages, own),
        summary,
        thoughts: thoughts
            .flat_map(|part| thoughts_of(&part.message))
            .collect(),
        work,
    })
}

/// What was thought in `message`.
pub fn thoughts_of(message: &Message) -> Vec<Thought> {
    let thought = |block: &Block| match block {
        Block::Thinking { text, duration_ms } if !js::trim(text).is_empty() => {
            Some((text.as_str().into(), duration_ms.unwrap_or_default()))
        }
        _ => None,
    };
    message.content.iter().filter_map(thought).collect()
}

/// How long a turn took: as its messages say, or since the user wrote.
fn spent(messages: &[Arc<Message>], own: &[usize]) -> Option<i64> {
    const LONGEST: i64 = 6 * 60 * 60 * 1000;
    let said: i64 = own.iter().filter_map(|at| messages[*at].duration_ms).sum();
    if said > 0 {
        return Some(said);
    }
    let before = messages.get(own.first()?.checked_sub(1)?)?;
    if before.role != Role::User {
        return None;
    }
    let from = clock::parse(&before.timestamp)?;
    let to = clock::parse(&messages[*own.last()?].timestamp)?;
    Some(to - from).filter(|spent| (1..LONGEST).contains(spent))
}
