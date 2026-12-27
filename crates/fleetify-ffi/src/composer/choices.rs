//! What the session's agent runs with, and what else it could.

use std::sync::Arc;

use fleetify_client::protocol::{Session, SessionChange};
use fleetify_viewmodel::agents::models::{self, effort_label, group_of, step_effort, Routed, AUTO};
use fleetify_viewmodel::agents::modes::{self, permission_of, Mode};
use fleetify_viewmodel::agents::reach;
use fleetify_viewmodel::agents::{Group, Lineup, Model};
use fleetify_viewmodel::remote::run::ModeCap;

use super::state::{
    ComposerChoices, ComposerRouted, EffortChoice, ModeChoice, ModelChoice, ModelGroup,
};
use super::{same, Came, Composer, Now};

/// What the composer picks from, for the session as it is now.
#[derive(Default)]
pub(super) struct Choices {
    session: Option<Arc<Session>>,
    lineup: Lineup,
    /// The models that the agent lists as it runs.
    listed: Vec<(String, String)>,
    groups: Vec<Group>,
    modes: Vec<Mode>,
    /// What the server that it runs on lets it do.
    cap: Option<ModeCap>,
    /// The levels of effort its model has.
    efforts: Vec<String>,
    /// What the last turn ran with, on "Auto".
    routed: Option<Routed>,
    /// The model's name.
    model: String,
    /// How many tokens a chat with it can hold.
    pub context_window: u64,
}

impl Choices {
    pub fn session(&self) -> Option<&Session> {
        self.session.as_deref()
    }

    pub fn lineup(&self) -> &Lineup {
        &self.lineup
    }

    pub fn is_linked(&self) -> bool {
        self.session().is_some_and(Session::is_linked)
    }

    fn effort(&self) -> &str {
        let effort = self.session().and_then(|session| session.effort.as_deref());
        effort.filter(|effort| !effort.is_empty()).unwrap_or("high")
    }

    /// The mode the agent is in, for one with more than one.
    fn mode(&self) -> Option<&Mode> {
        let id = self.session().map(|session| &*session.permission_mode);
        let mode = modes::current(&self.modes, id.unwrap_or_default());
        mode.filter(|_| self.modes.len() > 1)
    }

    fn mode_choice(&self, mode: &Mode) -> ModeChoice {
        let is_on = self.mode().is_some_and(|on| on.id == mode.id);
        ModeChoice {
            id: mode.id.clone(),
            label: mode.label.clone(),
            word: mode.word().into_owned(),
            short: mode.short().into_owned(),
            tone: mode.tone(),
            is_on,
            lock: modes::lock(mode, self.lineup.bypass_allowed, self.cap.as_ref())
                .filter(|_| !is_on),
        }
    }

    fn group(&self, group: &Group, session: &Session) -> ModelGroup {
        let lock = group.lock(session).map(str::to_owned);
        let is_here = session.tool == group.agent();
        let on = session.model_name.as_deref().filter(|_| is_here);
        let model = |model: &Model| ModelChoice {
            id: model.id.clone(),
            label: model.label.clone(),
            window: model.window.clone(),
            is_on: on == Some(&*model.id),
            lock: if model.is_retired {
                Some("Retired — no longer available".to_owned())
            } else {
                lock.clone()
            },
        };
        let how = || {
            let says = group.subtitle.clone();
            says.unwrap_or_else(|| "Picks the best model for each message.".to_owned())
        };
        ModelGroup {
            id: group.id.clone(),
            label: group.label.clone(),
            agent: group.agent().to_owned(),
            picks_itself: (group.id == AUTO).then(how),
            models: group.models.iter().map(model).collect(),
            lock,
        }
    }
}

