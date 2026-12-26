//! What Fleet does for the user's goals, and the box over the composer that
//! says so. It goes on while another page shows, for as long as the app runs.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleetify_client::protocol::BatchDispatch;
use fleetify_client::Client;
use fleetify_host::new_session::said;
use fleetify_host::Link;
use fleetify_viewmodel::fleet::plan::{
    highest, Hire, Next, Notice, Order, Phase, Planner, Preview, ASKS, PICK_A_FOLDER, PLANNING,
};
use fleetify_viewmodel::sessions::{SessionListVm, Sessions};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::time::sleep;

use super::state::counted;
use crate::core::Core;
use crate::running::Running;
use crate::updates::Updates;

/// The box at one moment.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetPlanLook {
    /// Which goal it is of. Another one has a box of its own.
    pub nth: u32,
    pub phase: FleetPlanPhase,
}

/// Where a goal is.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FleetPlanPhase {
    /// There is none, and so no box.
    Idle,
    /// Fleet plans, or gives the tasks out.
    Planning { says: String },
    /// The user is to agree.
    Preview {
        says: Option<String>,
        tasks: Vec<FleetPlanTask>,
    },
    /// No agent fits. The user may pick a folder for a new one.
    NeedsAgent { says: Option<String>, hint: String },
    /// The agents are at it.
    Tracking { agents: Vec<FleetPlanAgent> },
}

/// A task that an agent is to get.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetPlanTask {
    /// The agent's title.
    pub agent: String,
    pub task: String,
}

/// An agent at its task.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetPlanAgent {
    pub title: String,
    pub status: String,
    pub standing: FleetPlanStanding,
    /// What it said at the end, or why it failed.
    pub more: Option<String>,
    /// That is why it failed.
    pub is_wrong: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FleetPlanStanding {
    Queued,
    Running,
    Done,
    Failed,
}

/// Something that didn't work, for the user to know wherever they are.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FleetPlanTrouble {
    pub title: String,
    pub why: String,
}

/// How high the box's rows may be when it ends `end` points under the window's
/// top.
#[uniffi::export]
pub fn fleet_plan_highest(end: f64) -> f64 {
    highest(end as f32).into()
}

impl From<&BatchDispatch> for FleetPlanAgent {
    fn from(one: &BatchDispatch) -> Self {
        let is_wrong = !one.error.is_empty();
        let more = if is_wrong { &one.error } else { &one.summary };
        Self {
            title: one.target_title.clone(),
            status: one.status.clone(),
            standing: match &*one.status {
                "running" => FleetPlanStanding::Running,
                "done" => FleetPlanStanding::Done,
                "failed" => FleetPlanStanding::Failed,
                _ => FleetPlanStanding::Queued,
            },
            more: Some(more.clone()).filter(|more| !more.is_empty()),
            is_wrong,
        }
    }
}

/// See the module's words. The app has one, which the composers of Fleet's page
/// hand the user's goals to.
pub(crate) struct Planning {
    state: Mutex<State>,
    has_news: Notify,
    client: Client,
    sessions: SessionListVm,
    runtime: Handle,
}

#[derive(Default)]
struct State {
    planner: Planner,
    troubles: VecDeque<Notice>,
    /// The box can be seen.
    is_shown: bool,
    /// Asks how far a batch is, and which.
    asks: Option<(String, Running)>,
}

