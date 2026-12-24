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

fn save_key(dir: &Path, key: &str, value: Value) -> Result<(), String> {
    // It changes nothing but an object.
    update_config(dir, |cfg| cfg[key] = value).map_err(|error| {
        tracing::warn!(%error, key, "settings not saved");
        format!("Couldn't save Fleetify's settings: {error}")
    })
}
