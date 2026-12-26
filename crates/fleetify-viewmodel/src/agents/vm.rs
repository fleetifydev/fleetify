//! What every composer picks from, kept for the whole app.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fleetify_client::protocol::{Features, Session, SessionChange};
use fleetify_client::Client;
use futures_util::future::join_all;

use super::models::{self, Found, Group, Model, Use, ASKED, AUTO, CATALOGUED, CONFIGURED};
use super::modes::permission_of;
use super::{Agent, Kind};
use crate::observe::{Observable, Publisher, Snapshot};

/// How long to wait before the backend is asked again.
const AGAIN: Duration = Duration::from_secs(5);

/// The agents, their models and what the user allows them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lineup {
    pub agents: Arc<Vec<Agent>>,
    pub found: Arc<Found>,
    /// The model that an agent's own settings name, by the agent, where it
    /// said so.
    pub configured: Arc<HashMap<String, String>>,
    /// Whether the settings allow the modes that never ask.
    pub bypass_allowed: bool,
    pub features: Features,
}

impl Lineup {
    /// The models to pick from. `listed` is what the agent `agent` said its
    /// models are in the chat that asks, if it did: they join the others.
    pub fn groups(&self, agent: &str, listed: &[(String, String)]) -> Vec<Group> {
        let routed = self.features.auto_routing;
        let had = self.found.get(agent);
        let is_new = |id: &str| had.is_none_or(|had| had.iter().all(|model| model.id != id));
        let new: Vec<_> = listed.iter().filter(|(id, _)| is_new(id)).collect();
        if new.is_empty() {
            return models::groups(&self.agents, &self.found, routed);
        }
        let tile = self.agents.iter().find(|tile| tile.spec.id == agent);
        let new = new.into_iter().map(|(id, label)| Model {
            id: id.clone(),
            label: label.clone(),
            effort: tile.map(|tile| tile.effort(id)).unwrap_or_default(),
            ..Model::default()
        });
        let mut found = (*self.found).clone();
        found.entry(agent.to_owned()).or_default().extend(new);
        models::groups(&self.agents, &found, routed)
    }

    /// The models of `agent` alone, whether or not it is in use yet.
    pub fn models_of(&self, agent: &str) -> Vec<Model> {
        match self.found.get(agent) {
            Some(found) if !found.is_empty() => {
                let usable = found.iter().filter(|model| !model.is_retired);
                usable.cloned().collect()
            }
            _ => {
                let agent = self.agents.iter().find(|one| one.spec.id == agent);
                agent.map(models::before_asking).unwrap_or_default()
            }
        }
    }

    /// The model that takes the place of `model`, a session's with `agent`, if
    /// that one is gone.
    pub fn instead_of(&self, agent: &str, model: Option<&str>) -> Option<&str> {
        // Whatever its settings name, which no list has under this ID.
        if self.leaves_it_open(agent, model) {
            return self.configured.get(agent).map(String::as_str);
        }
        match models::usable(self.found.get(agent)?, model) {
            Use::Yes => None,
            Use::Instead(model) => Some(model),
        }
    }

    /// Whether a session leaves its model to the settings of its agent, one
    /// that can say which model that is.
    pub fn leaves_it_open(&self, agent: &str, model: Option<&str>) -> bool {
        agent == "hermes-agent" && model == Some(CONFIGURED)
    }

    /// The model a session is on, as it shows: its own, or the one that takes
    /// its place.
    pub fn model_of<'a>(&'a self, agent: &str, model: Option<&'a str>) -> Option<&'a str> {
        let model = model.filter(|model| !model.is_empty());
        model.map(|own| self.instead_of(agent, model).unwrap_or(own))
    }

    /// The model that a message goes out with in place of `model`, a session's
    /// with `agent`, if that one is gone.
    ///
    /// # Errors
    ///
    /// Why nothing can go out: the model was retired, and its agent has no
    /// other.
    pub fn model_to_send(&self, agent: &str, model: Option<&str>) -> Result<Option<&str>, String> {
        let model = model.filter(|id| !id.is_empty());
        let instead = self.instead_of(agent, model);
        let listed = self.found.get(agent);
        let retired = listed
            .into_iter()
            .flatten()
            .find(|listed| listed.is_retired && instead.is_none() && Some(&*listed.id) == model);
        match retired {
            Some(retired) => Err(format!(
                "\"{}\" is no longer available — pick another model.",
                retired.label
            )),
            None => Ok(instead),
        }
    }