impl Planning {
    pub fn new(link: &Link, sessions: SessionListVm) -> Self {
        Self {
            state: Mutex::default(),
            has_news: Notify::new(),
            client: link.client().clone(),
            sessions,
            runtime: link.handle().clone(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Whole between any two calls, whoever panicked with it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Does something to it, and sees to what follows.
    fn change<T>(self: &Arc<Self>, change: impl FnOnce(&mut Planner) -> T) -> T {
        let mut state = self.state();
        let changed = change(&mut state.planner);
        self.ask_or_rest(&mut state);
        drop(state);
        self.has_news.notify_one();
        changed
    }

    /// Asks how far the agents are while they are at it and the box can be seen.
    fn ask_or_rest(self: &Arc<Self>, state: &mut State) {
        let batch = state.planner.unfinished().filter(|_| state.is_shown);
        let batch = batch.map(str::to_owned);
        if state.asks.as_ref().map(|(asked, _)| asked) == batch.as_ref() {
            return;
        }
        state.asks = batch.map(|batch| {
            let (this, id) = (self.clone(), batch.clone());
            let asks = self.runtime.spawn(async move {
                loop {
                    match this.client.fleet_batch(&id).await {
                        Ok(now) => this.change(|planner| planner.take(&id, now)),
                        // It is asked again anyway.
                        Err(error) => tracing::debug!(%error, "couldn't see how far a batch is"),
                    }
                    sleep(ASKS).await;
                }
            });
            (batch, asks.into())
        });
    }

    /// Has Fleet plan `goal`. If it `gives_out` the tasks, the user isn't asked
    /// first.
    pub fn plan(self: &Arc<Self>, goal: &str, gives_out: bool) {
        let goal = self.change(|planner| planner.start(goal));
        let this = self.clone();
        self.runtime.spawn(async move {
            let plan = match goal.plan(&this.client).await {
                Ok(plan) => Some(plan),
                Err(error) => {
                    tracing::warn!(%error, "couldn't plan a goal");
                    None
                }
            };
            let next = this.change(|planner| planner.planned(goal, plan, gives_out));
            this.go_on(next).await;
        });
    }

    async fn go_on(self: &Arc<Self>, next: Option<Next>) {
        match next {
            Some(Next::GiveOut(order)) => self.give_out(order).await,
            Some(Next::Tell(notice)) => self.tell(notice),
            None => {}
        }
    }

    async fn give_out(self: &Arc<Self>, order: Order) {
        let given = order.carry_out(&self.client).await.map_err(said);
        if let Some(notice) = self.change(|planner| planner.given(order, given)) {
            self.tell(notice);
        }
    }

    /// Makes an agent for a goal, which then gets it.
    async fn hire(self: &Arc<Self>, hire: Hire) {
        let made = hire.carry_out(&self.client).await.map_err(said);
        let next = self.change(|planner| planner.made(hire, made.as_ref().map_err(String::clone)));
        if let Ok(agent) = made {
            self.sessions.add(agent);
        }
        self.go_on(Some(next)).await;
    }

    fn tell(&self, notice: Notice) {
        self.state().troubles.push_back(notice);
        self.has_news.notify_one();
    }
}

/// What the window sees of it. One for each window at a time.
#[derive(uniffi::Object)]
pub struct FleetPlanner {
    planning: Arc<Planning>,
    /// The agents may get other titles.
    sessions: Updates<Sessions>,
    is_over: AtomicBool,
}

#[uniffi::export]
impl Core {
    pub fn fleet_planner(&self) -> FleetPlanner {
        FleetPlanner {
            planning: self.planning.clone(),
            sessions: Updates::of(self.view_models.sessions.sessions()),
            is_over: AtomicBool::new(false),
        }
    }
}

#[uniffi::export]
impl FleetPlanner {
    /// Returns once something came that [`look`](Self::look) or
    /// [`trouble`](Self::trouble) may tell. False once the core has ended or
    /// this is closed. One caller at a time.
    pub async fn next(&self) -> bool {
        if self.is_over.load(Ordering::Acquire) {
            return false;
        }
        let goes_on = tokio::select! {
            () = self.planning.has_news.notified() => true,
            sessions = self.sessions.next() => sessions.is_some(),
        };
        goes_on && !self.is_over.load(Ordering::Acquire)
    }

    /// Ends the wait of whoever waits.
    pub fn close(&self) {
        self.is_over.store(true, Ordering::Release);
        self.set_shown(false);
        self.sessions.close();
        self.planning.has_news.notify_one();
    }

    /// What the box shows now.
    pub fn look(&self) -> FleetPlanLook {
        let state = self.planning.state();
        let phase = match state.planner.phase() {
            Phase::Idle => FleetPlanPhase::Idle,
            Phase::Planning => FleetPlanPhase::Planning {
                says: PLANNING.to_owned(),
            },
            Phase::Preview(preview) if preview.needs_agent => FleetPlanPhase::NeedsAgent {
                says: preview.says().map(str::to_owned),
                hint: PICK_A_FOLDER.to_owned(),
            },
            Phase::Preview(preview) => FleetPlanPhase::Preview {
                says: preview.says().map(str::to_owned),
                tasks: self.tasks(preview),
            },
            Phase::Tracking(batch) => FleetPlanPhase::Tracking {
                agents: batch.dispatches.iter().map(Into::into).collect(),
            },
        };
        FleetPlanLook {
            nth: counted(state.planner.nth()),
            phase,
        }
    }

    /// What didn't work since this was last asked, the first of it.
    pub fn trouble(&self) -> Option<FleetPlanTrouble> {
        let notice = self.planning.state().troubles.pop_front()?;
        Some(FleetPlanTrouble {
            title: notice.title.to_owned(),
            why: notice.why,
        })
    }

    /// Whether the box can be seen, if there is one.
    pub fn set_shown(&self, is_shown: bool) {
        let mut state = self.planning.state();
        state.is_shown = is_shown;
        self.planning.ask_or_rest(&mut state);
    }

    /// The user agrees to the plan: its tasks go out.
    pub fn agree(&self) {
        if let Some(order) = self.planning.change(Planner::agree) {
            let planning = self.planning.clone();
            self.planning
                .runtime
                .spawn(async move { planning.give_out(order).await });
        }
    }

    /// Leaves out a task of the plan.
    pub fn leave_out(&self, nth: u32) {
        self.planning
            .change(|planner| planner.leave_out(nth as usize));
    }

    /// The user is done with the goal, or drops it.
    pub fn drop_goal(&self) {
        self.planning.change(Planner::close);
    }

    /// The system's window for a folder is to open. False while it is open.
    pub fn pick(&self) -> bool {
        self.planning.change(Planner::pick)
    }

    /// The user picked a folder there, or none. A new agent works on the goal
    /// in it.
    pub fn picked(&self, folder: Option<String>) {
        if let Some(hire) = self.planning.change(|planner| planner.picked(folder)) {
            let planning = self.planning.clone();
            self.planning
                .runtime
                .spawn(async move { planning.hire(hire).await });
        }
    }
}

impl FleetPlanner {
    fn tasks(&self, preview: &Preview) -> Vec<FleetPlanTask> {
        let sessions = self.planning.sessions.sessions().snapshot();
        let title = |id: &str| {
            let session = sessions.0.iter().find(|session| session.id == id);
            session.map_or(id, |session| &session.title).to_owned()
        };
        let tasks = preview.dispatches.iter().map(|one| FleetPlanTask {
            agent: title(&one.target_id),
            task: one.task.clone(),
        });
        tasks.collect()
    }
}
