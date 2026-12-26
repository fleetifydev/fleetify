//! A chat's messages, each made ready to draw.

use fleetify_content::directives::{clean_user_text, strip_directives, strip_streaming};
use fleetify_viewmodel::chat::notes::Input;
use fleetify_viewmodel::chat::reading::{agent_task, is_command, starts_agent, written_at};
use fleetify_viewmodel::chat::{Block, Message, Role, SubagentStatus, Transcript};
use fleetify_viewmodel::steps::{self, Line, Names};
use fleetify_viewmodel::tool_names::server_tool;
use serde_json::Value;

use super::cards::ChatCard;
use super::known::Known;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChatMessage {
    pub id: String,
    pub body: ChatMessageBody,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ChatMessageBody {
    /// Input that the app itself gave the agent, in a line. `icon` is a name in
    /// Lucide, as every icon here.
    Note {
        icon: String,
        text: String,
    },
    /// A message from another agent, in markdown.
    FromAgent {
        title: String,
        folder: Option<String>,
        text: String,
    },
    /// What the user wrote.
    Mine {
        text: Vec<MaybeMention>,
        /// It is one of the agent's commands.
        is_command: bool,
        /// The places of its images (`Chat::picture`).
        pictures: Vec<usize>,
    },
    /// What an agent wrote and did.
    Answer {
        pieces: Vec<ChatPiece>,
        /// All its text, to copy.
        text: String,
        has_text: bool,
        thoughts: Vec<String>,
        /// "Thought 12s", where there are any.
        thought: String,
    },
    /// The summary that a compacted conversation goes on from, in markdown.
    Summary {
        text: String,
        /// When it was written, in Unix milliseconds.
        written: Option<i64>,
    },
    /// What the app says in a chat.
    System {
        icon: String,
        text: String,
    },
    /// A task that failed, and why.
    Failure {
        why: String,
    },
    Card {
        card: ChatCard,
    },
}

/// A part of what the user wrote.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MaybeMention {
    pub text: String,
    /// It names a session or a folder.
    pub is_mention: bool,
}

/// A part of an answer.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ChatPiece {
    /// Markdown.
    Text {
        text: String,
    },
    /// One tool call.
    Step {
        step: ChatStep,
    },
    /// Several made in a row, on one line.
    Steps {
        icon: String,
        summary: String,
        failed: usize,
        steps: Vec<ChatStep>,
    },
    /// An agent that the chat's own started. `None` when nothing is known of
    /// it any more.
    Agent {
        title: String,
        status: Option<AgentRun>,
    },
    Card {
        card: ChatCard,
    },
}

/// A tool call as its row says it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChatStep {
    /// The call's.
    pub id: String,
    pub icon: String,
    pub line: Line,
    /// The whole line, for a hint and a screen reader.
    pub summary: String,
    /// The attached server it ran on.
    pub server: Option<String>,
    pub running: bool,
    pub failed: bool,
    /// How long its answer is, once it came. What is open below the row is read
    /// again when this changes.
    pub answered: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AgentRun {
    Running,
    Done,
    Failed,
    Stopped,
}

impl From<SubagentStatus> for AgentRun {
    fn from(status: SubagentStatus) -> Self {
        match status {
            SubagentStatus::Running => Self::Running,
            SubagentStatus::Completed => Self::Done,
            SubagentStatus::Failed => Self::Failed,
            SubagentStatus::Stopped => Self::Stopped,
        }
    }
}

/// The answer that is being written.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LiveAnswer {
    pub pieces: Vec<ChatPiece>,
    /// The piece that the agent writes at: it shows letter by letter.
    pub growing: Option<usize>,
}

/// `message` as the chat shows it, or `None` when it shows nothing.
pub(super) fn read(message: &Message, known: &Known) -> Option<ChatMessage> {
    let body = match message.role {
        Role::User => match Input::of(message) {
            Some(Input::Message(from)) => {
                let sender = from.from_id.as_deref();
                let sender = sender.and_then(|id| known.sessions.get(id));
                let title = sender.map(|sender| sender.title.trim());
                ChatMessageBody::FromAgent {
                    title: title
                        .filter(|title| !title.is_empty())
                        .unwrap_or(&from.from_title)
                        .to_owned(),
                    folder: sender
                        .map(|sender| sender.folder.clone())
                        .filter(|folder| !folder.is_empty()),
                    text: from.body,
                }
            }
            Some(input) => ChatMessageBody::Note {
                icon: match input {
                    Input::Histories { .. } => "book-open",
                    _ => "inbox",
                }
                .to_owned(),
                text: input.note()?,
            },
            None => mine(message, known)?,
        },
        Role::Assistant => {
            let text = message.first_text().trim_start();
            match text.strip_prefix("[fleet:compact-summary]") {
                Some(summary) => ChatMessageBody::Summary {
                    text: summary.trim_start().to_owned(),
                    written: written_at(message),
                },
                None => answer(message, known),
            }
        }
        Role::System => system(message),
    };
    Some(ChatMessage {
        id: message.id.clone(),
        body,
    })
}

