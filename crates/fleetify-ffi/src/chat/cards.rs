//! The cards in a chat: what an agent made, the pages it read, what it waits
//! for the user to do, and what the app answers to its own commands.

use fleetify_client::protocol::Artifact;
use fleetify_viewmodel::chat::given::{level_name, short_task};
use fleetify_viewmodel::chat::notices::{ListCard, MemoryText, Notice, Tone};
use fleetify_viewmodel::chat::reading::{host_of, size_of};
use fleetify_viewmodel::chat::{Block, Page, PageKind, ReportLevel};

use super::agent_sign_in::SignInCard;
use super::known::Known;
use super::server::TurnRefusal;

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ChatCard {
    /// The pages an answer rests on: those found, and those it quotes.
    Pages {
        sources: Vec<WebPage>,
        citations: Vec<WebPage>,
    },
    /// Something an agent made.
    Artifact {
        made: ChatArtifact,
    },
    /// A sign-in the agent waits for.
    SignIn {
        provider: String,
        url: String,
        /// The browser shows its page already.
        in_browser: bool,
        /// It ends with a code to give back (`Chat::send_auth_code`).
        takes_code: bool,
    },
    SignedIn {
        provider: String,
    },
    /// An agent that isn't signed in.
    AgentSignIn {
        card: SignInCard,
    },
    /// Work given to another session, which is at it (`ChatStatus::given`).
    Given {
        who: OtherAgent,
        task: Option<String>,
    },
    /// How it ended.
    GivenResult {
        who: OtherAgent,
        /// Where it worked.
        folder: Option<String>,
        is_done: bool,
        /// Markdown.
        summary: String,
    },
    /// Something that another session has to say by itself.
    Report {
        who: OtherAgent,
        folder: Option<String>,
        level: Tone,
        /// What the mark on it says.
        mark: String,
        message: String,
    },
    /// Fleet asks where a new agent is to work (`Chat::spawn_card`).
    Spawn {
        message: String,
    },
    /// A turn on a server that didn't start.
    Refusal {
        refusal: TurnRefusal,
    },
    Info {
        tone: Tone,
        title: String,
        message: String,
    },
    /// The agent works in another mode from now on.
    Mode {
        mode: String,
        note: Option<String>,
    },
    /// How full the chat's context is.
    Context {
        /// How much is used, and of how much.
        used: String,
        /// Whole, from 0 to 100.
        percent: f64,
        /// What is left, where it is known.
        free: Option<String>,
    },
    Usage {
        sections: Vec<UsageSection>,
    },
    /// What the agent has, or the MCP servers.
    List {
        list: ListCard,
    },
    /// What isn't committed.
    Diff {
        /// "3 files changed"
        files: String,
        text: String,
    },
    /// The CLAUDE.md files that the agent reads.
    Memory {
        files: Vec<MemoryText>,
    },
}

/// A page on the web.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WebPage {
    pub url: String,
    pub host: String,
    pub title: Option<String>,
    pub snippet: Option<String>,
    pub date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChatArtifact {
    pub id: String,
    /// `code`, `file`, `data`, `report` or `image`.
    pub kind: String,
    pub name: String,
    pub content: String,
    /// Of code.
    pub language: Option<String>,
    /// How large it is, in words.
    pub size: Option<String>,
    /// The agent that made it.
    pub author: Option<String>,
}

/// A part of the card on what was used.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UsageSection {
    pub title: String,
    pub rows: Vec<UsageRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UsageRow {
    pub name: String,
    pub value: String,
}

fn filled(text: Option<&String>) -> Option<String> {
    text.filter(|text| !text.is_empty()).cloned()
}

impl From<&Page> for WebPage {
    fn from(page: &Page) -> Self {
        Self {
            url: page.url.clone(),
            host: host_of(&page.url),
            title: filled(page.title.as_ref()),
            snippet: filled(page.snippet.as_ref()),
            date: filled(page.date.as_ref()),
        }
    }
}

impl From<&Artifact> for ChatArtifact {
    fn from(made: &Artifact) -> Self {
        let is_code = made.artifact_type == "code";
        Self {
            id: made.artifact_id.clone(),
            kind: made.artifact_type.clone(),
            name: made.name.clone(),
            content: made.content.clone(),
            language: made.language.clone().filter(|_| is_code),
            size: made.size_bytes.map(size_of),
            author: filled(made.agent_name.as_ref()),
        }
    }
}

