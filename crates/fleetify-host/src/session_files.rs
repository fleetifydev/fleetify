//! The files of the folders that the sessions work in
//! (`workspace/panes/files-view.tsx`): the folders that are open, what was
//! searched for, and the file that shows.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fleetify_client::protocol::{FolderEntry, Session};
use fleetify_client::{Client, ClientError};
use fleetify_viewmodel::sessions::SessionListVm;
use fleetify_viewmodel::workspace::changes::Place;
use fleetify_viewmodel::workspace::files::{
    folders_to, found_lines, found_names, relative, rows, sorted, FoundRow, Marks, Query, TreeRow,
    MOST_LINES, MOST_NAMES,
};
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};

/// How often the folders are read again, and the file. On a server each look
/// takes trips there.
const FOLDERS: Duration = Duration::from_secs(4);
const FILE: Duration = Duration::from_millis(2500);
const ON_SERVER: Duration = Duration::from_secs(10);
/// How long after the last letter a search begins.
const NAMES_WAIT: Duration = Duration::from_millis(120);
const TEXT_WAIT: Duration = Duration::from_millis(200);
/// How long after the last letter a file is saved by itself.
const SAVE_WAIT: Duration = Duration::from_millis(700);

/// What was searched for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Found {
    /// Nothing is: the tree shows.
    #[default]
    None,
    Searching,
    /// Why there is nothing.
    Nothing(String),
    Rows {
        /// How much it is, for lines.
        says: Option<String>,
        rows: Arc<Vec<FoundRow>>,
    },
}

/// The file that shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    pub path: String,
    /// From the session's folder.
    pub relative: String,
    /// None until it was read, or if it can't be. What the user wrote is in it.
    pub text: Option<Arc<str>>,
    /// Another number means another text than what the user wrote.
    pub version: usize,
    pub trouble: Option<String>,
    /// The user wrote what isn't saved.
    pub is_unsaved: bool,
    /// Why that couldn't be saved.
    pub save_trouble: Option<String>,
    /// The file on the disk is another than the one that the user began from.
    pub is_conflict: bool,
    /// The line to go to, and how often one was asked for.
    pub line: Option<(u32, usize)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Files {
    /// The session's folder. Without one there is nothing else.
    pub root: Option<Place>,
    /// None until the folder was read.
    pub rows: Option<Arc<Vec<TreeRow>>>,
    /// Whether any folder in it is open.
    pub is_any_open: bool,
    pub query: String,
    pub found: Found,
    pub file: Option<OpenFile>,
}

/// The files of every session, for as long as the user is signed in. Cheap to
/// clone.
#[derive(Clone)]
pub struct AllFiles {
    client: Client,
    runtime: Handle,
    sessions: SessionListVm,
    all: Arc<Mutex<HashMap<String, SessionFiles>>>,
}

impl AllFiles {
    pub fn new(client: Client, runtime: Handle, sessions: SessionListVm) -> Self {
        Self {
            client,
            runtime,
            sessions,
            all: Arc::default(),
        }
    }

    pub fn of(&self, session: &str) -> SessionFiles {
        let mut all = lock(&self.all);
        let made = || SessionFiles {
            kept: Arc::new(Kept {
                client: self.client.clone(),
                runtime: self.runtime.clone(),
                sessions: self.sessions.clone(),
                session: session.to_owned(),
                state: Mutex::default(),
                now: watch::Sender::default(),
                kicked: Notify::new(),
                saving: tokio::sync::Mutex::default(),
            }),
        };
        all.entry(session.to_owned()).or_insert_with(made).clone()
    }
}

/// The files of a session. They are followed for as long as somebody watches
/// them. Cheap to clone.
#[derive(Clone)]
pub struct SessionFiles {
    kept: Arc<Kept>,
}

struct Kept {
    client: Client,
    runtime: Handle,
    sessions: SessionListVm,
    session: String,
    state: Mutex<State>,
    now: watch::Sender<Arc<Files>>,
    /// The folder is another one.
    kicked: Notify,
    /// Held while files are saved.
    saving: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    is_followed: bool,
    root: Option<Place>,
    /// A copy of the project that had nothing in it: it is gone, and the project
    /// shows in its place.
    gone: Option<String>,
    open: HashSet<String>,
    folders: HashMap<String, Listed>,
    marks: Marks,
    query: String,
    found: Found,
    file: Option<OpenFile>,
    /// What the user wrote and isn't saved. It is kept while another file shows.
    drafts: HashMap<DraftOf, Draft>,
    /// Whether that is saved by itself.
    saves_itself: bool,
    /// How often a file was written in.
    edits: usize,
    /// The same, and how often one was saved. What was read before that is
    /// too old.
    written: usize,
    /// How often something was asked for. Of two answers to the same, the one
    /// that was asked for later counts.
    asked: usize,
    searched: usize,
    file_asked: usize,
}

