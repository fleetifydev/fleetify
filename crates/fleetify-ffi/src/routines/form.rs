//! The form that makes a routine or changes one (`NewRoutineForm`). What is typed
//! into its fields is Swift's; the rest of what is filled in is kept here.

use std::future::poll_fn;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;

use fleetify_client::protocol::{AgentTemplate, Session};
use fleetify_desktop::config::SessionDefault;
use fleetify_host::routines::Routines;
use fleetify_viewmodel::agents::models::{self, effort_label, AUTO};
use fleetify_viewmodel::agents::{modes, Lineup};
use fleetify_viewmodel::routines::form::{
    file_name, folders, folders_found, sessions_found, sessions_of_user,
};
use fleetify_viewmodel::routines::templates::TEMPLATES;
use fleetify_viewmodel::routines::time_field::{TimePart, TimeTyping};
use fleetify_viewmodel::routines::{Routine, Schedule, Target};
use fleetify_viewmodel::sessions::list::folder_name;
use fleetify_viewmodel::sessions::Sessions;
use tokio::runtime::Handle;
use tokio::sync::{watch, Notify};

use super::{Around, ReadyMade, RoutineBook};
use crate::settings::providers::default_model::DefaultModelState;
use crate::updates::Updates;

/// How hard a model thinks for a routine that doesn't say.
const EFFORT: &str = "high";

/// What a routine is made of.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RoutineStart {
    Empty,
    /// One of [`RoutineBook::templates`].
    Template {
        name: String,
    },
    /// A ready-made agent.
    Preset {
        name: String,
    },
    /// The one with this ID, which is changed.
    Saved {
        id: String,
    },
}

/// What is typed into the form's fields.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineTyped {
    pub name: String,
    pub about: String,
    pub instructions: String,
    pub folder: String,
    /// What sessions are looked for by.
    pub query: String,
}

/// When a routine runs by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum RoutineWhen {
    Manual,
    Hourly,
    Daily,
    Weekdays,
    Weekly,
}

impl From<Schedule> for RoutineWhen {
    fn from(schedule: Schedule) -> Self {
        match schedule {
            Schedule::Manual => Self::Manual,
            Schedule::Hourly => Self::Hourly,
            Schedule::Daily => Self::Daily,
            Schedule::Weekdays => Self::Weekdays,
            Schedule::Weekly => Self::Weekly,
        }
    }
}

impl From<RoutineWhen> for Schedule {
    fn from(when: RoutineWhen) -> Self {
        match when {
            RoutineWhen::Manual => Self::Manual,
            RoutineWhen::Hourly => Self::Hourly,
            RoutineWhen::Daily => Self::Daily,
            RoutineWhen::Weekdays => Self::Weekdays,
            RoutineWhen::Weekly => Self::Weekly,
        }
    }
}

/// What an agent may do without asking.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineMode {
    pub id: String,
    pub name: String,
    pub is_on: bool,
    /// It runs commands without asking.
    pub is_loud: bool,
    /// The settings don't allow it.
    pub is_locked: bool,
}

/// A ready-made agent that a routine's own session can start as.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutinePersona {
    pub id: String,
    /// An emoji.
    pub icon: String,
    pub name: String,
    pub brief: String,
    pub is_on: bool,
}

/// A session of the user's that a routine can go on in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineResumed {
    pub id: String,
    pub title: String,
    pub agent: String,
    pub folder: String,
    pub is_on: bool,
}

/// What the form shows beside what is typed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineFormLook {
    /// There is all that a routine needs.
    pub is_ready: bool,
    /// It goes on in a session of the user's.
    pub resumes: bool,
    pub when: RoutineWhen,
    /// It runs at a time of the day.
    pub has_time: bool,
    pub uses_worktree: bool,
    /// The agent whose logo shows, its model, and how hard that thinks.
    pub agent: String,
    pub model: String,
    pub effort: Option<String>,
    pub modes: Vec<RoutineMode>,
    /// The mode that is on, if the agent has it.
    pub mode: Option<RoutineMode>,
    pub personas: Vec<RoutinePersona>,
    /// What the picked one is called.
    pub persona: Option<String>,
    /// Fleet writes the instructions better if it is asked to.
    pub has_enhancer: bool,
    /// The user has a session to go on in.
    pub has_sessions: bool,
    /// Those that are found.
    pub sessions: Vec<RoutineResumed>,
    /// The folders that fit what is typed.
    pub folders: Vec<String>,
}