fn mine(message: &Message, known: &Known) -> Option<ChatMessageBody> {
    let texts: Vec<_> = message.content.iter().filter_map(Block::text).collect();
    let text = clean_user_text(&texts.join("\n"));
    let pictures: Vec<_> = message
        .content
        .iter()
        .enumerate()
        .filter(|(_, block)| matches!(block, Block::Image(_)))
        .map(|(nth, _)| nth)
        .collect();
    if text.is_empty() && pictures.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    let mut from = 0;
    let mut put = |text: &str, is_mention| {
        if !text.is_empty() {
            parts.push(MaybeMention {
                text: text.to_owned(),
                is_mention,
            });
        }
    };
    for range in known.mentions.of(&text) {
        put(&text[from..range.start], false);
        from = range.end;
        put(&text[range], true);
    }
    put(&text[from..], false);
    Some(ChatMessageBody::Mine {
        text: parts,
        is_command: is_command(&text),
        pictures,
    })
}

fn system(message: &Message) -> ChatMessageBody {
    if let Some(card) = message.content.iter().find_map(ChatCard::of) {
        return ChatMessageBody::Card { card };
    }
    let text = message.first_text();
    if let Some(why) = text.strip_prefix("Task failed:") {
        return ChatMessageBody::Failure {
            why: why.trim_start().to_owned(),
        };
    }
    let icon = if text.starts_with("Task complete:") {
        "circle-check"
    } else {
        "arrow-right-left"
    };
    ChatMessageBody::System {
        icon: icon.to_owned(),
        // As HTML shows it: spaces and line ends in a row are one space.
        text: text.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

/// A tool call as a message has it.
#[derive(Clone, Copy)]
pub(super) struct Call<'a> {
    pub id: &'a str,
    pub tool: &'a str,
    pub kind: Option<&'a str>,
    pub input: &'a Value,
    /// What it answered, and whether it failed.
    pub result: Option<(&'a str, bool)>,
}

impl<'a> Call<'a> {
    /// The call that `block` is, with its result among `blocks`.
    pub fn of(
        block: &'a Block,
        blocks: impl DoubleEndedIterator<Item = &'a Block>,
    ) -> Option<Self> {
        let Block::ToolUse {
            tool_id,
            tool_name,
            tool_kind,
            input,
        } = block
        else {
            return None;
        };
        // The last one counts, as in the React UI.
        let result = blocks.rev().find_map(|block| match block {
            Block::ToolResult {
                tool_id: id,
                output,
                is_error,
            } if id == tool_id && !id.is_empty() => Some((output.as_str(), *is_error)),
            _ => None,
        });
        Some(Self {
            id: tool_id,
            tool: tool_name,
            kind: tool_kind.as_deref(),
            input,
            result,
        })
    }

    fn failed(&self) -> bool {
        self.result.is_some_and(|(_, failed)| failed)
    }

    fn verb(&self) -> &'a str {
        steps::kind(self.tool, self.kind)
    }

    fn icon(&self) -> &'static str {
        steps::icon(self.tool, self.kind, self.input)
    }

    fn step(&self, running: bool, known: &Known) -> ChatStep {
        let server = |slug: &str| known.server_name(slug);
        let agent = |id: &str| known.sessions.get(id).map(|session| session.title.clone());
        let names = Names {
            server: &server,
            agent: &agent,
        };
        let line = Line::of(self.tool, self.input, names);
        ChatStep {
            id: self.id.to_owned(),
            icon: self.icon().to_owned(),
            summary: line.summary(),
            line,
            server: server_tool(self.tool).map(|tool| server(tool.slug)),
            running,
            failed: self.failed(),
            answered: self.result.map(|(output, _)| output.len()),
        }
    }
}

