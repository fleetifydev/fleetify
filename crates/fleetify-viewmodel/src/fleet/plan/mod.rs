//! A message to Fleet that is a goal: Fleet plans which agents do what for it,
//! the user agrees, and then it says how far they are (`handleStaffSend` in
//! `chat/chat-view.tsx`, `plan-preview-card.tsx` and `lib/fleet-hub.ts`).

mod planner;

use std::time::Duration;

use fleetify_client::protocol::{Dispatch, FleetBatch, FleetPlan, NewSession, Session};
use fleetify_content::directives::neutralize;

use super::turn::FleetMode;
use crate::sessions::list::folder_name;

pub use planner::{Goal, Hire, Next, Notice, Order, Planner};

/// How often the agents are asked how far they are, while the box is there.
pub const ASKS: Duration = Duration::from_secs(2);

/// What of the page stays free over the box, and how high its rows may be at
/// the least.
const OVER: f32 = 170.0;
const LEAST: f32 = 120.0;

/// How high the box's rows may be when it ends `end` px under the window's top.
pub fn highest(end: f32) -> f32 {
    (end - OVER).max(LEAST)
}

/// What stands over the composer while the next message is a goal.
pub const PLANS_NEXT: &str =
    "Co-pilot on — your next message is planned across the fleet, not sent to chat.";
pub const PLANNING: &str = "Planning across the fleet…";
pub const PICK_A_FOLDER: &str =
    "Pick a folder and Fleet will spin up an agent there to run this goal.";

const UNREACHED: &str = "Couldn't reach the planner — try again.";
const NOBODY: &str = "No existing agent fits this goal.";

/// Where a goal is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Phase {
    /// There is none.
    #[default]
    Idle,
    /// Fleet is asked, or gives the tasks out.
    Planning,
    /// The user is to agree.
    Preview(Preview),
    /// The agents are at it.
    Tracking(FleetBatch),
}

/// A plan as the user may still change it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub dispatches: Vec<Dispatch>,
    summary: String,
    /// No agent that is there fits, so it takes a new one.
    pub needs_agent: bool,
}

impl From<FleetPlan> for Preview {
    fn from(plan: FleetPlan) -> Self {
        Self {
            needs_agent: plan.dispatches.is_empty(),
            dispatches: plan.dispatches,
            summary: plan.summary,
        }
    }
}

impl Preview {
    /// Fleet couldn't be asked.
    pub fn unreached() -> Self {
        Self::from(FleetPlan {
            summary: UNREACHED.to_owned(),
            ..FleetPlan::default()
        })
    }

    /// All of `goal` is for `agent`.
    pub fn for_agent(agent: &Session, goal: &str) -> Self {
        Self {
            dispatches: vec![Dispatch {
                target_id: agent.id.clone(),
                task: goal.to_owned(),
            }],
            summary: String::new(),
            needs_agent: false,
        }
    }

    /// What it says over the tasks, if anything.
    pub fn says(&self) -> Option<&str> {
        match &*self.summary {
            "" => self.needs_agent.then_some(NOBODY),
            summary => Some(summary),
        }
    }

    /// Leaves out the `nth` task.
    pub fn leave_out(&mut self, nth: usize) {
        if nth < self.dispatches.len() {
            self.dispatches.remove(nth);
        }
    }
}

/// Whether a message to Fleet is a goal to plan. The app's own commands go
/// where they always do.
pub fn is_goal(text: &str, mode: FleetMode) -> bool {
    let text = text.trim();
    mode.plans() && !text.is_empty() && !text.starts_with('/')
}

/// The agent that a goal gets in `folder`, in a worktree of its own. The user
/// picks that for this goal, so it may do what it takes. The backend refuses a title that could be read
/// as a directive.
pub fn new_agent(folder: &str) -> NewSession {
    let title = match folder_name(folder) {
        "" => "Fleet Agent".to_owned(),
        name => neutralize(name),
    };
    NewSession {
        title,
        project_path: folder.to_owned(),
        tool: "claude-code".to_owned(),
        use_worktree: true,
        permission_mode: Some("bypassPermissions".to_owned()),
        ..NewSession::default()
    }
}
