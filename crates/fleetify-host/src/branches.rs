//! The branches a session works on: what git says of them, again and again
//! while someone looks, and what the menus under the composer change.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use fleetify_client::protocol::Session;
use fleetify_client::Client;
use fleetify_desktop::events::EventSink;
use fleetify_desktop::host::DesktopHost;
use fleetify_desktop::{git, head_watcher};
use fleetify_viewmodel::chat::branches::{new_branch, Doing, Git, Menu, Side, Strip};
use fleetify_viewmodel::chat::{Block, ChatTranscriptVm, Role};
use fleetify_viewmodel::draft::{self, branches::Branches};
use fleetify_viewmodel::sessions::SessionListVm;
use serde_json::{json, Value};
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::github::GitHubSetup;

mod making;
mod pulls;

pub use making::{Made, Review, Written};

/// How often git is asked for what the branches are.
const ASKS: Duration = Duration::from_secs(5);
/// How old what is known of the remote can get before it is asked again.
const FETCHES: Duration = Duration::from_secs(30);

/// The folder whose branches are those of `session`: its worktree's, if it has
/// one. `None` for one that isn't on this computer, such as a server's.
pub fn folder_of(session: &Session) -> Option<PathBuf> {
    let worktree = session.worktree_path.as_deref();
    let folder = worktree.filter(|folder| !folder.is_empty());
    let folder = folder.unwrap_or(&session.project_path);
    (!folder.is_empty() && !folder.contains("://")).then(|| folder.into())
}

/// What it talks to.
#[derive(Clone)]
pub struct Links {
    /// The session's, where it says that something didn't work.
    pub chat: ChatTranscriptVm,
    pub sessions: SessionListVm,
    pub client: Client,
    pub github: GitHubSetup,
    /// Where the settings are.
    pub services: Arc<dyn DesktopHost>,
    pub runtime: Handle,
}

/// The branches of a session's folder, and the pull requests of its repository.
/// Git and GitHub are asked as long as this is there and someone
/// [watches](Self::watch).
pub struct SessionBranches {
    kept: Arc<Kept>,
    asks: Vec<AbortHandle>,
}

struct Kept {
    links: Links,
    folder: PathBuf,
    /// The folder that the user works in, whose worktree the other may be.
    source: PathBuf,
    now: watch::Sender<Strip>,
    asks: Notify,
    asks_pulls: Notify,
    fetched: Mutex<Option<Instant>>,
    /// When it was looked last who is signed in to GitHub.
    looked: Mutex<Option<Instant>>,
    /// How many menus were opened, and how many changes ended.
    opened: AtomicU64,
    ended: AtomicU64,
}

impl Drop for SessionBranches {
    fn drop(&mut self) {
        self.asks.iter().for_each(AbortHandle::abort);
    }
}

/// What is there of a session: the branches that are looked at, and what they
/// are kept in, which stays until all that was begun is done.
type Known = (Weak<SessionBranches>, Weak<Kept>);

