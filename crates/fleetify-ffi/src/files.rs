//! The files of a session's folder.

use std::future::Future;
use std::sync::Arc;

use fleetify_content::code;
use fleetify_host::session_files::{Files, Found, SessionFiles};
use fleetify_viewmodel::draft;
use fleetify_viewmodel::workspace::files::{
    cant_show, crumbs, glyph_of, is_markdown, name_problem, stem, Crumb, FilesSettings, FoundRow,
    Query, TreeGlyph, TreeRow, NARROWEST, WIDEST,
};
use tokio::runtime::Handle;
use tokio::sync::{watch, Mutex, Notify};

use crate::code::{code_lines, CodeRun};
use crate::Core;

/// The files of a session. They are followed only while somebody waits for what
/// changes.
#[derive(uniffi::Object)]
pub struct FileBook {
    files: SessionFiles,
    runtime: Handle,
    /// Held by whoever waits for the next change.
    watched: Mutex<Option<watch::Receiver<Arc<Files>>>>,
    closed: Notify,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FilesLook {
    /// The session's folder. Without one there is nothing else.
    pub root: Option<String>,
    /// It is on a server.
    pub is_remote: bool,
    /// Nothing until the folder was read.
    pub rows: Option<Vec<TreeRow>>,
    pub is_any_open: bool,
    pub query: String,
    pub found: FilesFound,
    pub file: Option<FileLooks>,
}

/// What was searched for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FilesFound {
    /// Nothing is: the tree shows.
    Tree,
    Searching,
    /// Why there is nothing.
    Nothing {
        why: String,
    },
    Rows {
        /// How much it is, for lines.
        says: Option<String>,
        /// What of a name or a line is marked.
        marked: String,
        rows: Vec<FoundRow>,
    },
}

/// The file that shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileLooks {
    pub path: String,
    pub name: String,
    /// From the session's folder.
    pub relative: String,
    pub crumbs: Vec<Crumb>,
    /// Another number means another text.
    pub version: usize,
    pub has_text: bool,
    /// Why it doesn't show.
    pub trouble: Option<String>,
    pub is_markdown: bool,
    /// The user wrote what isn't saved.
    pub is_unsaved: bool,
    /// Why that couldn't be saved.
    pub save_trouble: Option<String>,
    /// The file on the disk is another than the one that the user began from.
    pub is_conflict: bool,
    /// The line to go to.
    pub line: Option<u32>,
    /// How often one was asked for.
    pub asked: usize,
}

#[uniffi::export]
impl Core {
    /// Nothing beside a session that isn't started yet.
    pub fn file_book(&self, session_id: &str) -> Option<Arc<FileBook>> {
        (session_id != draft::ID).then(|| {
            Arc::new(FileBook {
                files: self.view_models.files.of(session_id),
                runtime: self.link.handle().clone(),
                watched: Mutex::default(),
                closed: Notify::new(),
            })
        })
    }

    /// Shows a file that belongs to a session, at a line if one is given.
    pub fn open_file(&self, session_id: &str, path: &str, line: Option<u32>) {
        self.view_models.files.of(session_id).open(path, line);
    }

    pub fn files_settings(&self) -> FilesSettings {
        self.remembered.get().files
    }

    pub fn set_files_settings(&self, settings: FilesSettings) {
        self.remembered.update(|state| state.files = settings);
    }
}

impl FileBook {
    /// On the core's threads, which the calls to the backend need.
    async fn act<F: Future<Output = Result<(), String>> + Send + 'static>(
        &self,
        act: impl FnOnce(SessionFiles) -> F,
    ) -> Option<String> {
        let done = self.runtime.spawn(act(self.files.clone())).await;
        done.unwrap_or_else(|error| Err(error.to_string())).err()
    }
}

