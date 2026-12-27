//! The bar on the composer under the map: who a message goes to, what can be
//! done with them, and the keys that do something now (`ActionBar` in
//! `fleet/fleet-tools.tsx`, `FleetLine` in `fleet/fleet-cards.tsx`).

use std::borrow::Cow;
use std::sync::Arc;

use fleetify_content::directives::{strip_directives, strip_streaming};

use super::control::{About, ActLook};
use super::layout::NodeState;
use super::map::Node;
use super::text::{gist, plain};
use crate::chat::notes::Input;
use crate::chat::{Block, Message, Role, Transcript};
use crate::js;

/// How many answers have a key.
const KEYED: usize = 9;
/// How much of the user's own words a line repeats.
const ASKED: usize = 80;

/// The map, as the bar sees it.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    pub selected: Option<&'a Node>,
    /// The session whose card is selected.
    pub session: Option<Seen<'a>>,
    /// How many cards are picked, and how many of their agents work.
    pub picked: usize,
    pub picked_working: usize,
    /// How many agents work, and how many wait for the user.
    pub working: usize,
    pub waiting: usize,
    /// Whether a message goes to all that work.
    pub writes_to_all: bool,
    /// "Stop all" was pressed once.
    pub confirms_stop: bool,
    /// Whether anything was said in Fleet's own chat.
    pub has_spoken: bool,
    /// Whether Fleet's own chat is open in front of the map.
    pub is_inside: bool,
    /// Whether the keyboard was used last.
    pub keyboard: bool,
}

/// The selected session.
#[derive(Debug, Clone, Copy)]
pub struct Seen<'a> {
    pub title: &'a str,
    pub project: &'a str,
    pub state: NodeState,
    pub is_open: bool,
    pub about: &'a About,
    /// The answer picked, not sent yet.
    pub answer: Option<&'a str>,
}

/// Who the bar is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// Fleet itself, or all that work: this many.
    Fleet { all: Option<usize> },
    /// The cards picked.
    Picks,
    /// The selected session.
    Session(NodeState),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub who: Who,
    pub title: String,
    /// What stands after the title.
    pub sub: Option<String>,
}

/// What a button of the bar does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarDeed {
    New,
    /// Writes to all that work, or to Fleet again.
    WriteToAll,
    StopAll,
    OpenPicks,
    ClosePicks,
    ShowPicks,
    StopPicks,
    Allow {
        always: bool,
    },
    Deny,
    /// Opens the card, to answer in it.
    OpenCard,
    /// Picks an answer.
    Pick(String),
    /// Sends the answer picked.
    Send,
    Dive,
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarAct {
    pub label: String,
    pub key: Option<String>,
    pub look: BarLook,
    pub does: BarDeed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarLook {
    Usual(ActLook),
    /// Filled a little.
    Tint,
}

impl BarAct {
    fn new(label: impl Into<String>, does: BarDeed) -> Self {
        Self {
            label: label.into(),
            key: None,
            look: BarLook::Usual(ActLook::Plain),
            does,
        }
    }

    fn key(self, key: impl Into<String>) -> Self {
        let key = Some(key.into());
        Self { key, ..self }
    }

    fn look(self, look: ActLook) -> Self {
        let look = BarLook::Usual(look);
        Self { look, ..self }
    }

    fn tint_if(self, is_tint: bool) -> Self {
        let look = if is_tint { BarLook::Tint } else { self.look };
        Self { look, ..self }
    }

    /// What its tooltip says.
    pub fn title(&self) -> String {
        match &self.key {
            Some(key) => format!("{} ({key})", self.label),
            None => self.label.clone(),
        }
    }
}

/// A key, and what it does now.
pub type Prompt = (Cow<'static, str>, Cow<'static, str>);

/// The bar. Without a head there are only the keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bar {
    pub head: Option<Head>,
    /// What the agent asks, and the buttons that answer it.
    pub ask: Option<String>,
    pub answers: Vec<BarAct>,
    pub acts: Vec<BarAct>,
    pub keys: Vec<Prompt>,
}

impl Bar {
    /// `None` when there is nothing to say: the project's name or the
    /// finished ones are selected with the pointer.
    pub fn of(view: &View) -> Option<Self> {
        let mut bar = if view.picked > 0 {
            Self::of_picks(view)
        } else {
            match (view.selected, view.session) {
                (Some(Node::Card(_)), Some(session)) => Self::of_session(&session),
                (None | Some(Node::Hub), _) => Self::of_fleet(view),
                _ if view.keyboard => Self::default(),
                _ => return None,
            }
        };
        if view.keyboard && view.picked == 0 {
            let has_button = |key: &str| {
                let buttons = bar.answers.iter().chain(&bar.acts);
                buttons
                    .filter_map(|act| act.key.as_deref())
                    .any(|own| own == key)
            };
            bar.keys = prompts(view);
            bar.keys.retain(|(key, _)| !has_button(key));
        }
        Some(bar)
    }

