//! The routines (`workflows/WorkflowsPage.tsx`): tasks that agents do again and
//! again, and what became of them. The shared core runs them; here is what Swift
//! sees of it.

mod form;
mod run;

use std::future::poll_fn;
use std::sync::Arc;
use std::task::Poll;
use std::time::{SystemTime, UNIX_EPOCH};

use fleetify_client::protocol::{AgentTemplate, Persona, Session};
use fleetify_desktop::system::local_offset;
use fleetify_host::routines::Routines;
use fleetify_viewmodel::agents::{AgentsVm, Lineup};
use fleetify_viewmodel::routines::facts::{last_was, of_session, Chip, Facts, Tint, LATEST};
use fleetify_viewmodel::routines::form::last_used;
use fleetify_viewmodel::routines::templates::TEMPLATES;
use fleetify_viewmodel::routines::{
    labels, upcoming, Book, Routine, Run, Schedule, Status, Target,
};
use fleetify_viewmodel::sessions::list::folder_name;
use fleetify_viewmodel::sessions::{SessionListVm, Sessions};
use tokio::runtime::Handle;
use tokio::sync::{watch, Mutex, Notify};

pub use self::form::{
    RoutineEnhanced, RoutineForm, RoutineFormChanges, RoutineFormLook, RoutineMode, RoutinePersona,
    RoutineResumed, RoutineStart, RoutineTimeKey, RoutineTimeLook, RoutineTimePart, RoutineTyped,
    RoutineWhen,
};
pub use self::run::{
    RoutineRunLook, RoutineRunMessage, RoutineRunPage, RoutineRunPart, RoutineRunShown,
};
use crate::updates::Updates;
use crate::Core;

/// The colours of a small sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RoutineTint {
    Neutral,
    Blue,
    Purple,
    Orange,
    Yellow,
}

/// A small sign.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineChip {
    pub tint: RoutineTint,
    pub says: String,
    /// It goes on right now.
    pub is_live: bool,
}

impl From<Chip> for RoutineChip {
    fn from(chip: Chip) -> Self {
        let tint = match chip.tint {
            Tint::Neutral => RoutineTint::Neutral,
            Tint::Blue => RoutineTint::Blue,
            Tint::Purple => RoutineTint::Purple,
            Tint::Orange => RoutineTint::Orange,
            Tint::Yellow => RoutineTint::Yellow,
        };
        Self {
            tint,
            says: chip.says,
            is_live: chip.is_live,
        }
    }
}

/// How a run stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RoutineStanding {
    Running,
    /// Its agent waits for a permission or an answer.
    NeedsUser,
    Ok,
    Error,
}

/// One time that a routine ran.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineRunRow {
    pub id: String,
    /// The routine's.
    pub name: String,
    /// Nobody knows that of a session that is gone.
    pub agent: Option<String>,
    pub standing: RoutineStanding,
    /// How it stands in words, or why it failed.
    pub says: String,
    pub took: Option<String>,
    pub when: String,
    /// What its agent said last.
    pub told: Option<String>,
    /// How many tools that used.
    pub did: Option<String>,
}

/// The runs of one routine.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineGroup {
    pub id: String,
    pub name: String,
    pub agent: Option<String>,
    /// How many of them run, went well and failed.
    pub running: u32,
    pub ok: u32,
    pub failed: u32,
    pub runs: Vec<RoutineRunRow>,
}

/// A routine in the list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineCard {
    pub id: String,
    pub name: String,
    pub about: Option<String>,
    pub agent: String,
    pub model: String,
    /// The folder it works in, and the session it goes on with.
    pub place: String,
    pub chips: Vec<RoutineChip>,
    /// It runs by itself.
    pub is_on: bool,
    /// The run that goes on right now.
    pub live_run: Option<String>,
    pub schedule: String,
    /// It never runs by itself.
    pub is_event: bool,
    /// Which of its last runs went well, the oldest first.
    pub latest: Vec<bool>,
    /// How many there are of them, with the one that runs, and at the most.
    pub latest_count: String,
    /// How many of them went well, in percent.
    pub success: Option<u32>,
    pub success_of: String,
    pub next: String,
}

/// All that the page's lists show.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutinesLook {
    /// How many routines there are, whatever is looked for.
    pub count: u32,
    pub cards: Vec<RoutineCard>,
    /// The latest runs, by routine.
    pub groups: Vec<RoutineGroup>,
    /// All of them, the newest first.
    pub log: Vec<RoutineRunRow>,
    /// The ready-made agents that a routine can be made with.
    pub presets: Vec<RoutinePreset>,
}

/// A ready-made agent.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutinePreset {
    pub name: String,
    pub title: String,
    pub about: String,
}

/// What a routine can start from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineTemplate {
    pub emoji: String,
    pub name: String,
    pub about: String,
    pub schedule: Option<String>,
    pub trigger: Option<String>,
    pub works_with: Option<String>,
}