fn known() -> MutexGuard<'static, HashMap<String, Known>> {
    static KNOWN: LazyLock<Mutex<HashMap<String, Known>>> = LazyLock::new(Mutex::default);
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SessionBranches {
    /// `None` for a session without a folder here. Whoever asks for the same
    /// session gets the same: a pull request that is being merged still is when
    /// the user comes back to the chat.
    pub fn of(session: &Session, links: Links) -> Option<Arc<Self>> {
        let folder = folder_of(session)?;
        let mut known = known();
        known.retain(|_, (_, kept)| kept.strong_count() > 0);
        let before = known.get(&session.id);
        let shown = before.and_then(|(shown, _)| shown.upgrade());
        if let Some(shown) = shown.filter(|shown| shown.kept.folder == folder) {
            return Some(shown);
        }
        let kept = before.and_then(|(_, kept)| kept.upgrade());
        let kept = kept.filter(|kept| kept.folder == folder);
        let kept = kept.unwrap_or_else(|| Kept::new(session, folder, links));
        let runtime = &kept.links.runtime;
        let mut asks = vec![runtime.spawn(kept.clone().ask()).abort_handle()];
        // One that isn't started only picks a branch.
        if session.id != draft::ID {
            asks.push(runtime.spawn(kept.clone().follow_pulls()).abort_handle());
        }
        let shown = Arc::new(Self {
            kept: kept.clone(),
            asks,
        });
        let both = (Arc::downgrade(&shown), Arc::downgrade(&kept));
        known.insert(session.id.clone(), both);
        Some(shown)
    }

    pub fn folder(&self) -> &Path {
        &self.kept.folder
    }

    pub fn now(&self) -> Strip {
        self.kept.now.borrow().clone()
    }

    pub fn watch(&self) -> watch::Receiver<Strip> {
        let now = self.kept.now.subscribe();
        self.kept.asks.notify_one();
        self.kept.asks_pulls.notify_one();
        now
    }

    /// The user is back at the app, and may have done something in between.
    pub fn look_again(&self) {
        self.kept.asks.notify_one();
        self.kept.asks_pulls.notify_one();
        self.kept.fetch();
        self.kept.look_at_account();
    }

    /// Opens the menu of `side`.
    pub fn open(&self, side: Side) {
        let nth = self.kept.opened.fetch_add(1, Ordering::Relaxed);
        let menu = Menu {
            nth,
            side,
            branches: None,
            trouble: None,
        };
        self.kept.now.send_modify(|now| now.menu = Some(menu));
        let kept = self.kept.clone();
        self.kept.links.runtime.spawn(async move {
            let said = Branches::read(&git::list_branches(&kept.folder).await);
            kept.now.send_modify(|now| {
                if let Some(menu) = now.menu.as_mut().filter(|menu| menu.nth == nth) {
                    menu.branches = Some(said);
                }
            });
        });
    }

    pub fn close(&self) {
        self.kept
            .now
            .send_if_modified(|now| now.menu.take().is_some());
    }

    /// Checks `branch` out. Git carries what isn't committed along, and refuses
    /// where that would be lost.
    pub fn switch(&self, branch: &str) {
        let (branch, folder) = (branch.to_owned(), self.kept.folder.clone());
        let doing = Doing::Switching(branch.clone());
        self.act(doing, format!("git checkout {branch} failed"), async move {
            git::checkout(&folder, &branch, false).await
        });
    }

    /// Makes a branch for the session `title`, from what the base is at its
    /// remote, and checks it out.
    pub fn create(&self, title: &str) {
        let now = self.kept.now.borrow().git.clone();
        let end = &Uuid::new_v4().simple().to_string()[..8];
        let name = new_branch(title, now.branch.as_deref(), end);
        let base = now.base.unwrap_or_else(|| "main".to_owned());
        let folder = self.kept.folder.clone();
        self.act(
            Doing::Creating,
            format!("Carve {name} failed"),
            async move { git::carve_next_round(&folder, &name, &base).await },
        );
    }

    /// Has the branches of this repository come from `branch`, which is made if
    /// it isn't there.
    pub fn pin(&self, branch: &str) {
        let branch = branch.trim().to_owned();
        if branch.is_empty() {
            let nth = self.kept.menu();
            return self.kept.say(nth, "Type a branch name first.");
        }
        let failed = format!("Couldn't pin base branch '{branch}'");
        let folder = self.kept.folder.clone();
        self.act(Doing::Pinning, failed, async move {
            git::set_base_branch(&folder, &branch).await
        });
    }

    /// Brings the base up to its remote.
    pub fn sync(&self) {
        let Git { base, branch, .. } = self.kept.now.borrow().git.clone();
        let (Some(base), Some(branch)) = (base, branch) else {
            return;
        };
        let folder = self.kept.folder.clone();
        self.act(Doing::Syncing, format!("Sync {base} failed"), async move {
            let said = git::sync_main(&folder, &base).await;
            // It goes by way of the base, and doesn't tell when that is where
            // it stays.
            let now = Git::read(&git::get_context(&folder).await).branch;
            if now.as_ref() == Some(&branch) {
                return said;
            }
            let on = now.unwrap_or_else(|| "no branch".to_owned());
            let why = said["error"].as_str().map(|why| format!(" ({why})"));
            let why = why.unwrap_or_default();
            json!({
                "ok": false,
                "error": format!(
                    "Syncing {base} couldn't go back to {branch}{why}. The folder is on {on} now: \
                     switch back before the agent goes on."
                ),
            })
        });
    }

    /// Brings the branch up to its base's remote, where that needs no merge.
    pub fn pull_base(&self) {
        let base = self.kept.now.borrow().git.base.clone();
        let base = base.unwrap_or_else(|| "main".to_owned());
        let folder = self.kept.folder.clone();
        let done = format!("Up to date with {base}");
        let pull = async move { git::pull_latest(&folder, &base).await };
        self.act_and_say(Doing::Syncing, "Pull failed".to_owned(), Some(done), pull);
    }

    /// Commits what isn't yet, and pushes the branch. The user agreed to that.
    pub fn commit_and_push(&self) {
        let now = self.kept.now.borrow().git.clone();
        let folder = self.kept.folder.clone();
        let branch = now.branch.as_deref().unwrap_or("branch");
        let done = format!("Pushed {branch} to its remote");
        let push = async move {
            // The user may have changed something since it was read. Git has
            // nothing to commit otherwise, and says that it failed.
            if read(&folder).await.is_dirty {
                let said = git::commit(&folder, &now.push_message()).await;
                if said["ok"] != true {
                    return said;
                }
            }
            git::push(&folder).await
        };
        self.act_and_say(Doing::Pushing, "Push failed".to_owned(), Some(done), push);
    }

    /// Opens the page of the branch's pull request, or that of all of them.
    pub fn open_page(&self) {
        let own = self
            .kept
            .now
            .borrow()
            .pulls
            .of_branch()
            .map(|own| own.number);
        let number = own.and_then(|number| i64::try_from(number).ok());
        let kept = self.kept.clone();
        self.kept.links.runtime.spawn(async move {
            let said = git::open_pr(&kept.folder, number).await;
            if said["ok"] != true {
                let why = said["error"].as_str().unwrap_or("The page didn't open");
                kept.links.chat.note_error(why);
            }
        });
    }

    /// Does one thing with the folder, unless another is still being done, and
    /// says what went wrong with it: git's words, else `failed`.
    fn act(&self, doing: Doing, failed: String, act: impl Future<Output = Value> + Send + 'static) {
        self.act_and_say(doing, failed, None, act);
    }

    /// The same, and says in the chat once it is `done`.
    fn act_and_say(
        &self,
        doing: Doing,
        failed: String,
        done: Option<String>,
        act: impl Future<Output = Value> + Send + 'static,
    ) {
        let is_free = self.kept.now.send_if_modified(|now| {
            let is_free = now.doing.is_none() && now.pulls.doing.is_none();
            if is_free {
                now.doing = Some(doing);
                if let Some(menu) = &mut now.menu {
                    menu.trouble = None;
                }
            }
            is_free
        });
        if !is_free {
            // The others have a button that says so.
            if done.is_some() {
                let why = "Something else is being done with this folder. Try again after that.";
                self.kept.links.chat.note_error(why);
            }
            return;
        }
        let kept = self.kept.clone();
        // These aren't in a menu.
        let is_alone = matches!(
            self.kept.now.borrow().doing,
            Some(Doing::Syncing | Doing::Pushing)
        );
        let menu = self.kept.menu().filter(|_| !is_alone);
        self.kept.links.runtime.spawn(async move {
            let said = act.await;
            let git = read(&kept.folder).await;
            let why = (said["ok"] != true).then(|| {
                let why = said["error"].as_str().unwrap_or_default().lines();
                // What git tells who uses it by hand.
                let why = why.filter(|line| !line.starts_with("hint:"));
                let why = why.collect::<Vec<_>>().join("\n");
                match why.trim() {
                    "" => failed,
                    why => why.to_owned(),
                }
            });
            // Whatever is being read says what was before.
            kept.ended.fetch_add(1, Ordering::Relaxed);
            kept.now.send_modify(|now| {
                kept.take(now, git);
                now.doing = None;
                // Another one may be open by now.
                if why.is_none() && menu.is_some() {
                    now.menu.take_if(|open| Some(open.nth) == menu);
                }
            });
            kept.asks.notify_one();
            if let Some(why) = why {
                tracing::warn!(%why, "the branches stay as they are");
                kept.say(menu, &why);
                kept.links.chat.note_error(&why);
            } else if let Some(text) = done {
                kept.links.chat.note(Role::System, Block::Text { text });
            }
        });
    }
}

