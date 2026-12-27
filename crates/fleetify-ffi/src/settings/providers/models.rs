//! The providers of models, which are reached with a key or run here.

use fleetify_client::protocol::ListedModel;
use fleetify_desktop::providers;
use fleetify_host::provider_changes::CLOUDFLARE;
use fleetify_host::provider_health::{Health, ProviderHealth};
use fleetify_viewmodel::agents::{Agent, AgentsVm, Kind, KnownModel, Lineup};
use fleetify_viewmodel::settings::providers as vm;
use fleetify_viewmodel::settings::providers::{Installing, KeyHealth, OllamaHealth};
use tokio::sync::watch;

use super::ProviderStanding;
use crate::core::Core;
use crate::updates::Updates;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ProviderTiles {
    /// Those on the network, in the order they are listed.
    pub remote: Vec<ProviderTile>,
    /// Ollama.
    pub local: Option<ProviderTile>,
    pub ollama: OllamaStage,
    /// Whether the providers are known.
    pub is_there: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ProviderTile {
    pub id: String,
    pub name: String,
    pub base_url: String,
    /// It also needs the ID of an account.
    pub is_cloudflare: bool,
    /// Whether it is offered in the app.
    pub is_on: bool,
    pub is_default: bool,
    pub has_key: bool,
    pub standing: ProviderStanding,
    /// It can be asked now which models it has, and says so itself.
    pub lists_its_models: bool,
    /// The variable its key is taken from when none is saved.
    pub key_variable: Option<String>,
    /// The models the app knows of it.
    pub models: Vec<ProviderModel>,
    /// The ones that are offered. None for all of them; for Ollama none is
    /// none.
    pub offered: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProviderModel {
    pub id: String,
    pub label: String,
    /// The size of its context window.
    pub window: Option<String>,
    pub note: Option<String>,
    /// What it is listed under.
    pub group: Option<String>,
}

/// Models that are listed together. The name can be empty.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProviderModelGroup {
    pub name: String,
    pub models: Vec<ProviderModel>,
}

/// Whether Ollama is there, and how far its installation is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum OllamaStage {
    Looking,
    Missing,
    Installer,
    /// It is there, or is being installed in the browser, and has to start.
    Starting {
        in_browser: bool,
    },
    TimedOut {
        in_browser: bool,
    },
    Running {
        models: usize,
    },
    Failed {
        why: String,
    },
}

impl From<&OllamaHealth> for OllamaStage {
    fn from(health: &OllamaHealth) -> Self {
        match health {
            OllamaHealth::Looking => Self::Looking,
            OllamaHealth::Missing => Self::Missing,
            OllamaHealth::Installing(Installing::Installer) => Self::Installer,
            &OllamaHealth::Installing(Installing::Daemon { in_browser }) => {
                Self::Starting { in_browser }
            }
            &OllamaHealth::Installing(Installing::TimedOut { in_browser }) => {
                Self::TimedOut { in_browser }
            }
            &OllamaHealth::Running(models) => Self::Running { models },
            OllamaHealth::Failed(why) => Self::Failed { why: why.clone() },
        }
    }
}

impl From<OllamaStage> for OllamaHealth {
    fn from(stage: OllamaStage) -> Self {
        match stage {
            OllamaStage::Looking => Self::Looking,
            OllamaStage::Missing => Self::Missing,
            OllamaStage::Installer => Self::Installing(Installing::Installer),
            OllamaStage::Starting { in_browser } => {
                Self::Installing(Installing::Daemon { in_browser })
            }
            OllamaStage::TimedOut { in_browser } => {
                Self::Installing(Installing::TimedOut { in_browser })
            }
            OllamaStage::Running { models } => Self::Running(models),
            OllamaStage::Failed { why } => Self::Failed(why),
        }
    }
}

impl From<&KnownModel> for ProviderModel {
    fn from(model: &KnownModel) -> Self {
        Self {
            id: model.id.clone(),
            label: model.label.clone(),
            window: model.context_window.clone(),
            note: model.note.clone(),
            group: model.group.clone(),
        }
    }
}

impl From<ListedModel> for ProviderModel {
    fn from(model: ListedModel) -> Self {
        Self {
            id: model.id,
            label: model.label,
            window: model.ctx,
            note: None,
            group: None,
        }
    }
}

impl From<ProviderModel> for KnownModel {
    fn from(model: ProviderModel) -> Self {
        Self {
            id: model.id,
            label: model.label,
            context_window: model.window,
            note: model.note,
            group: model.group,
        }
    }
}

impl ProviderTile {
    fn of(tile: &Agent, health: &Health) -> Self {
        let id = &tile.spec.id;
        let is_cloudflare = id == CLOUDFLARE;
        let key = health.keys.get(id).cloned().unwrap_or_default();
        let (standing, is_reached) = if is_cloudflare {
            (vm::cloudflare_standing(tile), tile.connected)
        } else if tile.spec.kind == Kind::LocalHttp {
            (vm::ollama_standing(&health.ollama, None), false)
        } else {
            (key.standing(), matches!(key, KeyHealth::Ok { .. }))
        };
        let auth = &tile.spec.auth;
        let variable = auth.env_hint.clone().filter(|name| !name.is_empty());
        Self {
            name: tile.spec.display_name.clone(),
            base_url: tile.spec.default_base_url.clone().unwrap_or_default(),
            is_cloudflare,
            is_on: tile.connected,
            is_default: tile.is_default,
            has_key: tile.has_key,
            standing: standing.into(),
            lists_its_models: is_reached && vm::lists_its_models(id),
            key_variable: variable.filter(|_| auth.kind == "bearer"),
            models: tile.spec.default_models.iter().map(Into::into).collect(),
            offered: tile.enabled_models.clone(),
            id: id.clone(),
        }
    }
}

