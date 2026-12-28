//! The model that new sessions start with, and what it is picked from.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_desktop::config::{self, SessionDefault};
use fleetify_viewmodel::agents::models::{self, effort_label, group_of, source_of, AUTO};
use fleetify_viewmodel::agents::{AgentsVm, Group, Lineup, Model};
use tokio::runtime::Handle;

use crate::composer::state::EffortChoice;
use crate::core::Core;
use crate::updates::Updates;

/// The agent whose models show first while none is picked.
const FIRST: &str = "claude-code";
const EFFORT: &str = "high";

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DefaultModelState {
    /// The agent or provider whose logo shows.
    pub tool: String,
    /// The model's name. Nothing while none is picked.
    pub model: Option<String>,
    /// How hard it thinks, for one that has that.
    pub effort: Option<String>,
    /// Whether there is an agent or a provider to pick from.
    pub has_any: bool,
    pub groups: Vec<PickerGroup>,
    /// The group that shows first.
    pub group: Option<String>,
    /// The levels of effort that the model has.
    pub efforts: Vec<EffortChoice>,
}

impl DefaultModelState {
    /// What shows while `picked` is, and what there is to pick from.
    pub(crate) fn of(picked: &SessionDefault, lineup: &Lineup) -> Self {
        let chosen = Chosen::of(picked);
        let groups = lineup.groups(&chosen.agent, &[]);
        let levels = models::efforts(&groups, &chosen.agent, chosen.model());
        let has_one = picked.model.is_some();
        let has_effort = has_one && chosen.agent != AUTO && !levels.is_empty();
        let group = group_of(&groups, &chosen.agent, chosen.model());
        let efforts = levels.iter().map(|level| EffortChoice {
            id: level.clone(),
            label: effort_label(level).to_owned(),
            is_on: *level == chosen.effort,
        });
        Self {
            model: has_one.then(|| models::label(&groups, &chosen.agent, chosen.model())),
            effort: has_effort.then(|| effort_label(&chosen.effort).to_owned()),
            has_any: lineup.agents.iter().any(|agent| agent.connected),
            group: group.map(|group| group.id.clone()),
            efforts: efforts.collect(),
            groups: groups
                .iter()
                .map(|group| chosen.group(group, lineup))
                .collect(),
            tool: chosen.agent,
        }
    }
}

