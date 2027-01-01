//! What the user picked in the Tauri app, for the native one that takes its
//! place (docs/native/adr/0014-settings-of-the-tauri-app.md).
//!
//! The Tauri app's page keeps it in the web view's storage, which has another
//! format on each system. The native app reads that of the last Tauri release,
//! 0.4.0, at its first start ([`web_view`]). Builds of the Tauri app since then
//! write it down themselves ([`hand_over`]). Either way it goes into
//! `ui-state.json` when the native app opens that ([`take_over`]). What is there
//! already stays as it is. Only names are logged.

mod level_db;
mod web_view;

use std::collections::BTreeMap;
use std::io::{self, Write as _};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use fleetify_client::protocol::{
    ModelTokens, OldServer, PlanWindow, RoutedTurn, SetupServer, TurnReport,
};
use fleetify_core::private_fs::{self, Links};
use fleetify_desktop::config;
use fleetify_viewmodel::clock;
use fleetify_viewmodel::fleet::turn::FleetMode;
use fleetify_viewmodel::github::Choice;
use fleetify_viewmodel::routines::{Book, Routine, Run, Schedule, Status, Target};
use fleetify_viewmodel::settings::voice::VoicePrefs;
use fleetify_viewmodel::usage::{self, AccountUse, Held, Setup};
use fleetify_viewmodel::workspace::browser::BrowserSettings;
use fleetify_viewmodel::workspace::files::FilesSettings;
use fleetify_viewmodel::workspace::shells::{SIZES, USUAL_SIZE};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ui_state::{self, ThemeMode, UiState};
use crate::{backend_ready, paths};

/// Beside `ui-state.json`.
const FILE: &str = "web-view-state.json";

/// How long a value may be, in bytes. A longer one stays behind.
const LONGEST: usize = 4 * 1024 * 1024;

const USAGE: &str = "fleet:usage:v1";

/// What is taken over of the page's. Left out on purpose: who is signed in, the
/// parts of API keys that Settings shows, and the product analytics' own values.
pub const NAMES: &[&str] = &[
    "fleet-theme",
    "fleet-theme-mode",
    "fleet.mic.deviceId",
    "fleet.voice.engine",
    "fleet.voice.language",
    "fleet.voice.model",
    "fleet.voice.prompt",
    "fleet:autoMode",
    "fleet:browser-bookmark-bar",
    "fleet:browser-bookmarks",
    "fleet:browser-select-mode",
    "fleet:browser-viewport",
    "fleet:camera:v1",
    "fleet:changes-scope",
    "fleet:chatStyle",
    "fleet:details",
    "fleet:details-open",
    "fleet:files-settings",
    "fleet:folded-groups",
    "fleet:folded-nests",
    "fleet:github-auth-method",
    "fleet:group-by",
    "fleet:member-since",
    "fleet:mode:default",
    "fleet:routines:runs:v1",
    "fleet:routines:spawned:v1",
    "fleet:routines:v2",
    "fleet:settings:completion-sound",
    "fleet:settings:github-enabled",
    "fleet:settings:providers-tab",
    "fleet:sessions-established",
    "fleet:setup-done",
    "fleet:sidebar:other-devices-open",
    "fleet:sidebarSortBy",
    "fleet:ssh-hosts",
    "fleet:term-font",
    "fleet:tour-done-v2",
    "fleet:transcriptView",
    "fleet:usage:routed:v1",
    USAGE,
    "fleet:view",
    "fleetify.fleet-early-access-notice.dismissed",
];

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Written {
    values: BTreeMap<String, String>,
}