/// A part of the field for the time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum RoutineTimePart {
    Hour,
    Minute,
    Half,
}

impl From<TimePart> for RoutineTimePart {
    fn from(part: TimePart) -> Self {
        match part {
            TimePart::Hour => Self::Hour,
            TimePart::Minute => Self::Minute,
            TimePart::Half => Self::Half,
        }
    }
}

impl From<RoutineTimePart> for TimePart {
    fn from(part: RoutineTimePart) -> Self {
        match part {
            RoutineTimePart::Hour => Self::Hour,
            RoutineTimePart::Minute => Self::Minute,
            RoutineTimePart::Half => Self::Half,
        }
    }
}

/// What a part of it shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineTimeLook {
    pub part: RoutineTimePart,
    pub name: String,
    pub says: String,
}

/// What came of a key in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct RoutineTimeKey {
    /// Where the keyboard goes.
    pub go_to: Option<RoutineTimePart>,
}

/// What came of having the instructions written better.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RoutineEnhanced {
    Better {
        text: String,
    },
    /// What to say where nothing better came of it.
    Says {
        says: String,
    },
}

/// The form while it is open. Look at it again after anything was picked, and
/// when [`RoutineFormChanges`] says so.
#[derive(uniffi::Object)]
pub struct RoutineForm {
    routines: Routines,
    known: Around,
    ready: watch::Sender<ReadyMade>,
    filled: Mutex<Filled>,
    runtime: Handle,
}

struct Filled {
    routine: Routine,
    time: TimeTyping,
}

/// Tells of what changes around the form.
#[derive(uniffi::Object)]
pub struct RoutineFormChanges {
    sessions: Updates<Sessions>,
    lineup: Updates<Lineup>,
    /// Held by whoever waits for the next change.
    ready: tokio::sync::Mutex<watch::Receiver<ReadyMade>>,
    closed: Notify,
}

fn of_agent(agent: &AgentTemplate) -> Routine {
    Routine {
        name: file_name(&agent.title),
        description: agent.description.clone(),
        agent_template: Some(agent.name.clone()),
        ..Routine::default()
    }
}

#[uniffi::export]
impl RoutineBook {
    /// Opens the form. Nothing where what it starts from is gone.
    pub fn write(&self, start: RoutineStart) -> Option<Arc<RoutineForm>> {
        let mut routine = match start {
            RoutineStart::Empty => Routine::default(),
            RoutineStart::Template { name } => {
                TEMPLATES.iter().find(|one| one.name == name)?.routine()
            }
            RoutineStart::Preset { name } => {
                let ready = self.ready.borrow();
                of_agent(ready.templates.iter().find(|agent| agent.name == name)?)
            }
            RoutineStart::Saved { id } => (**self.routines.known().routine(&id)?).clone(),
        };
        if routine.id.is_empty() {
            let lineup = self.known.agents.lineup().snapshot();
            routine.begin(&self.known.theirs(), &lineup);
        }
        Some(Arc::new(RoutineForm {
            routines: self.routines.clone(),
            known: self.known.clone(),
            ready: self.ready.clone(),
            filled: Mutex::new(Filled {
                time: TimeTyping::new(&routine.schedule_time),
                routine,
            }),
            runtime: self.runtime.clone(),
        }))
    }
}

impl Around {
    /// The user's sessions.
    fn theirs(&self) -> Vec<Arc<Session>> {
        let list = self.sessions.list().snapshot();
        let all = self.sessions.sessions().snapshot();
        sessions_of_user(&all.0, list.fleet.as_deref())
    }
}

#[uniffi::export]
impl RoutineForm {
    pub fn changes(&self) -> RoutineFormChanges {
        RoutineFormChanges {
            sessions: Updates::of(self.known.sessions.sessions()),
            lineup: Updates::of(self.known.agents.lineup()),
            ready: tokio::sync::Mutex::new(self.ready.subscribe()),
            closed: Notify::new(),
        }
    }

    /// The name of the routine that is changed. Nothing for a new one.
    pub fn changes_name(&self) -> Option<String> {
        let filled = self.filled();
        let is_saved = !filled.routine.id.is_empty();
        is_saved.then(|| filled.routine.name.clone())
    }

