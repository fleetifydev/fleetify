//! A session that isn't started yet: what it is going to be, where it can work,
//! and its start.
//!
//! Swift calls all of it from its main thread. What it reads of git, GitHub and
//! the backend comes in on the core's threads.

use std::future::{poll_fn, Future};
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_client::protocol::{RemoteBranches, ServerMode, Session, SessionChange};
use fleetify_client::Client;
use fleetify_desktop::host::DesktopHost;
use fleetify_host::containers::DockerContainers;
use fleetify_host::github::Told;
use fleetify_host::new_session::{self, said};
use fleetify_host::remote_servers::RemoteServers;
use fleetify_host::server_folders::ServerFolders;
use fleetify_host::ui_state::UiStateStore;
use fleetify_viewmodel::agents::{AgentsVm, Lineup};
use fleetify_viewmodel::chat::{Block, ChatTranscriptVm, ChatsVm, Outgoing, Role};
use fleetify_viewmodel::draft::branches::{self, local_name, Branches, Known};
use fleetify_viewmodel::draft::history::{self, Account, Conversation};
use fleetify_viewmodel::draft::repository::{clone_url, Repos};
use fleetify_viewmodel::draft::{
    is_on_this_machine, last_folder, Draft, Source, LETTER, NO_FOLDER, WELCOME,
};
use fleetify_viewmodel::sessions::list::folder_name;
use fleetify_viewmodel::sessions::{SessionListVm, Sessions};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::sleep;

use crate::chat::Chat;
use crate::composer::sending::Unsent;
use crate::core::Core;
use crate::running::Running;
use crate::updates::Updates;
use container::Starting;
use state::{
    AddressCheck, DraftChip, DraftFolder, DraftNotice, DraftPicked, DraftStart, DraftState,
};

pub(crate) mod container;
mod lists;
pub(crate) mod remote;
pub(crate) mod state;

/// How long after a folder was picked its branches are read, and how long after
/// one the conversations are.
const BRANCHES_WAIT: Duration = Duration::from_millis(250);
const HISTORY_WAITS: Duration = Duration::from_millis(350);

/// A session that isn't started yet, for as long as a window has it. A command
/// takes effect at once: look at it afterwards.
#[derive(uniffi::Object)]
pub struct SessionDraft {
    own: Arc<Drafting>,
    chat: Arc<Chat>,
}

/// Which draft was opened last. They share one chat: only that one writes in it.
pub(crate) type LastDraft = Arc<Mutex<u64>>;

/// What the draft, its chat and its composer share.
pub(crate) struct Drafting {
    links: Links,
    pub chat: ChatTranscriptVm,
    /// The session that is there already, whose place is picked anew. Without
    /// it, this is one that isn't started yet.
    moves: Option<String>,
    number: u64,
    last: LastDraft,
    now: Mutex<Now>,
    changed: watch::Sender<()>,
}

struct Links {
    client: Client,
    services: Arc<dyn DesktopHost>,
    sessions: SessionListVm,
    agents: AgentsVm,
    chats: ChatsVm,
    /// It knows who is signed in.
    remembered: UiStateStore,
    servers: RemoteServers,
    folders: ServerFolders,
    docker: DockerContainers,
    runtime: Handle,
}

/// The draft as it is.
struct Now {
    draft: Draft,
    /// The kind of place the user looks at.
    tab: Source,
    start: Start,
    /// The message that a draft before this one couldn't be started with.
    unsent: Option<Unsent>,
    picked: Option<DraftPicked>,

    repos: Repos,
    reads_repos: Reading,
    /// Counts the addresses that were checked, and what was picked instead.
    checks: u64,
    is_checking: bool,

    /// Whether this computer has git. It counts as there until that is known.
    has_git: bool,
    here: Option<Branches>,
    reads_here: Reading,
    /// The folder may not be a repository yet: it is made one before its
    /// branches are read.
    is_setting_up: bool,
    there: Option<There>,
    reads_there: Reading,
    is_switching: bool,

    /// What a folder is picked for, and on which server the user said so: each
    /// has its own usual one.
    server_mode: Option<(String, ServerMode)>,
    starting: Starting,

    kept: Vec<Conversation>,
    reads_kept: Reading,
    /// Only those about the draft's folder.
    here_only: bool,
    /// Only those of this account.
    account: Option<Account>,
}