/// A file's path, and the session where it is on its server.
type DraftOf = (Option<String>, String);

#[derive(Clone)]
struct Draft {
    text: Arc<str>,
    /// What the file had as the user began.
    began: Arc<str>,
    trouble: Option<String>,
    is_conflict: bool,
}

const CONFLICT: &str = "The file was changed on the disk while you wrote in it.";

impl State {
    /// The file that shows, as its draft is kept.
    fn draft_of(&self) -> Option<DraftOf> {
        let session = self.root.as_ref().and_then(|root| root.session.clone());
        Some((session, self.file.as_ref()?.path.clone()))
    }

    /// Has the file that shows say how what the user wrote in it stands.
    fn mark(&mut self) {
        let draft = self.draft_of().and_then(|of| self.drafts.get(&of)).cloned();
        let Some(file) = &mut self.file else {
            return;
        };
        file.is_unsaved = draft.is_some();
        file.is_conflict = draft.as_ref().is_some_and(|draft| draft.is_conflict);
        file.save_trouble = draft.and_then(|draft| draft.trouble);
    }
}

struct Listed {
    entries: Arc<Vec<FolderEntry>>,
    asked: usize,
}

/// What such a lock guards is whole between any two calls.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SessionFiles {
    pub fn watch(&self) -> watch::Receiver<Arc<Files>> {
        let watched = self.kept.now.subscribe();
        let is_followed = std::mem::replace(&mut self.kept.state().is_followed, true);
        if !is_followed {
            self.kept.settle();
            self.kept.runtime.spawn(follow(self.kept.clone()));
        }
        watched
    }

    pub fn now(&self) -> Arc<Files> {
        self.kept.now.borrow().clone()
    }

    /// Where in the folder of the session a path that its agent named is.
    fn whole(&self, path: &str) -> String {
        let is_whole = path.starts_with(['/', '\\', '~']) || path.get(1..2) == Some(":");
        let root = self.kept.state().root.clone();
        match root.filter(|_| !is_whole) {
            Some(root) => root.file(path.trim_start_matches("./")),
            None => path.to_owned(),
        }
    }

    /// Shows a file, at a line if one is given, and the folders that it is in.
    pub fn open(&self, path: &str, line: Option<u32>) {
        self.kept.settle();
        let path = self.whole(path);
        let folders = {
            let mut state = self.kept.state();
            state.file_asked += 1;
            let nth = state.file_asked;
            let line = line.map(|line| (line, nth));
            let root = state
                .root
                .as_ref()
                .map_or("", |root| &root.folder)
                .to_owned();
            let session = state.root.as_ref().and_then(|root| root.session.clone());
            let draft = state.drafts.get(&(session, path.clone()));
            let draft = draft.map(|draft| draft.text.clone());
            match &mut state.file {
                Some(file) if file.path == path => file.line = line,
                file => {
                    *file = Some(OpenFile {
                        relative: relative(&root, &path),
                        path: path.clone(),
                        is_unsaved: false,
                        text: draft,
                        version: nth,
                        trouble: None,
                        save_trouble: None,
                        is_conflict: false,
                        line,
                    });
                }
            }
            state.mark();
            let folders = folders_to(&root, &path);
            let closed = folders.into_iter();
            let closed = closed.filter(|folder| state.open.insert(folder.clone()));
            closed.collect::<Vec<_>>()
        };
        self.kept.tell();
        for folder in folders {
            self.kept
                .spawn(|kept| async move { kept.list(&folder).await });
        }
        self.kept
            .spawn(|kept| async move { kept.read_file().await });
    }

    pub fn close_file(&self) {
        self.kept.state().file = None;
        self.kept.tell();
    }

    /// The user wrote in the file at `path`, which has this text now. It is saved
    /// a little later if it `saves_itself`.
    pub fn edit(&self, path: &str, text: &str, saves_itself: bool) {
        let nth = {
            let mut state = self.kept.state();
            state.saves_itself = saves_itself;
            let Some(of) = state.draft_of().filter(|(_, own)| own == path) else {
                return;
            };
            let text: Arc<str> = text.into();
            let file = state.file.as_mut();
            let before = file.and_then(|file| file.text.replace(text.clone()));
            let draft = state.drafts.entry(of).or_insert_with(|| Draft {
                text: text.clone(),
                began: before.unwrap_or_default(),
                trouble: None,
                is_conflict: false,
            });
            draft.text = text;
            state.mark();
            state.written += 1;
            state.edits += 1;
            state.edits
        };
        self.kept.tell();
        if saves_itself {
            self.kept.spawn(move |kept| async move {
                tokio::time::sleep(SAVE_WAIT).await;
                if kept.state().edits == nth {
                    kept.save_all().await;
                }
            });
        }
    }

    /// Saves what the user wrote in the file that shows. Where the file is another
    /// by now, and the user was told, what they wrote takes its place.
    pub fn save(&self) {
        let Some(of) = self.kept.state().draft_of() else {
            return;
        };
        self.kept.spawn(|kept| async move {
            let _one = kept.saving.lock().await;
            kept.save_one(&of, true).await;
            kept.tell();
        });
    }

    /// Drops what the user wrote in the file that shows, and reads it again.
    pub fn discard(&self) {
        {
            let mut state = self.kept.state();
            let Some(of) = state.draft_of() else {
                return;
            };
            state.drafts.remove(&of);
            state.written += 1;
            state.mark();
        }
        self.kept.tell();
        self.kept
            .spawn(|kept| async move { kept.read_file().await });
    }

    /// Whether what the user writes is saved by itself from now on. What waits
    /// is saved then.
    pub fn set_saves_itself(&self, saves_itself: bool) {
        self.kept.state().saves_itself = saves_itself;
        if saves_itself {
            self.kept.spawn(|kept| async move { kept.save_all().await });
        }
    }

    /// Opens a folder of the tree, or closes it.
    pub fn turn(&self, folder: &str) {
        let is_open = self.kept.state().open.contains(folder);
        self.fold(folder, is_open);
    }

    pub fn fold(&self, folder: &str, is_folded: bool) {
        let mut state = self.kept.state();
        if is_folded {
            state.open.remove(folder);
        } else {
            state.open.insert(folder.to_owned());
        }
        drop(state);
        self.kept.tell();
        if !is_folded {
            let folder = folder.to_owned();
            self.kept
                .spawn(|kept| async move { kept.list(&folder).await });
        }
    }

    pub fn fold_all(&self) {
        self.kept.state().open.clear();
        self.kept.tell();
    }

    pub fn search(&self, query: &str) {
        let nth = {
            let mut state = self.kept.state();
            if state.query == query {
                return;
            }
            let before = state.query.clone();
            state.query = query.to_owned();
            if Query::of(&before) == Query::of(query) {
                drop(state);
                return self.kept.tell();
            }
            state.searched += 1;
            state.found = match Query::of(query) {
                Query::None => Found::None,
                Query::Text("") => {
                    Found::Nothing("Type a word after “?” to search inside files.".to_owned())
                }
                Query::Name(_) | Query::Text(_) => Found::Searching,
            };
            state.searched
        };
        self.kept.tell();
        let query = query.to_owned();
        self.kept
            .spawn(move |kept| async move { kept.search(&query, nth).await });
    }

    /// Makes a file or a folder, or says why it can't.
    pub async fn create(&self, folder: &str, name: &str, is_folder: bool) -> Result<(), String> {
        let (path, kept) = (join(folder, name), &self.kept);
        let made = kept.client.create_entry(&path, is_folder, &kept.session);
        let made = made.await;
        kept.state().open.insert(folder.to_owned());
        kept.refresh().await;
        made.map_err(|error| said(&error))
    }

    pub async fn rename(&self, path: &str, name: &str) -> Result<(), String> {
        let at = path.rfind(['/', '\\']).unwrap_or(0);
        let (to, kept) = (join(&path[..at], name), &self.kept);
        // One that is saved meanwhile would be there again.
        let _one = kept.saving.lock().await;
        let renamed = kept.client.rename_entry(path, &to, &kept.session).await;
        if renamed.is_ok() {
            kept.moved(path, Some(&to));
        }
        kept.refresh().await;
        renamed.map_err(|error| said(&error))
    }

    pub async fn delete(&self, path: &str) -> Result<(), String> {
        let kept = &self.kept;
        let _one = kept.saving.lock().await;
        let deleted = kept.client.delete_entry(path, &kept.session).await;
        if deleted.is_ok() {
            kept.moved(path, None);
        }
        kept.refresh().await;
        deleted.map_err(|error| said(&error))
    }
}

