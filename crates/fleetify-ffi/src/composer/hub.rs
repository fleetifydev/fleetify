//! The composer under Fleet's map: it writes to Fleet, or to the agents that
//! are selected there.

use fleetify_client::protocol::{AgentMode, SessionChange};
use fleetify_viewmodel::chat::working::{so_far, Working};
use fleetify_viewmodel::chat::{Block, ChatTranscriptVm, Outgoing, Role};
use fleetify_viewmodel::draft::{self, FLEET_ID};
use fleetify_viewmodel::fleet::ask;
use fleetify_viewmodel::fleet::bar::{Exchange, FleetLine, IDLE};
use fleetify_viewmodel::fleet::plan::{is_goal, PLANS_NEXT};
use fleetify_viewmodel::fleet::turn::{fleet_turn, invites, FleetMode, FleetOrder, Mention};

use super::files::{outgoing, Added};
use super::sending::Unsent;
use super::state::MentionRow;
use super::{Composer, Now};
use crate::chat::known::Known;
use crate::chat::messages::{live, ChatPiece};
use crate::fleet::below::Aim;

/// What the composer under the map shows besides.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ComposerOnMap {
    /// Fleet's own chat in one line, and what there is to read of it.
    pub line: FleetSays,
    pub last: FleetLast,
    /// Anything was said in that chat.
    pub has_spoken: bool,
    /// Nothing was: its messages were read, and there is none.
    pub is_silent: bool,
    /// A message goes to agents, and not to Fleet.
    pub has_target: bool,
    /// Said over the composer while the next message is a goal, unless the box
    /// of the last one is there.
    pub plans_next: Option<String>,
    pub mode: FleetModeRow,
    pub modes: Vec<FleetModeRow>,
    /// How the agents run that Fleet starts, once that was read.
    pub access: Option<FleetAccess>,
    /// Fleet's chat is another one by now, which takes a composer of its own.
    pub is_over: bool,
}

/// The one line of Fleet's own chat.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetSays {
    /// Nothing was said yet.
    Idle {
        text: String,
    },
    /// What it writes at the moment.
    Live {
        text: String,
    },
    Thinks {
        text: String,
    },
    Said {
        /// Which reply it is.
        id: String,
        text: String,
        /// There is more to read than the line.
        has_more: bool,
    },
}

/// What was said last in Fleet's own chat.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FleetLast {
    /// What the user wrote last.
    pub asked: Option<String>,
    /// The texts of the answer, in markdown.
    pub texts: Vec<String>,
    /// The answer is still to come, or to go on.
    pub is_waiting: bool,
    /// The one that goes on, with what Fleet did for it.
    pub live: Vec<ChatPiece>,
    /// What it does now.
    pub working: Option<Working>,
}

/// How much Fleet does with a message on its own.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetModeRow {
    pub mode: FleetMode,
    pub name: String,
    pub about: String,
    pub is_on: bool,
}

/// How the agents run that Fleet starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetAccess {
    /// They ask before they edit or run a command.
    Ask,
    /// They run without asking.
    Full,
}

impl From<AgentMode> for FleetAccess {
    fn from(mode: AgentMode) -> Self {
        match mode {
            AgentMode::Ask => Self::Ask,
            AgentMode::Full => Self::Full,
        }
    }
}

impl From<FleetAccess> for AgentMode {
    fn from(access: FleetAccess) -> Self {
        match access {
            FleetAccess::Ask => Self::Ask,
            FleetAccess::Full => Self::Full,
        }
    }
}

impl From<FleetLine> for FleetSays {
    fn from(line: FleetLine) -> Self {
        match line {
            FleetLine::Idle => Self::Idle {
                text: IDLE.to_owned(),
            },
            FleetLine::Live(text) => Self::Live { text },
            FleetLine::Thinks(text) => Self::Thinks { text },
            FleetLine::Said { id, text, more } => Self::Said {
                id,
                text,
                has_more: more,
            },
        }
    }
}

