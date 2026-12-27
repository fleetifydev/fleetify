//! The chat of a session, its messages made ready to draw.

use std::collections::HashMap;
use std::future::{poll_fn, Future};
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;

use fleetify_client::protocol::{Attachment, Session};
use fleetify_client::Client;
use fleetify_desktop::host::DesktopHost;
use fleetify_host::github::GitHubSetup;
use fleetify_host::introduction;
use fleetify_host::mcp_servers::McpStore;
use fleetify_host::remote_servers::RemoteServers;
use fleetify_host::session_removal::is_terminal_linked;
use fleetify_host::spawn_cards::SpawnCards;
use fleetify_host::ui_state::UiStateStore;
use fleetify_host::voice::WhisperModels;
use fleetify_viewmodel::agents::AgentsVm;
use fleetify_viewmodel::chat::given::Progress as GivenProgress;
use fleetify_viewmodel::chat::reading::{shown, title_of};
use fleetify_viewmodel::chat::turns::{self, Item, Reads};
use fleetify_viewmodel::chat::{
    Block, ChatTranscriptVm, ChatsVm, CompactionState, Message, Subagent, SubagentStatus,
    Transcript,
};
use fleetify_viewmodel::draft;
use fleetify_viewmodel::sessions::{SessionListVm, Sessions};
use fleetify_viewmodel::workspace::{agent_shown, word};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::composer::{Composer, Links};
use crate::core::Core;
use crate::draft::Drafting;
use crate::fleet::FleetMap;
use crate::updates::Updates;
use details::StepDetail;
use known::Known;
use messages::{AgentRun, Call, ChatMessage, LiveAnswer};

pub(crate) mod agent_sign_in;
pub(crate) mod cards;
pub(crate) mod details;
pub(crate) mod known;
pub(crate) mod markdown;
pub(crate) mod messages;
pub(crate) mod reads;
pub(crate) mod server;
pub(crate) mod spawn;

/// A window on the chat of a session, and what the user does in it. A command
/// returns at once, and what it did comes with the updates.
#[derive(uniffi::Object)]
pub struct Chat {
    vm: ChatTranscriptVm,
    /// The session it is of, if that isn't started yet.
    draft: Option<Arc<Drafting>>,
    /// The map it is under, if it is Fleet's own.
    map: Option<Arc<FleetMap>>,
    sessions: SessionListVm,
    agents: AgentsVm,
    /// The servers attached to the session, once they were asked for.
    servers: watch::Sender<Vec<Attachment>>,
    /// The user's servers.
    remote: RemoteServers,
    spawns: SpawnCards,
    reads: watch::Receiver<Reads>,
    chats: ChatsVm,
    client: Client,
    remembered: UiStateStore,
    whisper: WhisperModels,
    github: GitHubSetup,
    mcp: McpStore,
    services: Arc<dyn DesktopHost>,
    runtime: Handle,
    /// Keeps up with an agent whose run it is.
    _run: Option<Follows>,
    /// Its agent looks at the project first, if nothing was said yet.
    _introduction: Option<introduction::Shown>,
}

/// A task that ends with it.
struct Follows(AbortHandle);

impl Drop for Follows {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Chat {
    pub(crate) fn open(core: &Core, session_id: &str) -> Self {
        let chats = core.view_models.chats.clone();
        let vm = chats.open(session_id);
        let servers = watch::Sender::new(Vec::new());
        let tell = servers.clone();
        let (asked, id) = (core.link.client().clone(), session_id.to_owned());
        core.link.handle().spawn(async move {
            // Without an answer their tools are named by the servers' slugs.
            if let Ok(attached) = asked.attached_servers(&id).await {
                chats.set_servers(&id, attached.clone());
                tell.send_replace(attached);
            }
        });
        Self::new(core, vm, None, servers)
    }

    /// Fleet's own chat, under its map.
    pub(crate) fn of_fleet(core: &Core, map: Arc<FleetMap>) -> Self {
        let servers = watch::Sender::new(Vec::new());
        let chat = map.own.chat();
        map.own.read_access();
        Self {
            map: Some(map),
            ..Self::new(core, chat, None, servers)
        }
    }

    /// The chat of a session that isn't started yet.
    pub(crate) fn of_draft(core: &Core, draft: Arc<Drafting>) -> Self {
        let servers = watch::Sender::new(Vec::new());
        Self::new(core, draft.chat.clone(), Some(draft), servers)
    }

