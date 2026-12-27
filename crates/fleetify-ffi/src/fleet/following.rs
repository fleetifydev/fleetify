//! What Fleet's map is drawn from: the sessions, what their chats say they do,
//! the servers they work on and how they perform. It is followed off the main
//! thread, and the map takes it from here when it is told that it changed.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use fleetify_client::protocol::{Attachment, Metrics, Session};
use fleetify_client::Client;
use fleetify_host::remote_servers::Known;
use fleetify_viewmodel::chat::{ChatTranscriptVm, ChatsVm, Transcript};
use fleetify_viewmodel::fleet::control::Since;
use fleetify_viewmodel::fleet::face::Activity;
use fleetify_viewmodel::fleet::feed::Trail;
use fleetify_viewmodel::fleet::layout::TreeSession;
use fleetify_viewmodel::fleet::on_map;
use fleetify_viewmodel::fleet::pace::{
    ACCOUNTS_HOLD, LOADING, METRICS_EVERY, METRICS_SOON, READ_AGAIN, SETTLE,
};
use fleetify_viewmodel::sessions::{SessionList, SessionListVm, Sessions};
use fleetify_viewmodel::usage::Usage;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch, Notify};
use tokio::task::AbortHandle;

use super::unix_now;
use crate::core::Core;
use crate::updates::Updates;

/// How often it is looked whether a chat has to be read again.
const LOOKS: Duration = Duration::from_secs(5);

/// When the agents were last asked for their accounts, on whichever map.
pub(crate) type AccountsRead = Arc<Mutex<Option<Instant>>>;

/// What the map is drawn from, as it is now.
#[derive(Default)]
pub(super) struct Facts {
    pub sessions: Vec<Arc<Session>>,
    pub tree: Vec<TreeSession>,
    pub activities: HashMap<String, Arc<Activity>>,
    /// What is attached to each session, as far as that is known.
    pub attached: HashMap<String, Vec<Attachment>>,
    pub metrics: Arc<Metrics>,
    /// When they were read, in Unix milliseconds, or 0 until they are.
    pub metrics_at: i64,
    /// The time that they are of.
    pub since: Since,
    /// The chat of each session, as far as they are read.
    pub talks: HashMap<String, Talk>,
    /// How the agents are paid for, and what is used of their plans.
    pub usage: Arc<Usage>,
}

/// The chat of a session, for what its open card shows and answers.
pub(super) struct Talk {
    pub vm: ChatTranscriptVm,
    pub shown: Arc<Transcript>,
    /// What it has for the activity feed.
    pub trail: Arc<Trail>,
}

/// What the map and those who follow for it share.
#[derive(Default)]
pub(super) struct Board {
    facts: Mutex<Facts>,
    is_over: AtomicBool,
    has_news: Notify,
    /// The window is out of sight, so nobody sees the figures.
    pub is_hidden: AtomicBool,
}

impl Board {
    pub fn facts(&self) -> MutexGuard<'_, Facts> {
        // Whole between any two calls, whoever panicked with it.
        self.facts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Facts)) {
        change(&mut self.facts());
        self.has_news.notify_one();
    }

    /// Returns once there is something new, which may be nothing that shows.
    /// False once it is over.
    pub async fn news(&self) -> bool {
        if !self.is_over.load(Ordering::Acquire) {
            self.has_news.notified().await;
        }
        !self.is_over.load(Ordering::Acquire)
    }

    pub fn end(&self) {
        self.is_over.store(true, Ordering::Release);
        self.has_news.notify_one();
    }
}

/// Follows all of it for as long as it is held.
pub(super) struct Follower {
    pub board: Arc<Board>,
    pub servers: watch::Receiver<Known>,
    pub client: Client,
    pub vm: SessionListVm,
    pub runtime: Handle,
    follows: [AbortHandle; 4],
    metering: Mutex<AbortHandle>,
}

impl Drop for Follower {
    fn drop(&mut self) {
        for follows in &self.follows {
            follows.abort();
        }
        self.metering().abort();
    }
}

impl Follower {
    pub fn start(core: &Core) -> Self {
        let board = Arc::new(Board::default());
        let (client, runtime) = (core.link.client().clone(), core.link.handle().clone());
        let servers = core.servers.watch();
        let (tell, told) = mpsc::channel(LOADING);
        let agents = Agents {
            list: Updates::of(core.view_models.sessions.list()),
            all: Updates::of(core.view_models.sessions.sessions()),
            vm: core.view_models.sessions.clone(),
            chats: core.view_models.chats.clone(),
            client: client.clone(),
            runtime: runtime.clone(),
            followed: HashMap::new(),
            asked: HashMap::new(),
            tell,
            board: board.clone(),
        };
        let watched = tell_of(servers.clone(), board.clone());
        let chats = core.view_models.chats.clone();
        let used = tell_usage(chats, board.clone());
        let chats = core.view_models.chats.clone();
        let asks = ask_for_accounts(chats, core.accounts_read.clone(), board.clone());
        let metering = runtime.spawn(measure(client.clone(), board.clone(), Duration::ZERO));
        Self {
            follows: [
                runtime.spawn(agents.follow(told)).abort_handle(),
                runtime.spawn(watched).abort_handle(),
                runtime.spawn(used).abort_handle(),
                runtime.spawn(asks).abort_handle(),
            ],
            metering: Mutex::new(metering.abort_handle()),
            board,
            servers,
            client,
            vm: core.view_models.sessions.clone(),
            runtime,
        }
    }