impl From<Exchange> for FleetLast {
    fn from(exchange: Exchange) -> Self {
        let is_waiting = exchange.live.is_some() || exchange.is_thinking;
        let reply = exchange.reply.filter(|_| !is_waiting);
        let texts = match (exchange.live, reply) {
            (Some(live), _) => vec![live],
            (None, Some(reply)) => {
                let texts = reply.content.iter().filter_map(Block::text);
                texts.map(str::to_owned).collect()
            }
            (None, None) => Vec::new(),
        };
        let has_words = |text: &String| !text.trim().is_empty();
        Self {
            asked: exchange.asked,
            texts: texts.into_iter().filter(has_words).collect(),
            is_waiting,
            live: Vec::new(),
            working: None,
        }
    }
}

/// For how long something goes on that started at `since`, by `now`, both in Unix
/// milliseconds.
#[uniffi::export]
pub fn working_for(since: i64, now: i64) -> Option<String> {
    so_far(since, now)
}

impl MentionRow {
    pub(super) fn of(mention: &Mention) -> Self {
        let name = mention.name().to_owned();
        match mention {
            Mention::Agent { folder, status, .. } => {
                let word = match &**status {
                    "running" | "waiting" | "starting" => status,
                    _ => "idle",
                };
                let about = if folder.is_empty() { word } else { folder };
                Self {
                    name,
                    about: about.to_owned(),
                    has_folder: !folder.is_empty(),
                    status: Some(word.to_owned()),
                }
            }
            Mention::Folder { path, .. } => Self {
                name,
                about: path.clone(),
                has_folder: true,
                status: None,
            },
        }
    }
}

#[uniffi::export]
impl Composer {
    /// Has Fleet do so much with a message on its own.
    pub fn set_fleet_mode(&self, mode: FleetMode) {
        let now = self.now();
        now.links.remembered.update(|kept| kept.fleet_mode = mode);
        now.door.knock();
    }

    /// Has the agents run so that Fleet starts from now on.
    pub fn set_fleet_access(&self, access: FleetAccess) {
        if let Some(map) = &self.links.map {
            map.own.set_access(access.into());
        }
    }
}

impl Now {
    /// Whether the chat is Fleet's, whose session isn't there yet.
    pub(super) fn is_new_fleet(&self) -> bool {
        self.links.chat.session_id() == FLEET_ID
    }

    /// Whether the chat's session isn't started yet.
    pub(super) fn is_draft(&self) -> bool {
        self.links.draft.is_some() || self.is_new_fleet()
    }

    /// Who a message goes to by what is selected on the map.
    fn aim(&self) -> Aim {
        let map = self.links.map.as_ref();
        map.map(|map| map.aim()).unwrap_or_default()
    }

    pub(super) fn has_target(&self) -> bool {
        self.aim().target.is_some()
    }

    fn fleet_mode(&self) -> FleetMode {
        self.links.remembered.get().fleet_mode
    }

    /// What the empty field says under the map, unless Fleet asks something.
    pub(super) fn invites(&self) -> Option<String> {
        if self.links.map.is_none() || self.is_locked() || self.answering.is_some() {
            return None;
        }
        let aim = self.aim();
        let (target, mode) = (aim.target.as_ref(), self.fleet_mode());
        Some(invites(target, aim.is_hub_selected, mode))
    }

    /// Takes what became of Fleet's own session, and says to the map whether
    /// anything was said in its chat.
    pub(super) fn look_at_map(&mut self) {
        let Some(map) = self.links.map.clone() else {
            return;
        };
        map.set_spoken(Exchange::of(&self.seen).has_spoken());
        let failed = self.is_new_fleet().then(|| map.own.take_failed());
        if let Some((why, unsent)) = failed.flatten() {
            let text = draft::not_started(&why);
            self.links.chat.note(Role::Assistant, Block::Text { text });
            self.put_back(unsent);
        }
    }