    fn new(
        core: &Core,
        vm: ChatTranscriptVm,
        draft: Option<Arc<Drafting>>,
        servers: watch::Sender<Vec<Attachment>>,
    ) -> Self {
        let models = &core.view_models;
        Self {
            vm,
            draft,
            map: None,
            sessions: models.sessions.clone(),
            agents: models.agents.clone(),
            servers,
            remote: core.servers.clone(),
            spawns: core.spawns.clone(),
            reads: core.reads.subscribe(),
            chats: models.chats.clone(),
            client: core.link.client().clone(),
            remembered: core.remembered.clone(),
            whisper: core.whisper.clone(),
            github: core.github.clone(),
            mcp: core.mcp.clone(),
            services: core.link.services(),
            runtime: core.link.handle().clone(),
            _run: None,
            _introduction: None,
        }
    }

    /// The chat of a session on a page of its own.
    pub(crate) fn on_page(core: &Core, session_id: &str) -> Self {
        let (models, runtime) = (&core.view_models, core.link.handle());
        let (sessions, chats) = (&models.sessions, &models.chats);
        let shown = introduction::show(sessions, chats, &core.remembered, runtime, session_id);
        Self {
            _introduction: Some(shown),
            ..Self::open(core, session_id)
        }
    }

    /// What the agent `agent_id` does that the one of a session started. One
    /// that is a session of its own has that one's chat.
    pub(crate) fn of_run(core: &Core, session_id: &str, agent_id: &str) -> Self {
        let sessions = core.view_models.sessions.sessions().snapshot().0;
        if sessions.iter().any(|session| session.id == agent_id) {
            return Self::open(core, agent_id);
        }
        let vm = core.view_models.chats.open(session_id);
        let (own, follows) = vm.run_of(agent_id);
        let follows = core.link.handle().spawn(follows);
        Self {
            _run: Some(Follows(follows.abort_handle())),
            ..Self::new(core, own, None, watch::Sender::new(Vec::new()))
        }
    }

    /// Looks for the call `id` in a message, or in the answer that is being
    /// written.
    fn with_call<T>(
        &self,
        message_id: Option<&str>,
        id: &str,
        read: impl FnOnce(Call<'_>) -> T,
    ) -> Option<T> {
        let transcript = self.vm.transcript().snapshot();
        let is_it =
            |block: &&Block| matches!(block, Block::ToolUse { tool_id, .. } if tool_id == id);
        let Some(message_id) = message_id else {
            let blocks = || transcript.answer.iter().map(|block| &**block);
            if let Some(call) = blocks().find(is_it) {
                return Call::of(call, blocks()).map(read);
            }
            let running = transcript.calls.get(id)?;
            return Some(read(Call {
                id,
                tool: &running.name,
                kind: None,
                input: &running.input,
                result: None,
            }));
        };
        let messages = shown(&transcript.messages);
        let message = messages.iter().find(|message| message.id == message_id)?;
        let call = message.content.iter().find(is_it)?;
        Call::of(call, message.content.iter()).map(read)
    }
}

#[uniffi::export]
impl Chat {
    /// Gets every update from now on, the first of them the whole chat.
    pub fn subscribe(&self) -> Arc<ChatUpdates> {
        Arc::new(ChatUpdates {
            chat: Updates::of(self.vm.transcript()),
            sessions: Updates::of(self.sessions.sessions()),
            servers: Mutex::new(self.servers.subscribe()),
            reads: Mutex::new(self.reads.clone()),
            session_id: self.vm.session_id().to_owned(),
            vms: (self.vm.clone(), self.sessions.clone()),
            remembered: self.remembered.clone(),
            told: Mutex::default(),
        })
    }

    /// What the user writes to the agent with. Whoever shows the chat has one.
    pub fn composer(&self) -> Arc<Composer> {
        Arc::new(Composer::new(Links {
            chat: self.vm.clone(),
            chats: self.chats.clone(),
            draft: self.draft.clone(),
            map: self.map.clone(),
            sessions: self.sessions.clone(),
            agents: self.agents.clone(),
            servers: self.servers.clone(),
            remote: self.remote.clone(),
            client: self.client.clone(),
            remembered: self.remembered.clone(),
            whisper: self.whisper.clone(),
            github: self.github.clone(),
            mcp: self.mcp.clone(),
            services: self.services.clone(),
            runtime: self.runtime.clone(),
            reads: self.reads.clone(),
        }))
    }

    /// What a tool was given and what it answered so far: of the call `step_id`
    /// in a message, or in the answer that is being written. Nothing when it
    /// isn't there any more.
    pub fn step_detail(&self, message_id: Option<String>, step_id: String) -> Option<StepDetail> {
        self.with_call(message_id.as_deref(), &step_id, |call| {
            StepDetail::of(call.tool, call.input, call.result)
        })
    }