/// Writes `values` of the page's storage down in `dir`, those of [`NAMES`].
pub fn hand_over(dir: &Path, values: BTreeMap<String, String>) -> io::Result<()> {
    let values = allowed(values);
    let text = serde_json::to_vec(&Written { values })?;
    // One at a time: they fill the same file.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let file = dir.join(FILE);
    if std::fs::read(&file).is_ok_and(|before| before == text) {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let next = file.with_extension(format!("json.{}.tmp", std::process::id()));
    // It holds what the user wrote, such as a routine's instructions.
    let written = private_fs::prepare_private_file(&next, Links::Skip).and_then(|()| {
        let mut out = std::fs::File::create(&next)?;
        out.write_all(&text)?;
        out.sync_all()
    });
    let saved = written.and_then(|()| std::fs::rename(&next, &file));
    if saved.is_err() {
        let _ = std::fs::remove_file(&next);
    }
    saved
}

/// Those of `values` that may be taken over.
fn allowed(mut values: BTreeMap<String, String>) -> BTreeMap<String, String> {
    values.retain(|name, value| {
        let fits = value.len() <= LONGEST;
        if !fits {
            tracing::warn!(name, "a setting is too long to hand over");
        }
        fits && NAMES.contains(&name.as_str())
    });
    if let Some(usage) = values.remove(USAGE) {
        values.extend(without_accounts(&usage).map(|usage| (USAGE.to_owned(), usage)));
    }
    values
}

/// `usage` with only what [`Old::plans`] and [`Old::runs`] read. The rest names
/// the user's accounts and their organisations.
fn without_accounts(usage: &str) -> Option<String> {
    let mut usage: Map<String, Value> = serde_json::from_str(usage).ok()?;
    usage.retain(|name, _| ["accounts", "context", "env", "turns"].contains(&name.as_str()));
    serde_json::to_string(&usage).ok()
}

/// Takes what was handed over in `dir` into its `ui-state.json`, where that
/// doesn't say something itself. What was handed over is gone afterwards. Without
/// any, the installed app looks at its first start for what 0.4.0 left.
///
/// `Some` if that made a difference: the state as it is now, even where it
/// couldn't be saved.
pub(crate) fn take_over(dir: &Path) -> Option<UiState> {
    let file = dir.join(FILE);
    let text = match std::fs::read(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if !is_first_start(dir) {
                return None;
            }
            let port = backend_ready::port().unwrap_or(backend_ready::DEFAULT_PORT);
            let values = allowed(web_view::values(port));
            return take(dir, &Old(&values)).0;
        }
        Err(error) => {
            tracing::warn!(%error, "couldn't read {FILE}");
            return None;
        }
    };
    let values = match serde_json::from_slice::<Written>(&text) {
        Ok(written) => written.values,
        Err(error) => {
            // Not its text, which the error may quote.
            let (line, column) = (error.line(), error.column());
            tracing::warn!(line, column, "couldn't understand {FILE}");
            BTreeMap::new()
        }
    };
    let (state, is_done) = take(dir, &Old(&values));
    if is_done {
        if let Err(error) = std::fs::remove_file(&file) {
            tracing::warn!(%error, "couldn't remove {FILE}");
        }
    }
    state
}

/// Whether the installed app starts for the first time, on its own folders. Any
/// other has nothing to do with the Tauri app that is installed.
fn is_first_start(dir: &Path) -> bool {
    !cfg!(debug_assertions)
        && std::env::var_os("FLEETIFY_HOME").is_none_or(|home| home.is_empty())
        && paths::data_dir().is_some_and(|own| own == dir)
        && matches!(dir.join(ui_state::FILE).try_exists(), Ok(false))
}

/// Takes `old` into what is in `dir`. The state if that changed it, and whether
/// all of it is saved.
fn take(dir: &Path, old: &Old) -> (Option<UiState>, bool) {
    let is_set_up = keep_set_up(dir, old);
    let state = merged(dir, old);
    let is_saved = state.as_ref().is_none_or(|state| {
        let saved = ui_state::write(&dir.join(ui_state::FILE), state);
        if let Err(error) = &saved {
            tracing::warn!(%error, "couldn't save the settings of before");
        }
        saved.is_ok()
    });
    (state, is_set_up && is_saved)
}