/// Something that is being read, at most once at a time.
#[derive(Default)]
struct Reading {
    /// Counts how often it was: only the last answer counts.
    number: u64,
    running: Option<Running>,
}

impl Reading {
    fn is_on(&self) -> bool {
        self.running.is_some()
    }

    fn stop(&mut self) {
        self.number += 1;
        self.running = None;
    }
}

/// The branches of a repository that isn't cloned yet.
struct There {
    url: String,
    /// `None` while they are read.
    answer: Option<Result<RemoteBranches, String>>,
}

enum Start {
    No,
    Underway,
    /// The list may not have the session yet. Its chat stays as it is until a
    /// window shows it.
    Started(ChatTranscriptVm),
    Failed {
        why: String,
        unsent: Unsent,
    },
}

/// What of the draft has other things read when it changes.
#[derive(PartialEq, Eq)]
struct Place {
    folder: Option<String>,
    tool: String,
}

impl Place {
    fn of(draft: &Draft) -> Self {
        Self {
            folder: draft.folder().map(str::to_owned),
            tool: draft.session().tool.clone(),
        }
    }
}

#[uniffi::export]
impl Core {
    /// A session that starts with its first message.
    pub fn new_session(&self) -> Arc<SessionDraft> {
        let defaults = new_session::defaults(&*self.link.services());
        let sessions = &self.view_models.sessions;
        let all = sessions.sessions().snapshot();
        let had = agents_sessions(sessions, &all).map(|session| &**session);
        let draft = Draft::new(defaults, had);
        SessionDraft::of(self, draft, None, None)
    }

    /// Another place to work for a session that is there already. `None` when
    /// it isn't.
    pub fn place_of(&self, session_id: &str) -> Option<Arc<SessionDraft>> {
        let all = self.view_models.sessions.sessions().snapshot();
        let session = all.0.iter().find(|session| session.id == session_id)?;
        let draft = Draft::of_session(session);
        Some(SessionDraft::of(
            self,
            draft,
            None,
            Some(session.id.clone()),
        ))
    }

    /// The session that `draft` was going to be, once more: with the message
    /// that it couldn't be started with.
    pub fn reopen(&self, draft: Arc<SessionDraft>) -> Arc<SessionDraft> {
        let unsent = draft.own.take_failed().map(|(_, unsent)| unsent);
        let again = draft.own.now().draft.clone();
        SessionDraft::of(self, again, unsent, None)
    }
}

/// The sessions of the user's own agents, of all there are.
pub(crate) fn agents_sessions<'a>(
    vm: &SessionListVm,
    all: &'a Sessions,
) -> impl Iterator<Item = &'a Arc<Session>> + use<'a> {
    let list = vm.list().snapshot();
    let is_own = move |session: &&Arc<Session>| {
        !list.options.hidden.contains(&session.id) && list.fleet.as_deref() != Some(&*session.id)
    };
    all.0.iter().filter(is_own)
}

impl SessionDraft {
    fn of(core: &Core, draft: Draft, unsent: Option<Unsent>, moves: Option<String>) -> Arc<Self> {
        let models = &core.view_models;
        // The chat of all drafts stays with the last one that is to be started.
        let (chat, number) = if moves.is_some() {
            (models.chats.open_draft(), 0)
        } else {
            let mut last = core
                .last_draft
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *last += 1;
            (models.chats.open_draft(), *last)
        };
        let own = Arc::new(Drafting {
            chat,
            moves,
            number,
            last: core.last_draft.clone(),
            links: Links {
                client: core.link.client().clone(),
                services: core.link.services(),
                sessions: models.sessions.clone(),
                agents: models.agents.clone(),
                chats: models.chats.clone(),
                remembered: core.remembered.clone(),
                servers: core.servers.clone(),
                folders: ServerFolders::new(core.servers.clone(), core.link.handle().clone()),
                docker: DockerContainers::new(
                    core.link.client().clone(),
                    core.link.handle().clone(),
                ),
                runtime: core.link.handle().clone(),
            },
            now: Mutex::new(Now {
                draft,
                tab: Source::Local,
                start: Start::No,
                unsent,
                picked: None,
                repos: Repos::default(),
                reads_repos: Reading::default(),
                checks: 0,
                is_checking: false,
                has_git: true,
                here: None,
                reads_here: Reading::default(),
                is_setting_up: false,
                there: None,
                reads_there: Reading::default(),
                is_switching: false,
                server_mode: None,
                starting: Starting::default(),
                kept: Vec::new(),
                reads_kept: Reading::default(),
                here_only: false,
                account: None,
            }),
            changed: watch::Sender::new(()),
        });
        own.begin();
        own.follow(core.github.told());
        own.follow_servers();
        own.follow_docker();
        Arc::new(Self {
            chat: Arc::new(Chat::of_draft(core, own.clone())),
            own,
        })
    }
}