/// Puts the calls made in a row into lines.
fn rows(calls: &mut Vec<Call<'_>>, pieces: &mut Vec<ChatPiece>, known: &Known) {
    let calls = std::mem::take(calls);
    let kinds: Vec<_> = calls.iter().map(Call::verb).collect();
    for range in steps::groups(&kinds) {
        let (calls, kinds) = (&calls[range.clone()], &kinds[range]);
        let mut steps = calls.iter().map(|call| call.step(false, known));
        if calls.len() == 1 {
            pieces.extend(steps.next().map(|step| ChatPiece::Step { step }));
            continue;
        }
        let icon = match kinds {
            [first, rest @ ..] if rest.iter().any(|kind| kind != first) => "layers",
            ["Run", ..] => "square-terminal",
            _ => calls[0].icon(),
        };
        pieces.push(ChatPiece::Steps {
            icon: icon.to_owned(),
            summary: steps::summary(kinds.iter().copied()),
            failed: calls.iter().filter(|call| call.failed()).count(),
            steps: steps.collect(),
        });
    }
}

fn answer(message: &Message, known: &Known) -> ChatMessageBody {
    let blocks = &message.content;
    let mut pieces = Vec::new();
    let mut run: Vec<Call<'_>> = Vec::new();
    let (mut texts, mut thoughts, mut spent) = (Vec::new(), Vec::new(), 0);
    for block in blocks {
        if let Some(call) = Call::of(block, blocks.iter()) {
            if starts_agent(call.tool) {
                rows(&mut run, &mut pieces, known);
                let agent = known.agents.iter().find(|agent| agent.call == call.id);
                pieces.push(ChatPiece::Agent {
                    title: agent
                        .map_or_else(|| agent_task(call.input), |agent| agent.description.clone()),
                    status: agent.map(|agent| agent.status),
                });
            } else {
                run.push(call);
            }
            continue;
        }
        if matches!(block, Block::ToolResult { .. }) {
            continue;
        }
        rows(&mut run, &mut pieces, known);
        match block {
            Block::Text { text } => {
                let text = strip_directives(text);
                if !text.is_empty() {
                    pieces.push(ChatPiece::Text { text: text.clone() });
                }
                texts.push(text);
            }
            Block::Thinking { text, duration_ms } if !text.trim().is_empty() => {
                thoughts.push(text.clone());
                spent += duration_ms.unwrap_or(0);
            }
            block => pieces.extend(ChatCard::of(block).map(|card| ChatPiece::Card { card })),
        }
    }
    rows(&mut run, &mut pieces, known);
    let written = blocks.iter().filter_map(Block::text);
    ChatMessageBody::Answer {
        pieces,
        text: texts.join("\n\n"),
        has_text: written.into_iter().any(|text| !text.trim().is_empty()),
        thoughts,
        thought: if spent > 0 {
            format!("Thought {}", steps::duration(spent))
        } else {
            "Thought".to_owned()
        },
    }
}

/// The answer that `transcript`'s agent writes, if it does.
pub(super) fn live(transcript: &Transcript, known: &Known) -> Option<LiveAnswer> {
    let blocks = &transcript.answer;
    if !transcript.turn.running || blocks.is_empty() && transcript.calls.is_empty() {
        return None;
    }
    let last_text = blocks.iter().rposition(|block| block.text().is_some());
    let mut growing = None;
    let mut pieces = Vec::new();
    for (nth, block) in blocks.iter().enumerate() {
        if let Some(text) = block.text() {
            let is_last = Some(nth) == last_text;
            let text = if is_last {
                strip_streaming(text)
            } else {
                strip_directives(text)
            };
            if !text.is_empty() {
                growing = is_last.then_some(pieces.len());
                pieces.push(ChatPiece::Text { text });
            }
        } else if let Some(call) = Call::of(block, blocks.iter().map(|block| &**block)) {
            pieces.push(ChatPiece::Step {
                step: call.step(call.result.is_none(), known),
            });
        }
    }
    for (id, running) in transcript.calls.iter() {
        let is_there =
            |block: &Block| matches!(block, Block::ToolUse { tool_id, .. } if tool_id == id);
        if !blocks.iter().any(|block| is_there(block)) {
            let call = Call {
                id,
                tool: &running.name,
                kind: None,
                input: &running.input,
                result: None,
            };
            pieces.push(ChatPiece::Step {
                step: call.step(true, known),
            });
        }
    }
    Some(LiveAnswer { pieces, growing })
}