    fn of_fleet(view: &View) -> Self {
        let mut acts = vec![BarAct::new("New session", BarDeed::New)];
        let working = view.working;
        if working > 0 {
            let all = if view.writes_to_all {
                "Talk to Fleet".to_owned()
            } else {
                format!("Message all working ({working})")
            };
            let stop = if view.confirms_stop {
                format!("Confirm: stop {working}")
            } else {
                format!("Stop all ({working})")
            };
            acts.push(BarAct::new(all, BarDeed::WriteToAll).tint_if(view.writes_to_all));
            acts.push(BarAct::new(stop, BarDeed::StopAll).look(ActLook::Danger));
        }
        Self {
            head: Some(Head {
                who: Who::Fleet {
                    all: view.writes_to_all.then_some(working),
                },
                title: "Fleet".to_owned(),
                sub: None,
            }),
            acts,
            ..Self::default()
        }
    }

    fn of_picks(view: &View) -> Self {
        let mut acts = vec![
            BarAct::new("Open cards", BarDeed::OpenPicks),
            BarAct::new("Close cards", BarDeed::ClosePicks),
            BarAct::new("Show them", BarDeed::ShowPicks),
        ];
        if view.picked_working > 0 {
            let stop = format!("Stop {}", view.picked_working);
            acts.push(BarAct::new(stop, BarDeed::StopPicks).look(ActLook::Danger));
        }
        Self {
            head: Some(Head {
                who: Who::Picks,
                title: format!("{} selected", view.picked),
                sub: None,
            }),
            acts,
            ..Self::default()
        }
    }

    fn of_session(session: &Seen) -> Self {
        let about = session.about;
        let (ask, answers) = if let Some(tool) = &about.tool {
            let command = about.wants.as_ref().filter(|command| *command != tool);
            let ask = command.map_or_else(|| tool.clone(), |what| format!("{tool}: {what}"));
            let allow = |always| BarDeed::Allow { always };
            let answers = vec![
                BarAct::new("Deny", BarDeed::Deny).key("D"),
                BarAct::new("Allow", allow(false)).key("A").tint_if(true),
                BarAct::new("Always allow", allow(true)).look(ActLook::Primary),
            ];
            (Some(ask), answers)
        } else if !about.options.is_empty() {
            let options = about.options.iter().take(KEYED).enumerate();
            let options = options.map(|(at, option)| {
                BarAct::new(option.clone(), BarDeed::Pick(option.clone()))
                    .key((at + 1).to_string())
                    .tint_if(session.answer == Some(&**option))
            });
            let send = session.answer.map(|_| {
                let send = BarAct::new("Send", BarDeed::Send);
                send.key("↵").look(ActLook::Primary)
            });
            (about.question.clone(), options.chain(send).collect())
        } else if session.state == NodeState::Needs {
            let answer = BarAct::new("Answer", BarDeed::OpenCard);
            (None, vec![answer.key("Space").look(ActLook::Primary)])
        } else {
            (None, Vec::new())
        };
        // An open card asks itself, with buttons of its own.
        let (ask, answers) = if session.is_open {
            (None, Vec::new())
        } else {
            (ask, answers)
        };
        let mut acts = vec![BarAct::new("Dive in", BarDeed::Dive).key("↵")];
        if session.state == NodeState::Working {
            acts.push(BarAct::new("Stop", BarDeed::Stop).look(ActLook::Danger));
        }
        let title = match session.title {
            "" => "Session",
            title => title,
        };
        let sub = Some(session.project).filter(|sub| !sub.is_empty() && *sub != title);
        Self {
            head: Some(Head {
                who: Who::Session(session.state),
                title: title.to_owned(),
                sub: sub.map(str::to_owned),
            }),
            ask,
            answers,
            acts,
            keys: Vec::new(),
        }
    }
}

/// The keys that do something now.
fn prompts(view: &View) -> Vec<Prompt> {
    fn keys<const N: usize>(keys: [(&'static str, &'static str); N]) -> Vec<Prompt> {
        let keys = keys.into_iter();
        keys.map(|(key, does)| (key.into(), does.into())).collect()
    }
    if view.is_inside {
        return keys([
            ("R", "write to Fleet"),
            ("Tab", "next waiting"),
            ("Esc", "back to map"),
        ]);
    }
    let turn = |is_open| if is_open { "close" } else { "open" };
    match (view.selected, view.session) {
        (Some(Node::Hub), _) => {
            let enter = if view.has_spoken {
                "open the conversation"
            } else {
                "talk to Fleet"
            };
            keys([
                ("↵", enter),
                ("←→", "enter a side"),
                ("Tab", "next waiting"),
                ("⌘K", "search"),
            ])
        }
        (Some(Node::Head(_)), _) => keys([
            ("↑↓", "move"),
            ("↵", "show the project"),
            ("Space", "open its cards"),
            ("H", "hub"),
        ]),
        (Some(Node::Fold(_)), _) => {
            keys([("↑↓", "move"), ("Space", "show the finished"), ("H", "hub")])
        }
        (Some(Node::Card(_)), Some(session)) if session.about.tool.is_some() => keys([
            ("A", "allow"),
            ("D", "deny"),
            ("↵", "reply"),
            ("Tab", "next"),
            ("⌫", "back"),
        ]),
        (Some(Node::Card(_)), Some(session)) if !session.about.options.is_empty() => {
            let most = session.about.options.len().min(KEYED);
            let mut prompts = vec![(format!("1–{most}").into(), "pick".into())];
            if session.answer.is_some() {
                prompts.extend(keys([("↵", "send")]));
            }
            prompts.extend(keys([("Space", turn(session.is_open)), ("Tab", "next")]));
            prompts
        }
        (Some(Node::Card(_)), session) => keys([
            ("↑↓←→", "move"),
            ("↵", "dive in"),
            ("R", "talk"),
            (
                "Space",
                turn(session.is_some_and(|session| session.is_open)),
            ),
            ("Z", "zoom"),
            ("Tab", "next waiting"),
        ]),
        (None, _) => {
            let mut prompts = keys([
                ("←→", "enter a side"),
                ("Tab", "next waiting"),
                ("⌘K", "search"),
                ("?", "all keys"),
            ]);
            if view.waiting > 0 {
                prompts[1].1 = format!("next waiting ({})", view.waiting).into();
            }
            prompts
        }
    }
}