/// A folder's path has the signs between its parts that its machine has.
fn join(folder: &str, name: &str) -> String {
    let is_windows = folder.contains('\\') && !folder.contains('/');
    let between = if is_windows { '\\' } else { '/' };
    format!("{}{between}{name}", folder.trim_end_matches(['/', '\\']))
}

impl Kept {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    fn spawn<F: Future<Output = ()> + Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(Arc<Self>) -> F,
    ) {
        self.runtime.spawn(work(self.clone()));
    }

    /// Tells the watchers what there is now.
    fn tell(&self) {
        let state = self.state();
        let root = state.root.as_ref().map(|root| &*root.folder);
        let folders = state.folders.iter();
        let folders = folders.map(|(path, listed)| (path.clone(), listed.entries.clone()));
        let folders = folders.collect();
        let rows = root.and_then(|root| rows(root, &folders, &state.open, &state.marks));
        let next = Files {
            root: state.root.clone(),
            rows: rows.map(Arc::new),
            is_any_open: !state.open.is_empty(),
            query: state.query.clone(),
            found: state.found.clone(),
            file: state.file.clone(),
        };
        self.now.send_if_modified(|now| {
            let is_new = **now != next;
            if is_new {
                *now = Arc::new(next);
            }
            is_new
        });
    }

    fn session_now(&self) -> Option<Arc<Session>> {
        let all = self.sessions.sessions().snapshot().0;
        let own = all.iter().find(|session| session.id == self.session);
        own.cloned()
    }

    /// Looks where the session works. In another folder everything is another.
    fn settle(&self) {
        let session = self.session_now();
        let place = session.as_deref().and_then(Place::of).map(|place| Place {
            folder: trimmed(&place.folder),
            ..place
        });
        let mut state = self.state();
        let project = session
            .as_deref()
            .map(|session| trimmed(&session.project_path));
        let place = match place {
            Some(place) if state.gone.as_ref() == Some(&place.folder) => Some(Place {
                folder: project.unwrap_or(place.folder),
                session: None,
            }),
            place => place,
        };
        if state.root == place {
            return;
        }
        state.root = place;
        state.open.clear();
        state.folders.clear();
        state.marks = Marks::default();
        state.asked += 1;
        state.searched += 1;
        state.query.clear();
        state.found = Found::None;
        state.file = None;
        drop(state);
        self.kicked.notify_one();
        self.tell();
    }

    /// Reads one folder.
    async fn list(self: &Arc<Self>, folder: &str) {
        let (root, asked) = {
            let mut state = self.state();
            state.asked += 1;
            let Some(root) = state.root.clone() else {
                return;
            };
            (root, state.asked)
        };
        let listed = self.client.list_folder(folder, root.session.as_deref());
        // One whose server isn't reached keeps what it had.
        let Ok(entries) = listed.await else {
            return;
        };
        if entries.is_empty() && folder == root.folder && self.gives_up_copy(&root) {
            return;
        }
        let mut state = self.state();
        if state.root.as_ref() != Some(&root) {
            return;
        }
        let known = state.folders.get(folder);
        if known.is_some_and(|known| known.asked > asked) {
            return;
        }
        let entries = Arc::new(sorted(entries));
        state
            .folders
            .insert(folder.to_owned(), Listed { entries, asked });
        drop(state);
        self.tell();
    }

    /// Shows the project instead of a copy of it that has nothing in it, which
    /// was removed.
    fn gives_up_copy(&self, root: &Place) -> bool {
        let session = self.session_now();
        let project = session.map(|session| trimmed(&session.project_path));
        let has_other =
            project.is_some_and(|project| !project.is_empty() && project != root.folder);
        if root.session.is_some() || !has_other {
            return false;
        }
        self.state().gone = Some(root.folder.clone());
        self.settle();
        true
    }

    async fn read_marks(&self) {
        let Some(root) = self.state().root.clone() else {
            return;
        };
        let state = self.client.git_state(&root.folder, root.session.as_deref());
        let marks = match state.await {
            Ok(state) => Marks::of(&state),
            // One whose server isn't reached keeps what it had.
            Err(_) if root.session.is_some() => return,
            Err(_) => Marks::default(),
        };
        let mut state = self.state();
        if state.root.as_ref() == Some(&root) {
            state.marks = marks;
            drop(state);
            self.tell();
        }
    }

    /// Reads all folders that show, and what git says of them.
    async fn refresh(self: &Arc<Self>) {
        let folders: Vec<_> = {
            let state = self.state();
            let root = state.root.as_ref().map(|root| root.folder.clone());
            root.into_iter().chain(state.open.iter().cloned()).collect()
        };
        let mut work = tokio::task::JoinSet::new();
        for folder in folders {
            let kept = self.clone();
            work.spawn_on(async move { kept.list(&folder).await }, &self.runtime);
        }
        let kept = self.clone();
        work.spawn_on(async move { kept.read_marks().await }, &self.runtime);
        while work.join_next().await.is_some() {}
    }

    /// Saves all that the user wrote, but where they are to say what stays.
    async fn save_all(&self) {
        let _one = self.saving.lock().await;
        let drafts: Vec<_> = self.state().drafts.keys().cloned().collect();
        for of in drafts {
            self.save_one(&of, false).await;
        }
        self.tell();
    }

    /// Saves one draft. The caller holds `saving`.
    async fn save_one(&self, of: &DraftOf, is_asked: bool) {
        let Some(draft) = self.state().drafts.get(of).cloned() else {
            return;
        };
        let (session, path) = (of.0.as_deref(), &of.1);
        if draft.is_conflict && !is_asked {
            return;
        }
        if !draft.is_conflict {
            // An agent can have written in it. One that can't be read is gone, or
            // the saving says what is wrong.
            let now = self.client.read_file(path, session).await;
            let is_other = now.is_ok_and(|now| *now != *draft.began && *now != *draft.text);
            if is_other {
                let mut state = self.state();
                if let Some(draft) = state.drafts.get_mut(of) {
                    draft.is_conflict = true;
                    draft.trouble = Some(CONFLICT.to_owned());
                }
                state.mark();
                return;
            }
        }
        let saved = self.client.save_file(path, &draft.text, session).await;
        let mut state = self.state();
        state.written += 1;
        match (saved, state.drafts.get_mut(of)) {
            (Ok(()), Some(now)) if now.text == draft.text => {
                state.drafts.remove(of);
            }
            // What was written meanwhile isn't saved yet.
            (Ok(()), Some(now)) => {
                now.began = draft.text;
                (now.is_conflict, now.trouble) = (false, None);
            }
            (Err(error), Some(now)) => now.trouble = Some(said(&error)),
            (_, None) => {}
        }
        state.mark();
    }

    /// Reads the file that shows, unless the user is writing in it.
    async fn read_file(&self) {
        let saves_again = {
            let state = self.state();
            let mut drafts = state.drafts.values();
            let failed = drafts.any(|draft| draft.trouble.is_some() && !draft.is_conflict);
            failed && state.saves_itself
        };
        if saves_again {
            // Their server can be back by now.
            self.save_all().await;
        }
        let is_unsaved = self
            .state()
            .file
            .as_ref()
            .is_some_and(|file| file.is_unsaved);
        if is_unsaved {
            return;
        }
        let (path, session, asked, written) = {
            let mut state = self.state();
            let session = state.root.as_ref().and_then(|root| root.session.clone());
            let Some(path) = state.file.as_ref().map(|file| file.path.clone()) else {
                return;
            };
            state.file_asked += 1;
            (path, session, state.file_asked, state.written)
        };
        let read = self.client.read_file(&path, session.as_deref()).await;
        let mut state = self.state();
        if state.written != written {
            return;
        }
        let Some(file) = state.file.as_mut().filter(|file| file.path == path) else {
            return;
        };
        match read {
            Ok(text) => {
                file.trouble = None;
                if file.text.as_deref() != Some(&*text) {
                    file.text = Some(text.into());
                    file.version = asked;
                }
            }
            // One that showed already stays, as a server can be away for a while.
            Err(_) if file.text.is_some() => return,
            Err(error) => file.trouble = Some(said(&error)),
        }
        drop(state);
        self.tell();
    }

    async fn search(&self, query: &str, nth: usize) {
        let Some(root) = self.state().root.clone() else {
            return;
        };
        let (folder, session) = (&*root.folder, root.session.as_deref());
        let wait = match Query::of(query) {
            Query::Name(_) => NAMES_WAIT,
            Query::Text(text) if !text.is_empty() => TEXT_WAIT,
            Query::Text(_) | Query::None => return,
        };
        tokio::time::sleep(wait).await;
        if self.state().searched != nth {
            return;
        }
        let found = match Query::of(query) {
            Query::Name(name) => {
                let found = self.client.find_files(folder, name, MOST_NAMES, session);
                let rows = found_names(&found.await.unwrap_or_default(), &self.state().marks);
                if rows.is_empty() {
                    Found::Nothing(format!("No file name has “{name}” in it."))
                } else {
                    Found::Rows {
                        says: None,
                        rows: Arc::new(rows),
                    }
                }
            }
            Query::Text(text) => {
                let found = self.client.find_text(folder, text, MOST_LINES, session);
                let (says, rows) = found_lines(folder, &found.await.unwrap_or_default());
                if rows.is_empty() {
                    Found::Nothing(format!("Nothing in these files says “{text}”."))
                } else {
                    Found::Rows {
                        says: Some(says),
                        rows: Arc::new(rows),
                    }
                }
            }
            Query::None => return,
        };
        let mut state = self.state();
        if state.searched == nth {
            state.found = found;
            drop(state);
            self.tell();
        }
    }

    /// What was at `from` is at `to` now, or gone.
    fn moved(&self, from: &str, to: Option<&str>) {
        let other = |path: &str| {
            let rest = path.strip_prefix(from)?;
            let is_in = rest.is_empty() || rest.starts_with(['/', '\\']);
            is_in.then(|| to.map(|to| format!("{to}{rest}")))
        };
        let mut state = self.state();
        let drafts = std::mem::take(&mut state.drafts).into_iter();
        let drafts = drafts.filter_map(|((session, path), draft)| {
            let path = other(&path).unwrap_or(Some(path))?;
            Some(((session, path), draft))
        });
        state.drafts = drafts.collect();
        let open = std::mem::take(&mut state.open).into_iter();
        let open = open.filter_map(|path| other(&path).unwrap_or(Some(path)));
        state.open = open.collect();
        let root = state
            .root
            .as_ref()
            .map_or("", |root| &root.folder)
            .to_owned();
        let Some(file) = &mut state.file else {
            return;
        };
        match other(&file.path) {
            None => {}
            Some(None) => state.file = None,
            Some(Some(path)) => {
                file.relative = relative(&root, &path);
                file.path = path;
            }
        }
    }

    /// Whether nobody looks any more, and then this is no longer followed.
    fn lets_go(&self) -> bool {
        let mut state = self.state();
        let is_over = self.now.receiver_count() == 0;
        if is_over {
            state.is_followed = false;
        }
        is_over
    }
}