    /// Reads how the sessions perform at once, or a while after a turn started
    /// or ended, and then every so often.
    pub fn measure(&self, at_once: bool) {
        let wait = if at_once {
            Duration::ZERO
        } else {
            METRICS_SOON
        };
        let measures = measure(self.client.clone(), self.board.clone(), wait);
        let measures = self.runtime.spawn(measures).abort_handle();
        std::mem::replace(&mut *self.metering(), measures).abort();
    }

    /// Reads the figures of another time, from now on.
    pub fn measure_since(&self, since: Since) {
        self.board.facts().since = since;
        self.measure(true);
    }

    fn metering(&self) -> MutexGuard<'_, AbortHandle> {
        self.metering.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

async fn measure(client: Client, board: Arc<Board>, wait: Duration) {
    tokio::time::sleep(wait).await;
    loop {
        if !board.is_hidden.load(Ordering::Relaxed) {
            let since = board.facts().since;
            // Without them the cards leave out their figures.
            if let Ok(metrics) = client.metrics(since.id()).await {
                board.change(|facts| {
                    facts.metrics = Arc::new(metrics);
                    facts.metrics_at = unix_now();
                });
            }
        }
        tokio::time::sleep(METRICS_EVERY).await;
    }
}

/// The user's servers say on the cards how they stand.
async fn tell_of(mut servers: watch::Receiver<Known>, board: Arc<Board>) {
    while servers.changed().await.is_ok() {
        board.change(|_| {});
    }
}

/// What the agents say of their plans is told on the island.
async fn tell_usage(chats: ChatsVm, board: Arc<Board>) {
    let updates = Updates::of(chats.usage());
    loop {
        let usage = Arc::new(chats.usage().snapshot());
        board.change(|facts| facts.usage = usage);
        if updates.next().await.is_none() {
            return;
        }
    }
}

/// Asks the agents how their accounts are paid for, once what they said last is
/// old. It starts the agents' own programs.
async fn ask_for_accounts(chats: ChatsVm, read: AccountsRead, board: Arc<Board>) {
    loop {
        if !board.is_hidden.load(Ordering::Relaxed) {
            let mut read = read.lock().unwrap_or_else(PoisonError::into_inner);
            if !read.is_some_and(|at| at.elapsed() < ACCOUNTS_HOLD) {
                *read = Some(Instant::now());
                chats.read_accounts();
            }
        }
        tokio::time::sleep(LOOKS).await;
    }
}

/// A session and its servers, or `None` if they couldn't be read.
type Told = (String, Option<Vec<Attachment>>);

/// Follows the sessions on the map, and the chat of each.
struct Agents {
    list: Updates<SessionList>,
    all: Updates<Sessions>,
    vm: SessionListVm,
    chats: ChatsVm,
    client: Client,
    runtime: Handle,
    followed: HashMap<String, Followed>,
    /// The sessions whose servers were asked for, each with when that failed, if
    /// it did.
    asked: HashMap<String, Option<Instant>>,
    tell: mpsc::Sender<Told>,
    board: Arc<Board>,
}

/// The chat of a session on the map.
struct Followed {
    /// It is read for as long as this is held.
    chat: ChatTranscriptVm,
    changes: Updates<Transcript>,
    shown: Arc<Transcript>,
    activity: Arc<Activity>,
    trail: Arc<Trail>,
    is_stale: bool,
    opened: Instant,
}

impl Followed {
    fn open(chats: &ChatsVm, id: &str) -> Self {
        let chat = chats.open(id);
        let shown = Arc::new(chat.transcript().snapshot());
        Self {
            changes: Updates::of(chat.transcript()),
            chat,
            activity: Arc::new(Activity::of(&shown)),
            trail: Arc::new(Trail::of(&shown)),
            shown,
            is_stale: false,
            opened: Instant::now(),
        }
    }

    /// Whether its messages couldn't be read, and it is time to try again.
    fn is_due(&self) -> bool {
        let has_failed = self.shown.history.trouble.is_some() && self.shown.messages.is_empty();
        has_failed && self.opened.elapsed() >= READ_AGAIN
    }

