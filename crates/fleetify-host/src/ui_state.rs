//! How the user left the window: the theme, the view of Fleet, how the session
//! list is set up. The React UI keeps the same in the web view's storage.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::OldServer;
use fleetify_core::private_fs::{self, Links};
use fleetify_viewmodel::account::Account;
use fleetify_viewmodel::chat::turns::{Reads, Style, View};
use fleetify_viewmodel::fleet::map::CameraMode;
use fleetify_viewmodel::fleet::turn::FleetMode;
use fleetify_viewmodel::github::Choice;
use fleetify_viewmodel::routines::Book;
use fleetify_viewmodel::sessions::list::{GroupBy, ListOptions, SortBy};
use fleetify_viewmodel::settings::voice::VoicePrefs;
use fleetify_viewmodel::usage::{AccountUse, Runs, Usage};
use fleetify_viewmodel::workspace::browser::BrowserSettings;
use fleetify_viewmodel::workspace::changes::Scope;
use fleetify_viewmodel::workspace::files::FilesSettings;
use fleetify_viewmodel::workspace::shells::{SIZES, USUAL_SIZE};
use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;

use crate::old_settings;

pub(crate) const FILE: &str = "ui-state.json";

/// Which theme the user picked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    /// As the system looks.
    System,
    Light,
    #[default]
    Dark,
}

/// The two ways to look at Fleet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FleetView {
    #[default]
    Map,
    Chat,
}

/// The two halves of the Providers settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProvidersTab {
    /// The agents that run as programs.
    Agents,
    /// The providers that are reached with a key, and local models.
    #[default]
    Models,
}

/// What is remembered from one launch to the next. A value the file leaves out
/// is the default, so a new one needs no migration.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UiState {
    /// Who was signed in last. It is gone after a sign-out.
    pub account: Account,
    pub theme: ThemeMode,
    pub fleet_view: FleetView,
    pub sort_by: Sorted,
    pub group_by: Grouped,
    pub folded_groups: BTreeSet<String>,
    pub folded_nests: BTreeSet<String>,
    /// A short ding when an agent finishes.
    pub completion_sound: bool,
    /// When the user's account first showed here, in Unix milliseconds.
    pub member_since: Option<i64>,
    pub providers_tab: ProvidersTab,
    pub voice: VoicePrefs,
    /// How much of each agent's plan was used, as its agent last told.
    pub plans: Vec<AccountUse>,
    /// How each session's agent ran.
    #[serde(with = "shared")]
    pub runs: Runs,
    pub camera: Camera,
    /// How much Fleet does with a message on its own.
    pub fleet_mode: FleetMode,
    /// Whether the user has read that Fleet is free for now.
    pub knows_plan: bool,
    /// Which GitHub sign-in Fleetify and its agents use.
    pub github: Choice,
    /// The tasks that agents do again and again, and their runs.
    #[serde(with = "shared")]
    pub routines: Arc<Book>,
    /// How the chats read, and what shows of the agents' work there.
    pub chat_style: Style,
    pub transcript_view: View,
    /// How large a terminal's letters are, where that isn't as usual.
    pub terminal_size: Option<u8>,
    /// What the changes of a session compare.
    pub changes_scope: Scope,
    /// How the files of a session show.
    pub files: FilesSettings,
    /// The browser's bookmarks, and how its pages show.
    pub browser: BrowserSettings,
    /// The user wants nothing open beside the agents on Fleet's map.
    pub is_shut_inside: bool,
    /// The details of a session show beside its chat.
    pub shows_details: bool,
    /// The sessions on the account's other devices are folded away.
    pub folds_other_devices: bool,
    /// The sessions whose chat began, the latest first. One that was cleared
    /// since isn't new again.
    pub begun: Vec<String>,
    /// The servers that Fleetify 0.4.0 kept, until the backend has them
    /// (`RemoteServers::take_old`).
    pub old_servers: Vec<OldServer>,
}

/// How many of them are kept.
pub(crate) const MOST_BEGUN: usize = 500;

/// Something shared, as what it is of.
mod shared {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T: Serialize, S: Serializer>(of: &Arc<T>, to: S) -> Result<S::Ok, S::Error> {
        T::serialize(of, to)
    }

    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        from: D,
    ) -> Result<Arc<T>, D::Error> {
        T::deserialize(from).map(Arc::new)
    }
}

/// [`CameraMode`], as the file has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Camera {
    #[default]
    Follow,
    Fleet,
    Still,
}

impl From<CameraMode> for Camera {
    fn from(mode: CameraMode) -> Self {
        match mode {
            CameraMode::Follow => Self::Follow,
            CameraMode::Fleet => Self::Fleet,
            CameraMode::Still => Self::Still,
        }
    }
}

impl From<Camera> for CameraMode {
    fn from(kept: Camera) -> Self {
        match kept {
            Camera::Follow => Self::Follow,
            Camera::Fleet => Self::Fleet,
            Camera::Still => Self::Still,
        }
    }
}

/// [`SortBy`], as the file has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sorted {
    #[default]
    Recent,
    Status,
    Name,
}

/// [`GroupBy`], as the file has it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Grouped {
    #[default]
    Project,
    Status,
    None,
}

impl UiState {
    /// How the user wants to read the chats.
    pub fn reads(&self) -> Reads {
        Reads {
            style: self.chat_style,
            view: self.transcript_view,
        }
    }

    /// How large a terminal's letters are.
    pub fn terminal_size(&self) -> u8 {
        let size = self.terminal_size.filter(|size| SIZES.contains(size));
        size.unwrap_or(USUAL_SIZE)
    }

