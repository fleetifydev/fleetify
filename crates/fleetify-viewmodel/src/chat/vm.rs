//! The chats as they live: the board of them, joined to the backend, to the
//! session list and to the windows that show them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fleetify_client::live::{Events, Live, LiveEvent};
use fleetify_client::protocol::{
    is_display_only, now_ms, Answer, Command, Event, Session, SessionChange,
};
use fleetify_client::{Client, ClientError};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{sleep, sleep_until, Instant};

use super::board::Board;
use super::composer::context_used;
use super::context::{Effect, EnhanceError, Known, Rows, PAGE};
use super::history::Messages;
use super::message::{Attachment, Block, Message, Role, NOTE};
use super::orders::{self, Context, Order};
use super::send::Outgoing;
use super::state::Chat;
use super::transcript::{Subagent, Transcript};
use crate::agents::Lineup;
use crate::clock;
use crate::draft;
use crate::observe::{Observable, Pace, Publisher, Subscription};
use crate::sessions::{CommandError, SessionListVm, Sessions};
use crate::usage::{AccountUse, Held, Report, Runs, Usage};
use crate::work::{Asks, Calls, Closed, Step};

/// Every chat of the app. Cheap to clone; it ends once every clone and every
/// [`ChatTranscriptVm`] is dropped.
///
/// It goes on without a window: a chat that runs is followed until nothing
/// happens in it any more, and the session list shows what it does.
#[derive(Clone)]
pub struct ChatsVm {
    asks: Asks<Core>,
    latest: Latest,
    usage: Observable<Usage>,
}

/// One session's chat, for as long as a window shows it. Cheap to clone; the
/// chat counts as shown until every clone is dropped.
///
/// A command is given when it is called. What comes of it shows in the
/// transcript: none fails for want of a connection, it goes out with the next
/// one, or the chat says that it came too late.
#[derive(Clone)]
pub struct ChatTranscriptVm {
    window: Arc<Window>,
    transcript: Observable<Transcript>,
}

struct Window {
    asks: Asks<Core>,
    number: u64,
    session_id: String,
}

/// What each chat showed last, so a window starts with it.
type Latest = Arc<Mutex<HashMap<String, Transcript>>>;