/// Keeps the first set-up and the tour from coming again. Says whether that is
/// done; why it isn't is in the log.
fn keep_set_up(dir: &Path, old: &Old) -> bool {
    let settings = config::load_config_from(dir);
    let intro = !old.is("fleet:setup-done", "1")
        || config::is_intro_done(&settings)
        || config::save_intro_done(dir).is_ok();
    let tour = !old.is("fleet:tour-done-v2", "1")
        || config::is_tour_seen(&settings)
        || config::save_tour_seen(dir).is_ok();
    intro && tour
}

/// The state in `dir` with what `old` adds to it. `None` if that is nothing.
fn merged(dir: &Path, old: &Old) -> Option<UiState> {
    let mut kept: Map<String, Value> = match std::fs::read(dir.join(ui_state::FILE)) {
        // Whatever it says, it was there first.
        Ok(text) => serde_json::from_slice(&text).ok()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Map::new(),
        Err(_) => return None,
    };
    let Value::Object(picked) = serde_json::to_value(old.state(now())).ok()? else {
        return None;
    };
    let usual = serde_json::to_value(UiState::default()).ok()?;
    let mut taken = Vec::new();
    for (name, value) in picked {
        if usual.get(&name) != Some(&value) && !kept.contains_key(&name) {
            taken.push(name.clone());
            kept.insert(name, value);
        }
    }
    if taken.is_empty() {
        return None;
    }
    let state = serde_json::from_value(Value::Object(kept)).ok()?;
    tracing::info!(?taken, "took over the settings of before");
    Some(state)
}

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

/// The values of before, by their names in the page's storage. One that is
/// missing, or that the page itself wouldn't understand, counts as the usual.
struct Old<'a>(&'a BTreeMap<String, String>);