impl ProviderTiles {
    fn of(lineup: &Lineup, health: &Health) -> Self {
        let of = |kind: Kind| lineup.agents.iter().filter(move |a| a.spec.kind == kind);
        let mut remote: Vec<_> = of(Kind::Api)
            .map(|tile| ProviderTile::of(tile, health))
            .collect();
        // Cloudflare comes last.
        remote.sort_by_key(|tile| tile.is_cloudflare);
        Self {
            remote,
            local: of(Kind::LocalHttp)
                .next()
                .map(|tile| ProviderTile::of(tile, health)),
            ollama: (&health.ollama).into(),
            is_there: !lineup.agents.is_empty(),
        }
    }
}

/// One subscriber's updates of the providers. Each comes whole. While it is
/// there, the providers are asked how they stand.
#[derive(uniffi::Object)]
pub struct ProviderTilesUpdates {
    agents: AgentsVm,
    health: ProviderHealth,
    lineup: Updates<Lineup>,
    /// Held by whoever waits for the next one.
    seen: tokio::sync::Mutex<Seen>,
}

struct Seen {
    health: watch::Receiver<Health>,
    /// The providers, and whether each had a key when they were last asked.
    asked: Vec<(String, bool)>,
    told: Option<ProviderTiles>,
}

#[uniffi::export]
impl ProviderTilesUpdates {
    /// The providers once something of them is new, at first at once. Nothing
    /// once the core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> Option<ProviderTiles> {
        let mut seen = self.seen.lock().await;
        let Seen {
            health,
            asked,
            told,
        } = &mut *seen;
        loop {
            let goes_on = tokio::select! {
                lineup = self.lineup.next() => lineup.is_some(),
                changed = health.changed() => changed.is_ok(),
            };
            if !goes_on {
                return None;
            }
            let lineup = self.agents.lineup().snapshot();
            let providers = lineup.agents.iter().filter(|a| a.spec.kind != Kind::Cli);
            let now: Vec<_> = providers
                .map(|tile| (tile.spec.id.clone(), tile.has_key))
                .collect();
            if !now.is_empty() && now != *asked {
                *asked = now;
                self.health.check(&lineup.agents);
            }
            let now = ProviderTiles::of(&lineup, &health.borrow());
            if told.as_ref() != Some(&now) {
                *told = Some(now.clone());
                return Some(now);
            }
        }
    }

    /// Asks the providers again: a key is another now.
    pub fn check(&self) {
        self.health.check(&self.agents.lineup().snapshot().agents);
    }

    /// Runs Ollama's own installer, and looks whether it comes up.
    pub fn install_ollama(&self) {
        self.health.install_ollama();
    }

    /// Stops looking. The installer may go on.
    pub fn stop_waiting_for_ollama(&self) {
        self.health.stop_waiting();
    }

    /// Unsubscribes. Whoever waits for the next update gets nothing.
    pub fn close(&self) {
        self.lineup.close();
    }
}

#[uniffi::export]
impl Core {
    /// Whether this is what is kept of the provider `id` now. Right after a
    /// change it may not be yet what [`ProviderTilesUpdates::next`] told last.
    pub fn is_up_to_date(&self, id: &str, is_on: bool, has_key: bool, offered: &[String]) -> bool {
        let lineup = self.view_models.agents.lineup().snapshot();
        let kept = lineup.agents.iter().find(|agent| agent.spec.id == id);
        kept.is_none_or(|kept| {
            (kept.connected, kept.has_key) == (is_on, has_key) && kept.enabled_models == offered
        })
    }

    /// The providers of models, for as long as somebody follows them.
    pub fn provider_tiles(&self) -> ProviderTilesUpdates {
        let agents = self.view_models.agents.clone();
        let (client, services) = (self.link.client().clone(), self.link.services());
        let health = ProviderHealth::new(client, services, self.link.handle().clone());
        ProviderTilesUpdates {
            lineup: Updates::of(agents.lineup()),
            agents,
            seen: tokio::sync::Mutex::new(Seen {
                health: health.health(),
                asked: Vec::new(),
                told: None,
            }),
            health,
        }
    }

    /// The models that the provider `id` says it has. Nothing where it doesn't
    /// say.
    pub async fn provider_models(&self, id: String) -> Option<Vec<ProviderModel>> {
        let client = self.link.client().clone();
        let asked = async move { client.provider_models(&id, false).await };
        let listed = self.done(asked).await.ok()?.ok()?;
        let models: Vec<_> = listed.models.into_iter().map(Into::into).collect();
        Some(models).filter(|models| !models.is_empty())
    }

    /// Offers these models of the provider `id`, and no others.
    pub async fn offer_models(&self, id: String, models: Vec<String>) {
        self.change(|host| async move { providers::set_enabled_models(&*host, id, models).await })
            .await;
    }
}

/// The models that fit `query`, in the groups they are listed in.
#[uniffi::export]
pub fn group_models(models: Vec<ProviderModel>, query: &str) -> Vec<ProviderModelGroup> {
    let models: Vec<KnownModel> = models.into_iter().map(Into::into).collect();
    let groups = vm::grouped(&models, query).into_iter();
    groups
        .map(|(name, models)| ProviderModelGroup {
            name: name.to_owned(),
            models: models.into_iter().map(Into::into).collect(),
        })
        .collect()
}

/// The models that are offered once `model` is turned over. `offered` are those
/// that are now, none for all of `models`.
#[uniffi::export]
pub fn turn_model_over(
    offered: Vec<String>,
    models: Vec<ProviderModel>,
    model: &str,
) -> Vec<String> {
    let models: Vec<KnownModel> = models.into_iter().map(Into::into).collect();
    vm::turned_over(&offered, &models, model)
}