/// Why a chat wasn't emptied.
#[derive(Debug, thiserror::Error)]
pub enum ClearError {
    #[error(transparent)]
    Backend(#[from] ClientError),
    #[error(transparent)]
    Closed(#[from] Closed),
}

impl ChatsVm {
    /// The chats over `client` and the connection `live` with its `events`,
    /// both of the same backend. They tell `list` what each does. The caller
    /// spawns the task on a tokio runtime.
    pub fn new(
        client: Client,
        live: Live,
        events: Events,
        list: SessionListVm,
    ) -> (Self, impl Future<Output = ()> + Send + 'static) {
        let (asks, asked) = Asks::new();
        let latest = Latest::default();
        let sessions = list.sessions().subscribe();
        let told = Publisher::new(Usage::default());
        let usage = told.observable();
        let core = Core {
            board: Board::new(Box::new(|| uuid::Uuid::new_v4().to_string())),
            client,
            live,
            known: list.sessions().clone(),
            list,
            windows: HashMap::new(),
            enhancing: HashMap::new(),
            calls: Calls::new(),
            latest: latest.clone(),
            usage: Usage::default(),
            reads_accounts: false,
            told,
        };
        let vm = Self {
            asks,
            latest,
            usage,
        };
        (vm, core.run(asked, events, sessions))
    }

    /// What a chat showed last, if it was open.
    pub fn known(&self, session_id: &str) -> Option<Transcript> {
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        latest.get(session_id).cloned()
    }

    /// The attached server that a session's agent asks to use now.
    pub fn asks_about(&self, session_id: &str) -> Option<String> {
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = latest.get(session_id)?.permission.as_ref()?;
        Some(asked.server.as_ref()?.name.clone())
    }

    /// A window on `session_id`'s chat. It starts with what the chat showed
    /// last, and the messages are fetched.
    pub fn open(&self, session_id: &str) -> ChatTranscriptVm {
        let id = session_id.to_owned();
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let first = latest.get(session_id).cloned().unwrap_or_default();
        drop(latest);
        let shown = Publisher::new(first);
        let transcript = shown.observable();
        // Any number no other window has.
        let number = NEXT_WINDOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.asks.tell(move |core| {
            core.board.open(&id, now());
            core.windows.entry(id).or_default().insert(number, shown);
        });
        let window = Arc::new(Window {
            asks: self.asks.clone(),
            number,
            session_id: session_id.to_owned(),
        });
        ChatTranscriptVm { window, transcript }
    }

    /// A window on the chat of the session that isn't started yet. It is
    /// empty: nothing of an earlier one is left, and nothing is fetched.
    pub fn open_draft(&self) -> ChatTranscriptVm {
        self.open_new(draft::ID)
    }

    /// As [`open_draft`](Self::open_draft), for the one that goes by `id`
    /// until it is started.
    pub fn open_new(&self, id: &str) -> ChatTranscriptVm {
        let session_id = id.to_owned();
        let mut first = Transcript::default();
        first.history.loaded = true;
        first.history.older = false;
        let shown = Publisher::new(first.clone());
        let transcript = shown.observable();
        let number = NEXT_WINDOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.asks.tell(move |core| {
            core.board.start_draft(&session_id, first);
            let windows = BTreeMap::from([(number, shown)]);
            core.windows.insert(session_id, windows);
        });
        let window = Arc::new(Window {
            asks: self.asks.clone(),
            number,
            session_id: id.to_owned(),
        });
        ChatTranscriptVm { window, transcript }
    }

    /// The server that a turn of `session_id` was refused for was found ready
    /// since: the card in the message `message_id` says so.
    pub fn refusal_fixed(&self, session_id: &str, message_id: &str) {
        let (id, message) = (session_id.to_owned(), message_id.to_owned());
        self.asks.tell(move |core| {
            core.board
                .on(&id, now(), |chat, _| chat.refusal_fixed(&message));
        });
    }

    /// Looks at the run of the agent `agent_id` that the one of `session_id`
    /// started.
    pub fn look_at(&self, session_id: &str, agent_id: &str) {
        let (id, agent) = (session_id.to_owned(), agent_id.to_owned());
        self.asks.tell(move |core| {
            core.board
                .on(&id, now(), |chat, _| chat.shown.subagent = Some(agent));
        });
    }

    /// When the user wrote, in all chats that were open, in Unix milliseconds.
    pub fn prompted(&self) -> Vec<i64> {
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let messages = latest.values().flat_map(|chat| chat.messages.iter());
        messages
            .filter(|message| message.role == Role::User)
            .filter_map(|message| clock::parse(&message.timestamp))
            .collect()
    }

    /// What the agents tell of their accounts.
    pub fn usage(&self) -> &Observable<Usage> {
        &self.usage
    }

    /// Takes back what was kept of [`Usage::accounts`] and [`Usage::runs`].
    pub fn restore_usage(&self, accounts: Vec<AccountUse>, runs: Runs) {
        self.asks.tell(move |core| {
            core.usage.restore(accounts);
            core.usage.restore_runs(runs);
            core.told.publish(core.usage.clone());
        });
    }

    /// Asks the agents how their accounts are paid for. Until they answered,
    /// and for those that don't, it is known once a session on one runs.
    pub fn read_accounts(&self) {
        self.asks.tell(|core| {
            if std::mem::replace(&mut core.reads_accounts, true) {
                return;
            }
            let client = core.client.clone();
            let asked = async move { client.agent_accounts().await };
            core.calls.start(asked, |core, accounts| {
                core.reads_accounts = false;
                if let Ok(accounts) = accounts {
                    core.usage.list(accounts);
                    core.told.publish(core.usage.clone());
                }
            });
        });
    }

    /// The servers attached to a session, whose tools its prompts name.
    pub fn set_servers(&self, session_id: &str, servers: Vec<Attachment>) {
        let id = session_id.to_owned();
        self.asks.tell(move |core| core.board.attach(&id, servers));
    }

    /// The user signed in to `provider`'s agent, with the account
    /// `account_id` or the machine's own. The messages that waited for it go
    /// out again.
    pub fn signed_in(&self, provider: &str, account_id: Option<&str>) {
        let provider = provider.to_owned();
        let account_id = account_id.map(str::to_owned);
        self.asks.tell(move |core| {
            core.board
                .signed_in(&provider, account_id.as_deref(), now());
        });
    }
}

static NEXT_WINDOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl ChatTranscriptVm {
    /// What the agent `id` does that this chat's own started, as a chat of its
    /// own. The caller spawns the task that keeps up with it, and stops it.
    pub fn run_of(&self, id: &str) -> (Self, impl Future<Output = ()> + Send + 'static) {
        let whole = self.transcript.clone();
        let agent = |now: &Transcript, id: &str| {
            let agent = now.subagents.iter().find(|agent| agent.id == id);
            agent.cloned()
        };
        let log = |agent: Option<&Arc<Subagent>>| {
            agent.map(|agent| agent.transcript()).unwrap_or_default()
        };
        let mut had = agent(&whole.snapshot(), id);
        let shown = Publisher::new(log(had.as_ref()));
        let own = Self {
            window: self.window.clone(),
            transcript: shown.observable(),
        };
        let id = id.to_owned();
        let follows = async move {
            let mut changes = whole.subscribe();
            while changes.next().await.is_some() {
                let now = agent(&whole.snapshot(), &id);
                let is_same = match (&now, &had) {
                    (Some(now), Some(had)) => Arc::ptr_eq(now, had),
                    (now, had) => now.is_none() && had.is_none(),
                };
                if !is_same {
                    shown.publish(log(now.as_ref()));
                    had = now;
                }
            }
        };
        (own, follows)
    }

    pub fn session_id(&self) -> &str {
        &self.window.session_id
    }

    /// The chat, to watch.
    pub fn transcript(&self) -> &Observable<Transcript> {
        &self.transcript
    }

    fn act(&self, act: impl FnOnce(&mut Chat, &mut super::context::Cx) + Send + 'static) {
        let id = self.window.session_id.clone();
        self.window
            .asks
            .tell(move |core| core.board.on(&id, now(), act));
    }

    fn command(&self, command: Command) {
        self.act(|chat, cx| {
            chat.command(cx, command);
        });
    }

    /// Sends a message. It shows at once, and goes out when the turn that
    /// runs is done.
    pub fn send(&self, message: Outgoing) {
        self.act(|chat, cx| chat.send(cx, message));
    }

    /// Changes how the session's agent runs, from its next message on:
    /// [`SessionListVm::set_up`]. What is sent meanwhile waits for it.
    pub fn set_up(
        &self,
        change: SessionChange,
    ) -> impl Future<Output = Result<(), CommandError>> + Send + 'static {
        let id = self.window.session_id.clone();
        let answer = self.window.asks.ask(move |core, answer| {
            core.set_up(id, change, |_, _, done| {
                let _ = answer.send(done);
            });
        });
        async { answer.await.unwrap_or_else(|closed| Err(closed.into())) }
    }

    /// Stops the turn. What it wrote stays, its agent too.
    pub fn stop(&self) {
        self.act(Chat::stop);
    }

    /// Answers the permission prompt `id`. `always` allows the same without
    /// asking from now on. `message` tells another backend's agent why not.
    pub fn answer_permission(
        &self,
        id: &str,
        approved: bool,
        always: bool,
        message: Option<String>,
    ) {
        let id = id.to_owned();
        self.act(move |chat, cx| chat.answer_permission(cx, id, approved, always, message));
    }

    /// Answers an agent's questions, or skips them with `None`.
    pub fn answer_questions(&self, id: &str, answers: Option<Vec<Answer>>) {
        let id = id.to_owned();
        self.act(|chat, cx| chat.answer_questions(cx, id, answers));
    }

    /// Has the agent that runs use another model.
    pub fn switch_model(&self, model: &str) {
        self.command(Command::ModelSwitch {
            model: model.to_owned(),
        });
    }

    /// Sets an option of the agent that runs.
    pub fn switch_config(&self, config_id: &str, value: &str) {
        self.command(Command::ConfigSwitch {
            config_id: config_id.to_owned(),
            value: value.to_owned(),
        });
    }

    /// Gives the agent the code its sign-in page showed.
    pub fn send_auth_code(&self, code: &str) {
        self.command(Command::AuthCode {
            code: code.to_owned(),
        });
    }

    /// Fetches the messages before the oldest one shown.
    pub fn load_older(&self) {
        self.act(Chat::load_older);
    }

    /// Looks at one of the agents, or at none.
    pub fn select_subagent(&self, id: Option<&str>) {
        let id = id.map(str::to_owned);
        self.act(|chat, _| chat.shown.subagent = id);
    }

    /// Takes the agents that are done off the list.
    pub fn clear_finished_subagents(&self) {
        self.act(|chat, _| chat.clear_finished_subagents());
    }

    /// Shows a message that no agent gets: one of the app's own commands,
    /// `role` user, or what the app answers to it. The chat's history doesn't
    /// keep it.
    pub fn note(&self, role: Role, block: Block) {
        let id = self.window.session_id.clone();
        self.window
            .asks
            .tell(move |core| core.note(&id, role, block));
    }

    /// Shows `text` as the message `id`, in place of what that one said
    /// before. No agent gets it, and the chat's history doesn't keep it.
    pub fn put(&self, id: &str, role: Role, text: &str) {
        let (id, text) = (id.to_owned(), text.to_owned());
        self.act(move |chat, cx| chat.put(id, role, text, clock::text(cx.now)));
    }

    /// Answers `order`, one of the app's own commands that the user gave as
    /// `text`, in the chat. Does nothing for one the chat has no answer to.
    pub fn answer_order(
        &self,
        text: &str,
        order: &Order,
        session: &Session,
        lineup: &Lineup,
        context: Context,
    ) {
        let echo = Block::Text {
            text: text.to_owned(),
        };
        let id = self.window.session_id.clone();
        if *order == Order::Usage {
            self.note(Role::User, echo);
            self.window.asks.tell(move |core| {
                let client = core.client.clone();
                let asked = async move { (orders::usage(&client, &id).await, id) };
                core.calls.start(asked, |core, (card, id)| {
                    core.note(&id, Role::Assistant, card);
                });
            });
            return;
        }
        if let Order::List(what) = *order {
            self.note(Role::User, echo);
            let session = session.clone();
            self.window.asks.tell(move |core| {
                let client = core.client.clone();
                let asked = async move { (orders::list(&client, &session, what).await, id) };
                core.calls.start(asked, |core, (card, id)| {
                    core.note(&id, Role::Assistant, card);
                });
            });
            return;
        }
        let Some(reply) = orders::reply(order, session, lineup, context) else {
            return;
        };
        self.note(Role::User, echo);
        let Some(change) = reply.change else {
            return self.note(Role::Assistant, reply.card);
        };
        self.window.asks.tell(move |core| {
            core.set_up(id, change, |core, id, done| {
                let card = match done {
                    Ok(()) => reply.card,
                    Err(why) => orders::not_changed(&why.to_string()),
                };
                core.note(id, Role::Assistant, card);
            });
        });
    }

    /// Shows that something the user asked for didn't work.
    pub fn note_error(&self, what: &str) {
        let what = what.to_owned();
        self.act(move |chat, cx| chat.add_error(cx, &what));
    }

    /// The composer has taken [`Transcript::draft`].
    pub fn draft_taken(&self) {
        self.act(|chat, _| chat.shown.draft = None);
    }

    /// Has the session's agent write a draft better. The chat doesn't show
    /// it.
    pub fn enhance(
        &self,
        draft: &str,
    ) -> impl Future<Output = Result<String, EnhanceError>> + Send + 'static {
        let (id, draft) = (self.window.session_id.clone(), draft.to_owned());
        let answer = self.window.asks.ask(move |core, answer| {
            match core.board.enhance(&id, &draft, now()) {
                Ok(()) => {
                    core.enhancing.insert(id, answer);
                }
                Err(why) => {
                    let _ = answer.send(Err(why));
                }
            }
        });
        async { answer.await.unwrap_or(Err(EnhanceError::Closed)) }
    }