impl Old<'_> {
    fn text(&self, name: &str) -> Option<&str> {
        debug_assert!(NAMES.contains(&name), "{name} isn't handed over");
        self.0.get(name).map(String::as_str)
    }

    fn is(&self, name: &str, value: &str) -> bool {
        self.text(name) == Some(value)
    }

    /// One of a few names, which both apps spell the same.
    fn one<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        self.text(name).and_then(named).unwrap_or_default()
    }

    fn json(&self, name: &str) -> Value {
        let text = self.text(name).unwrap_or_default();
        serde_json::from_str(text).unwrap_or_default()
    }

    fn list(&self, name: &str) -> Vec<Value> {
        match self.json(name) {
            Value::Array(list) => list,
            _ => Vec::new(),
        }
    }

    fn texts(&self, name: &str) -> impl Iterator<Item = String> + use<> {
        let list = self.list(name).into_iter();
        list.filter_map(|one| match one {
            Value::String(text) => Some(text),
            _ => None,
        })
    }

    /// All of it. Without `..` for the rest: a new field has to be thought of.
    fn state(&self, now: i64) -> UiState {
        let usual = UiState::default();
        let theme = self
            .text("fleet-theme-mode")
            .or_else(|| self.text("fleet-theme"));
        UiState {
            // The sign-in brings it.
            account: usual.account,
            theme: theme.and_then(named::<ThemeMode>).unwrap_or_default(),
            fleet_view: self.one("fleet:view"),
            sort_by: self.one("fleet:sidebarSortBy"),
            group_by: self.one("fleet:group-by"),
            folded_groups: self.texts("fleet:folded-groups").collect(),
            folded_nests: self.texts("fleet:folded-nests").collect(),
            completion_sound: self.is("fleet:settings:completion-sound", "1"),
            member_since: self.text("fleet:member-since").and_then(clock::parse),
            providers_tab: self.one("fleet:settings:providers-tab"),
            voice: self.voice(),
            plans: self.plans(),
            runs: Arc::new(self.runs()),
            camera: self.one("fleet:camera:v1"),
            fleet_mode: self.fleet_mode(),
            knows_plan: self.is("fleetify.fleet-early-access-notice.dismissed", "1"),
            github: self.github(),
            routines: Arc::new(self.routines(now)),
            chat_style: self.one("fleet:chatStyle"),
            transcript_view: self.one("fleet:transcriptView"),
            terminal_size: self
                .text("fleet:term-font")
                .and_then(|size| size.parse().ok())
                .filter(|size| SIZES.contains(size) && *size != USUAL_SIZE),
            changes_scope: self.one("fleet:changes-scope"),
            files: self.files(),
            browser: self.browser(),
            is_shut_inside: self.is("fleet:details", "0"),
            shows_details: self.is("fleet:details-open", "1"),
            folds_other_devices: self.is("fleet:sidebar:other-devices-open", "0"),
            begun: self
                .texts("fleet:sessions-established")
                .take(ui_state::MOST_BEGUN)
                .collect(),
            old_servers: self.servers(),
        }
    }

    /// "Auto" lets Fleet act without asking. The page has a switch of its own
    /// for that, which its menu doesn't turn on: only both together were it.
    fn fleet_mode(&self) -> FleetMode {
        match self.one("fleet:mode:default") {
            FleetMode::Auto if !self.is("fleet:autoMode", "true") => FleetMode::Copilot,
            mode => mode,
        }
    }

    /// The servers that 0.4.0 kept itself. It asked for no passwords. One that
    /// can't be read, such as with a port that there isn't, stays behind.
    fn servers(&self) -> Vec<OldServer> {
        let servers = self.list("fleet:ssh-hosts").into_iter();
        servers
            .filter_map(|server| serde_json::from_value(server).ok())
            .collect()
    }

    fn voice(&self) -> VoicePrefs {
        let text = |name| self.text(name).filter(|text| !text.is_empty());
        let usual = VoicePrefs::default();
        VoicePrefs {
            engine: self.one("fleet.voice.engine"),
            language: text("fleet.voice.language").map_or(usual.language, str::to_owned),
            model: text("fleet.voice.model").unwrap_or_default().to_owned(),
            prompt: text("fleet.voice.prompt").unwrap_or_default().to_owned(),
            microphone: text("fleet.mic.deviceId").map(str::to_owned),
        }
    }

    fn github(&self) -> Choice {
        Choice {
            method: self.text("fleet:github-auth-method").and_then(named),
            is_on: self
                .text("fleet:settings:github-enabled")
                .is_none_or(|on| on == "1"),
        }
    }

    fn files(&self) -> FilesSettings {
        let old = self.json("fleet:files-settings");
        let usual = FilesSettings::default();
        let is = |name: &str, usual| old[name].as_bool().unwrap_or(usual);
        FilesSettings {
            has_tree: is("tree", usual.has_tree),
            place: old["pos"].as_str().and_then(named).unwrap_or(usual.place),
            width: number(&old["treeWidth"])
                .and_then(|width| u16::try_from(width).ok())
                .filter(|width| (160..=520).contains(width))
                .unwrap_or(usual.width),
            wraps: is("wrap", usual.wraps),
            saves_itself: is("autosave", usual.saves_itself),
            tab: number(&old["tab"])
                .and_then(|tab| u8::try_from(tab).ok())
                .filter(|tab| [2, 4, 8].contains(tab))
                .unwrap_or(usual.tab),
        }
    }

    fn browser(&self) -> BrowserSettings {
        const MOST: usize = 50;
        let picks = self.text("fleet:browser-select-mode").unwrap_or_default();
        BrowserSettings {
            bookmarks: self.texts("fleet:browser-bookmarks").take(MOST).collect(),
            has_bar: self.is("fleet:browser-bookmark-bar", "1"),
            viewport: self.one("fleet:browser-viewport"),
            picks: named(picks.strip_prefix("copy:").unwrap_or(picks)).unwrap_or_default(),
        }
    }

    fn plans(&self) -> Vec<AccountUse> {
        let old = self.json(USAGE);
        let accounts = entries(&old["accounts"]);
        accounts
            .filter_map(|(_, account)| {
                Some(AccountUse {
                    provider: string(&account["provider"])?,
                    account: string(&account["account"])?,
                    plan: string(&account["plan"]),
                    windows: entries(&account["windows"])
                        .filter_map(|(_, window)| plan_window(window))
                        .collect(),
                })
            })
            .collect()
    }

    fn runs(&self) -> BTreeMap<String, usage::Run> {
        const TURNS: usize = 10;
        let old = self.json(USAGE);
        let mut runs: BTreeMap<String, usage::Run> = BTreeMap::new();
        for (session, setup) in entries(&old["env"]) {
            runs.entry(session.clone()).or_default().setup = Some(agent_setup(setup));
        }
        for (session, turns) in entries(&old["turns"]) {
            let turns = items(turns);
            let last = turns.len().saturating_sub(TURNS);
            let turns = turns[last..].iter().map(turn).collect();
            runs.entry(session.clone()).or_default().turns = turns;
        }
        for (session, context) in entries(&old["context"]) {
            runs.entry(session.clone()).or_default().held =
                count(&context["used"]).map(|tokens| Held {
                    tokens,
                    most: count(&context["window"]),
                });
        }
        for (session, routed) in entries(&self.json("fleet:usage:routed:v1")) {
            let to = string(&routed["agent"]).zip(string(&routed["model"]));
            runs.entry(session.clone()).or_default().routed = to.map(|(agent, model)| RoutedTurn {
                agent,
                model,
                effort: string(&routed["effort"]),
                requested_effort: string(&routed["requested"]),
            });
        }
        runs.retain(|_, run| *run != usage::Run::default());
        runs
    }

    fn routines(&self, now: i64) -> Book {
        const MOST_RUNS: usize = 200;
        let runs = self.list("fleet:routines:runs:v1");
        let runs: Vec<_> = runs
            .iter()
            .filter_map(routine_run)
            .take(MOST_RUNS)
            .collect();
        let routines = self.list("fleet:routines:v2");
        let routines: Vec<_> = routines
            .iter()
            .filter_map(|old| {
                let mut routine = routine(old, now)?;
                let own = runs.iter().filter(|run| run.routine_id == routine.id);
                // Without it, it is due at once.
                routine.last_run = own.map(|run| run.started_at).max();
                Some(routine)
            })
            .collect();
        // Those of routines and runs that are gone too: they stay out of the
        // user's list.
        let of = |session: &String| {
            let is_it = |own: &Option<String>| own.as_ref() == Some(session);
            let rolling = routines.iter().find(|one| is_it(&one.rolling_session_id));
            let run = || runs.iter().find(|run| is_it(&run.session_id));
            let id = rolling.map(|routine| &routine.id);
            id.or_else(|| run().map(|run| &run.routine_id))
                .cloned()
                .unwrap_or_default()
        };
        let sessions = self
            .texts("fleet:routines:spawned:v1")
            .map(|session| (of(&session), session))
            .map(|(routine, session)| (session, routine))
            .collect();
        Book {
            sessions,
            routines: routines.into_iter().map(Arc::new).collect(),
            runs: runs.into_iter().map(Arc::new).collect(),
        }
    }
}