    /// The ID of the routine that is changed. Nothing for a new one.
    pub fn changes_id(&self) -> Option<String> {
        let id = self.filled().routine.id.clone();
        Some(id).filter(|id| !id.is_empty())
    }

    /// What its fields say at first.
    pub fn typed(&self) -> RoutineTyped {
        let routine = &self.filled().routine;
        RoutineTyped {
            name: routine.name.clone(),
            about: routine.description.clone(),
            instructions: routine.instructions.clone(),
            folder: routine.project_path.clone(),
            query: String::new(),
        }
    }

    pub fn look(&self, typed: RoutineTyped) -> RoutineFormLook {
        let lineup = self.known.agents.lineup().snapshot();
        let theirs = self.known.theirs();
        let ready = self.ready.borrow();
        let (query, folder) = (typed.query.clone(), typed.folder.clone());
        let routine = self.filled_in(typed);
        let agent = &*routine.provider;
        let groups = lineup.groups(agent, &[]);
        let model = Some(&*routine.model_id);
        // One that isn't on the list any more may well have some.
        let mut listed = groups.iter().flat_map(|group| &group.models);
        let is_listed = listed.any(|listed| listed.id == routine.model_id);
        let has_effort =
            agent != AUTO && (!is_listed || !models::efforts(&groups, agent, model).is_empty());
        let effort = routine.effort.as_deref().unwrap_or(EFFORT);
        let modes = modes_of(&routine, &lineup);
        let picked = routine.agent_template.as_deref();
        let personas = ready.personas.iter().map(|persona| RoutinePersona {
            is_on: picked == Some(&*persona.id),
            id: persona.id.clone(),
            icon: persona.icon.clone(),
            name: persona.name.clone(),
            brief: persona.brief.clone(),
        });
        let personas: Vec<_> = personas.filter(|_| lineup.features.personas).collect();
        let persona = picked.map(|id| {
            let persona = personas.iter().find(|persona| persona.id == id);
            persona.map_or(id, |persona| &*persona.name).to_owned()
        });
        let resumed = |session: &Arc<Session>| RoutineResumed {
            id: session.id.clone(),
            title: session.title.clone(),
            agent: session.tool.clone(),
            folder: match folder_name(&session.project_path) {
                "" => session.project_path.clone(),
                name => name.to_owned(),
            },
            is_on: routine.resume_session_id.as_ref() == Some(&session.id),
        };
        RoutineFormLook {
            is_ready: routine.is_complete(),
            resumes: routine.target == Target::Resume,
            when: routine.schedule.into(),
            has_time: routine.schedule.has_time(),
            uses_worktree: routine.use_worktree,
            model: models::label(&groups, agent, model),
            effort: has_effort.then(|| effort_label(effort).to_owned()),
            mode: modes.iter().find(|mode| mode.is_on).cloned(),
            modes,
            personas,
            persona,
            has_enhancer: lineup.features.prompt_enhancer,
            has_sessions: !theirs.is_empty(),
            sessions: sessions_found(&theirs, &query)
                .iter()
                .map(resumed)
                .collect(),
            folders: folders_found(&folders(&theirs), &folder),
            agent: routine.provider,
        }
    }

    // ── What is picked ──

    /// Has it go on in a session of the user's, or work in one of its own.
    pub fn set_resumes(&self, resumes: bool) {
        self.filled().routine.target = if resumes { Target::Resume } else { Target::New };
    }

    pub fn resume(&self, session: String) {
        self.filled().routine.resume_session_id = Some(session);
    }

    pub fn set_when(&self, when: RoutineWhen) {
        self.filled().routine.schedule = when.into();
    }

    pub fn use_worktree(&self, uses: bool) {
        self.filled().routine.use_worktree = uses;
    }

    /// Picks the mode `id`. False where the settings don't allow it.
    pub fn set_mode(&self, id: &str) -> bool {
        let lineup = self.known.agents.lineup().snapshot();
        let routine = &mut self.filled().routine;
        let modes = modes_of(routine, &lineup);
        let mode = modes.iter().find(|mode| mode.id == id);
        let is_free = mode.is_some_and(|mode| !mode.is_locked);
        if is_free {
            id.clone_into(&mut routine.permission_mode);
        }
        is_free
    }

    /// Picks a ready-made agent, or no longer.
    pub fn turn_persona(&self, id: String) {
        let picked = &mut self.filled().routine.agent_template;
        *picked = Some(id).filter(|id| picked.as_ref() != Some(id));
    }

