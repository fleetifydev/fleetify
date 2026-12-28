//! What a session's folder has changed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_host::session_changes::{Changes, SessionChanges, Viewed};
use fleetify_host::ui_state::UiStateStore;
use fleetify_viewmodel::draft;
use fleetify_viewmodel::workspace::changes::{
    columns, counted, found, left_out, look_of, marks, search, unmodified, ChangedFile, FileLook,
    From, Kind, Reading, Row, Scope, Status,
};
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};

use crate::code::{code_lines, CodeRun};
use crate::Core;

/// The changes of a session's folder. They are followed for as long as somebody
/// has this.
#[derive(uniffi::Object)]
pub struct ChangesBook {
    changes: SessionChanges,
    viewed: Viewed,
    store: UiStateStore,
    runtime: Handle,
    now: watch::Receiver<Arc<Changes>>,
    /// Held by whoever waits for the next change.
    next: tokio::sync::Mutex<watch::Receiver<Arc<Changes>>>,
    reading: Mutex<Reading>,
    /// The changes of the branch were asked for, this time.
    wants_branch: AtomicBool,
    closed: Notify,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangesLook {
    /// The session works in a folder. Without one there is nothing else.
    pub has_folder: bool,
    pub project: String,
    pub branch: Option<String>,
    /// What it came from, or `main`.
    pub base: String,
    /// What the user picked to be compared.
    pub scope: Scope,
    /// What of the two is, where the user left it open.
    pub shows: Option<Scope>,
    pub files: Vec<ChangeFile>,
    pub is_loading: bool,
    /// Another number means other changes.
    pub version: usize,
    /// Why they couldn't be.
    pub trouble: Option<String>,
    /// How many new files aren't in them, in words.
    pub left_out: Option<String>,
    /// The folder is on a server.
    pub is_remote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangeFile {
    pub path: String,
    pub folder: String,
    pub name: String,
    pub look: FileLook,
    pub status: Status,
    /// How many lines are new, and how many are gone, where there are any.
    pub added: Option<String>,
    pub removed: Option<String>,
}

/// A part of what shows of a file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ChangeRow {
    /// Why there are no lines.
    Note {
        says: String,
    },
    /// Lines before the change `hunk` that stayed as they were.
    Gap {
        hunk: usize,
        says: String,
        context: String,
    },
    Line {
        line: ChangeLine,
    },
    /// More of the file can show.
    More,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangeLine {
    pub kind: Kind,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub text: String,
    /// The text that its colours are in, and its line there.
    pub side: ChangeSide,
    pub nth: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChangeSide {
    After,
    Before,
    Whole,
}

/// The colours of a file's lines, by the texts that they are in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangePaint {
    pub after: Vec<Vec<CodeRun>>,
    pub before: Vec<Vec<CodeRun>>,
    pub whole: Vec<Vec<CodeRun>>,
}

/// What was found in the changes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangesFound {
    /// The places of the files that have it.
    pub files: Vec<usize>,
    /// How much was found, in words.
    pub says: String,
}

/// A part of a text that was searched.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchedPart {
    pub text: String,
    pub is_found: bool,
}

#[uniffi::export]
impl Core {
    /// Nothing beside a session that isn't started yet.
    pub fn changes_book(&self, session_id: &str) -> Option<Arc<ChangesBook>> {
        if session_id == draft::ID {
            return None;
        }
        let runtime = self.link.handle().clone();
        let store = self.remembered.clone();
        let scope = store.get().changes_scope;
        let client = self.link.client().clone();
        let sessions = self.view_models.sessions.clone();
        let changes = SessionChanges::new(client, runtime.clone(), sessions, session_id, scope);
        let now = changes.watch();
        Some(Arc::new(ChangesBook {
            changes,
            viewed: self.view_models.viewed.clone(),
            store,
            runtime,
            next: tokio::sync::Mutex::new(now.clone()),
            now,
            reading: Mutex::default(),
            wants_branch: AtomicBool::new(false),
            closed: Notify::new(),
        }))
    }
}

impl ChangesBook {
    fn reading(&self) -> MutexGuard<'_, Reading> {
        self.reading.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is compared.
    fn scope(&self) -> Scope {
        let kept = self.store.get().changes_scope;
        if kept == Scope::Auto && self.wants_branch.load(Ordering::Relaxed) {
            return Scope::Branch;
        }
        kept
    }

    fn file_at(&self, path: &str) -> Option<ChangedFile> {
        let now = self.now.borrow();
        now.files.iter().find(|file| *file.path == *path).cloned()
    }

    /// Reads the file, if it wasn't yet, and has more of it show.
    async fn show(&self, path: String, more: impl FnOnce(&mut Reading, &str)) -> bool {
        let is_read = self.reading().whole(&path).is_some();
        if !is_read {
            let version = self.now.borrow().version;
            let (changes, file) = (self.changes.clone(), path.clone());
            let read = self
                .runtime
                .spawn(async move { changes.whole(&file).await });
            let Ok(Some(text)) = read.await else {
                return false;
            };
            // The changes may be others by now.
            if self.now.borrow().version != version {
                return false;
            }
            self.reading().read(&path, &text);
        }
        more(&mut self.reading(), &path);
        true
    }
}