/// `None` for one that can't run as it did.
fn routine(old: &Value, now: i64) -> Option<Routine> {
    let usual = Routine::default();
    let text = |name: &str| string(&old[name]);
    Some(Routine {
        id: text("id").filter(|id| !id.is_empty())?,
        name: text("name").unwrap_or_default(),
        description: text("description").unwrap_or_default(),
        instructions: text("instructions")?,
        target: named::<Target>(old["target"].as_str()?)?,
        permission_mode: text("permissionMode").unwrap_or(usual.permission_mode),
        project_path: text("projectPath").unwrap_or_default(),
        provider: text("provider").unwrap_or(usual.provider),
        model_id: text("modelId").unwrap_or(usual.model_id),
        effort: text("effort"),
        use_worktree: old["useWorktree"].as_bool().unwrap_or(usual.use_worktree),
        agent_template: text("agentTemplate"),
        resume_session_id: text("resumeSessionId"),
        // One that can't be read doesn't run by itself.
        schedule: old["schedule"]
            .as_str()
            .and_then(named)
            .unwrap_or(Schedule::Manual),
        schedule_time: text("scheduleTime").unwrap_or(usual.schedule_time),
        // A weekly one runs on this day of the week.
        created_at: text("createdAt")
            .as_deref()
            .and_then(clock::parse)
            .unwrap_or(now),
        is_enabled: old["enabled"] != Value::Bool(false),
        rolling_session_id: text("rollingSessionId"),
        last_sent: text("lastSentInstructions"),
        last_run: None,
    })
}