/// The models of an agent or a provider.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickerGroup {
    pub id: String,
    pub label: String,
    /// Whose logo shows.
    pub agent: String,
    /// What is said under its name.
    pub about: String,
    /// A line parts the groups of one section from the next.
    pub section: u8,
    /// What is picked is one of its models.
    pub is_chosen: bool,
    /// The app picks a model of its own: it is picked itself.
    pub picks_itself: bool,
    pub is_searched: bool,
    /// The providers behind an agent that reaches several.
    pub sources: Vec<PickerSource>,
    /// The one of them that shows first.
    pub source: Option<String>,
    pub models: Vec<PickerModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickerSource {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickerModel {
    pub id: String,
    pub label: String,
    /// The size of its context window.
    pub window: Option<String>,
    pub is_on: bool,
    pub is_retired: bool,
    /// The source it comes from.
    pub source: Option<String>,
}

/// What is picked now.
struct Chosen {
    agent: String,
    /// Empty while none is.
    model: String,
    effort: String,
}

impl Chosen {
    fn of(picked: &SessionDefault) -> Self {
        let model = picked.model.clone();
        let (agent, model) = model.unwrap_or_else(|| (FIRST.to_owned(), String::new()));
        let effort = picked.effort.as_deref().unwrap_or(EFFORT).to_owned();
        Self {
            agent,
            model,
            effort,
        }
    }

    fn model(&self) -> Option<&str> {
        Some(&*self.model).filter(|id| !id.is_empty())
    }

    fn group(&self, group: &Group, lineup: &Lineup) -> PickerGroup {
        let picks_itself = group.id == AUTO;
        let own = group.models.iter().find(|model| model.id == self.model);
        let is_chosen = if picks_itself {
            self.agent == AUTO || self.model == AUTO
        } else {
            group.agent() == self.agent && own.is_some()
        };
        let count = || match group.models.len() {
            1 => "1 model".to_owned(),
            count => format!("{count} models"),
        };
        let about = group.subtitle.clone().unwrap_or_else(|| {
            let own = own.filter(|_| is_chosen);
            own.map_or_else(count, |model| model.label.clone())
        });
        let sources: Vec<_> = group
            .sources()
            .into_iter()
            .map(|(id, label)| PickerSource {
                id: id.to_owned(),
                label,
            })
            .collect();
        let known = |id: &&str| sources.iter().any(|source| source.id == *id);
        let source = source_of(&self.model).filter(known).map(str::to_owned);
        let source = source.or_else(|| sources.first().map(|source| source.id.clone()));
        let model = |model: &Model| PickerModel {
            id: model.id.clone(),
            label: model.label.clone(),
            window: model.window.clone(),
            // Copilot has a model that is called as the choice of none is.
            is_on: model.id == self.model && self.agent != AUTO,
            is_retired: model.is_retired,
            source: source_of(&model.id).map(str::to_owned),
        };
        PickerGroup {
            id: group.id.clone(),
            label: group.label.clone(),
            agent: group.agent().to_owned(),
            about,
            section: group.section(&lineup.agents),
            is_chosen,
            picks_itself,
            is_searched: group.is_searched(),
            source,
            models: group.models.iter().map(model).collect(),
            sources,
        }
    }
}

/// What the settings file is to say. Whoever writes it takes what was picked
/// last.
struct Kept {
    picked: Mutex<SessionDefault>,
    writes: Mutex<()>,
    dir: PathBuf,
}

/// The model that new sessions start with. What is picked takes effect at once:
/// look at it afterwards.
#[derive(uniffi::Object)]
pub struct DefaultModel {
    agents: AgentsVm,
    lineup: Updates<Lineup>,
    kept: Arc<Kept>,
    runtime: Handle,
}

#[uniffi::export]
impl Core {
    pub fn default_model(&self) -> DefaultModel {
        let settings = config::load_config_from(&self.data_dir);
        let agents = self.view_models.agents.clone();
        DefaultModel {
            lineup: Updates::of(agents.lineup()),
            agents,
            kept: Arc::new(Kept {
                picked: Mutex::new(config::session_default_from(&settings)),
                writes: Mutex::default(),
                dir: self.data_dir.clone(),
            }),
            runtime: self.link.handle().clone(),
        }
    }
}

#[uniffi::export]
impl DefaultModel {
    pub fn now(&self) -> DefaultModelState {
        DefaultModelState::of(&self.picked().clone(), &self.agents.lineup().snapshot())
    }

    /// Picks a model of an agent or a provider, or the group that picks one
    /// itself: its ID twice.
    pub fn pick(&self, agent: String, model: String) {
        self.set(|picked| picked.model = Some((agent, model)));
    }

    pub fn pick_effort(&self, level: String) {
        self.set(|picked| picked.effort = Some(level));
    }

    /// Forgets what is picked.
    pub fn clear(&self) {
        self.set(|picked| *picked = SessionDefault::default());
    }

    /// Asks the agents and providers again which models they have.
    pub fn refresh(&self) {
        let agents = self.agents.clone();
        self.runtime.spawn(async move { agents.discover("").await });
    }

    /// Returns when there may be something new to look at: true, or false once
    /// the core has ended or this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        self.lineup.next().await.is_some()
    }

    /// Unsubscribes, and ends the wait of whoever waits.
    pub fn close(&self) {
        self.lineup.close();
    }
}

impl DefaultModel {
    fn picked(&self) -> MutexGuard<'_, SessionDefault> {
        let picked = &self.kept.picked;
        picked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, change: impl FnOnce(&mut SessionDefault)) {
        change(&mut self.picked());
        let kept = self.kept.clone();
        self.runtime.spawn_blocking(move || {
            // One after the other: the last one writes what was picked last.
            let _writes = kept.writes.lock().unwrap_or_else(PoisonError::into_inner);
            let picked = {
                let picked = kept.picked.lock();
                picked.unwrap_or_else(PoisonError::into_inner).clone()
            };
            if let Err(error) = config::save_session_default(&kept.dir, &picked) {
                tracing::warn!(%error, "the session default couldn't be saved");
            }
        });
    }
}
