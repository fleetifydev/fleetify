//! What the session's agent runs with, and what else it could.

use std::sync::Arc;

use fleetify_client::protocol::{Session, SessionChange};
use fleetify_viewmodel::agents::models::{self, effort_label, Routed};
use fleetify_viewmodel::agents::modes::{self, permission_of, Mode};
use fleetify_viewmodel::agents::{Agent, Group, Lineup};
use gpui::Context;

use super::Composer;
use fleetify_viewmodel::draft;
use fleetify_viewmodel::remote::run::ModeCap;

/// What the composer picks from, for the session as it is now.
#[derive(Default)]
pub(super) struct Choices {
    session: Option<Arc<Session>>,
    lineup: Lineup,
    listed: Vec<(String, String)>,
    /// What the server that it runs on lets it do.
    pub cap: Option<ModeCap>,
    /// The models, by the agent or provider they are picked in.
    pub groups: Vec<Group>,
    pub modes: Vec<Mode>,
    /// The levels of effort its model has.
    pub efforts: Vec<String>,
    /// What the last turn ran with, on "Auto".
    pub routed: Option<Routed>,
    /// The model's name.
    pub model: String,
    /// How many tokens a chat with it can hold.
    pub context_window: u64,
}

impl Choices {
    pub fn session(&self) -> Option<&Session> {
        self.session.as_deref()
    }

    /// The effort in a word: what the last turn got, where that was left open.
    pub fn effort_word(&self) -> String {
        let routed = self.routed.as_ref();
        routed.map_or_else(
            || effort_label(self.effort()).to_owned(),
            |routed| routed.effort.clone(),
        )
    }

    /// Whether the session isn't started yet.
    pub fn is_draft(&self) -> bool {
        self.session()
            .is_some_and(|session| session.id == draft::ID || session.id == draft::FLEET_ID)
    }

    pub fn is_linked(&self) -> bool {
        self.session().is_some_and(Session::is_linked)
    }

    pub fn agents(&self) -> &[Agent] {
        &self.lineup.agents
    }

    pub fn bypass_allowed(&self) -> bool {
        self.lineup.bypass_allowed
    }

    pub fn effort(&self) -> &str {
        let effort = self.session().and_then(|session| session.effort.as_deref());
        effort.filter(|effort| !effort.is_empty()).unwrap_or("high")
    }

    /// The mode the agent is in, for one with more than one.
    pub fn mode(&self) -> Option<&Mode> {
        let id = self.session().map(|session| &*session.permission_mode);
        let mode = modes::current(&self.modes, id.unwrap_or_default());
        mode.filter(|_| self.modes.len() > 1)
    }
}

fn is_same(one: &Lineup, other: &Lineup) -> bool {
    Arc::ptr_eq(&one.agents, &other.agents)
        && Arc::ptr_eq(&one.found, &other.found)
        && Arc::ptr_eq(&one.configured, &other.configured)
        && one.bypass_allowed == other.bypass_allowed
        && one.features == other.features
}