fn routine_run(old: &Value) -> Option<Run> {
    let time = |name: &str| old[name].as_str().and_then(clock::parse);
    Some(Run {
        id: string(&old["id"])?,
        routine_id: string(&old["routineId"])?,
        started_at: time("startedAt")?,
        finished_at: time("finishedAt"),
        status: named::<Status>(old["status"].as_str()?)?,
        session_id: string(&old["sessionId"]),
        needs_user: false,
        error: string(&old["error"]),
        outcome: None,
    })
}

fn plan_window(old: &Value) -> Option<PlanWindow> {
    Some(PlanWindow {
        id: string(&old["id"])?,
        used: old["used"].as_f64(),
        resets_at: number(&old["resetsAt"]),
        status: old["status"].as_str().and_then(named).unwrap_or_default(),
        minutes: number(&old["minutes"]),
        overage: old["overage"].as_bool().unwrap_or_default(),
    })
}

fn agent_setup(old: &Value) -> Setup {
    let servers = items(&old["mcp"]).iter().filter_map(|server| {
        Some(SetupServer {
            name: string(&server["name"])?,
            status: string(&server["status"]).unwrap_or_default(),
        })
    });
    Setup {
        at: number(&old["at"]).unwrap_or_default(),
        version: string(&old["version"]),
        permission_mode: string(&old["permissionMode"]),
        servers: servers.collect(),
        tools: items(&old["tools"]).len(),
        skills: items(&old["skills"]).len(),
        plugins: items(&old["plugins"]).len(),
        agents: items(&old["agents"]).len(),
    }
}

fn turn(old: &Value) -> TurnReport {
    let models = items(&old["models"]).iter().filter_map(|model| {
        let tokens = |name: &str| count(&model[name]).unwrap_or_default();
        Some(ModelTokens {
            model: string(&model["model"])?,
            input: tokens("input"),
            output: tokens("output"),
            cache_read: tokens("cacheRead"),
            cache_write: tokens("cacheWrite"),
            web_searches: tokens("webSearches"),
        })
    });
    TurnReport {
        duration_ms: old["durationMs"].as_f64(),
        api_ms: old["apiMs"].as_f64(),
        ttft_ms: old["ttftMs"].as_f64(),
        turns: count(&old["calls"]),
        stop_reason: string(&old["stopReason"]),
        is_error: old["isError"].as_bool().unwrap_or_default(),
        denied: items(&old["denied"]).iter().filter_map(string).collect(),
        models: models.collect(),
    }
}

/// One of a few names.
fn named<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(Value::from(text)).ok()
}

fn string(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}

/// A whole number. JavaScript's may have a part after the point.
#[expect(clippy::cast_possible_truncation, reason = "it is checked to fit")]
fn number(value: &Value) -> Option<i64> {
    const MOST: f64 = 9_007_199_254_740_991.0;
    let number = value.as_f64()?.round();
    (number.abs() <= MOST).then_some(number as i64)
}

fn count(value: &Value) -> Option<u64> {
    number(value).and_then(|number| u64::try_from(number).ok())
}
