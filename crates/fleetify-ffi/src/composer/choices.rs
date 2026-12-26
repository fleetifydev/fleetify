//! What the session's agent runs with, and what else it could.

use std::sync::Arc;

use fleetify_client::protocol::{Session, SessionChange};
use fleetify_viewmodel::agents::models::{self, effort_label, group_of, step_effort, AUTO};
use fleetify_viewmodel::agents::modes::{self, is_allowed, permission_of, Mode};
use fleetify_viewmodel::agents::{Group, Lineup, Model};
use fleetify_viewmodel::chat::branches::{cut_in_the_middle, place, Branch, Git, Place};

use super::state::{
    ComposerChoices, EffortChoice, ModeChoice, ModelChoice, ModelGroup, WorkBranch, WorkPlace,
};
use super::{same, Came, Now};

/// How many letters of a branch show.
const LETTERS: usize = 32;

/// What the composer picks from, for the session as it is now.
#[derive(Default)]
pub(super) struct Choices {
    session: Option<Arc<Session>>,
    lineup: Lineup,
    /// The models that the agent lists as it runs.
    listed: Vec<(String, String)>,
    groups: Vec<Group>,
    modes: Vec<Mode>,
    /// The levels of effort its model has.
    efforts: Vec<String>,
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
            is_locked: !is_on && !is_allowed(&mode.id, self.lineup.bypass_allowed),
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
        let models = self.seen.models.iter().flat_map(|listed| &listed.models);
        let listed: Vec<_> = models
            .map(|model| (model.id.clone(), model.label.clone()))
            .collect();
        let had = &self.choices;
        let is_known = same(had.session.as_ref(), session.as_ref())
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

        let had_folder = self.folder();
        self.choices = Choices {
            efforts: models::efforts(&groups, agent, model),
            model: models::label(&groups, agent, model),
            context_window: lineup.context_window(agent, model),
            modes,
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
        if self.folder() != had_folder {
            if self.links.draft.is_some() {
                // What git said was of the folder before.
                self.git = Git::default();
            }
            self.door.asks_git.notify_one();
        }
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
        if let Some(next) = modes::next(&choices.modes, &mode.id, choices.lineup.bypass_allowed) {
            self.set_mode(&next.id);
        }
        true
    }

    pub(super) fn set_effort(&self, level: &str) {
        self.change(SessionChange {
            effort: Some(level.to_owned()),
            ..SessionChange::default()
        });
    }

    pub(super) fn turn_effort(&self, up: bool) {
        let choices = &self.choices;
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
        ComposerChoices {
            model: choices.model.clone(),
            effort: effort_label(effort).to_owned(),
            mode: choices.mode().map(|mode| choices.mode_choice(mode)),
            groups: groups.unwrap_or_default(),
            group: on.map(|group| group.id.clone()),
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

    /// The branches the session works on.
    pub(super) fn place(&self) -> Option<WorkPlace> {
        let session = self.session().filter(|_| self.links.map.is_none())?;
        let shown = |branch: Branch| WorkBranch {
            short: cut_in_the_middle(&branch.name, LETTERS),
            name: branch.name,
            is_faint: branch.is_faint,
        };
        let (own, base) = match place(session, &self.git)? {
            Place::Base(base) => (None, base),
            Place::Own { branch, base } => (Some(branch), base),
        };
        let worktree = session.worktree_path.as_deref();
        Some(WorkPlace {
            own: own.map(shown),
            base: shown(base),
            is_worktree: worktree.is_some_and(|folder| !folder.is_empty()),
        })
    }
}
