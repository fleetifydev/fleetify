//! What Settings → General and Rules set.

use fleetify_client::protocol;
use fleetify_desktop::config::{self, Switch};
use fleetify_desktop::sound;
use fleetify_host::{load_agents, telemetry};

use crate::core::Core;

/// Said when a save fails without a reason of its own.
const NOT_SAVED: &str = "Couldn't save this setting.";

/// A setting that is on or off, which the app keeps in its own file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AppSwitch {
    LaunchOnStartup,
    RestoreLastSession,
    /// The app stays when its window is closed.
    KeepRunning,
    Notifications,
    NotifyOnErrors,
    NotifyOnBudget,
    DoNotDisturb,
    AutomaticUpdates,
    /// The modes in which an agent never asks can be picked.
    BypassPermissions,
    /// Commits and pull requests credit Fleetify.
    Attribution,
}

impl AppSwitch {
    const ALL: [Self; 10] = [
        Self::LaunchOnStartup,
        Self::RestoreLastSession,
        Self::KeepRunning,
        Self::Notifications,
        Self::NotifyOnErrors,
        Self::NotifyOnBudget,
        Self::DoNotDisturb,
        Self::AutomaticUpdates,
        Self::BypassPermissions,
        Self::Attribution,
    ];
}

impl From<AppSwitch> for Switch {
    fn from(switch: AppSwitch) -> Self {
        match switch {
            AppSwitch::LaunchOnStartup => Self::LaunchOnStartup,
            AppSwitch::RestoreLastSession => Self::RestoreLastSession,
            AppSwitch::KeepRunning => Self::KeepRunning,
            AppSwitch::Notifications => Self::Notifications,
            AppSwitch::NotifyOnErrors => Self::NotifyOnErrors,
            AppSwitch::NotifyOnBudget => Self::NotifyOnBudget,
            AppSwitch::DoNotDisturb => Self::DoNotDisturb,
            AppSwitch::AutomaticUpdates => Self::AutomaticUpdates,
            AppSwitch::BypassPermissions => Self::BypassPermissions,
            AppSwitch::Attribution => Self::Attribution,
        }
    }
}

/// What the app's own file holds of the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct AppSettings {
    /// The switches that are on.
    pub on: Vec<AppSwitch>,
    /// The folder that new agents start in, if the user picked one.
    pub folder: Option<String>,
}

/// What can be sent to Fleetify, and to the analytics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Sending {
    Dashboard,
    Analytics,
}

/// The switches for the sessions in other apps, which the backend keeps.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ElsewhereSwitch {
    /// Whether they show at all.
    All,
    Agent {
        id: String,
    },
    /// Fleet reads what they are at.
    Seen,
}

/// The switches under the one for all of them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct Elsewhere {
    pub agents: Vec<ElsewhereAgent>,
    pub is_seen: bool,
}

/// Whether the sessions of an agent show that are open in other apps.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ElsewhereAgent {
    pub id: String,
    pub name: String,
    pub is_on: bool,
}

impl From<protocol::ElsewhereSwitch> for ElsewhereAgent {
    fn from(agent: protocol::ElsewhereSwitch) -> Self {
        Self {
            id: agent.id,
            name: agent.label,
            is_on: agent.enabled,
        }
    }
}

/// Where a save has `Option<String>`, that is why it failed, for the user.
/// Saves of one thing are the caller's to do one after the other.
#[uniffi::export]
impl Core {
    pub async fn app_settings(&self) -> AppSettings {
        let dir = self.data_dir.clone();
        let read = self.link.handle().spawn_blocking(move || {
            let kept = config::load_config_from(&dir);
            let on = AppSwitch::ALL.into_iter();
            AppSettings {
                on: on
                    .filter(|switch| config::switch_from(&kept, (*switch).into()))
                    .collect(),
                folder: config::default_folder_from(&kept).map(str::to_owned),
            }
        });
        read.await.unwrap_or_default()
    }

