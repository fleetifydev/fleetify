//! The routines and what became of them.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Outcome, Routine, Run, Status};

/// How many runs are kept.
const MOST_RUNS: usize = 200;

/// Every routine and its runs. It is kept from one launch to the next.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Book {
    /// The newest first.
    pub routines: Vec<Arc<Routine>>,
    /// The newest first.
    pub runs: Vec<Arc<Run>>,
    /// The sessions the routines made for themselves, each with the ID of its
    /// routine.
    pub sessions: BTreeMap<String, String>,
}

impl Book {
    pub fn routine(&self, id: &str) -> Option<&Arc<Routine>> {
        self.routines.iter().find(|routine| routine.id == id)
    }

    pub fn run(&self, id: &str) -> Option<&Arc<Run>> {
        self.runs.iter().find(|run| run.id == id)
    }

    /// The routines with `query` in their name or description.
    pub fn found(&self, query: &str) -> Vec<&Arc<Routine>> {
        let query = query.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&query);
        let fits = |routine: &&Arc<Routine>| has(&routine.name) || has(&routine.description);
        self.routines.iter().filter(fits).collect()
    }

    /// The runs of a routine, the newest first.
    pub fn runs_of<'a>(&'a self, routine_id: &str) -> impl Iterator<Item = &'a Arc<Run>> + use<'a> {
        let routine_id = routine_id.to_owned();
        self.runs
            .iter()
            .filter(move |run| run.routine_id == routine_id)
    }

    /// The run of a routine that goes on right now.
    pub fn live_run(&self, routine_id: &str) -> Option<&Arc<Run>> {
        self.runs_of(routine_id).find(|run| run.is_running())
    }

    pub fn is_running(&self, run_id: &str) -> bool {
        self.run(run_id).is_some_and(|run| run.is_running())
    }

    /// The sessions that the session list leaves out: the routines' own, but for
    /// those whose agent waits for the user.
    pub fn hidden(&self) -> HashSet<String> {
        let needs_user = |id: &String| {
            let mut runs = self.runs.iter();
            runs.any(|run| run.needs_user && run.session_id.as_ref() == Some(id))
        };
        let own = self.sessions.keys();
        own.filter(|id| !needs_user(id)).cloned().collect()
    }

    /// How many of a routine's last `count` runs went well, in percent. `None`
    /// before one is over.
    pub fn success(&self, routine_id: &str, count: usize) -> Option<usize> {
        let last = self.runs_of(routine_id).take(count);
        let over: Vec<_> = last.filter(|run| !run.is_running()).collect();
        let good = over.iter().filter(|run| run.status == Status::Ok).count();
        // A half rounds up.
        (!over.is_empty()).then(|| (good * 200 + over.len()) / (over.len() * 2))
    }

    /// How long a routine's runs took on average, in milliseconds.
    pub fn average(&self, routine_id: &str) -> Option<i64> {
        let took: Vec<_> = self
            .runs_of(routine_id)
            .filter_map(|run| run.took())
            .collect();
        let count = i64::try_from(took.len()).ok().filter(|count| *count > 0)?;
        Some((took.iter().sum::<i64>() + count / 2) / count)
    }

    /// Puts in a new routine, or what the user changed of one.
    pub fn save(&mut self, routine: Routine) {
        match self.routine_mut(&routine.id) {
            Some(kept) => kept.take_edits(routine),
            None => self.routines.insert(0, Arc::new(routine)),
        }
    }

    pub fn routine_mut(&mut self, id: &str) -> Option<&mut Routine> {
        let routine = self.routines.iter_mut().find(|routine| routine.id == id)?;
        Some(Arc::make_mut(routine))
    }

    /// Takes out a routine with its runs. Its sessions are the user's then.
    pub fn delete(&mut self, routine_id: &str) {
        self.sessions.retain(|_, routine| routine != routine_id);
        self.routines.retain(|routine| routine.id != routine_id);
        self.runs.retain(|run| run.routine_id != routine_id);
    }

    pub fn delete_run(&mut self, run_id: &str) {
        self.runs.retain(|run| run.id != run_id);
    }

    /// A run began.
    pub fn begin(&mut self, run: Run) {
        if let Some(routine) = self.routine_mut(&run.routine_id) {
            routine.last_run = Some(run.started_at);
        }
        self.runs.insert(0, Arc::new(run));
        self.sort_runs();
        // One that goes on stays, however old it is.
        let mut count = 0;
        self.runs.retain(|run| {
            count += 1;
            count <= MOST_RUNS || run.is_running()
        });
    }

    /// Puts the newest first, also after a clock was set back.
    fn sort_runs(&mut self) {
        self.runs.sort_by_key(|run| Reverse(run.started_at));
    }

    /// A run that waited for its session had it from `at` on. What came there
    /// before isn't the run's.
    pub fn got_its_turn(&mut self, run_id: &str, at: i64) {
        if let Some(run) = self.run_mut(run_id) {
            run.started_at = at;
        }
        self.sort_runs();
    }

    /// Whether a run's agent waits for the user.
    pub fn set_needs_user(&mut self, run_id: &str, needs_user: bool) {
        let run = self.run_mut(run_id).filter(|run| run.is_running());
        if let Some(run) = run {
            run.needs_user = needs_user;
        }
    }

    /// The session a run works in.
    pub fn set_session(&mut self, run_id: &str, session_id: &str) {
        if let Some(run) = self.run_mut(run_id) {
            run.session_id = Some(session_id.to_owned());
        }
    }

    /// A run ended at `at`: well, or for the reason in `ended`. One that was
    /// over already stays as it is.
    pub fn end(&mut self, run_id: &str, at: i64, ended: Result<(), String>, last: Option<Outcome>) {
        let run = self.run_mut(run_id).filter(|run| run.is_running());
        if let Some(run) = run {
            run.finished_at = Some(at);
            run.needs_user = false;
            run.status = if ended.is_ok() {
                Status::Ok
            } else {
                Status::Error
            };
            run.error = ended.err();
            run.outcome = last;
        }
    }

    /// What a run's agent said last.
    pub fn set_outcome(&mut self, run_id: &str, last: Option<Outcome>) {
        if let Some(run) = self.run_mut(run_id) {
            run.outcome = last;
        }
    }

    /// Ends the runs that the app was closed in. Nobody knows when.
    pub fn end_interrupted(&mut self) {
        for run in self.runs.iter_mut().filter(|run| run.is_running()) {
            let run = Arc::make_mut(run);
            run.status = Status::Error;
            run.needs_user = false;
            run.error = Some("Interrupted: Fleetify was closed".to_owned());
        }
    }

    fn run_mut(&mut self, id: &str) -> Option<&mut Run> {
        let run = self.runs.iter_mut().find(|run| run.id == id)?;
        Some(Arc::make_mut(run))
    }
}