    /// The image in this place of a message, as a `data:` URL.
    pub fn picture(&self, message_id: String, place: usize) -> Option<String> {
        let transcript = self.vm.transcript().snapshot();
        let mut messages = transcript.messages.iter();
        let message = messages.find(|message| message.id == message_id)?;
        match message.content.get(place)? {
            Block::Image(image) => Some(match &image.preview {
                Some(preview) => preview.clone(),
                None => format!("data:{};base64,{}", image.media_type, image.data),
            }),
            _ => None,
        }
    }

    /// Fetches the messages before the oldest one shown.
    pub fn load_older(&self) {
        self.vm.load_older();
    }

    /// Gives the agent the code its sign-in page showed.
    pub fn send_auth_code(&self, code: String) {
        self.vm.send_auth_code(&code);
    }

    /// Empties the chat.
    pub fn clear(&self) {
        let vm = self.vm.clone();
        self.runtime.spawn(async move {
            if let Err(error) = vm.clear().await {
                tracing::warn!(%error, "couldn't clear a chat");
            }
        });
    }

    /// Keeps a message's text in the memory of the session's project. Returns
    /// whether that worked.
    pub async fn remember(&self, text: String) -> bool {
        let (client, id) = (self.client.clone(), self.vm.session_id().to_owned());
        let kept = self
            .runtime
            .spawn(async move { client.remember(&id, &title_of(&text), &text).await });
        match kept.await {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                tracing::warn!(%error, "couldn't save a message to memory");
                false
            }
            Err(_) => false,
        }
    }
}

/// One subscriber's updates of a chat.
#[derive(uniffi::Object)]
pub struct ChatUpdates {
    chat: Updates<Transcript>,
    sessions: Updates<Sessions>,
    /// It has seen the servers that the subscriber was told of.
    servers: Mutex<watch::Receiver<Vec<Attachment>>>,
    /// Likewise.
    reads: Mutex<watch::Receiver<Reads>>,
    session_id: String,
    vms: (ChatTranscriptVm, SessionListVm),
    remembered: UiStateStore,
    told: Mutex<Told>,
}

/// A message or a turn, and what the chat shows of it.
type Read = (Item, ChatMessage);

/// What the subscriber has.
#[derive(Default)]
struct Told {
    known: Known,
    /// The messages, each with what it was made of, and all of those.
    messages: Vec<Read>,
    source: Arc<Vec<Arc<Message>>>,
    live: Option<LiveAnswer>,
    /// `None` before the first update.
    status: Option<ChatStatus>,
}

#[uniffi::export]
impl ChatUpdates {
    /// The next update, or nothing once the core has ended or this is closed.
    /// What happens while Swift is busy comes as one. One caller at a time.
    pub async fn next(&self) -> Option<ChatUpdate> {
        loop {
            let mut servers = self.servers().clone();
            let mut reads = self.reads().clone();
            {
                let mut attached = pin!(servers.changed());
                let mut read_as = pin!(reads.changed());
                // Once they are told, nobody is left to tell more.
                let (mut is_told, mut is_read) = (false, false);
                let goes_on = poll_fn(|cx| {
                    let mut has_changed = false;
                    if !is_told {
                        if let Poll::Ready(told) = attached.as_mut().poll(cx) {
                            is_told = true;
                            has_changed = told.is_ok();
                        }
                    }
                    if !is_read {
                        if let Poll::Ready(read) = read_as.as_mut().poll(cx) {
                            is_read = true;
                            has_changed |= read.is_ok();
                        }
                    }
                    let polled = [self.chat.drain(cx), self.sessions.drain(cx)];
                    if polled.contains(&None) {
                        return Poll::Ready(false);
                    }
                    if has_changed || polled.contains(&Some(true)) {
                        Poll::Ready(true)
                    } else {
                        Poll::Pending
                    }
                });
                if !goes_on.await {
                    return None;
                }
            }
            if let Some(update) = self.look() {
                return Some(update);
            }
        }
    }

    /// Unsubscribes. Whoever waits for the next update gets nothing.
    pub fn close(&self) {
        self.chat.close();
        self.sessions.close();
    }
}

impl ChatUpdates {
    fn servers(&self) -> MutexGuard<'_, watch::Receiver<Vec<Attachment>>> {
        self.servers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn reads(&self) -> MutexGuard<'_, watch::Receiver<Reads>> {
        self.reads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the subscriber hasn't been told.
    fn look(&self) -> Option<ChatUpdate> {
        let transcript = self.vms.0.transcript().snapshot();
        let sessions = self.vms.1.sessions().snapshot();
        let reads = *self.reads().borrow_and_update();
        let servers = self.servers().borrow_and_update().clone();
        let known = Known::of(&transcript, &sessions, &servers, reads);
        let session = sessions.0.iter().find(|one| one.id == self.session_id);
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);