impl Drafting {
    fn now(&self) -> MutexGuard<'_, Now> {
        // Whole between any two calls, whoever panicked with it.
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whoever waits is told by it that there is something new to look at.
    pub fn changed(&self) -> watch::Sender<()> {
        self.changed.clone()
    }

    fn tell(&self) {
        self.changed.send_replace(());
    }

    /// Greets, and reads what there is to pick from.
    fn begin(self: &Arc<Self>) {
        let lineup = self.links.agents.lineup().snapshot();
        let mut now = self.now();
        now.draft.heal(&lineup);
        self.greet(&now);
        self.read_branches(&mut now, true);
        self.read_history(&mut now);
        drop(now);
        let own = Arc::downgrade(self);
        self.links.runtime.spawn(async move {
            let has_git = new_session::has_git().await;
            let Some(own) = own.upgrade() else { return };
            own.now().has_git = has_git;
            own.set(|_| ());
            own.tell();
        });
    }

    /// Reads the repositories again each time the user signed in to GitHub, or
    /// out.
    fn follow(self: &Arc<Self>, mut told: Told) {
        let own = Arc::downgrade(self);
        self.links.runtime.spawn(async move {
            while told.next().await {
                let Some(own) = own.upgrade() else { return };
                own.read_repositories(&mut own.now());
                own.tell();
            }
        });
    }

    /// Says what comes next in its chat.
    fn greet(&self, now: &Now) {
        self.put(WELCOME, &now.draft.welcome());
    }

    /// Has the message `id` in its chat say `text`. False when the chat is
    /// another draft's by now.
    fn put(&self, id: &str, text: &str) -> bool {
        let last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let is_last = *last == self.number;
        if is_last {
            self.chat.put(id, Role::Assistant, text);
        }
        is_last
    }

    /// Shows the message `text` of the user's, and writes under it that a
    /// folder is missing.
    pub fn ask_for_folder(self: &Arc<Self>, text: &str) {
        if !text.is_empty() {
            let text = text.to_owned();
            self.chat.note(Role::User, Block::Text { text });
        }
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let id = format!("warn-folder-{}", since.map_or(0, |since| since.as_millis()));
        let own = Arc::downgrade(self);
        self.links.runtime.spawn(async move {
            for (at, letter) in NO_FOLDER.char_indices() {
                let so_far = &NO_FOLDER[..at + letter.len_utf8()];
                if !own.upgrade().is_some_and(|own| own.put(&id, so_far)) {
                    return;
                }
                sleep(LETTER).await;
            }
        });
    }

    /// Changes what the session is going to be.
    fn set(self: &Arc<Self>, change: impl FnOnce(&mut Draft)) {
        let mut now = self.now();
        let before = now.draft.clone();
        change(&mut now.draft);
        if !now.has_git && now.draft.session().use_worktree {
            now.draft.use_worktree(false);
        }
        if now.draft == before {
            return;
        }
        if now.draft.welcome() != before.welcome() {
            self.greet(&now);
        }
        let (had, has) = (Place::of(&before), Place::of(&now.draft));
        if had.folder != has.folder {
            self.read_branches(&mut now, true);
        }
        if had != has {
            self.read_history(&mut now);
        }
        self.follow_container(&mut now);
        drop(now);
        self.tell();
    }

    /// The draft has its place now. A session that is there already moves to it
    /// once the user agrees.
    fn settle(&self) {
        if self.moves.is_none() {
            return;
        }
        let mut now = self.now();
        let known = self.links.servers.watch();
        let name = now.draft.server().map(|(id, _)| {
            let known = known.borrow();
            let server = known.servers.get(id);
            server.map_or_else(|| id.to_owned(), |server| server.setup.name.clone())
        });
        let question = now.draft.asks_to_move(name.as_deref().unwrap_or_default());
        now.picked = Some(DraftPicked::Place { question });
        drop(now);
        self.tell();
    }