    pub async fn save_switch(&self, which: AppSwitch, on: bool) -> Option<String> {
        let dir = self.data_dir.clone();
        let failed = self
            .saved(move || config::save_switch(&dir, which.into(), on))
            .await;
        if failed.is_none() && which == AppSwitch::BypassPermissions {
            // The chats offer the modes that are allowed.
            let (services, agents) = (self.link.services(), self.view_models.agents.clone());
            self.link
                .handle()
                .spawn(async move { load_agents(&*services, &agents).await });
        }
        failed
    }

    /// `None` forgets the folder.
    pub async fn save_default_folder(&self, folder: Option<String>) -> Option<String> {
        let dir = self.data_dir.clone();
        self.saved(move || config::save_default_folder(&dir, folder.as_deref()))
            .await
    }

    /// Whether a sound plays when an agent is done.
    pub fn has_completion_sound(&self) -> bool {
        self.remembered.get().completion_sound
    }

    pub fn set_completion_sound(&self, on: bool) {
        self.remembered.update(|state| state.completion_sound = on);
    }

    /// Plays it.
    pub fn play_completion_sound(&self) {
        sound::ding();
    }

    pub fn is_sending(&self, what: Sending) -> bool {
        let (dashboard, analytics) = telemetry::is_sending();
        match what {
            Sending::Dashboard => dashboard,
            Sending::Analytics => analytics,
        }
    }

    pub async fn choose_sending(&self, what: Sending, on: bool) -> Option<String> {
        let dir = self.data_dir.clone();
        let chosen = self.done(async move {
            match what {
                Sending::Dashboard => telemetry::choose_cloud_sync(&dir, on).await,
                Sending::Analytics => telemetry::choose_analytics(&dir, on),
            }
        });
        why_not(chosen.await.ok())
    }

    /// Whether the sessions in other apps show. `None` when it isn't known.
    pub async fn shows_elsewhere(&self) -> Option<bool> {
        let client = self.link.client().clone();
        let asked = self.done(async move { client.shows_elsewhere().await });
        asked.await.ok()?.ok()
    }

    /// The other switches for them. `None` when they can't be read.
    pub async fn elsewhere(&self) -> Option<Elsewhere> {
        let client = self.link.client().clone();
        let asked = self.done(async move {
            tokio::try_join!(client.elsewhere_switches(), client.fleet_sees_elsewhere())
        });
        let (agents, is_seen) = asked.await.ok()?.ok()?;
        Some(Elsewhere {
            agents: agents.into_iter().map(Into::into).collect(),
            is_seen,
        })
    }

    /// Turns one of them, and says how it is then. `None` when that failed.
    pub async fn turn_elsewhere(&self, which: ElsewhereSwitch, on: bool) -> Option<bool> {
        let client = self.link.client().clone();
        let asked = self.done(async move {
            match which {
                ElsewhereSwitch::All => client.show_elsewhere(on).await,
                ElsewhereSwitch::Seen => client.let_fleet_see_elsewhere(on).await,
                ElsewhereSwitch::Agent { id } => {
                    let agent = client.show_elsewhere_of(&id, on).await;
                    agent.map(|agent| agent.enabled)
                }
            }
        });
        asked.await.ok()?.ok()
    }

    /// What `FLEET.md` holds. `None` when it can't be read, which isn't an
    /// empty one: that could be written over.
    pub async fn fleet_rules(&self) -> Option<String> {
        let client = self.link.client().clone();
        let asked = self.done(async move { client.fleet_rules().await });
        asked.await.ok()?.ok()?
    }

    /// Writes it, and says what it holds then. `None` when that failed.
    pub async fn save_fleet_rules(&self, rules: String) -> Option<String> {
        let client = self.link.client().clone();
        let asked = self.done(async move { client.set_fleet_rules(&rules).await });
        asked.await.ok()?.ok()
    }
}

impl Core {
    async fn saved(
        &self,
        save: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> Option<String> {
        let saved = self.link.handle().spawn_blocking(save);
        why_not(saved.await.ok())
    }
}

fn why_not(saved: Option<Result<(), String>>) -> Option<String> {
    saved.unwrap_or_else(|| Err(NOT_SAVED.to_owned())).err()
}