impl Kept {
    fn new(session: &Session, folder: PathBuf, links: Links) -> Arc<Self> {
        let worktree = session.worktree_path.as_deref();
        let now = Strip {
            is_worktree: worktree.is_some_and(|folder| !folder.is_empty()),
            ..Strip::default()
        };
        Arc::new(Self {
            links,
            folder,
            source: session.project_path.clone().into(),
            now: watch::Sender::new(now),
            asks: Notify::new(),
            asks_pulls: Notify::new(),
            fetched: Mutex::default(),
            looked: Mutex::default(),
            opened: AtomicU64::default(),
            ended: AtomicU64::default(),
        })
    }

    /// Which menu is open.
    fn menu(&self) -> Option<u64> {
        self.now.borrow().menu.as_ref().map(|menu| menu.nth)
    }

    /// Says in the menu `nth` what is wrong, if that is still open.
    fn say(&self, nth: Option<u64>, why: &str) {
        self.now.send_if_modified(|now| {
            let menu = now.menu.as_mut();
            let menu = menu.filter(|menu| Some(menu.nth) == nth);
            menu.map(|menu| menu.trouble = Some(why.to_owned()))
                .is_some()
        });
    }

    /// Takes what git says. What is known of a branch's pull request is nothing
    /// to another.
    fn take(&self, now: &mut Strip, git: Git) {
        let is_other = now.git.own_branch() != git.own_branch();
        now.git = git;
        if is_other {
            now.pulls.own = None;
            self.asks_pulls.notify_one();
        }
    }