        let had = std::mem::take(&mut told.messages);
        let is_same_known = known == told.known;
        let is_first = told.status.is_none();
        let mut changes = Vec::new();
        // With every part of an answer that is written, they stay as they are.
        let messages = if is_same_known && Arc::ptr_eq(&told.source, &transcript.messages) {
            had
        } else {
            let messages = read_all(&transcript.messages, &had, &known, is_same_known);
            if !is_first {
                message_changes(&had, &messages, &mut changes);
            }
            messages
        };
        let live = messages::live(&transcript, &known);
        let session = session.map(|session| &**session);
        let is_draft = self.session_id == draft::ID;
        let is_unset = session
            .is_some_and(|session| introduction::is_unset(session, &transcript, &self.remembered));
        let status = ChatStatus {
            is_unset,
            ..ChatStatus::of(&transcript, session, is_draft, &messages)
        };
        if !is_first {
            if live != told.live {
                changes.push(ChatChange::Live { live: live.clone() });
            }
            if Some(&status) != told.status.as_ref() {
                changes.push(ChatChange::Status {
                    status: status.clone(),
                });
            }
        }
        let first = is_first.then(|| ChatState {
            messages: owned(&messages),
            live: live.clone(),
            status: status.clone(),
        });
        *told = Told {
            known,
            messages,
            source: transcript.messages.clone(),
            live,
            status: Some(status),
        };
        match first {
            Some(chat) => Some(ChatUpdate::Reset {
                chat: Box::new(chat),
            }),
            None if changes.is_empty() => None,
            None => Some(ChatUpdate::Changes { changes }),
        }
    }
}

/// The messages to show. One that is as it was isn't read again.
fn read_all(
    messages: &[Arc<Message>],
    had: &[Read],
    known: &Known,
    is_same_known: bool,
) -> Vec<Read> {
    let had: HashMap<_, _> = if is_same_known {
        had.iter().map(|one| (&*one.1.id, one)).collect()
    } else {
        HashMap::new()
    };
    let read = |(_, item): (usize, Item)| {
        let id = match &item {
            Item::Message(message) => &*message.id,
            Item::Turn(turn) => &*turn.id,
        };
        let same = had.get(id).filter(|(of, _)| *of == item);
        let made = match (same, &item) {
            (Some((_, made)), _) => made.clone(),
            (None, Item::Message(message)) => messages::read(message, known)?,
            (None, Item::Turn(turn)) => messages::turn(turn, known),
        };
        Some((item, made))
    };
    let items = turns::items(&shown(messages), known.reads);
    items.into_iter().filter_map(read).collect()
}

fn owned(messages: &[Read]) -> Vec<ChatMessage> {
    messages
        .iter()
        .map(|(_, message)| message.clone())
        .collect()
}

/// What turns `had` into `now`: what is between the first and the last message
/// that came or went is replaced, and of the rest what changed.
fn message_changes(had: &[Read], now: &[Read], changes: &mut Vec<ChatChange>) {
    let named = |(one, other): &(&Read, &Read)| one.1.id == other.1.id;
    let start = had.iter().zip(now).take_while(named).count();
    let end = had[start..]
        .iter()
        .rev()
        .zip(now[start..].iter().rev())
        .take_while(named)
        .count();
    let (had_end, now_end) = (had.len() - end, now.len() - end);
    if had_end > start || now_end > start {
        changes.push(ChatChange::Spliced {
            at: start,
            removed: had_end - start,
            messages: owned(&now[start..now_end]),
        });
    }
    let head = (0..start).zip(had.iter().zip(now));
    let tail = (now_end..).zip(had[had_end..].iter().zip(&now[now_end..]));
    changes.extend(
        head.chain(tail)
            .filter(|(_, (had, now))| had.1 != now.1)
            .map(|(at, (_, now))| ChatChange::Updated {
                at,
                message: now.1.clone(),
            }),
    );
}

/// What a subscriber gets.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ChatUpdate {
    /// All there is to show: the first update.
    Reset { chat: Box<ChatState> },
    /// What changed since the update before, in the order to apply it.
    Changes { changes: Vec<ChatChange> },
}

/// A chat at one moment.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChatState {
    pub messages: Vec<ChatMessage>,
    pub live: Option<LiveAnswer>,
    pub status: ChatStatus,
}

