//! A goal that Fleet gives out to agents: the plan of it, and how far they are.

use serde::{Deserialize, Serialize};

/// What Fleet would have agents do for a goal (`POST /api/fleet/plan`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct FleetPlan {
    pub dispatches: Vec<Dispatch>,
    /// What Fleet says about it, or why no agent fits.
    pub summary: String,
}

/// A task for an agent that is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dispatch {
    pub target_id: String,
    pub task: String,
}

/// The tasks that were given out together (`/api/fleet/delegate`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct FleetBatch {
    pub batch_id: String,
    /// None of them is still to be done.
    pub done: bool,
    pub dispatches: Vec<BatchDispatch>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct BatchDispatch {
    pub target_id: String,
    pub target_title: String,
    /// `queued`, `running`, `done` or `failed`.
    pub status: String,
    /// What the agent said at the end.
    pub summary: String,
    /// Why it failed. Empty when it didn't.
    pub error: String,
}