    /// Empties the conversation, here and in the backend. Its agent starts a
    /// new one with the next message.
    pub fn clear(&self) -> impl Future<Output = Result<(), ClearError>> + Send + 'static {
        let id = self.window.session_id.clone();
        let answer = self.window.asks.ask(move |core, answer| {
            let client = core.client.clone();
            let call = async move { (client.clear_messages(&id).await, id) };
            core.calls.start(call, |core, (done, id)| {
                if done.is_ok() {
                    core.board.on(&id, now(), |chat, _| chat.clear());
                }
                let _ = answer.send(done);
            });
        });
        async { Ok(answer.await??) }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let (id, number) = (std::mem::take(&mut self.session_id), self.number);
        self.asks.tell(move |core| {
            if let Some(windows) = core.windows.get_mut(&id) {
                windows.remove(&number);
                if windows.is_empty() {
                    core.windows.remove(&id);
                }
            }
            core.board.close(&id, now());
        });
    }
}

/// The time as the chats count it: Unix milliseconds.
pub(super) fn now() -> i64 {
    i64::try_from(now_ms()).unwrap_or(i64::MAX)
}

/// The view model's state, and what joins it to the rest.
struct Core {
    board: Board,
    client: Client,
    live: Live,
    list: SessionListVm,
    known: Observable<Sessions>,
    /// The windows on each session.
    windows: HashMap<String, BTreeMap<u64, Publisher<Transcript>>>,
    /// Who waits for a better draft, by session.
    enhancing: HashMap<String, oneshot::Sender<Result<String, EnhanceError>>>,
    calls: Calls<Core>,
    latest: Latest,
    usage: Usage,
    /// The agents are being asked how their accounts are paid for.
    reads_accounts: bool,
    told: Publisher<Usage>,
}