/// Keeps the files as they are on the disk, for as long as somebody looks.
async fn follow(kept: Arc<Kept>) {
    let mut sessions = kept.sessions.sessions().subscribe();
    let (mut folders, mut file) = (None, None);
    loop {
        // One that is slow isn't asked for once more meanwhile.
        let reads_folders = folders.get_or_insert_with(|| {
            let kept = kept.clone();
            Box::pin(async move {
                kept.refresh().await;
                tokio::time::sleep(kept.pause(FOLDERS)).await;
            })
        });
        let reads_file = file.get_or_insert_with(|| {
            let kept = kept.clone();
            Box::pin(async move {
                kept.read_file().await;
                tokio::time::sleep(kept.pause(FILE)).await;
            })
        });
        tokio::select! {
            () = reads_folders => folders = None,
            () = reads_file => file = None,
            () = kept.kicked.notified() => folders = None,
            changed = sessions.next() => {
                if changed.is_none() {
                    kept.state().is_followed = false;
                    return;
                }
                kept.settle();
            }
            () = kept.now.closed() => {
                if kept.lets_go() {
                    return;
                }
            }
        }
    }
}

impl Kept {
    fn pause(&self, here: Duration) -> Duration {
        let state = self.state();
        let is_on_server = state
            .root
            .as_ref()
            .is_some_and(|root| root.session.is_some());
        if is_on_server {
            ON_SERVER
        } else {
            here
        }
    }
}

fn trimmed(folder: &str) -> String {
    folder.trim_end_matches(['/', '\\']).to_owned()
}

/// What a call to the files says went wrong.
pub(crate) fn said(error: &ClientError) -> String {
    match error {
        ClientError::Refused { message, .. } if message.trim().is_empty() => "Failed".to_owned(),
        ClientError::Refused { message, .. } => {
            // A server that can't be reached answers so.
            let said: Option<serde_json::Value> = serde_json::from_str(message).ok();
            let said = said.and_then(|said| said["error"].as_str().map(str::to_owned));
            said.unwrap_or_else(|| message.clone())
        }
        error => error.to_string(),
    }
}