    pub(super) fn on_map(&self) -> Option<ComposerOnMap> {
        let map = self.links.map.as_ref()?;
        let exchange = Exchange::of(&self.seen).without_directives();
        let on = self.fleet_mode();
        let row = |mode: FleetMode| FleetModeRow {
            mode,
            name: mode.name().to_owned(),
            about: mode.about().to_owned(),
            is_on: mode == on,
        };
        // What is being said would go with the composer.
        let is_other = map.own.id() != self.links.chat.session_id();
        // One for an agent goes to that agent.
        let has_target = self.has_target();
        let plans_next = (on.plans() && !has_target).then(|| PLANS_NEXT.to_owned());
        Some(ComposerOnMap {
            line: exchange.line().into(),
            has_spoken: exchange.has_spoken(),
            is_silent: self.seen.history.loaded && !exchange.has_spoken(),
            last: self.last(exchange),
            has_target,
            plans_next,
            mode: row(on),
            modes: FleetMode::ALL.into_iter().map(row).collect(),
            access: map.own.access().map(Into::into),
            is_over: is_other && !self.dictation.is_dictating(),
        })
    }

    fn last(&self, exchange: Exchange) -> FleetLast {
        let is_live = exchange.live.is_some();
        let mut last = FleetLast::from(exchange);
        if is_live {
            let reads = *self.links.reads.borrow();
            let known = Known::of(&self.seen, &self.sessions, &self.servers, reads);
            let answer = live(&self.seen, &known);
            last.live = answer.map(|answer| answer.pieces).unwrap_or_default();
            last.working = self.with_names(|names| Working::of(&self.seen, reads, names));
        }
        last
    }

    /// The names that are marked in what was typed.
    pub(super) fn known_names(&self) -> Vec<String> {
        let mut names = self.mentioned.clone();
        let map = self.links.map.as_ref();
        if let Some(map) = map.filter(|_| self.text.contains('@')) {
            let titles = map.own.agents().into_iter();
            names.extend(titles.map(|session| session.title.clone()));
            names.retain(|name| !name.is_empty());
        }
        names
    }

    /// The agents that can be mentioned with what was typed, and their folders.
    pub(super) fn mentions(&self, typed: &str) -> Vec<Mention> {
        let agents = self.links.map.iter().flat_map(|map| map.own.agents());
        let agents: Vec<_> = agents.filter(|one| one.archived_at.is_none()).collect();
        Mention::all(agents.iter().map(|session| &**session), typed)
    }

    // ── What goes out ──

    /// Sends what was typed to the agents that are selected, at once. False
    /// when it is for Fleet.
    pub(super) fn send_to_target(&mut self) -> bool {
        if self.is_empty() {
            return self.has_target();
        }
        let (text, files) = (self.text.trim().to_owned(), self.files.clone());
        let told = self.tell_target(&text, &files);
        if told {
            self.sent_it(false);
        }
        told
    }

    /// Sends a message to the agents that are selected. False without any.
    pub(super) fn tell_target(&mut self, text: &str, files: &[Added]) -> bool {
        let Some(map) = self.links.map.clone() else {
            return false;
        };
        let Some(target) = map.aim().target else {
            return false;
        };
        let message = outgoing(text, files);
        for id in &target.ids {
            map.send_to(id, message.clone());
        }
        self.sent.add(text);
        true
    }

    /// Does what a message to Fleet says that the app carries out itself. False
    /// when it is none.
    pub(super) fn order_fleet(&mut self, text: &str) -> bool {
        let Some(map) = &self.links.map else {
            return false;
        };
        let Some(order) = FleetOrder::read(text) else {
            return false;
        };
        let all = map.own.agents();
        let all = all.iter().map(|session| &**session);
        let agents = if order == FleetOrder::Status {
            all.collect()
        } else {
            order.agents(all)
        };
        let sessions = &self.links.sessions;
        for session in &agents {
            let (name, chat) = (session.title.clone(), self.links.chat.clone());
            match order {
                FleetOrder::Stop(_) => {
                    let stops = sessions.stop(&session.id);
                    let done = async move { stops.await.is_ok() };
                    self.links.runtime.spawn(tell_if_not(done, name, chat));
                }
                FleetOrder::Restart(_) => {
                    let restarts = sessions.restart(&session.id);
                    let done = async move { restarts.await.is_ok() };
                    self.links.runtime.spawn(tell_if_not(done, name, chat));
                }
                FleetOrder::New | FleetOrder::Status => {}
            }
        }
        let reply = order.reply(&agents);
        let chat = &self.links.chat;
        let text = text.to_owned();
        chat.note(Role::User, Block::Text { text });
        chat.note(Role::Assistant, Block::Text { text: reply });
        true
    }