impl Core {
    async fn run(
        mut self,
        mut asked: mpsc::UnboundedReceiver<Step<Self>>,
        mut events: Events,
        mut sessions: Subscription<Sessions>,
    ) {
        let mut pace = Pace::default();
        let mut listed = true;
        loop {
            self.carry_out();
            if self.board.has_changed() {
                pace.changed(Instant::now());
            }
            let publish = pace.due();
            let tick = self.board.next_due().map(|due| {
                // A time that has passed is due at once.
                Duration::from_millis(u64::try_from(due - now()).unwrap_or(0))
            });
            tokio::select! {
                step = asked.recv() => match step {
                    Some(step) => step(&mut self),
                    None => return,
                },
                step = self.calls.next() => step(&mut self),
                event = events.recv() => match event {
                    Some(event) => self.live_event(event),
                    // The connection's task has ended, so the app is closing.
                    None => return,
                },
                update = sessions.next(), if listed => match update {
                    Some(_) => self.know(),
                    None => listed = false,
                },
                () = sleep(tick.unwrap_or_default()), if tick.is_some() => {
                    self.board.tick(now());
                }
                () = sleep_until(publish.unwrap_or_else(Instant::now)), if publish.is_some() => {
                    self.publish();
                    pace.published(Instant::now());
                }
            }
        }
    }