    async fn look_at_branch(&self) {
        let said = read(&self.folder).await;
        self.ended.fetch_add(1, Ordering::Relaxed);
        self.now.send_modify(|now| self.take(now, said));
    }

    async fn ask(self: Arc<Self>) {
        let mut head = Head::of(&self.folder).await;
        loop {
            while self.now.receiver_count() == 0 {
                self.asks.notified().await;
            }
            let ended = self.ended.load(Ordering::Relaxed);
            let said = read(&self.folder).await;
            self.now.send_if_modified(|now| {
                // What is being done has its own look at the end, and what was
                // read before that is too old.
                let is_late = ended != self.ended.load(Ordering::Relaxed);
                let is_new = now.doing.is_none() && !is_late && now.git != said;
                if is_new {
                    self.take(now, said);
                }
                is_new
            });
            self.fetch_first();
            tokio::select! {
                () = tokio::time::sleep(ASKS) => {}
                () = self.asks.notified() => {}
                () = head.moved.notified() => {
                    // Git puts another file in its place, which nobody watches.
                    head = Head::of(&self.folder).await;
                }
            }
        }
    }

    fn fetch_first(self: &Arc<Self>) {
        let is_first = lock(&self.fetched).is_none();
        if is_first {
            self.fetch();
        }
    }

    /// Asks the remote what the base is there, for how far it is behind. A
    /// worktree's isn't brought up from here.
    fn fetch(self: &Arc<Self>) {
        let now = self.now.borrow();
        let (Some(base), false) = (now.git.base.clone(), now.is_worktree) else {
            return;
        };
        drop(now);
        if !is_due(&self.fetched) {
            return;
        }
        let kept = self.clone();
        self.links.runtime.spawn(async move {
            let said = git::fetch_base(&kept.folder, &base).await;
            match said["error"].as_str() {
                Some(error) => tracing::debug!(%error, "the base couldn't be fetched"),
                None => kept.asks.notify_one(),
            }
        });
    }
}

/// What git says of `folder`.
async fn read(folder: &Path) -> Git {
    let (all, working) = tokio::join!(git::get_context(folder), git::working_diff(folder));
    Git::read(&all).with_working(&working)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether something was `last` done long enough ago to do it again, which it
/// is now.
fn is_due(last: &Mutex<Option<Instant>>) -> bool {
    let mut last = lock(last);
    let is_due = last.is_none_or(|at| at.elapsed() >= FETCHES);
    if is_due {
        *last = Some(Instant::now());
    }
    is_due
}

/// Hears that the folder gets another branch, whoever does it.
struct Head {
    key: String,
    moved: Arc<Notify>,
}

struct Moves(Arc<Notify>);

impl EventSink for Moves {
    fn emit(&self, _: &str, _: Value) {
        self.0.notify_one();
    }
}

impl Head {
    async fn of(folder: &Path) -> Self {
        let head = Self {
            key: format!("branches:{}", Uuid::new_v4()),
            moved: Arc::default(),
        };
        let events = Arc::new(Moves(head.moved.clone()));
        head_watcher::watch(events, &folder.to_string_lossy(), &head.key).await;
        head
    }
}

impl Drop for Head {
    fn drop(&mut self) {
        head_watcher::unwatch(&self.key);
    }
}