impl Composer {
    /// Takes what changed of the session, or of what there is to pick from.
    pub(super) fn look_at_choices(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let session = state.session_row(&self.session);
        let usage = state.usage();
        let servers = state.remote.read(cx).known();
        let cap = session.as_deref();
        let cap = cap.and_then(|session| ModeCap::of(session, servers));
        let turn = session.as_deref();
        let turn = turn.and_then(|session| usage.routed(session)).cloned();
        let models = self.seen.models.iter().flat_map(|listed| &listed.models);
        let listed: Vec<_> = models
            .map(|model| (model.id.clone(), model.label.clone()))
            .collect();
        let had = &self.choices;
        let is_known = super::same_arc(&had.session, &session)
            && is_same(&had.lineup, state.lineup())
            && had.cap == cap
            && had.routed.as_ref().map(|routed| &routed.turn) == turn.as_ref()
            && had.listed == listed;
        if is_known {
            return;
        }
        let lineup = state.lineup().clone();
        let agent = session.as_ref().map_or("", |session| &*session.tool);
        let kept = session.as_ref().and_then(|s| s.model_name.as_deref());
        let model = lineup.model_of(agent, kept);
        let groups = lineup.groups(agent, &listed);
        let permission = permission_of(&lineup.agents, agent);
        let modes = permission.modes();
        let is_new_agent = had.session().map(|session| &*session.tool) != Some(agent);
        // An agent that doesn't know the session's mode starts in its own.
        let mode = session.as_ref().map(|session| &*session.permission_mode);
        let is_lost = !lineup.agents.is_empty()
            && !modes.is_empty()
            && mode.is_some_and(|mode| modes.iter().all(|known| known.id != mode));
        let first = is_lost.then(|| permission.first_mode());

        if is_new_agent && lineup.leaves_it_open(agent, kept) && model == kept {
            let (agents, agent) = (state.agents.clone(), agent.to_owned());
            let runtime = state.runtime.clone();
            runtime.spawn(async move { agents.discover_one(&agent).await });
        }

        let routed = turn.map(|turn| Routed::of(&turn, &groups));
        // The room in the chat is the model's that answers.
        let (runs, on) = match &routed {
            Some(Routed { turn, .. }) => (&*turn.agent, Some(&*turn.model)),
            None => (agent, model),
        };
        self.choices = Choices {
            efforts: models::efforts(&groups, agent, model),
            model: match &routed {
                Some(routed) => routed.model.clone(),
                None => models::label(&groups, agent, model),
            },
            context_window: lineup.context_window(runs, on),
            routed,
            modes,
            cap,
            groups,
            session,
            lineup,
            listed,
        };
        if let Some(first) = first {
            self.set_mode(&first, cx);
        }
        if is_new_agent {
            self.ask_for_plugins(cx);
        }
        self.follow_branches(cx);
        self.speak(cx);
        cx.notify();
    }

    /// The commands of the plugins that the session's agent has.
    pub(super) fn ask_for_plugins(&self, cx: &mut Context<Self>) {
        // One that isn't started has only the app's own commands.
        let session = self.choices.session();
        let Some(session) = session.filter(|_| !self.choices.is_draft()) else {
            return;
        };
        let state = self.state.read(cx);
        let client = state.client.clone();
        let (id, folder, tool) = (
            session.id.clone(),
            session.project_path.clone(),
            session.tool.clone(),
        );
        let asked = state
            .runtime
            .spawn(async move { client.plugin_commands(&id, &folder, &tool).await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(plugins)) = asked.await else { return };
            let _ = this.update(cx, |this, _| this.plugins = plugins.into());
        })
        .detach();
    }

    pub(super) fn set_mode(&self, mode: &str, cx: &mut Context<Self>) {
        let change = SessionChange {
            permission_mode: Some(mode.to_owned()),
            ..SessionChange::default()
        };
        self.change(change, cx);
    }

    /// Goes to the mode after the one that is on. False for an agent with no
    /// choice of them.
    pub(super) fn next_mode(&self, cx: &mut Context<Self>) -> bool {
        let Some(mode) = self.choices.mode() else {
            return false;
        };
        let bypass = self.choices.bypass_allowed();
        let cap = self.choices.cap.as_ref();
        if let Some(next) = modes::next(&self.choices.modes, &mode.id, bypass, cap) {
            self.set_mode(&next.id, cx);
        }
        true
    }

    pub(super) fn set_effort(&self, level: &str, cx: &mut Context<Self>) {
        let change = SessionChange {
            effort: Some(level.to_owned()),
            ..SessionChange::default()
        };
        self.change(change, cx);
    }

    /// Has `model` of the group `group` answer from now on.
    pub(super) fn set_model(&self, group: &Group, model: &str, cx: &mut Context<Self>) {
        if let Some(session) = self.choices.session() {
            let change = self.choices.lineup.change_to(group, model, session);
            self.change(change, cx);
        }
    }
}