    /// Changes how a session's agent runs, then calls `then`. What is sent
    /// meanwhile waits.
    fn set_up(
        &mut self,
        id: String,
        change: SessionChange,
        then: impl FnOnce(&mut Self, &str, Result<(), CommandError>) + Send + 'static,
    ) {
        self.board
            .on(&id, now(), |chat, _| chat.sending.setting_up += 1);
        let done = self.list.set_up(&id, change);
        self.calls.start(done, move |core, done| {
            core.board.on(&id, now(), |chat, _| {
                let left = &mut chat.sending.setting_up;
                *left = left.saturating_sub(1);
            });
            then(core, &id, done);
        });
    }

    fn note(&mut self, id: &str, role: Role, block: Block) {
        self.board.on(id, now(), |chat, cx| {
            let id = format!("{NOTE}{}", cx.id());
            chat.add(id, role, vec![block], clock::text(cx.now));
        });
    }

    fn live_event(&mut self, event: LiveEvent) {
        match event {
            LiveEvent::Connected => self.board.connected(),
            LiveEvent::Disconnected { .. } => self.board.disconnected(now()),
            LiveEvent::Frame(frame) => {
                let Some(id) = &frame.session_id else {
                    return;
                };
                match frame.event {
                    Event::Usage {
                        provider,
                        billing,
                        plan,
                        windows,
                    } => {
                        let report = Report {
                            provider,
                            billing,
                            plan,
                            windows,
                        };
                        self.note_usage(id, report);
                    }
                    Event::Env { env } => {
                        self.usage.set_up(id, env, now());
                        self.told.publish(self.usage.clone());
                    }
                    Event::TurnStats(turn) => {
                        self.usage.add_turn(id, turn);
                        self.told.publish(self.usage.clone());
                    }
                    Event::Routed(turn) => {
                        self.usage.route(id, turn);
                        self.told.publish(self.usage.clone());
                        // How full the chat was is of the model before.
                        self.board
                            .on(id, now(), |chat, _| chat.shown.context = None);
                    }
                    event => self.board.event(id, event, now()),
                }
            }
        }
    }