    /// Has Fleet plan what the user wrote, if that is a goal in the mode that
    /// is on. False when it is none.
    pub(super) fn plan(&self, text: &str) -> bool {
        let mode = self.fleet_mode();
        match &self.links.map {
            Some(map) if is_goal(text, mode) => {
                map.planning.plan(text, mode == FleetMode::Auto);
                true
            }
            _ => false,
        }
    }

    /// Adds what goes to Fleet with a message.
    pub(super) fn with_roster(&self, message: Outgoing) -> Outgoing {
        let Some(map) = &self.links.map else {
            return message;
        };
        let agents = map.own.agents();
        let gives_out = self.fleet_mode() == FleetMode::Auto;
        let turn = fleet_turn(agents.iter().map(|session| &**session), gives_out);
        Outgoing {
            fleet_turn: Some(turn),
            ..message
        }
    }

    /// Tells every agent what a message to Fleet says to all of them as well.
    pub(super) fn tell_everyone(&self, message: &Outgoing) {
        if let Some(map) = &self.links.map {
            map.own.tell_everyone(message, Some(map));
        }
    }

    /// Starts Fleet's own session with its first message, set up as `change`
    /// says, and then tells every agent if it is for all of them. False while
    /// one is being started, or when it is there and this composer is about to
    /// go.
    pub(super) fn start_fleet(
        &mut self,
        message: Outgoing,
        text: &str,
        files: &[Added],
        change: SessionChange,
    ) -> bool {
        let Some(map) = self.links.map.clone().filter(|map| map.own.can_start()) else {
            return false;
        };
        self.change(change);
        let chat = &self.links.chat;
        let said = message.text.clone();
        chat.note(Role::User, Block::Text { text: said });
        let unsent = Unsent::new(text.to_owned(), files.to_vec());
        map.start_fleet(message, unsent);
        true
    }

    /// Sends the answers to what Fleet asked in a message: to Fleet alone, and
    /// as they are. False when they didn't go out.
    pub(super) fn answer_fleet(&self, answers: String) -> bool {
        let model_name = match self.model_now() {
            Ok(gone) => gone,
            Err(why) => {
                self.links.chat.note_error(&why);
                return false;
            }
        };
        self.change(SessionChange {
            model_name,
            ..SessionChange::default()
        });
        let message = Outgoing {
            text: answers,
            ..Outgoing::default()
        };
        self.links.chat.send(self.with_roster(message));
        true
    }

    /// Lets go of the questions in a message of Fleet's. False when these are
    /// the agent's, which waits for the answer.
    pub(super) fn is_done_with(&mut self, id: &str) -> bool {
        let is_ours = self.links.map.is_some() && ask::is_of_message(id);
        if is_ours {
            self.done_with = Some(id.to_owned());
            self.look_at_questions();
        }
        is_ours
    }

    /// Escape in the field under the map: stops Fleet as its button does. False
    /// when the field is all there is to leave.
    pub(super) fn stop_fleet(&self) -> bool {
        let runs = self.seen.turn.running && !self.has_target();
        let stops = runs || self.asking.is_some();
        // The stop first: after a no Fleet would go on for a moment.
        if stops {
            self.links.chat.stop();
        }
        self.deny();
        stops
    }
}

/// Says in Fleet's chat when what the user ordered didn't work.
async fn tell_if_not(
    done: impl std::future::Future<Output = bool>,
    name: String,
    chat: ChatTranscriptVm,
) {
    if !done.await {
        chat.note_error(&format!("{name}: that did not work"));
    }
}