/// What was said last in Fleet's own chat.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exchange {
    /// What the user wrote last, without markdown's marks.
    pub asked: Option<String>,
    /// Fleet's last reply.
    pub reply: Option<Arc<Message>>,
    /// What it writes at the moment.
    pub live: Option<String>,
    /// It has yet to answer what was asked last.
    pub is_thinking: bool,
}

/// The one line of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FleetLine {
    /// Nothing was said yet.
    Idle,
    Live(String),
    Thinks(String),
    Said {
        /// Which reply it is.
        id: String,
        text: String,
        /// Whether there is more to read than the line.
        more: bool,
    },
}

/// What stands there before anything was said.
pub const IDLE: &str = "Starts, steers and stops your agents";

/// The texts of a message, a line each.
fn lines(blocks: &[Block]) -> String {
    let texts: Vec<_> = blocks.iter().filter_map(Block::text).collect();
    js::trim(&texts.join("\n")).to_owned()
}

impl Exchange {
    pub fn of(chat: &Transcript) -> Self {
        let said = |message: &&Arc<Message>| {
            matches!(message.role, Role::User | Role::Assistant)
                && Input::of(message).is_none()
                && !lines(&message.content).is_empty()
        };
        let of = |role| {
            let mut from_last = chat.messages.iter().enumerate().rev();
            from_last.find(|(_, message)| message.role == role && said(message))
        };
        let (asked, reply) = (of(Role::User), of(Role::Assistant));
        let texts = chat.answer.iter().filter_map(|block| block.text());
        let live = texts.collect::<String>();
        let live = (!live.is_empty()).then_some(live);
        let at = |found: Option<(usize, _)>| found.map(|(at, _)| at);
        let is_unanswered = asked.is_some() && at(asked) > at(reply);
        Self {
            is_thinking: live.is_none() && (chat.turn.running || is_unanswered),
            asked: asked.map(|(_, message)| plain(&lines(&message.content))),
            reply: reply.map(|(_, message)| message.clone()),
            live,
        }
    }

    /// The same without what Fleet writes for the app to carry out.
    pub fn without_directives(mut self) -> Self {
        if let Some(live) = self.live.take() {
            let live = strip_streaming(&live);
            self.is_thinking = live.is_empty();
            self.live = (!live.is_empty()).then_some(live);
        }
        if let Some(reply) = &mut self.reply {
            let has_some = |block: &Block| block.text().is_some_and(|text| text.contains("[["));
            if reply.content.iter().any(has_some) {
                for block in &mut Arc::make_mut(reply).content {
                    if let Block::Text { text } = block {
                        *text = strip_directives(text);
                    }
                }
            }
        }
        self
    }

    pub fn line(&self) -> FleetLine {
        if let Some(live) = &self.live {
            let text = gist(live).text;
            return FleetLine::Live(if text.is_empty() { plain(live) } else { text });
        }
        if self.is_thinking {
            let asked = self.asked.as_ref();
            let asked = asked.map(|asked| format!("“{}” · ", js::head(asked, ASKED)));
            return FleetLine::Thinks(format!("{}Thinking…", asked.unwrap_or_default()));
        }
        let Some(reply) = &self.reply else {
            return FleetLine::Idle;
        };
        let said = gist(&lines(&reply.content));
        if said.text.is_empty() {
            return FleetLine::Idle;
        }
        FleetLine::Said {
            id: reply.id.clone(),
            text: said.text,
            more: said.more,
        }
    }

    /// Whether the user or Fleet said anything.
    pub fn has_spoken(&self) -> bool {
        self.asked.is_some() || self.reply.is_some()
    }

    /// Whether there is anything to look at.
    pub fn is_empty(&self) -> bool {
        self.reply.is_none() && self.live.is_none() && !self.is_thinking
    }
}