    /// As [`set`](Self::set), for what a session can change too.
    pub fn change(self: &Arc<Self>, change: &SessionChange) {
        self.set(|draft| draft.change(change));
    }

    /// How it shows until it is a session, using only what `lineup` has.
    pub fn session(self: &Arc<Self>, lineup: &Lineup) -> Arc<Session> {
        self.set(|draft| {
            draft.heal(lineup);
        });
        self.now().draft.session().clone()
    }

    pub fn is_ready(&self) -> bool {
        self.now().draft.is_ready()
    }

    pub fn is_starting(&self) -> bool {
        matches!(self.now().start, Start::Underway | Start::Started(_))
    }

    pub fn take_unsent(&self) -> Option<Unsent> {
        self.now().unsent.take()
    }

    /// Why it couldn't be started, and what with, if it couldn't.
    pub fn take_failed(&self) -> Option<(String, Unsent)> {
        let mut now = self.now();
        match std::mem::replace(&mut now.start, Start::No) {
            Start::Failed { why, unsent } => Some((why, unsent)),
            other => {
                now.start = other;
                None
            }
        }
    }

    /// Starts the session with `message`, which was `unsent` until now. That
    /// goes on whatever the window shows meanwhile.
    pub fn start(self: &Arc<Self>, message: Outgoing, unsent: Unsent) {
        let draft = {
            let mut now = self.now();
            now.start = Start::Underway;
            now.draft.clone()
        };
        let client = self.links.client.clone();
        let started = async move { new_session::start(&client, &draft).await };
        let started = self.links.runtime.spawn(started);
        let own = self.clone();
        self.links.runtime.spawn(async move {
            let started = started.await;
            let started = started.unwrap_or_else(|error| Err(error.to_string()));
            let start = match started {
                Ok(session) => {
                    let id = session.id.clone();
                    own.links.sessions.add(session);
                    let chat = own.links.chats.open(&id);
                    chat.send(message);
                    Start::Started(chat)
                }
                Err(why) => Start::Failed { why, unsent },
            };
            own.now().start = start;
            own.tell();
        });
        self.tell();
    }