    /// What has `model` of `group` answer in `session` from now on.
    pub fn change_to(&self, group: &Group, model: &str, session: &Session) -> SessionChange {
        let agent = group.agent();
        let mut change = SessionChange {
            model_name: Some(model.to_owned()),
            ..SessionChange::default()
        };
        if session.tool != agent {
            change.tool = Some(agent.to_owned());
            if agent != AUTO {
                let permission = permission_of(&self.agents, agent);
                change.permission_mode = Some(permission.first_mode());
                change.sandbox = Some(None);
            }
        }
        change
    }

    /// How many tokens a chat with `agent` on `model` can hold.
    pub fn context_window(&self, agent: &str, model: Option<&str>) -> u64 {
        models::context_window(&self.agents, &self.found, agent, model)
    }
}

impl Snapshot for Lineup {
    type Change = Self;

    fn changes_to(&self, next: &Self) -> Vec<Self> {
        let same = self == next;
        (!same).then(|| next.clone()).into_iter().collect()
    }

    fn apply(&mut self, change: Self) {
        *self = change;
    }
}

/// Keeps the [`Lineup`]. Cheap to clone.
#[derive(Clone)]
pub struct AgentsVm {
    client: Client,
    kept: Arc<Mutex<Kept>>,
    lineup: Observable<Lineup>,
}

struct Kept {
    now: Lineup,
    shown: Publisher<Lineup>,
}

impl AgentsVm {
    pub fn new(client: Client) -> Self {
        let shown = Publisher::new(Lineup::default());
        let lineup = shown.observable();
        let now = Lineup::default();
        Self {
            client,
            kept: Arc::new(Mutex::new(Kept { now, shown })),
            lineup,
        }
    }

    pub fn lineup(&self) -> &Observable<Lineup> {
        &self.lineup
    }

    /// Takes what the app's catalogue and settings say.
    pub fn set(&self, agents: Vec<Agent>, bypass_allowed: bool) {
        self.change(|lineup| {
            lineup.agents = Arc::new(agents);
            lineup.bypass_allowed = bypass_allowed;
        });
    }

    /// Asks for the models of all agents and providers, and for what the
    /// backend can do, as the app starts. No agent is started for it: those
    /// that would be say what they said last.
    pub async fn preload(&self) {
        // No answer comes before someone is signed in, say.
        let features = loop {
            match self.client.features().await {
                Ok(features) => break features,
                Err(_) => tokio::time::sleep(AGAIN).await,
            }
        };
        self.change(|lineup| lineup.features = features);
        self.ask("", true).await;
    }

    /// Asks the agent `id` alone for its models.
    pub async fn discover_one(&self, id: &str) {
        let answer = self.client.agent_models(id, "", false).await;
        self.take(id, answer);
    }

    /// Asks every agent and provider for its models, for one that works in
    /// `folder`. What each says shows as it comes in.
    pub async fn discover(&self, folder: &str) {
        // Only so that the backend looks; the lists below have the news.
        let _ = self.client.check_catalog().await;
        self.ask(folder, false).await;
    }

    async fn ask(&self, folder: &str, cached: bool) {
        let providers: Vec<_> = {
            let lineup = self.lineup.snapshot();
            let on = lineup.agents.iter().filter(|agent| agent.connected);
            on.filter(|agent| agent.spec.kind == Kind::Api)
                .map(|agent| agent.spec.id.clone())
                .collect()
        };
        let providers = join_all(providers.iter().map(|id| async move {
            let answer = self.client.provider_models(id, cached).await;
            self.take(id, answer);
        }));
        let agents = CATALOGUED
            .iter()
            .map(|id| (id, false))
            .chain(ASKED.iter().map(|id| (id, cached)));
        let agents = join_all(agents.map(|(id, cached)| async move {
            let answer = self.client.agent_models(id, folder, cached).await;
            self.take(id, answer);
        }));
        futures_util::future::join(agents, providers).await;
    }

    /// Keeps what `id` said. One that said nothing keeps what it had.
    fn take(
        &self,
        id: &str,
        answer: Result<fleetify_client::protocol::ListedModels, fleetify_client::ClientError>,
    ) {
        let Ok(answer) = answer else { return };
        // An agent that wasn't asked itself doesn't know: what it said stays.
        let configured = answer.current;
        if let Some(model) = configured.filter(|id| !id.is_empty() && id != CONFIGURED) {
            self.change(|lineup| {
                Arc::make_mut(&mut lineup.configured).insert(id.to_owned(), model);
            });
        }
        if answer.models.is_empty() {
            return;
        }
        self.change(|lineup| {
            let models = models::found(&lineup.agents, id, answer.models);
            Arc::make_mut(&mut lineup.found).insert(id.to_owned(), models);
        });
    }

    fn change(&self, change: impl FnOnce(&mut Lineup)) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut kept.now);
        let next = kept.now.clone();
        kept.shown.publish(next);
    }
}