/// A line of what a routine works with.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineFact {
    pub name: String,
    pub value: String,
    /// The agent whose logo stands before it.
    pub agent: Option<String>,
    /// It is a path, or the like.
    pub is_code: bool,
}

impl RoutineFact {
    fn new(name: &str, value: impl Into<String>) -> Self {
        Self {
            name: name.to_owned(),
            value: value.into(),
            agent: None,
            is_code: false,
        }
    }

    fn code(name: &str, value: &str) -> Option<Self> {
        let is_there = !value.is_empty();
        is_there.then(|| Self {
            is_code: true,
            ..Self::new(name, value)
        })
    }
}

/// The user's session that a routine works in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineSession {
    pub id: String,
    pub title: String,
    pub agent: String,
    pub stands: RoutineChip,
}

/// Where a routine works.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutinePlace {
    /// In a session of the user's, not in one of its own.
    pub resumes: bool,
    /// That session, while it is there.
    pub session: Option<RoutineSession>,
    pub facts: Vec<RoutineFact>,
}

/// When a routine runs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineUpcoming {
    pub at: String,
    /// How long that is from now.
    pub left: String,
}

/// A routine on its own page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineLook {
    /// As in the list.
    pub card: RoutineCard,
    pub description: String,
    pub folder: String,
    pub total: u32,
    pub since: String,
    pub average: Option<String>,
    pub last: Option<String>,
    /// How that run stands.
    pub last_was: String,
    pub instructions: String,
    pub letters: u32,
    pub words: u32,
    pub place: RoutinePlace,
    pub upcoming: Vec<RoutineUpcoming>,
    /// The latest runs.
    pub runs: Vec<RoutineRunRow>,
}

/// A routine that the page of a run leads back to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoutineLead {
    pub id: String,
    pub name: String,
}

/// The ready-made agents, once they are read.
#[derive(Default)]
struct ReadyMade {
    templates: Vec<AgentTemplate>,
    personas: Vec<Persona>,
}

/// The routines, while the user is on their page. Swift has it
/// [`look`](RoutineBook::look) after each [`next`](RoutineBook::next), and from
/// time to time: it says how long ago things were.
#[derive(uniffi::Object)]
pub struct RoutineBook {
    routines: Routines,
    known: Around,
    ready: watch::Sender<ReadyMade>,
    /// Held by whoever waits for the next change.
    changes: Mutex<(watch::Receiver<Arc<Book>>, watch::Receiver<ReadyMade>)>,
    sessions: Updates<Sessions>,
    lineup: Updates<Lineup>,
    closed: Notify,
    runtime: Handle,
}

/// What the routines name that isn't theirs.
#[derive(Clone)]
struct Around {
    sessions: SessionListVm,
    agents: AgentsVm,
}

impl Around {
    fn of(core: &Core) -> Self {
        let models = &core.view_models;
        Self {
            sessions: models.sessions.clone(),
            agents: models.agents.clone(),
        }
    }

    /// What is drawn at one moment.
    fn scene<'a>(&self, book: &'a Book, personas: &'a [Persona]) -> Scene<'a> {
        Scene {
            book,
            personas,
            sessions: self.sessions.sessions().snapshot(),
            lineup: self.agents.lineup().snapshot(),
            now: now(),
        }
    }
}

struct Scene<'a> {
    book: &'a Book,
    personas: &'a [Persona],
    sessions: Sessions,
    lineup: Lineup,
    now: i64,
}

/// In Unix milliseconds.
pub(crate) fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    i64::try_from(since.unwrap_or_default().as_millis()).unwrap_or(i64::MAX)
}

fn count(of: usize) -> u32 {
    u32::try_from(of).unwrap_or(u32::MAX)
}