    pub fn set_reads(&mut self, reads: Reads) {
        (self.chat_style, self.transcript_view) = (reads.style, reads.view);
    }

    /// The session list as the user left it.
    pub fn list_options(&self) -> ListOptions {
        ListOptions {
            sort_by: match self.sort_by {
                Sorted::Recent => SortBy::Recent,
                Sorted::Status => SortBy::Status,
                Sorted::Name => SortBy::Name,
            },
            group_by: match self.group_by {
                Grouped::Project => GroupBy::Project,
                Grouped::Status => GroupBy::Status,
                Grouped::None => GroupBy::None,
            },
            folded_groups: self.folded_groups.iter().cloned().collect(),
            folded_nests: self.folded_nests.iter().cloned().collect(),
            ..ListOptions::default()
        }
    }

    /// Takes over how the session list is set up now.
    pub fn set_list_options(&mut self, options: &ListOptions) {
        self.sort_by = match options.sort_by {
            SortBy::Recent => Sorted::Recent,
            SortBy::Status => Sorted::Status,
            SortBy::Name => Sorted::Name,
        };
        self.group_by = match options.group_by {
            GroupBy::Project => Grouped::Project,
            GroupBy::Status => Grouped::Status,
            GroupBy::None => Grouped::None,
        };
        self.folded_groups = options.folded_groups.iter().cloned().collect();
        self.folded_nests = options.folded_nests.iter().cloned().collect();
    }
}

/// The remembered state and the file it is in. Cheap to clone.
#[derive(Clone)]
pub struct UiStateStore {
    kept: Arc<Kept>,
    runtime: Handle,
}

struct Kept {
    state: Mutex<UiState>,
    /// Held while the file is written, so the last write has the last state.
    file: Mutex<PathBuf>,
    /// Whether a write is still to start. It takes what changes until then, so
    /// a user who types makes no queue of them.
    is_due: AtomicBool,
}

impl UiStateStore {
    /// Reads the state kept in `dir`, with what the Tauri app left for it. A file
    /// that is missing or can't be read gives the defaults. Writes run on
    /// `runtime`.
    pub fn open(dir: &Path, runtime: Handle) -> Self {
        let taken_over = old_settings::take_over(dir);
        let file = dir.join(FILE);
        let state = taken_over.unwrap_or_else(|| Self::read(&file));
        Self {
            kept: Arc::new(Kept {
                state: Mutex::new(state),
                file: Mutex::new(file),
                is_due: AtomicBool::new(false),
            }),
            runtime,
        }
    }

    fn read(file: &Path) -> UiState {
        match std::fs::read(file) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                tracing::warn!(%error, "couldn't understand {FILE}; using defaults");
                UiState::default()
            }),
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(%error, "couldn't read {FILE}; using defaults");
                }
                UiState::default()
            }
        }
    }

    pub fn get(&self) -> UiState {
        lock(&self.kept.state).clone()
    }

    /// Whether something was said in the chat of `session` before.
    pub fn has_begun(&self, session: &str) -> bool {
        lock(&self.kept.state).begun.iter().any(|id| id == session)
    }

    /// Notes that. False if it was noted already.
    pub fn note_begun(&self, session: &str) -> bool {
        // Without a copy of all the rest, as nearly always.
        if self.has_begun(session) {
            return false;
        }
        let mut is_new = false;
        self.update(|state| {
            is_new = !state.begun.iter().any(|id| id == session);
            if is_new {
                state.begun.insert(0, session.to_owned());
                state.begun.truncate(MOST_BEGUN);
            }
        });
        is_new
    }

    /// Keeps what is used of the agents' plans, and how they ran, for the next
    /// launch.
    pub fn remember_usage(&self, usage: &Usage) {
        let (plans, runs) = (usage.accounts(), usage.runs());
        // Before the first answer, what was kept isn't in it yet.
        if plans.is_empty() && runs.is_empty() {
            return;
        }
        self.update(|state| {
            if !plans.is_empty() && state.plans != plans {
                state.plans = plans.to_vec();
            }
            if !runs.is_empty() && !Arc::ptr_eq(&state.runs, runs) {
                state.runs = runs.clone();
            }
        });
    }

    /// Changes the state, and writes it if that made a difference.
    pub fn update(&self, change: impl FnOnce(&mut UiState)) {
        {
            let mut state = lock(&self.kept.state);
            let before = state.clone();
            change(&mut state);
            if *state == before {
                return;
            }
        }
        if self.kept.is_due.swap(true, Ordering::AcqRel) {
            return;
        }
        let kept = self.kept.clone();
        self.runtime.spawn_blocking(move || {
            let file = lock(&kept.file);
            kept.is_due.store(false, Ordering::Release);
            let state = lock(&kept.state).clone();
            if let Err(error) = write(&file, &state) {
                tracing::warn!(%error, "couldn't save {FILE}");
            }
        });
    }
}

/// What a panic left behind is still a whole value: nothing here changes in
/// steps.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Fills a file next to `file`, then puts it in its place, so a crash leaves
/// one of the two whole.
pub(crate) fn write(file: &Path, state: &UiState) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let next = file.with_extension(format!("json.{}.tmp", std::process::id()));
    // It may name the user's servers.
    let prepared = private_fs::prepare_private_file(&next, Links::Skip);
    let created = prepared.and_then(|()| std::fs::File::create(&next));
    let written = created.and_then(|mut out| {
        out.write_all(&serde_json::to_vec_pretty(state)?)?;
        out.sync_all()
    });
    let saved = written.and_then(|()| std::fs::rename(&next, file));
    if saved.is_err() {
        let _ = std::fs::remove_file(&next);
    }
    saved
}