    /// Reads something after `wait`, in place of what `part` was reading, and
    /// has `take` put it where it belongs. It is `None` if the read broke off.
    fn read<T: Send + 'static>(
        self: &Arc<Self>,
        now: &mut Now,
        part: fn(&mut Now) -> &mut Reading,
        wait: Duration,
        work: impl Future<Output = T> + Send + 'static,
        take: impl FnOnce(&mut Now, Option<T>) + Send + 'static,
    ) {
        let reading = part(now);
        reading.stop();
        let number = reading.number;
        let (own, runtime) = (Arc::downgrade(self), self.links.runtime.clone());
        let task = self.links.runtime.spawn(async move {
            sleep(wait).await;
            // What has begun goes on to its end, whoever still wants to know:
            // git isn't to stop halfway through making a repository.
            let answer = runtime.spawn(work).await.ok();
            let Some(own) = own.upgrade() else { return };
            {
                let mut now = own.now();
                let reading = part(&mut now);
                if reading.number != number {
                    return;
                }
                reading.running = None;
                take(&mut now, answer);
            }
            own.tell();
        });
        reading.running = Some(task.into());
    }

    /// Asks GitHub for the user's repositories, if the user looks for them.
    fn read_repositories(self: &Arc<Self>, now: &mut Now) {
        if now.tab != Source::Git {
            return;
        }
        now.repos = Repos::Loading;
        let services = self.links.services.clone();
        let work = async move { new_session::repositories(&*services).await };
        let take = |now: &mut Now, repos: Option<Repos>| now.repos = repos.unwrap_or_default();
        self.read(now, |now| &mut now.reads_repos, Duration::ZERO, work, take);
    }

    /// Reads the branches of the draft's folder. One that was picked just now
    /// `is_new`: it becomes a repository first, if it isn't one.
    fn read_branches(self: &Arc<Self>, now: &mut Now, is_new: bool) {
        if is_new {
            now.here = None;
        } else if now.is_setting_up {
            // That ends with reading them.
            return;
        }
        // This makes the folder a repository. One that is only thought of for a
        // session that is there already stays as it is.
        let folder = now.draft.folder().filter(|_| self.moves.is_none());
        let Some(folder) = folder.filter(|folder| is_on_this_machine(folder)) else {
            now.is_setting_up = false;
            now.reads_here.stop();
            return;
        };
        let folder = PathBuf::from(folder);
        now.is_setting_up = is_new;
        let account = self.links.remembered.get().account;
        let work = async move {
            if is_new {
                new_session::make_repository(&folder, &account).await;
            }
            new_session::branches(&folder).await
        };
        let wait = if is_new {
            BRANCHES_WAIT
        } else {
            Duration::ZERO
        };
        let take = |now: &mut Now, read: Option<Branches>| {
            now.is_setting_up = false;
            now.here = Some(read.unwrap_or_default());
        };
        self.read(now, |now| &mut now.reads_here, wait, work, take);
    }

    /// Reads the branches of the repository to clone, unless they are here.
    fn read_there(self: &Arc<Self>, now: &mut Now) {
        let Some(url) = now.draft.repository().map(|own| own.url.clone()) else {
            return;
        };
        let had = now.there.as_ref();
        if had.is_some_and(|had| had.url == url && !matches!(had.answer, Some(Err(_)))) {
            return;
        }
        now.there = Some(There {
            url: url.clone(),
            answer: None,
        });
        let client = self.links.client.clone();
        let work = async move { client.remote_branches(&url).await.map_err(said) };
        let take = |now: &mut Now, answer: Option<Result<RemoteBranches, String>>| {
            if let Some(there) = &mut now.there {
                let broken = || Err("Couldn't reach this repository.".to_owned());
                there.answer = Some(answer.unwrap_or_else(broken));
            }
        };
        self.read(now, |now| &mut now.reads_there, Duration::ZERO, work, take);
    }

    /// Reads the conversations there are, for a draft that can go on with one.
    fn read_history(self: &Arc<Self>, now: &mut Now) {
        if history::refusal(&now.draft).is_some() {
            now.kept.clear();
            now.reads_kept.stop();
            return;
        }
        let folder = now.draft.folder().filter(|_| now.here_only);
        let folder = folder.map(str::to_owned);
        let client = self.links.client.clone();
        let work = async move { new_session::conversations(&client, folder.as_deref()).await };
        let take = |now: &mut Now, kept: Option<Vec<Conversation>>| {
            now.kept = kept.unwrap_or_default();
        };
        self.read(now, |now| &mut now.reads_kept, HISTORY_WAITS, work, take);
    }

    /// Forgets the address that is being checked: something else was picked.
    fn drop_check(&self) {
        let mut now = self.now();
        now.checks += 1;
        now.is_checking = false;
    }

    fn clone_from(self: &Arc<Self>, url: &str) {
        self.drop_check();
        self.set(|draft| draft.pick_repository(url));
        self.settle();
        self.tell();
    }
}

impl Now {
    fn known(&self) -> Known<'_> {
        let repository = self.draft.repository();
        let there = self.there.as_ref();
        let there = there.filter(|there| repository.is_some_and(|own| own.url == there.url));
        let answer = there.and_then(|there| there.answer.as_ref());
        Known {
            has_git: self.has_git,
            here: self.here.as_ref(),
            there: answer.and_then(|answer| answer.as_ref().ok()),
            is_switching: self.is_switching,
        }
    }
}

fn folder(path: &str) -> DraftFolder {
    DraftFolder {
        path: path.to_owned(),
        name: folder_name(path).to_owned(),
        is_here: is_on_this_machine(path),
    }
}

#[uniffi::export]
impl SessionDraft {
    /// Its chat, with the composer that starts it.
    pub fn chat(&self) -> Arc<Chat> {
        self.chat.clone()
    }

    /// Tells whenever there may be something new to look at.
    pub fn subscribe(&self) -> Arc<DraftUpdates> {
        let links = &self.own.links;
        Arc::new(DraftUpdates {
            sessions: Updates::of(links.sessions.sessions()),
            lineup: Updates::of(links.agents.lineup()),
            changed: Mutex::new(self.own.changed.subscribe()),
        })
    }