impl Scene<'_> {
    fn past(&self, at: i64) -> String {
        labels::past(at, self.now, local_offset)
    }

    fn session(&self, id: &str) -> Option<Arc<Session>> {
        let mut all = self.sessions.0.iter();
        all.find(|session| session.id == id).cloned()
    }

    fn facts(&self, routine: &Routine) -> Facts {
        Facts::of(routine, self.personas, &self.lineup, |id| self.session(id))
    }

    fn agent_name(&self, agent: &str) -> String {
        let groups = self.lineup.groups(agent, &[]);
        let group = groups.iter().find(|group| group.agent() == agent);
        group.map_or_else(|| agent.to_owned(), |group| group.label.clone())
    }

    fn run(&self, run: &Run) -> RoutineRunRow {
        let routine = self.book.routine(&run.routine_id);
        let told = run.outcome.as_ref();
        RoutineRunRow {
            id: run.id.clone(),
            name: routine.map_or_else(String::new, |routine| routine.name.clone()),
            agent: routine.and_then(|routine| routine.agent(|id| self.session(id))),
            standing: match run.status {
                Status::Running if run.needs_user => RoutineStanding::NeedsUser,
                Status::Running => RoutineStanding::Running,
                Status::Ok => RoutineStanding::Ok,
                Status::Error => RoutineStanding::Error,
            },
            says: run.status_label().to_owned(),
            took: run.took().map(labels::duration),
            when: self.past(run.started_at),
            told: told
                .map(|told| told.text.clone())
                .filter(|text| !text.is_empty()),
            did: told.and_then(fleetify_viewmodel::routines::Outcome::did),
        }
    }

    fn group(&self, routine: &Routine) -> Option<RoutineGroup> {
        let runs: Vec<_> = self.book.runs_of(&routine.id).take(LATEST).collect();
        let of = |status| count(runs.iter().filter(|run| run.status == status).count());
        (!runs.is_empty()).then(|| RoutineGroup {
            id: routine.id.clone(),
            name: routine.name.clone(),
            agent: routine.agent(|id| self.session(id)),
            running: of(Status::Running),
            ok: of(Status::Ok),
            failed: of(Status::Error),
            runs: runs.iter().map(|run| self.run(run)).collect(),
        })
    }

    fn card(&self, routine: &Routine, facts: &Facts) -> RoutineCard {
        let latest: Vec<_> = self.book.runs_of(&routine.id).take(LATEST).collect();
        let done = latest.iter().rev().filter(|run| !run.is_running());
        let done: Vec<_> = done.map(|run| run.status == Status::Ok).collect();
        let session = facts.session.as_ref();
        let resumes = session.map(|session| format!("resumes {}", session.title));
        let place = [folder_name(&facts.folder).to_owned()];
        let place = place.into_iter().chain(resumes);
        let place: Vec<_> = place.filter(|part| !part.is_empty()).collect();
        let live = self.book.live_run(&routine.id);
        let chips = facts.chips(routine, self.book);
        RoutineCard {
            id: routine.id.clone(),
            name: routine.name.clone(),
            about: routine.about(),
            agent: facts.agent.clone(),
            model: facts.model.clone(),
            place: place.join(" · "),
            chips: chips.into_iter().map(Into::into).collect(),
            is_on: routine.is_enabled,
            live_run: live.map(|run| run.id.clone()),
            schedule: labels::schedule(routine.schedule, &routine.schedule_time),
            is_event: routine.schedule == Schedule::Manual,
            latest_count: format!("{}/{LATEST}", latest.len()),
            success: self.book.success(&routine.id, LATEST).map(count),
            success_of: match done.len() {
                0 => "no runs".to_owned(),
                1 => "1 run".to_owned(),
                many => format!("{many} runs"),
            },
            latest: done,
            next: labels::next(routine, self.now, local_offset),
        }
    }

    /// Where a routine works.
    fn place(&self, routine: &Routine, facts: &Facts) -> RoutinePlace {
        let provider = |agent: &str| RoutineFact {
            agent: Some(agent.to_owned()),
            ..RoutineFact::new("Provider", self.agent_name(agent))
        };
        if routine.target == Target::New {
            let path = &*routine.project_path;
            let mut all = vec![
                provider(&routine.provider),
                RoutineFact::new("Model", &*facts.model),
            ];
            all.extend(RoutineFact::code("Project", folder_name(path)));
            all.extend(RoutineFact::code("Path", path));
            let worktree = if routine.use_worktree { "Yes" } else { "No" };
            all.push(RoutineFact::new("Worktree", worktree));
            let persona = facts.persona.as_deref();
            all.extend(persona.map(|agent| RoutineFact::new("Agent", agent)));
            return RoutinePlace {
                resumes: false,
                session: None,
                facts: all,
            };
        }
        let mut all = Vec::new();
        if let Some(session) = &facts.session {
            let folder = folder_name(&session.project_path);
            all.extend(RoutineFact::code("Project", folder));
            all.push(provider(&session.tool));
            let branch = session.worktree_branch.as_deref();
            all.extend(branch.and_then(|branch| RoutineFact::code("Branch", branch)));
            let used = last_used(session);
            all.extend(used.map(|at| RoutineFact::new("Last active", self.past(at))));
        }
        RoutinePlace {
            resumes: true,
            session: facts.session.as_ref().map(|session| RoutineSession {
                id: session.id.clone(),
                title: session.title.clone(),
                agent: session.tool.clone(),
                stands: of_session(&session.status).into(),
            }),
            facts: all,
        }
    }

    fn routine(&self, routine: &Routine) -> RoutineLook {
        let facts = self.facts(routine);
        let runs: Vec<_> = self.book.runs_of(&routine.id).collect();
        let last = runs.first().map(|run| &***run);
        let coming = upcoming(routine, self.now, local_offset);
        let coming = coming.into_iter().map(|at| RoutineUpcoming {
            at: labels::moment(at, local_offset),
            left: labels::until(at, self.now, local_offset),
        });
        let told = &routine.instructions;
        RoutineLook {
            card: self.card(routine, &facts),
            description: routine.description.clone(),
            folder: folder_name(&facts.folder).to_owned(),
            total: count(runs.len()),
            since: format!("since {}", self.past(routine.created_at)),
            average: self.book.average(&routine.id).map(labels::duration),
            last: last.map(|run| self.past(run.started_at)),
            last_was: last_was(last).to_owned(),
            instructions: told.clone(),
            letters: count(told.encode_utf16().count()),
            words: count(told.split_whitespace().count()),
            place: self.place(routine, &facts),
            upcoming: coming.collect(),
            runs: runs.iter().take(LATEST).map(|run| self.run(run)).collect(),
        }
    }
}