impl Now {
    /// Takes what changed of the session, or of what there is to pick from.
    pub(super) fn look_at_choices(&mut self) {
        let links = &self.links;
        self.servers.clone_from(&links.servers.borrow());
        self.sessions = links.sessions.sessions().snapshot();
        let lineup = links.agents.lineup().snapshot();
        let own = links.map.as_ref().map(|map| &map.own);
        let session = match (&links.draft, own) {
            (Some(draft), _) => Some(draft.session(&lineup)),
            (None, Some(own)) if self.is_new_fleet() => own.session(&lineup),
            (None, _) => {
                let id = links.chat.session_id();
                let mut sessions = self.sessions.0.iter();
                sessions.find(|session| session.id == id).cloned()
            }
        };
        let usage = links.chats.usage().snapshot();
        let cap = {
            let known = links.remote.watch();
            let known = known.borrow();
            let session = session.as_deref();
            session.and_then(|session| ModeCap::of(session, &known.servers))
        };
        let turn = session.as_deref();
        let turn = turn.and_then(|session| usage.routed(session)).cloned();
        let models = self.seen.models.iter().flat_map(|listed| &listed.models);
        let listed: Vec<_> = models
            .map(|model| (model.id.clone(), model.label.clone()))
            .collect();
        let had = &self.choices;
        let is_known = same(had.session.as_ref(), session.as_ref())
            && had.cap == cap
            && had.routed.as_ref().map(|routed| &routed.turn) == turn.as_ref()
            && had.lineup == lineup
            && had.listed == listed
            && self.choices_number > 0;
        if is_known {
            return;
        }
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
            let (agents, agent) = (links.agents.clone(), agent.to_owned());
            links
                .runtime
                .spawn(async move { agents.discover_one(&agent).await });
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
        self.choices_number += 1;
        if let Some(first) = first {
            self.set_mode(&first);
        }
        if is_new_agent {
            self.ask_for_plugins();
        }
        self.follow_branches();
    }

    /// The commands of the plugins that the session's agent has.
    fn ask_for_plugins(&self) {
        // One that isn't started has only the app's own commands.
        let session = self.session();
        let Some(session) = session.filter(|_| !self.is_draft()) else {
            return;
        };
        let (id, folder, tool) = (
            session.id.clone(),
            session.project_path.clone(),
            session.tool.clone(),
        );
        let (client, door) = (self.links.client.clone(), self.door.clone());
        self.links.runtime.spawn(async move {
            if let Ok(plugins) = client.plugin_commands(&id, &folder, &tool).await {
                door.leave(Came::Plugins(plugins));
            }
        });
    }

    /// Changes how the session's agent runs. What changes nothing isn't sent.
    pub(super) fn change(&self, change: SessionChange) {
        let Some(session) = self.session() else {
            return;
        };
        let mut changed = session.clone();
        change.apply(&mut changed);
        if changed == *session {
            return;
        }
        if let Some(draft) = &self.links.draft {
            return draft.change(&change);
        }
        if let Some(map) = self.links.map.as_ref().filter(|_| self.is_new_fleet()) {
            return map.own.change(&change);
        }
        let done = self.links.chat.set_up(change);
        self.links.runtime.spawn(async move {
            if let Err(error) = done.await {
                tracing::warn!(%error, "couldn't change how a session runs");
            }
        });
    }

    pub(super) fn set_mode(&self, mode: &str) {
        self.change(SessionChange {
            permission_mode: Some(mode.to_owned()),
            ..SessionChange::default()
        });
    }

    /// Goes to the mode after the one that is on. False for an agent with no
    /// choice of them.
    pub(super) fn next_mode(&self) -> bool {
        let choices = &self.choices;
        let Some(mode) = choices.mode() else {
            return false;
        };
        let (bypass, cap) = (choices.lineup.bypass_allowed, choices.cap.as_ref());
        if let Some(next) = modes::next(&choices.modes, &mode.id, bypass, cap) {
            self.set_mode(&next.id);
        }
        true
    }

    fn set_rules(&self, rules: String) {
        self.change(SessionChange {
            tool_overrides: Some(rules),
            ..SessionChange::default()
        });
    }

    pub(super) fn set_effort(&self, level: &str) {
        self.change(SessionChange {
            effort: Some(level.to_owned()),
            ..SessionChange::default()
        });
    }

