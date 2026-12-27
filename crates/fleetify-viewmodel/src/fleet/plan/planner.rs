//! What Fleet does for the user's goals, one after the other.
//!
//! Whoever holds a [`Planner`] carries out what it returns, and tells it what
//! came of that: a [`Goal`] by [`Goal::plan`], an [`Order`] by
//! [`Order::carry_out`] and a [`Hire`] by [`Hire::carry_out`].

use fleetify_client::protocol::{FleetBatch, FleetPlan, Session};
use fleetify_client::{Client, ClientError};

use super::{new_agent, Phase, Preview};

const NOT_GIVEN: &str = "Couldn't give out the tasks";
const NOT_STARTED: &str = "Couldn't start an agent there";
const NOT_PICKED: &str = "Couldn't pick a folder";

/// The box shows the last goal. The tasks of those before it are still given
/// out.
#[derive(Debug, Clone, Default)]
pub struct Planner {
    phase: Phase,
    goal: Goal,
    /// The one that the user picks a folder for in the system's window.
    picking: Option<Goal>,
}

/// What the user wants to have done.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[must_use]
pub struct Goal {
    /// Counts them, so that each has a box of its own.
    nth: usize,
    text: String,
}

impl Goal {
    pub async fn plan(&self, client: &Client) -> Result<FleetPlan, ClientError> {
        client.plan_fleet(&self.text).await
    }
}

/// Tasks to be given out.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Order {
    goal: Goal,
    preview: Preview,
    /// The user agreed to them.
    is_approved: bool,
}

impl Order {
    pub async fn carry_out(&self, client: &Client) -> Result<FleetBatch, ClientError> {
        let dispatches = &self.preview.dispatches;
        client
            .delegate_fleet(dispatches, &self.goal.text, self.is_approved)
            .await
    }
}

/// An agent to be made for a goal, in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Hire {
    goal: Goal,
    folder: String,
    /// What the box showed.
    before: Phase,
}

impl Hire {
    pub async fn carry_out(&self, client: &Client) -> Result<Session, ClientError> {
        client.create_session(&new_agent(&self.folder)).await
    }
}

/// Something that the user is told, wherever they are.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct Notice {
    pub title: &'static str,
    pub why: String,
}

/// What follows from what came of something.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Next {
    GiveOut(Order),
    Tell(Notice),
}

impl Planner {
    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn is_idle(&self) -> bool {
        self.phase == Phase::Idle
    }

    /// Which goal the box is of.
    pub fn nth(&self) -> usize {
        self.goal.nth
    }

    fn is_shown(&self, goal: &Goal) -> bool {
        self.goal.nth == goal.nth
    }

    /// Shows where `goal` is, unless the box is another one's by now.
    fn show(&mut self, goal: &Goal, phase: Phase) {
        if self.is_shown(goal) {
            self.phase = phase;
        }
    }

    /// The user has a goal, which is to be planned.
    pub fn start(&mut self, goal: &str) -> Goal {
        self.goal = Goal {
            nth: self.goal.nth + 1,
            text: goal.to_owned(),
        };
        self.phase = Phase::Planning;
        self.goal.clone()
    }

    /// Takes the plan for `goal`, `None` when Fleet couldn't be asked. If it
    /// `gives_out` the tasks, the user isn't asked first.
    pub fn planned(
        &mut self,
        goal: Goal,
        plan: Option<FleetPlan>,
        gives_out: bool,
    ) -> Option<Next> {
        let preview = plan.map_or_else(Preview::unreached, Preview::from);
        if gives_out && !preview.needs_agent {
            // Nobody saw it, so nobody agreed to it.
            return Some(Next::GiveOut(self.give_out(goal, preview, false)));
        }
        if gives_out && !self.is_shown(&goal) {
            let why = preview.says().unwrap_or_default();
            return Some(Next::Tell(Notice {
                title: NOT_GIVEN,
                why: format!("“{}”: {why}", goal.text),
            }));
        }
        self.show(&goal, Phase::Preview(preview));
        None
    }

    fn give_out(&mut self, goal: Goal, preview: Preview, is_approved: bool) -> Order {
        self.show(&goal, Phase::Planning);
        Order {
            goal,
            preview,
            is_approved,
        }
    }

    /// Takes what came of an order, or why it couldn't be carried out.
    pub fn given(&mut self, order: Order, given: Result<FleetBatch, String>) -> Option<Notice> {
        match given {
            Ok(batch) => {
                self.show(&order.goal, Phase::Tracking(batch));
                None
            }
            Err(why) => {
                self.show(&order.goal, Phase::Preview(order.preview));
                Some(Notice {
                    title: NOT_GIVEN,
                    why,
                })
            }
        }
    }

    /// The user agrees to the plan as it is by now.
    pub fn agree(&mut self) -> Option<Order> {
        let Phase::Preview(preview) = &self.phase else {
            return None;
        };
        let (goal, preview) = (self.goal.clone(), preview.clone());
        Some(self.give_out(goal, preview, true))
    }

    /// Leaves out the `nth` task of the plan.
    pub fn leave_out(&mut self, nth: usize) {
        if let Phase::Preview(preview) = &mut self.phase {
            preview.leave_out(nth);
        }
    }

    /// The user is done with the goal, or drops it.
    pub fn close(&mut self) {
        // What still comes for it has no box any more.
        self.goal.nth += 1;
        self.phase = Phase::Idle;
    }

    // ── A new agent ──

    /// The system's window for a folder is to open. False while it is open.
    pub fn pick(&mut self) -> bool {
        if self.picking.is_some() {
            return false;
        }
        self.picking = Some(self.goal.clone());
        true
    }

    /// The goal that a folder was picked for, unless the user went on to
    /// another one, or dropped it.
    fn picked_for(&mut self) -> Option<Goal> {
        let goal = self.picking.take()?;
        self.is_shown(&goal).then_some(goal)
    }

    /// The user picked `folder`, or none. They did that for the goal, so they
    /// agreed to it.
    pub fn picked(&mut self, folder: Option<String>) -> Option<Hire> {
        let (goal, folder) = (self.picked_for()?, folder?);
        let before = std::mem::replace(&mut self.phase, Phase::Planning);
        Some(Hire {
            goal,
            folder,
            before,
        })
    }

    /// That window couldn't open.
    pub fn not_picked(&mut self, why: String) -> Option<Notice> {
        self.picked_for().map(|_| Notice {
            title: NOT_PICKED,
            why,
        })
    }

    /// Takes the agent that was made for a goal, or why it couldn't be. If the
    /// goal can't be given out, the agent is there for another try.
    pub fn made(&mut self, hire: Hire, agent: Result<&Session, String>) -> Next {
        match agent {
            Ok(agent) => {
                let preview = Preview::for_agent(agent, &hire.goal.text);
                Next::GiveOut(self.give_out(hire.goal, preview, true))
            }
            Err(why) => {
                self.show(&hire.goal, hire.before);
                Next::Tell(Notice {
                    title: NOT_STARTED,
                    why,
                })
            }
        }
    }

    // ── The agents at work ──

    /// The batch whose agents are still at it.
    pub fn unfinished(&self) -> Option<&str> {
        match &self.phase {
            Phase::Tracking(batch) if !batch.done => Some(&batch.batch_id),
            _ => None,
        }
    }

    /// Takes how far the batch is that was `asked` about.
    pub fn take(&mut self, asked: &str, batch: FleetBatch) {
        if self.unfinished() == Some(asked) {
            self.phase = Phase::Tracking(batch);
        }
    }
}