    // ── The model, as `DefaultModel` ──

    pub fn now(&self) -> DefaultModelState {
        let picked = {
            let routine = &self.filled().routine;
            SessionDefault {
                model: Some((routine.provider.clone(), routine.model_id.clone())),
                effort: routine.effort.clone(),
            }
        };
        DefaultModelState::of(&picked, &self.known.agents.lineup().snapshot())
    }

    pub fn pick(&self, agent: &str, model: &str) {
        let lineup = self.known.agents.lineup().snapshot();
        let model = if agent == AUTO { AUTO } else { model };
        self.filled().routine.use_model(agent, model, &lineup);
    }

    pub fn pick_effort(&self, level: String) {
        self.filled().routine.effort = Some(level);
    }

    /// Asks the agents and providers again which models they have.
    pub fn refresh(&self) {
        let agents = self.known.agents.clone();
        self.runtime.spawn(async move { agents.discover("").await });
    }

    // ── The time ──

    pub fn time(&self) -> Vec<RoutineTimeLook> {
        let time = &self.filled().time;
        let parts = TimePart::ALL.map(|part| RoutineTimeLook {
            part: part.into(),
            name: part.name().to_owned(),
            says: time.says(part),
        });
        parts.into()
    }

    /// Hears a key in a part of the time: "up", "down", "left", "right", or what
    /// it writes. Nothing for one that means nothing there.
    pub fn press(&self, part: RoutineTimePart, key: &str) -> Option<RoutineTimeKey> {
        let Filled { routine, time } = &mut *self.filled();
        let typed = time.press(part.into(), key)?;
        routine.schedule_time = time.time();
        Some(RoutineTimeKey {
            go_to: typed.go_to.map(Into::into),
        })
    }

    // ── What is done ──

    /// Has an agent write the instructions better.
    pub async fn enhance(&self, text: String) -> RoutineEnhanced {
        let routines = self.routines.clone();
        let written = self
            .runtime
            .spawn(async move { routines.enhance(&text).await });
        match written.await {
            Ok(Ok(text)) => RoutineEnhanced::Better { text },
            Ok(Err(says)) => RoutineEnhanced::Says { says: says.into() },
            Err(_) => RoutineEnhanced::Says {
                says: "Enhance unavailable, try again".into(),
            },
        }
    }

    /// Saves the routine. A new one that runs by itself begins at once. False
    /// while something is missing.
    pub fn save(&self, typed: RoutineTyped) -> bool {
        let routine = self.filled_in(typed);
        let is_ready = routine.is_complete();
        if is_ready {
            self.routines.save(routine.tidied());
        }
        is_ready
    }
}

impl RoutineForm {
    fn filled(&self) -> MutexGuard<'_, Filled> {
        self.filled.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The routine with what is typed.
    fn filled_in(&self, typed: RoutineTyped) -> Routine {
        Routine {
            name: typed.name,
            description: typed.about,
            instructions: typed.instructions,
            project_path: typed.folder,
            ..self.filled().routine.clone()
        }
    }
}

fn modes_of(routine: &Routine, lineup: &Lineup) -> Vec<RoutineMode> {
    let all = modes::permission_of(&lineup.agents, &routine.provider).modes();
    let now = modes::current(&all, &routine.permission_mode).map(|mode| mode.id.clone());
    let all = all.iter().map(|mode| {
        let is_on = now.as_ref() == Some(&mode.id);
        RoutineMode {
            id: mode.id.clone(),
            name: mode.label.clone(),
            is_on,
            is_loud: modes::is_loud(&mode.id),
            is_locked: !is_on && !modes::is_allowed(&mode.id, lineup.bypass_allowed),
        }
    });
    all.collect()
}

#[uniffi::export]
impl RoutineFormChanges {
    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut ready = self.ready.lock().await;
        let around = poll_fn(|cx| {
            let polled = [self.sessions.drain(cx), self.lineup.drain(cx)];
            if polled.contains(&None) {
                Poll::Ready(false)
            } else if polled.contains(&Some(true)) {
                Poll::Ready(true)
            } else {
                Poll::Pending
            }
        });
        tokio::select! {
            () = self.closed.notified() => false,
            changed = ready.changed() => changed.is_ok(),
            goes_on = around => goes_on,
        }
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.sessions.close();
        self.lineup.close();
        self.closed.notify_one();
    }
}