#[uniffi::export]
impl FileBook {
    pub fn look(&self) -> FilesLook {
        let now = self.files.now();
        let root = now.root.as_ref();
        let folder = root.map_or("", |root| &root.folder);
        let file = now.file.as_ref().map(|file| FileLooks {
            name: file
                .path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_owned(),
            crumbs: crumbs(folder, &file.path),
            path: file.path.clone(),
            relative: file.relative.clone(),
            version: file.version,
            has_text: file.text.is_some(),
            trouble: file.trouble.as_deref().map(cant_show),
            is_markdown: is_markdown(&file.path),
            is_unsaved: file.is_unsaved,
            save_trouble: file.save_trouble.clone(),
            is_conflict: file.is_conflict,
            line: file.line.map(|(line, _)| line),
            asked: file.line.map_or(0, |(_, nth)| nth),
        });
        let marked = match Query::of(&now.query) {
            Query::Name(text) | Query::Text(text) => text.to_owned(),
            Query::None => String::new(),
        };
        FilesLook {
            root: root.map(|root| root.folder.clone()),
            is_remote: root.is_some_and(|root| root.session.is_some()),
            rows: now.rows.as_ref().map(|rows| (**rows).clone()),
            is_any_open: now.is_any_open,
            query: now.query.clone(),
            found: match &now.found {
                Found::None => FilesFound::Tree,
                Found::Searching => FilesFound::Searching,
                Found::Nothing(why) => FilesFound::Nothing { why: why.clone() },
                Found::Rows { says, rows } => FilesFound::Rows {
                    says: says.clone(),
                    marked,
                    rows: (**rows).clone(),
                },
            },
            file,
        }
    }

    /// The text of the file that shows.
    pub fn text(&self) -> String {
        let now = self.files.now();
        let text = now.file.as_ref().and_then(|file| file.text.clone());
        text.map(|text| text.to_string()).unwrap_or_default()
    }

    pub fn open(&self, path: &str, line: Option<u32>) {
        self.files.open(path, line);
    }

    /// The user wrote in the file at `path`, which has this text now. It is saved
    /// a little later if it `saves_itself`.
    pub fn edit(&self, path: &str, text: &str, saves_itself: bool) {
        self.files.edit(path, text, saves_itself);
    }

    /// Saves the file that shows.
    pub fn save(&self) {
        self.files.save();
    }

    /// Drops what the user wrote in it, and reads it again.
    pub fn discard(&self) {
        self.files.discard();
    }

    /// What waits is saved once that goes by itself.
    pub fn set_saves_itself(&self, saves_itself: bool) {
        self.files.set_saves_itself(saves_itself);
    }

    pub fn close_file(&self) {
        self.files.close_file();
    }

    /// Opens a folder of the tree, or closes it.
    pub fn turn(&self, folder: &str) {
        self.files.turn(folder);
    }

    pub fn unfold(&self, folder: &str) {
        self.files.fold(folder, false);
    }

    pub fn fold_all(&self) {
        self.files.fold_all();
    }

    pub fn search(&self, query: &str) {
        self.files.search(query);
    }

    /// Makes a file or a folder, or says why it can't.
    pub async fn create(&self, folder: String, name: String, is_folder: bool) -> Option<String> {
        self.act(|files| async move { files.create(&folder, &name, is_folder).await })
            .await
    }

    pub async fn rename(&self, path: String, name: String) -> Option<String> {
        self.act(|files| async move { files.rename(&path, &name).await })
            .await
    }

    pub async fn delete(&self, path: String) -> Option<String> {
        self.act(|files| async move { files.delete(&path).await })
            .await
    }

    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut watched = self.watched.lock().await;
        let Some(changes) = watched.as_mut() else {
            *watched = Some(self.files.watch());
            return true;
        };
        let goes_on = tokio::select! {
            () = self.closed.notified() => false,
            changed = changes.changed() => changed.is_ok(),
        };
        if !goes_on {
            *watched = None;
        }
        goes_on
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}

/// How wide the tree is beside a file.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct TreeWidth {
    pub width: f32,
    /// It lies over the file.
    pub lies_over: bool,
}

#[uniffi::export]
pub fn tree_width(settings: FilesSettings, whole: f32, has_file: bool) -> TreeWidth {
    let (width, lies_over) = settings.tree(whole, has_file);
    TreeWidth { width, lies_over }
}

/// How narrow and how wide the tree can be made.
#[uniffi::export]
pub fn tree_width_limits() -> Vec<u16> {
    vec![NARROWEST, WIDEST]
}

#[uniffi::export]
pub fn tree_glyph(name: &str) -> TreeGlyph {
    glyph_of(name)
}

/// Why something can't have this name, if it can't.
#[uniffi::export]
pub fn file_name_problem(name: &str) -> Option<String> {
    name_problem(name.trim()).map(str::to_owned)
}

/// The name without its ending, which is what is selected as it is changed.
#[uniffi::export]
pub fn file_stem(name: &str) -> String {
    name[..stem(name)].to_owned()
}

/// The lines of a file in the editor's colours. It takes a while: not for the
/// main thread.
#[uniffi::export]
pub fn color_file(text: &str, path: &str, is_dark: bool) -> Vec<Vec<CodeRun>> {
    let language = code::language_of(path);
    let found = code::editor_colors(text, language, is_dark).unwrap_or_default();
    code_lines(text.split('\n'), &found)
}