    /// The draft as it is now.
    pub fn look(&self) -> DraftState {
        let links = &self.own.links;
        if self.own.moves.is_none() {
            self.own.session(&links.agents.lineup().snapshot());
        }
        let sessions = links.sessions.sessions().snapshot();
        let had = agents_sessions(&links.sessions, &sessions);
        let last = last_folder(had.map(|session| &**session)).map(folder);
        let last = last.filter(|_| self.own.moves.is_none());
        let now = self.own.now();
        let draft = &now.draft;
        let branch = branches::chip(draft, now.known());
        let history = history::chip(draft, &now.kept, now.reads_kept.is_on());
        DraftState {
            title: draft.session().title.clone(),
            folder: draft.folder().map(folder),
            source: draft.source().unwrap_or(match now.tab {
                // Until one is picked it works here.
                Source::Container => Source::Local,
                tab => tab,
            }),
            container: now.container_chip(&self.own.links.docker.watch().borrow()),
            tab: now.tab,
            place: draft.place(),
            last_folder: last,
            server_id: draft.server().map(|(id, _)| id.to_owned()),
            branch: DraftChip {
                name: branch.name,
                title: branch.title,
                is_enabled: branch.is_enabled,
            },
            has_worktree: draft.gets_worktree(),
            worktree: DraftChip {
                name: "worktree".to_owned(),
                title: branches::worktree_title(draft, now.has_git).to_owned(),
                is_enabled: branches::can_have_worktree(draft, now.has_git),
            },
            history: DraftChip {
                name: "History".to_owned(),
                title: history.title,
                is_enabled: history.is_enabled,
            },
            resumed: history.resumed,
            conversations: now.kept.len(),
            is_checking: now.is_checking,
            start: match &now.start {
                Start::No => DraftStart::No,
                Start::Underway => DraftStart::Underway,
                Start::Started(chat) => {
                    let id = chat.session_id();
                    if sessions.0.iter().any(|session| session.id == id) {
                        DraftStart::Started {
                            session_id: id.to_owned(),
                        }
                    } else {
                        DraftStart::Underway
                    }
                }
                Start::Failed { why, .. } => DraftStart::Failed { why: why.clone() },
            },
            picked: now.picked.clone(),
        }
    }

    /// Has the session that is there already work where it was picked. Says why
    /// that can't be, if it can't.
    pub async fn move_session(&self) -> Option<String> {
        let id = self.own.moves.clone()?;
        let (links, draft) = (&self.own.links, self.own.now().draft.clone());
        let client = links.client.clone();
        let moved = async move { new_session::move_to(&client, &id, &draft).await };
        match links.runtime.spawn(moved).await {
            Ok(Ok(session)) => {
                links.sessions.replace(session);
                None
            }
            Ok(Err(why)) => Some(why),
            Err(error) => Some(error.to_string()),
        }
    }

    pub fn rename(&self, title: String) {
        self.own.change(&SessionChange {
            title: Some(title),
            ..SessionChange::default()
        });
    }

    pub fn pick_folder(&self, path: String) {
        self.own.now().tab = Source::Local;
        self.own.drop_check();
        self.own.set(|draft| draft.pick_folder(&path));
        self.own.settle();
        self.own.tell();
    }

    /// The user looks at this kind of place in the menu, or opened that. Their
    /// repositories and servers are read anew for it.
    pub fn look_at(&self, tab: Source) {
        let mut now = self.own.now();
        now.tab = tab;
        self.own.read_repositories(&mut now);
        drop(now);
        self.own.read_servers(tab);
        self.own.read_containers(tab);
    }

    /// Has it work in a clone of one of the [`repositories`](Self::repositories).
    pub fn pick_repository(&self, url: String) {
        self.own.clone_from(&url);
    }

    /// Has it work in a clone of the repository at the address `typed`, if that
    /// can be read.
    pub async fn use_address(&self, typed: String) -> AddressCheck {
        let url = clone_url(&typed);
        let number = {
            let mut now = self.own.now();
            if url.is_empty() || now.is_checking {
                return AddressCheck::Dropped;
            }
            now.is_checking = true;
            now.checks += 1;
            now.checks
        };
        self.own.tell();
        let (client, asked) = (self.own.links.client.clone(), url.clone());
        let runtime = &self.own.links.runtime;
        let checked = runtime
            .spawn(async move { client.check_repository(&asked).await.map_err(said) })
            .await
            .unwrap_or_else(|_| Err("Couldn't reach this repository.".to_owned()));
        if self.own.now().checks != number {
            return AddressCheck::Dropped;
        }
        match checked {
            Ok(()) => {
                self.own.clone_from(&url);
                AddressCheck::Used
            }
            Err(why) => {
                self.own.drop_check();
                self.own.tell();
                AddressCheck::Refused { why }
            }
        }
    }