#[uniffi::export]
impl Core {
    /// Opens the page of the routines.
    pub fn routines(&self) -> RoutineBook {
        let ready = watch::Sender::default();
        let known = Around::of(self);
        let (client, tell) = (self.link.client().clone(), ready.clone());
        let has_personas = known.agents.lineup().snapshot().features.personas;
        self.link.handle().spawn(async move {
            let (templates, personas) = tokio::join!(client.agent_templates(), async {
                if has_personas {
                    client.personas().await
                } else {
                    Ok(Vec::new())
                }
            });
            let failed = [templates.as_ref().err(), personas.as_ref().err()];
            for error in failed.into_iter().flatten() {
                tracing::warn!(%error, "the ready-made agents couldn't be read");
            }
            tell.send_replace(ReadyMade {
                templates: templates.unwrap_or_default(),
                personas: personas.unwrap_or_default(),
            });
        });
        RoutineBook {
            changes: Mutex::new((self.routines.book(), ready.subscribe())),
            sessions: Updates::of(known.sessions.sessions()),
            lineup: Updates::of(known.agents.lineup()),
            routines: self.routines.clone(),
            known,
            ready,
            closed: Notify::new(),
            runtime: self.link.handle().clone(),
        }
    }
}

#[uniffi::export]
impl RoutineBook {
    /// Returns when there may be something new to look at: true, or false once
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        let mut changes = self.changes.lock().await;
        let (book, ready) = &mut *changes;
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
            changed = book.changed() => changed.is_ok(),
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

    /// The lists. Of the routines those with `query` in them.
    pub fn look(&self, query: &str) -> RoutinesLook {
        let book = self.routines.known();
        let ready = self.ready.borrow();
        let scene = self.known.scene(&book, &ready.personas);
        let cards = book.found(query).into_iter();
        let cards = cards.map(|routine| scene.card(routine, &scene.facts(routine)));
        let groups = book.routines.iter();
        // Without the ready-made roles, the agents made of them go too.
        let has_personas = scene.lineup.features.personas;
        let presets = ready.templates.iter();
        let presets = presets.filter(|agent| has_personas || agent.plugin != "builtin");
        let presets = presets.map(|agent| RoutinePreset {
            name: agent.name.clone(),
            title: agent.title.clone(),
            about: agent.description.clone(),
        });
        RoutinesLook {
            count: count(book.routines.len()),
            cards: cards.collect(),
            groups: groups.filter_map(|routine| scene.group(routine)).collect(),
            log: book.runs.iter().map(|run| scene.run(run)).collect(),
            presets: presets.collect(),
        }
    }

    /// The page of a routine, while there is one with this ID.
    pub fn routine(&self, id: &str) -> Option<RoutineLook> {
        let book = self.routines.known();
        let ready = self.ready.borrow();
        let scene = self.known.scene(&book, &ready.personas);
        Some(scene.routine(book.routine(id)?))
    }

    /// The routines to start from.
    pub fn templates(&self) -> Vec<RoutineTemplate> {
        let all = TEMPLATES.iter().map(|template| RoutineTemplate {
            emoji: template.emoji.to_owned(),
            name: template.name.to_owned(),
            about: template.description.to_owned(),
            schedule: template.schedule(),
            trigger: template.trigger.map(str::to_owned),
            works_with: template.works_with.map(|with| format!("Works with {with}")),
        });
        all.collect()
    }

    /// Runs a routine now, unless it runs already.
    pub fn run(&self, id: &str) {
        self.routines.run(id);
    }

    /// Has a routine run by itself, or no longer.
    pub fn turn(&self, id: &str, on: bool) {
        self.routines.set_enabled(id, on);
    }

    /// Deletes a routine and its runs.
    pub fn delete(&self, id: &str) {
        self.routines.delete(id);
    }

    pub fn stop_run(&self, id: &str) {
        self.routines.stop_run(id);
    }

    pub fn delete_run(&self, id: &str) {
        self.routines.delete_run(id);
    }
}