    pub(super) fn turn_effort(&self, up: bool) {
        let choices = &self.choices;
        // What the last turn got shows then, not what would change.
        if choices.routed.is_some() {
            return;
        }
        if let Some(next) = step_effort(&choices.efforts, choices.effort(), up) {
            self.set_effort(next);
        }
    }

    pub(super) fn set_model(&self, group: &str, model: &str) {
        let mut groups = self.choices.groups.iter();
        let group = groups.find(|known| known.id == group);
        if let (Some(group), Some(session)) = (group, self.session()) {
            self.change(self.choices.lineup.change_to(group, model, session));
        }
    }

    pub(super) fn refresh_models(&self) {
        if let Some(session) = self.session() {
            let (agents, folder) = (self.links.agents.clone(), session.project_path.clone());
            self.links
                .runtime
                .spawn(async move { agents.discover(&folder).await });
        }
    }

    pub(super) fn shown_choices(&self) -> ComposerChoices {
        let choices = &self.choices;
        let session = self.session();
        let effort = choices.effort();
        let groups = session.map(|session| {
            let groups = choices.groups.iter();
            groups.map(|group| choices.group(group, session)).collect()
        });
        let on = session.and_then(|session| {
            group_of(
                &choices.groups,
                &session.tool,
                session.model_name.as_deref(),
            )
        });
        let levels = choices.efforts.iter();
        // Fleet itself runs nothing.
        let agents = session.filter(|_| self.links.map.is_none());
        ComposerChoices {
            model: choices.model.clone(),
            effort: match &choices.routed {
                Some(routed) => routed.effort.clone(),
                None => effort_label(effort).to_owned(),
            },
            picked_effort: effort_label(effort).to_owned(),
            routed: choices.routed.as_ref().map(|routed| ComposerRouted {
                agent: routed.turn.agent.clone(),
                title: routed.title.clone(),
            }),
            mode: choices.mode().map(|mode| choices.mode_choice(mode)),
            groups: groups.unwrap_or_default(),
            group: on.map(|group| group.id.clone()),
            modes_note: modes::note(choices.cap.as_ref()),
            sandbox: agents.and_then(|session| reach::sandbox(&choices.lineup.agents, session)),
            tool_rules: agents
                .and_then(|session| reach::tool_rules(&choices.lineup.agents, session)),
            modes: choices
                .modes
                .iter()
                .map(|mode| choices.mode_choice(mode))
                .collect(),
            efforts: levels
                .map(|level| EffortChoice {
                    id: level.clone(),
                    label: effort_label(level).to_owned(),
                    is_on: *level == *effort,
                })
                .collect(),
            has_enhancer: choices.lineup.features.prompt_enhancer,
            is_linked: choices.is_linked(),
            has_folder: self.links.map.is_none()
                && session.is_some_and(|session| !session.project_path.is_empty()),
        }
    }
}

#[uniffi::export]
impl Composer {
    /// Sets what the agent's commands can reach.
    pub fn set_sandbox(&self, id: String) {
        self.now().change(SessionChange {
            sandbox: Some(Some(id)),
            ..SessionChange::default()
        });
    }

    /// Switches the sandbox of an agent on or off that has no more of it.
    pub fn turn_sandbox(&self) {
        let turned = {
            let now = self.now();
            let session = now.session();
            let sandbox =
                session.and_then(|session| reach::sandbox(&now.choices.lineup.agents, session));
            sandbox.and_then(|sandbox| sandbox.turned())
        };
        if let Some(turned) = turned {
            self.set_sandbox(turned.to_owned());
        }
    }

    /// Sets the rule for one of the agent's tools, or leaves that to the agent.
    pub fn set_tool_rule(&self, tool: &str, decision: Option<String>) {
        let now = self.now();
        if let Some(session) = now.session() {
            let had = session.tool_overrides.as_deref();
            now.set_rules(reach::with_rule(had, tool, decision.as_deref()));
        }
    }

    pub fn reset_tool_rules(&self) {
        self.now().set_rules(reach::NO_RULES.to_owned());
    }
}