/// Another session that a card is about.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OtherAgent {
    pub id: String,
    pub name: String,
    /// The agent's. Nothing once the session is gone: it doesn't open then.
    pub tool: Option<String>,
}

impl OtherAgent {
    fn of(id: &str, name: &str, known: &Known) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            tool: known.sessions.get(id).map(|session| session.tool.clone()),
        }
    }
}

impl ChatCard {
    /// The card of a block that has one, in the message with this ID.
    pub(super) fn of(message: &str, block: &Block, known: &Known) -> Option<Self> {
        let some = |text: &String| (!text.is_empty()).then(|| text.clone());
        Some(match block {
            Block::DispatchPending {
                agent_id,
                agent_name,
                task,
            } => Self::Given {
                who: OtherAgent::of(agent_id, agent_name, known),
                task: short_task(task),
            },
            Block::DispatchResult {
                agent_id,
                agent_name,
                success,
                summary,
                project_path,
                ..
            } => {
                let its = known.sessions.get(agent_id).map(|session| &session.path);
                Self::GivenResult {
                    who: OtherAgent::of(agent_id, agent_name, known),
                    folder: project_path.as_ref().or(its).and_then(some),
                    is_done: *success,
                    summary: summary.clone(),
                }
            }
            Block::SpawnForm(_) => Self::Spawn {
                message: message.to_owned(),
            },
            Block::AgentReport {
                agent_id,
                agent_name,
                message,
                level,
            } => Self::Report {
                who: OtherAgent::of(agent_id, agent_name, known),
                folder: known
                    .sessions
                    .get(agent_id)
                    .and_then(|session| some(&session.folder)),
                level: match level {
                    ReportLevel::Info => Tone::Info,
                    ReportLevel::Warn => Tone::Warning,
                    ReportLevel::Error => Tone::Error,
                },
                mark: level_name(*level).to_owned(),
                message: message.clone(),
            },
            Block::Citations { items } if !items.is_empty() => {
                let of_kind = |kind: PageKind| {
                    let pages = items.iter().filter(|page| page.kind == kind);
                    pages.map(WebPage::from).collect()
                };
                Self::Pages {
                    sources: of_kind(PageKind::SearchResult),
                    citations: of_kind(PageKind::Citation),
                }
            }
            Block::Artifact(made) => Self::Artifact { made: made.into() },
            Block::AuthRequired {
                provider,
                url,
                opened_in_browser,
                session_id,
                signed_in,
            } => {
                let provider = match &**provider {
                    "antigravity" => "Antigravity".to_owned(),
                    other => other.to_owned(),
                };
                if *signed_in {
                    Self::SignedIn { provider }
                } else {
                    Self::SignIn {
                        provider,
                        url: url.clone(),
                        in_browser: *opened_in_browser,
                        takes_code: session_id.is_some(),
                    }
                }
            }
            Block::CliLogin(login) => Self::AgentSignIn {
                card: SignInCard::of(login, message),
            },
            Block::RemoteRefusal(card) => Self::Refusal {
                refusal: TurnRefusal::of(card, message),
            },
            Block::ResourceCard { card_kind, data } => Notice::read(card_kind, data)?.into(),
            _ => return None,
        })
    }
}

impl From<Notice> for ChatCard {
    fn from(notice: Notice) -> Self {
        match notice {
            Notice::Info {
                tone,
                title,
                message,
            } => Self::Info {
                tone,
                title,
                message,
            },
            Notice::Mode { mode, note } => Self::Mode { mode, note },
            Notice::Context {
                used,
                percent,
                free,
            } => Self::Context {
                used,
                percent,
                free,
            },
            Notice::Usage(sections) => {
                let sections = sections.into_iter().map(|section| UsageSection {
                    title: section.title.to_owned(),
                    rows: section
                        .rows
                        .into_iter()
                        .map(|(name, value)| UsageRow {
                            name: name.to_owned(),
                            value,
                        })
                        .collect(),
                });
                Self::Usage {
                    sections: sections.collect(),
                }
            }
            Notice::List(list) => Self::List { list },
            Notice::Diff { files, text } => Self::Diff { files, text },
            Notice::Memory(files) => Self::Memory { files },
        }
    }
}
