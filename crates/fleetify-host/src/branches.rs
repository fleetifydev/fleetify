//! The branches a session works on: what git says of them, again and again
//! while someone looks, and what the menus under the composer change.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use fleetify_client::protocol::Session;
use fleetify_desktop::events::EventSink;
use fleetify_desktop::{git, head_watcher};
use fleetify_viewmodel::chat::branches::{new_branch, Doing, Git, Menu, Side, Strip};
use fleetify_viewmodel::chat::ChatTranscriptVm;
use fleetify_viewmodel::draft::branches::Branches;
use serde_json::{json, Value};
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};
use tokio::task::AbortHandle;
use uuid::Uuid;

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

/// The branches of a session's folder. Git is asked as long as this is there
/// and someone [watches](Self::watch).
pub struct SessionBranches {
    kept: Arc<Kept>,
    asks: AbortHandle,
}

struct Kept {
    runtime: Handle,
    /// Where it says that something didn't work.
    chat: ChatTranscriptVm,
    folder: PathBuf,
    now: watch::Sender<Strip>,
    asks: Notify,
    fetched: Mutex<Option<Instant>>,
    /// How many menus were opened, and how many changes ended.
    opened: AtomicU64,
    ended: AtomicU64,
}

impl Drop for SessionBranches {
    fn drop(&mut self) {
        self.asks.abort();
    }
}

impl SessionBranches {
    /// `None` for a session without a folder here.
    pub fn of(session: &Session, chat: ChatTranscriptVm, runtime: Handle) -> Option<Self> {
        let folder = folder_of(session)?;
        let worktree = session.worktree_path.as_deref();
        let now = Strip {
            is_worktree: worktree.is_some_and(|folder| !folder.is_empty()),
            ..Strip::default()
        };
        let kept = Arc::new(Kept {
            runtime,
            chat,
            folder,
            now: watch::Sender::new(now),
            asks: Notify::new(),
            fetched: Mutex::default(),
            opened: AtomicU64::default(),
            ended: AtomicU64::default(),
        });
        let asks = kept.runtime.spawn(kept.clone().ask()).abort_handle();
        Some(Self { kept, asks })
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
        now
    }

    /// The user is back at the app, and may have done something in between.
    pub fn look_again(&self) {
        self.kept.asks.notify_one();
        self.kept.fetch();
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
        self.kept.runtime.spawn(async move {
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

    /// Does one thing with the folder, unless another is still being done, and
    /// says what went wrong with it: git's words, else `failed`.
    fn act(&self, doing: Doing, failed: String, act: impl Future<Output = Value> + Send + 'static) {
        let is_free = self.kept.now.send_if_modified(|now| {
            let is_free = now.doing.is_none();
            if is_free {
                now.doing = Some(doing);
                if let Some(menu) = &mut now.menu {
                    menu.trouble = None;
                }
            }
            is_free
        });
        if !is_free {
            return;
        }
        let kept = self.kept.clone();
        // Syncing isn't in a menu.
        let is_sync = self.kept.now.borrow().doing == Some(Doing::Syncing);
        let menu = self.kept.menu().filter(|_| !is_sync);
        self.kept.runtime.spawn(async move {
            let said = act.await;
            let git = Git::read(&git::get_context(&kept.folder).await);
            let why = (said["ok"] != true).then(|| {
                let why = said["error"].as_str().map(str::trim);
                let why = why.filter(|why| !why.is_empty()).unwrap_or(&failed);
                why.to_owned()
            });
            // Whatever is being read says what was before.
            kept.ended.fetch_add(1, Ordering::Relaxed);
            kept.now.send_modify(|now| {
                now.git = git;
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
                kept.chat.note_error(&why);
            }
        });
    }
}

impl Kept {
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

    async fn ask(self: Arc<Self>) {
        let mut head = Head::of(&self.folder).await;
        loop {
            while self.now.receiver_count() == 0 {
                self.asks.notified().await;
            }
            let ended = self.ended.load(Ordering::Relaxed);
            let said = Git::read(&git::get_context(&self.folder).await);
            self.now.send_if_modified(|now| {
                // What is being done has its own look at the end, and what was
                // read before that is too old.
                let is_late = ended != self.ended.load(Ordering::Relaxed);
                let is_new = now.doing.is_none() && !is_late && now.git != said;
                if is_new {
                    now.git = said;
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
        let is_first = self.fetched().is_none();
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
        let mut fetched = self.fetched();
        if fetched.is_some_and(|at| at.elapsed() < FETCHES) {
            return;
        }
        *fetched = Some(Instant::now());
        let kept = self.clone();
        self.runtime.spawn(async move {
            let said = git::fetch_base(&kept.folder, &base).await;
            match said["error"].as_str() {
                Some(error) => tracing::debug!(%error, "the base couldn't be fetched"),
                None => kept.asks.notify_one(),
            }
        });
    }

    fn fetched(&self) -> MutexGuard<'_, Option<Instant>> {
        self.fetched.lock().unwrap_or_else(PoisonError::into_inner)
    }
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