    /// The menu of branches opened.
    pub fn look_at_branches(&self) {
        let mut now = self.own.now();
        if now.draft.repository().is_some() {
            self.own.read_there(&mut now);
        } else {
            self.own.read_branches(&mut now, false);
        }
    }

    /// Has it work on `branch`. In a folder that is checked out there, which a
    /// `remote`'s branch is too. Returns what to tell the user if that didn't
    /// work.
    pub async fn pick_branch(&self, branch: String, remote: bool) -> Option<DraftNotice> {
        if self.own.now().draft.repository().is_some() {
            self.own.set(|draft| draft.pick_branch(&branch));
            return None;
        }
        let folder = {
            let mut now = self.own.now();
            let here = now.here.as_ref();
            let is_current = here.and_then(|here| here.current.as_deref()) == Some(&*branch);
            if now.is_switching || !remote && is_current {
                return None;
            }
            let folder = now.draft.folder().map(PathBuf::from)?;
            now.is_switching = true;
            folder
        };
        self.own.tell();
        let (to, name) = (folder.clone(), branch.clone());
        let runtime = &self.own.links.runtime;
        let out = runtime
            .spawn(async move { new_session::check_out(&to, &name).await })
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
        let mut now = self.own.now();
        now.is_switching = false;
        // The user may have picked another folder meanwhile.
        if out.is_ok() && now.draft.folder().is_some_and(|now| folder == *now) {
            let shown = if remote { local_name(&branch) } else { &branch };
            if let Some(here) = &mut now.here {
                here.current = Some(shown.to_owned());
            }
            self.own.read_branches(&mut now, false);
        }
        drop(now);
        self.own.tell();
        let title = if remote {
            "Couldn't check out"
        } else {
            "Couldn't switch"
        };
        out.err().map(|why| DraftNotice {
            title: title.to_owned(),
            why,
        })
    }

    /// Whether it gets a worktree of its own.
    pub fn use_worktree(&self, yes: bool) {
        self.own.set(|draft| draft.use_worktree(yes));
    }

    /// Has it go on with one of the [`conversations`](Self::conversations).
    pub fn resume(&self, conversation: String) {
        self.own.set(|draft| draft.resume(&conversation));
    }

    /// Lists only the conversations about its folder, or all there are.
    pub fn list_here_only(&self, yes: bool) {
        let mut now = self.own.now();
        if now.here_only != yes {
            now.here_only = yes;
            self.own.read_history(&mut now);
        }
    }

    /// Lists only the conversations of the account called this, or of all.
    pub fn list_account(&self, name: Option<String>) {
        let mut now = self.own.now();
        let all = history::accounts(&now.kept);
        let mut all = all.into_iter().map(|(account, _)| account);
        now.account = name.and_then(|name| all.find(|own| own.name() == name).cloned());
    }
}

/// Tells one window when to look at a draft again.
#[derive(uniffi::Object)]
pub struct DraftUpdates {
    sessions: Updates<Sessions>,
    lineup: Updates<Lineup>,
    changed: Mutex<watch::Receiver<()>>,
}

#[uniffi::export]
impl DraftUpdates {
    /// Returns when there may be something new to look at: true, or false once
    /// the draft is gone or this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut receiver = self.changed().clone();
        let goes_on = {
            let mut changed = pin!(receiver.changed());
            poll_fn(|cx| {
                let polled = [self.sessions.drain(cx), self.lineup.drain(cx)];
                if polled.contains(&None) {
                    return Poll::Ready(false);
                }
                match changed.as_mut().poll(cx) {
                    Poll::Ready(told) => Poll::Ready(told.is_ok()),
                    Poll::Pending if polled.contains(&Some(true)) => Poll::Ready(true),
                    Poll::Pending => Poll::Pending,
                }
            })
            .await
        };
        // Whoever looks now sees all of it.
        self.changed().mark_unchanged();
        goes_on
    }

    /// Unsubscribes, and ends the wait of whoever waits.
    pub fn close(&self) {
        self.sessions.close();
        self.lineup.close();
    }
}

impl DraftUpdates {
    fn changed(&self) -> MutexGuard<'_, watch::Receiver<()>> {
        self.changed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