#[uniffi::export]
impl ChangesBook {
    pub fn look(&self) -> ChangesLook {
        let now = self.now.borrow();
        let count =
            |sign: &str, count: usize| (count > 0).then(|| format!("{sign}{}", counted(count)));
        let files = now.files.iter().map(|file| {
            let (folder, name) = file.parts();
            ChangeFile {
                path: file.path.to_string(),
                folder: folder.to_owned(),
                name: name.to_owned(),
                look: look_of(&file.path),
                status: file.status,
                added: count("+", file.added),
                removed: count("−", file.removed),
            }
        });
        ChangesLook {
            has_folder: now.place.is_some(),
            project: now.project.clone(),
            branch: now.branch.clone(),
            base: now.base.clone().unwrap_or_else(|| "main".to_owned()),
            scope: self.scope(),
            shows: now.shows,
            files: files.collect(),
            is_loading: now.is_loading,
            version: now.version,
            trouble: now.trouble.clone(),
            left_out: left_out(now.left_out),
            is_remote: now
                .place
                .as_ref()
                .is_some_and(|place| place.session.is_some()),
        }
    }

    /// The diff itself.
    pub fn diff(&self) -> String {
        self.now.borrow().diff.to_string()
    }

    /// Reads them again.
    pub fn read(&self) {
        self.changes.read(self.scope());
    }

    /// Reads what the branch changed, unless the user picked something else for
    /// good.
    pub fn read_branch(&self) {
        self.wants_branch.store(true, Ordering::Relaxed);
        self.read();
    }

    pub fn compare(&self, scope: Scope) {
        self.wants_branch.store(false, Ordering::Relaxed);
        self.store.update(|kept| kept.changes_scope = scope);
        self.read();
    }

    /// The changes are others than those that lines were shown between.
    pub fn renew(&self) {
        self.reading().renew();
    }

    pub fn search(&self, query: &str) -> ChangesFound {
        let (files, lines) = search(&self.now.borrow().files, query);
        ChangesFound {
            says: found(lines, files.len()),
            files,
        }
    }

    /// What shows of the file at `path` once it isn't folded.
    pub fn rows(&self, path: &str) -> Vec<ChangeRow> {
        let Some(file) = self.file_at(path) else {
            return Vec::new();
        };
        let rows = self.reading().rows(&file);
        rows.into_iter().map(shown).collect()
    }

    /// Shows the lines before the change `hunk` of a file. False if they
    /// couldn't be read.
    pub async fn open_gap(&self, path: String, hunk: usize) -> bool {
        self.show(path, |reading, path| reading.open(path, hunk))
            .await
    }

    /// Shows more lines after the last change of a file.
    pub async fn show_more(&self, path: String) -> bool {
        self.show(path, Reading::show_more).await
    }

    /// Whether all of a file was read, which gives its lines more colours.
    pub fn is_whole(&self, path: &str) -> bool {
        self.reading().whole(path).is_some()
    }

    pub async fn paint(&self, path: String, is_dark: bool) -> Option<ChangePaint> {
        let file = self.file_at(&path)?;
        let whole = self.reading().whole(&path).cloned();
        let paint = self.runtime.spawn_blocking(move || {
            let paint = file.paint(whole.as_deref(), is_dark);
            let (after, before) = file.sides();
            let whole = whole.iter().flat_map(|lines| lines.iter());
            ChangePaint {
                after: code_lines(after.into_iter(), &paint.after),
                before: code_lines(before.into_iter(), &paint.before),
                whole: code_lines(whole.map(|line| &**line), &paint.whole),
            }
        });
        paint.await.ok()
    }

    /// Where the file at `path` is, all of the way.
    pub fn whole_path(&self, path: &str) -> String {
        path_in(&self.now.borrow(), path)
    }

    /// Those of the files that the user has looked at.
    pub fn viewed(&self) -> Vec<String> {
        let now = self.now.borrow();
        let viewed = now.files.iter();
        let viewed = viewed.filter(|file| self.viewed.has(&path_in(&now, &file.path)));
        viewed.map(|file| file.path.to_string()).collect()
    }

    pub fn mark(&self, path: &str, is_viewed: bool) {
        self.viewed.mark(self.whole_path(path), is_viewed);
    }

    pub fn clear_viewed(&self) {
        self.viewed.clear();
    }

    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut next = self.next.lock().await;
        tokio::select! {
            () = self.closed.notified() => false,
            changed = next.changed() => changed.is_ok(),
        }
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}

fn path_in(now: &Changes, path: &str) -> String {
    let place = now.place.as_ref();
    place.map_or_else(|| path.to_owned(), |place| place.file(path))
}

fn shown(row: Row) -> ChangeRow {
    match row {
        Row::Note(says) => ChangeRow::Note {
            says: says.to_owned(),
        },
        Row::Gap {
            hunk,
            count,
            context,
        } => ChangeRow::Gap {
            hunk,
            says: unmodified(count),
            context: context.to_string(),
        },
        Row::More => ChangeRow::More,
        Row::Line(line) => {
            let (side, nth) = match line.from {
                From::After(nth) => (ChangeSide::After, nth),
                From::Before(nth) => (ChangeSide::Before, nth),
                From::Whole(nth) => (ChangeSide::Whole, nth),
            };
            ChangeRow::Line {
                line: ChangeLine {
                    kind: line.kind,
                    old: line.old,
                    new: line.new,
                    text: line.text.to_string(),
                    side,
                    nth,
                },
            }
        }
    }
}

/// How many letters wide a line of code is, at least.
#[uniffi::export]
pub fn code_columns(line: &str) -> usize {
    columns(line)
}

/// `text` by where `query` is in it.
#[uniffi::export]
pub fn searched_parts(text: &str, query: &str) -> Vec<SearchedPart> {
    let part = |text: &str, is_found: bool| SearchedPart {
        text: text.to_owned(),
        is_found,
    };
    let mut parts = Vec::new();
    let mut at = 0;
    for (start, end) in marks(text, query) {
        if start > at {
            parts.push(part(&text[at..start], false));
        }
        parts.push(part(&text[start..end], true));
        at = end;
    }
    if at < text.len() {
        parts.push(part(&text[at..], false));
    }
    parts
}
