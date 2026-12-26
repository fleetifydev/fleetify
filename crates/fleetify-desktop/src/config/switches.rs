//! What Settings → General keeps as flat keys of the config.

use super::*;

/// A setting that is on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Switch {
    LaunchOnStartup,
    RestoreLastSession,
    Notifications,
    NotifyOnErrors,
    NotifyOnBudget,
    DoNotDisturb,
    AutomaticUpdates,
    /// The app stays when its window is closed.
    KeepRunning,
    /// Commits and pull requests credit Fleetify ([`git_attribution_from`]).
    Attribution,
    /// The modes in which an agent never asks can be picked.
    BypassPermissions,
}

impl Switch {
    fn key(self) -> &'static str {
        match self {
            Self::LaunchOnStartup => "launchOnStartup",
            Self::RestoreLastSession => "restoreLastSession",
            Self::Notifications => "notificationsEnabled",
            Self::NotifyOnErrors => "notifyErrorsEnabled",
            Self::NotifyOnBudget => "notifyBudgetEnabled",
            Self::DoNotDisturb => "doNotDisturb",
            Self::AutomaticUpdates => "updatesAuto",
            Self::KeepRunning => "keepRunningOnClose",
            Self::Attribution => "gitAttribution",
            Self::BypassPermissions => "allowBypassPermissions",
        }
    }

    /// What holds until the user picks: on, but for what changes the system,
    /// silences the app or takes away a question.
    fn is_on_at_first(self) -> bool {
        !matches!(
            self,
            Self::LaunchOnStartup | Self::DoNotDisturb | Self::BypassPermissions
        )
    }
}

pub fn switch_from(cfg: &Value, switch: Switch) -> bool {
    cfg.get(switch.key())
        .and_then(Value::as_bool)
        .unwrap_or_else(|| switch.is_on_at_first())
}

/// Saves one switch and leaves the other settings as they are. `Err` says what
/// went wrong, for the user.
pub fn save_switch(dir: &Path, switch: Switch, on: bool) -> Result<(), String> {
    save_key(dir, switch.key(), json!(on))
}

const TOUR_SEEN: &str = "tourComplete";

/// Whether the user went through the tour of the first launch, or skipped it.
pub fn is_tour_seen(cfg: &Value) -> bool {
    cfg.get(TOUR_SEEN).and_then(Value::as_bool) == Some(true)
}

/// Keeps the tour from coming again.
pub fn save_tour_seen(dir: &Path) -> Result<(), String> {
    save_key(dir, TOUR_SEEN, json!(true))
}

const INTRO_DONE: &str = "onboardingComplete";

/// Whether the user went through the first set-up.
pub fn is_intro_done(cfg: &Value) -> bool {
    cfg.get(INTRO_DONE).and_then(Value::as_bool) == Some(true)
}

/// Keeps the first set-up from coming again.
pub fn save_intro_done(dir: &Path) -> Result<(), String> {
    save_key(dir, INTRO_DONE, json!(true))
}

const DEFAULT_FOLDER: &str = "defaultFolder";

/// The folder new agents start in, if the user picked one.
pub fn default_folder_from(cfg: &Value) -> Option<&str> {
    let folder = cfg.get(DEFAULT_FOLDER).and_then(Value::as_str);
    folder.filter(|folder| !folder.is_empty())
}

/// As [`save_switch`], for the default folder. `None` forgets it.
pub fn save_default_folder(dir: &Path, folder: Option<&str>) -> Result<(), String> {
    save_key(dir, DEFAULT_FOLDER, json!(folder.unwrap_or_default()))
}

const DEFAULT_PROVIDER: &str = "sessionDefaultProvider";
const DEFAULT_MODEL: &str = "sessionDefaultModel";
const DEFAULT_EFFORT: &str = "sessionDefaultEffort";

/// What new sessions start with, as the user picked it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionDefault {
    /// The agent or provider, and its model: `auto` twice to leave the pick
    /// to Fleetify.
    pub model: Option<(String, String)>,
    pub effort: Option<String>,
}

pub fn session_default_from(cfg: &Value) -> SessionDefault {
    let text = |key: &str| {
        let value = cfg.get(key).and_then(Value::as_str);
        value.filter(|value| !value.is_empty()).map(str::to_owned)
    };
    let model = text(DEFAULT_PROVIDER);
    SessionDefault {
        model: model.map(|provider| (provider, text(DEFAULT_MODEL).unwrap_or_default())),
        effort: text(DEFAULT_EFFORT),
    }
}

/// The agent and model for whoever hasn't used one yet, as the providers'
/// page keeps them.
pub fn first_model_from(cfg: &Value) -> Option<(String, String)> {
    let text = |key: &str| cfg.get(key).and_then(Value::as_str);
    let provider = text("defaultProvider").filter(|provider| !provider.is_empty())?;
    let model = text("defaultModel").unwrap_or_default();
    Some((provider.to_owned(), model.to_owned()))
}

/// Saves it. What it leaves out is forgotten.
pub fn save_session_default(dir: &Path, default: &SessionDefault) -> Result<(), String> {
    let (provider, model) = match &default.model {
        Some((provider, model)) => (Some(provider), Some(model)),
        None => (None, None),
    };
    let keys = [
        (DEFAULT_PROVIDER, provider),
        (DEFAULT_MODEL, model),
        (DEFAULT_EFFORT, default.effort.as_ref()),
    ];
    save(dir, "the session default", |cfg| {
        for (key, value) in keys {
            match (value, cfg.as_object_mut()) {
                (Some(value), _) => cfg[key] = json!(value),
                (None, Some(cfg)) => {
                    cfg.remove(key);
                }
                (None, None) => {}
            }
        }
    })
}

fn save_key(dir: &Path, key: &str, value: Value) -> Result<(), String> {
    // It changes nothing but an object.
    save(dir, key, |cfg| cfg[key] = value)
}

/// Changes the settings. `what` names the change in the log.
fn save(dir: &Path, what: &str, change: impl FnOnce(&mut Value)) -> Result<(), String> {
    update_config(dir, change).map_err(|error| {
        tracing::warn!(%error, what, "settings not saved");
        format!("Couldn't save Fleetify's settings: {error}")
    })
}