    /// Another backend's sessions run on accounts of its own, so they aren't
    /// counted here.
    fn note_usage(&mut self, id: &str, report: Report) {
        if is_display_only(id) {
            return;
        }
        let sessions = self.known.snapshot();
        if let Some(session) = sessions.0.iter().find(|session| session.id == id) {
            self.usage.report(session, report);
            self.told.publish(self.usage.clone());
        }
    }

    /// Takes over what the chats need to know of the sessions.
    fn know(&mut self) {
        let sessions = self.known.snapshot();
        let known = sessions.0.iter().map(|session| {
            let known = Known {
                title: session.title.clone(),
                project_path: session.project_path.clone(),
                has_agent_history: session
                    .claude_session_id
                    .as_ref()
                    .is_some_and(|id| !id.is_empty()),
            };
            (session.id.clone(), known)
        });
        self.board.know(known.collect(), now());
        let there: HashSet<&str> = sessions.0.iter().map(|s| s.id.as_str()).collect();
        // Before the first answer there are none.
        if !there.is_empty() && self.usage.keep_runs(|id| there.contains(id)) {
            self.told.publish(self.usage.clone());
        }
    }

    fn publish(&mut self) {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let mut is_new = false;
        for id in self.board.changed() {
            let Some(chat) = self.board.chat(&id) else {
                latest.remove(&id);
                self.list.set_chat(&id, None);
                continue;
            };
            for window in self.windows.get(&id).into_iter().flat_map(BTreeMap::values) {
                window.publish(chat.shown.clone());
            }
            self.list.set_chat(&id, Some(chat.shown.glance()));
            if !chat.shown.turn.running {
                let told = chat.shown.context.map(|told| Held {
                    tokens: told.used,
                    most: Some(told.most),
                });
                let read = || {
                    // The user may have emptied it.
                    let history = &chat.shown.history;
                    let is_empty = history.loaded
                        && history.trouble.is_none()
                        && chat.shown.messages.is_empty()
                        && self.usage.held(&id).tokens > 0;
                    let tokens = context_used(&chat.shown.messages);
                    let tokens = tokens.or(is_empty.then_some(0))?;
                    Some(Held { tokens, most: None })
                };
                let held = told.or_else(read);
                is_new |= held.is_some_and(|held| self.usage.hold(&id, held));
            }
            latest.insert(id, chat.shown.clone());
        }
        if is_new {
            self.told.publish(self.usage.clone());
        }
    }

    /// Does what the chats asked for.
    fn carry_out(&mut self) {
        for effect in self.board.effects() {
            match effect {
                Effect::Follow(id) => self.live.follow(&id),
                Effect::FollowAfresh(id) => self.live.follow_afresh(&id),
                Effect::Unfollow(id) => self.live.unfollow(&id),
                Effect::Write(command) => self.live.write(command),
                Effect::Forget(command_id) => self.live.forget(&command_id),
                Effect::Status(id, status) => self.list.set_status(&id, status),
                Effect::Enhanced(id, draft) => {
                    if let Some(answer) = self.enhancing.remove(&id) {
                        let _ = answer.send(draft);
                    }
                }
                Effect::Fetch {
                    session_id,
                    ask,
                    what,
                } => {
                    let client = self.client.clone();
                    let call = async move {
                        let rows = fetch(&client, &session_id, what).await;
                        (session_id, rows)
                    };
                    self.calls.start(call, move |core, (id, rows)| {
                        let rows = rows.map_err(|error| error.to_string().into());
                        core.board.fetched(&id, ask, rows, now());
                    });
                }
            }
        }
    }
}

/// Asks for messages of `session_id`, oldest first.
pub(super) async fn fetch(
    client: &Client,
    session_id: &str,
    what: Rows,
) -> Result<Messages, ClientError> {
    let stored = match what {
        Rows::Newest => client.messages(session_id, PAGE, None).await?,
        Rows::Before(at) => client.messages(session_id, PAGE, Some(&at)).await?,
        Rows::AgentHistory => {
            let kept = client.agent_history(session_id).await?;
            let kept = kept.into_iter().map(Message::kept_by_agent);
            return Ok(kept.map(Arc::new).collect());
        }
    };
    Ok(stored
        .into_iter()
        .map(|row| Arc::new(Message::stored(row)))
        .collect())
}