/// One change of a chat, its places as they are when it is applied.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ChatChange {
    /// `messages` take the place of the `removed` messages from `at` on.
    Spliced {
        at: usize,
        removed: usize,
        messages: Vec<ChatMessage>,
    },
    /// The message at `at` is the same one, with something new to it.
    Updated {
        at: usize,
        message: ChatMessage,
    },
    /// The answer that is being written is this now.
    Live {
        live: Option<LiveAnswer>,
    },
    Status {
        status: ChatStatus,
    },
}

/// What else there is to know of a chat.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChatStatus {
    /// A turn runs.
    pub running: bool,
    /// The newest messages were asked for and came, or couldn't. Until then a
    /// chat without messages is not empty but unknown.
    pub loaded: bool,
    /// There may be older messages than those here (`Chat::load_older`).
    pub has_older: bool,
    pub loading_older: bool,
    /// It is of a session that isn't started yet, and nothing was said so far:
    /// the composer is in the middle of the page.
    pub is_landing: bool,
    /// Nothing was said so far in the chat of a session that is there already:
    /// where it works can be picked over the composer.
    pub is_unset: bool,
    /// The user can empty it.
    pub can_clear: bool,
    /// What goes on below the messages.
    pub progress: Vec<ChatProgress>,
    /// How far the sessions are that this one gave work, by their IDs.
    pub given: HashMap<String, GivenProgress>,
    /// The agent whose run shows beside the chat: one that its own started.
    pub agent: Option<AgentLook>,
    /// How many it has started, and whether the last of them works.
    pub agents: usize,
    pub agent_works: bool,
}

/// An agent that the chat's own started.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgentLook {
    pub id: String,
    pub description: String,
    /// What kind of agent it is.
    pub kind: Option<String>,
    pub status: AgentRun,
    /// How it stands, in a word.
    pub word: String,
    /// What it came to, once it has.
    pub summary: Option<String>,
}

impl AgentLook {
    fn of(agent: &Subagent) -> Self {
        let has_ended = agent.status != SubagentStatus::Running;
        let summary = agent.summary.clone().filter(|_| has_ended);
        Self {
            id: agent.id.clone(),
            description: agent.description.clone(),
            kind: agent.task_type.clone().filter(|kind| !kind.is_empty()),
            status: agent.status.into(),
            word: word(agent.status).to_owned(),
            summary: summary.filter(|summary| !summary.trim().is_empty()),
        }
    }
}

/// Something that takes a while: a container that starts, or a compaction.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChatProgress {
    pub says: String,
    /// How much is done, from 0 to 1, when it is known.
    pub part: Option<f64>,
    /// When it started, in Unix milliseconds, where the chat says how long ago
    /// that was.
    pub since: Option<i64>,
}

impl ChatStatus {
    fn of(
        transcript: &Transcript,
        session: Option<&Session>,
        is_draft: bool,
        messages: &[Read],
    ) -> Self {
        let history = &transcript.history;
        let container = transcript.container.as_ref().map(|container| ChatProgress {
            says: if container.detail.is_empty() {
                container.step.clone()
            } else {
                container.detail.clone()
            },
            part: container.pct,
            since: None,
        });
        let compaction = transcript
            .compaction
            .as_ref()
            .filter(|compaction| compaction.state == CompactionState::Running)
            .map(|compaction| ChatProgress {
                says: "Compacting conversation…".to_owned(),
                part: None,
                since: Some(compaction.started_at),
            });
        let started = transcript.subagents.iter();
        let started = started.filter(|one| one.kind.as_deref() != Some("local_bash"));
        let last = started.clone().next_back();
        let shown = agent_shown(&transcript.subagents, transcript.subagent.as_deref());
        Self {
            agent: shown.map(|agent| AgentLook::of(agent)),
            agents: started.count(),
            agent_works: last.is_some_and(|one| one.status == SubagentStatus::Running),
            running: transcript.turn.running,
            loaded: history.loaded,
            has_older: history.older,
            loading_older: history.loading_older,
            // The backend keeps the messages of a terminal's session.
            can_clear: !messages.is_empty()
                && !is_draft
                && !session.is_some_and(is_terminal_linked),
            is_landing: is_draft && draft::is_landing(transcript),
            is_unset: false,
            progress: container.into_iter().chain(compaction).collect(),
            given: {
                let given = transcript.dispatches.iter();
                given
                    .map(|(id, now)| (id.clone(), GivenProgress::of(now)))
                    .collect()
            },
        }
    }
}