    fn catch_up(&mut self) {
        if std::mem::take(&mut self.is_stale) {
            self.shown = Arc::new(self.chat.transcript().snapshot());
            self.activity = Arc::new(Activity::of(&self.shown));
            self.trail = Arc::new(Trail::of(&self.shown));
        }
    }
}

/// Whether what failed then may be tried again.
fn is_past(failed: &Option<Instant>) -> bool {
    failed.is_some_and(|at| at.elapsed() >= READ_AGAIN)
}

impl Agents {
    async fn follow(mut self, mut told: mpsc::Receiver<Told>) {
        loop {
            self.sync();
            loop {
                tokio::select! {
                    goes_on = poll_fn(|cx| self.poll_changed(cx)) => {
                        if !goes_on {
                            return self.board.end();
                        }
                        break;
                    }
                    Some((id, servers)) = told.recv() => self.take_servers(id, servers),
                    () = tokio::time::sleep(LOOKS) => {
                        let is_due = self.followed.values().any(Followed::is_due);
                        if is_due || self.asked.values().any(is_past) {
                            break;
                        }
                    }
                }
            }
            // A few changes of a chat become one of the map's.
            tokio::time::sleep(SETTLE).await;
        }
    }

    /// Reads what waits, and is ready once something did: with false when the
    /// core has ended.
    fn poll_changed(&mut self, cx: &mut Context<'_>) -> Poll<bool> {
        let (Some(list), Some(all)) = (self.list.drain(cx), self.all.drain(cx)) else {
            return Poll::Ready(false);
        };
        let mut has_changed = list || all;
        for chat in self.followed.values_mut() {
            match chat.changes.drain(cx) {
                Some(has_news) => chat.is_stale |= has_news,
                None => return Poll::Ready(false),
            }
            has_changed |= chat.is_stale;
        }
        if has_changed {
            Poll::Ready(true)
        } else {
            Poll::Pending
        }
    }

    /// Takes the sessions as they are now.
    fn sync(&mut self) {
        let list = self.vm.list().snapshot();
        let all = self.vm.sessions().snapshot().0;
        let sessions: Vec<_> = on_map(&all, &list).cloned().collect();
        let known: HashSet<&str> = sessions.iter().map(|session| &*session.id).collect();
        self.followed.retain(|id, _| known.contains(&**id));
        self.asked.retain(|id, _| known.contains(&**id));
        for chat in self.followed.values_mut() {
            chat.catch_up();
        }
        self.open_missing(&sessions);
        self.ask_again();
        let of = |session: &Arc<Session>| {
            let chat = self.followed.get(&session.id);
            TreeSession::new(session, chat.map(|chat| &*chat.shown))
        };
        let tree = sessions.iter().map(of).collect();
        let activities = self.followed.iter();
        let activities = activities.map(|(id, chat)| (id.clone(), chat.activity.clone()));
        let activities = activities.collect();
        let talks = self.followed.iter().map(|(id, chat)| {
            let talk = Talk {
                vm: chat.chat.clone(),
                shown: chat.shown.clone(),
                trail: chat.trail.clone(),
            };
            (id.clone(), talk)
        });
        let talks = talks.collect();
        self.board.change(|facts| {
            facts.attached.retain(|id, _| known.contains(&**id));
            facts.tree = tree;
            facts.activities = activities;
            facts.talks = talks;
            facts.sessions.clone_from(&sessions);
        });
    }

    /// Opens the chats that aren't yet, a few at a time, and those again that
    /// couldn't be read.
    fn open_missing(&mut self, sessions: &[Arc<Session>]) {
        let is_loading = |chat: &&Followed| !chat.shown.history.loaded;
        let loading = self.followed.values().filter(is_loading).count();
        let missing = sessions
            .iter()
            .filter(|session| !self.followed.contains_key(&session.id))
            .take(LOADING.saturating_sub(loading));
        let due = self.followed.iter().filter(|(_, chat)| chat.is_due());
        let ids: Vec<_> = missing
            .map(|session| &session.id)
            .chain(due.map(|(id, _)| id))
            .cloned()
            .collect();
        for id in ids {
            self.ask_for_servers(&id);
            let chat = Followed::open(&self.chats, &id);
            self.followed.insert(id, chat);
        }
    }

    fn take_servers(&mut self, id: String, servers: Option<Vec<Attachment>>) {
        let Some(servers) = servers else {
            if let Some(failed) = self.asked.get_mut(&id) {
                *failed = Some(Instant::now());
            }
            return;
        };
        self.chats.set_servers(&id, servers.clone());
        self.board.change(|facts| {
            facts.attached.insert(id, servers);
        });
    }

    /// Asks for the servers that couldn't be read.
    fn ask_again(&mut self) {
        let failed = self.asked.iter().filter(|(_, failed)| is_past(failed));
        let failed: Vec<_> = failed.map(|(id, _)| id.clone()).collect();
        for id in failed {
            self.asked.remove(&id);
            self.ask_for_servers(&id);
        }
    }

    fn ask_for_servers(&mut self, id: &str) {
        let Entry::Vacant(asked) = self.asked.entry(id.to_owned()) else {
            return;
        };
        asked.insert(None);
        let (client, tell, id) = (self.client.clone(), self.tell.clone(), id.to_owned());
        self.runtime.spawn(async move {
            let servers = client.attached_servers(&id).await.ok();
            // Nobody listens once the map is gone.
            let _ = tell.send((id, servers)).await;
        });
    }
}
