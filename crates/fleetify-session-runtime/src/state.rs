//! The states a session moves through, the moves allowed between them, and the
//! stages at which a turn can fail.

use serde::{Deserialize, Serialize};

/// Where a session is. [`has_live_turn`](SessionState::has_live_turn) says
/// whether a turn is in flight, and
/// [`can_transition_to`](SessionState::can_transition_to) which moves are
/// allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// A turn is waiting to start.
    Queued,
    /// The turn is starting (a container pull, the agent's start-up); the agent
    /// isn't working on it yet.
    Preparing,
    /// The agent is working on the turn.
    Running,
    /// The turn waits on a permission prompt.
    WaitingApproval,
    /// No turn: the session waits for a message.
    Idle,
    /// A permission prompt went unanswered past its timeout and the turn was
    /// set aside; the prompt can still be answered.
    Parked,
    /// The turn was cut short because the process running it went away: a
    /// reconcile sets it, with the reason `process_restarted`. A new message
    /// carries the session on. (A turn ended by Interrupt ends `idle`, with
    /// the reason `interrupted_by_user`.)
    Interrupted,
    /// A cap on usage ended the turn.
    Capped,
    /// Stopped by Stop, which ends the turn as Interrupt does and also stops
    /// the session's container.
    Stopped,
    /// The turn failed, at a [`FailStage`].
    Failed,
    /// The session is archived. It can only come back to idle.
    Archived,
}

/// Every state, in the order [`SessionState`] declares them.
pub const ALL_STATES: [SessionState; 11] = [
    SessionState::Queued,
    SessionState::Preparing,
    SessionState::Running,
    SessionState::WaitingApproval,
    SessionState::Idle,
    SessionState::Parked,
    SessionState::Interrupted,
    SessionState::Capped,
    SessionState::Stopped,
    SessionState::Failed,
    SessionState::Archived,
];

impl SessionState {
    /// The state's name as it is stored and sent, the same one serde uses:
    /// `"waiting_approval"` for [`SessionState::WaitingApproval`].
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Preparing => "preparing",
            Self::Running => "running",
            Self::WaitingApproval => "waiting_approval",
            Self::Idle => "idle",
            Self::Parked => "parked",
            Self::Interrupted => "interrupted",
            Self::Capped => "capped",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Archived => "archived",
        }
    }

    /// The state whose [`as_str`](Self::as_str) is `s`, or `None` for any other
    /// text.
    pub fn parse(s: &str) -> Option<Self> {
        ALL_STATES.into_iter().find(|state| state.as_str() == s)
    }

    /// Whether a session in this state may move to `next`.
    ///
    /// A turn starts at `queued` or `preparing`, so nothing reaches `running`
    /// without `preparing`, and an archived session only comes back to `idle`.
    pub fn can_transition_to(self, next: Self) -> bool {
        use SessionState::*;
        match self {
            Idle | Interrupted | Capped | Stopped | Failed => {
                matches!(next, Queued | Preparing | Stopped | Archived)
            }
            Queued => matches!(next, Preparing | Stopped | Interrupted | Archived),
            Preparing => matches!(next, Running | Idle | Failed | Stopped | Interrupted),
            Running => matches!(
                next,
                WaitingApproval | Idle | Capped | Failed | Stopped | Interrupted
            ),
            WaitingApproval => matches!(
                next,
                Running | Parked | Idle | Failed | Stopped | Interrupted
            ),
            Parked => matches!(next, Running | Idle | Failed | Stopped | Interrupted),
            Archived => matches!(next, Idle),
        }
    }

    /// Whether the session has a turn in flight: queued, starting, running, or
    /// waiting on a prompt, parked or not.
    pub fn has_live_turn(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Preparing | Self::Running | Self::WaitingApproval | Self::Parked
        )
    }
}

/// Where a failed turn failed. Every failure names its stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailStage {
    /// Getting the turn ready to start.
    Preparing,
    /// Setting up the session's environment.
    Environment,
    /// Starting or running the session's container.
    Container,
    /// The agent itself.
    Agent,
    /// Pushing the session's commits.
    Push,
}

impl FailStage {
    /// The stage's name as it is stored and sent, the same one serde uses:
    /// `"agent"` for [`FailStage::Agent`].
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preparing => "preparing",
            Self::Environment => "environment",
            Self::Container => "container",
            Self::Agent => "agent",
            Self::Push => "push",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SessionState::{self, *};
    use super::ALL_STATES;

    #[test]
    fn the_specs_path_is_allowed() {
        for (a, b) in [
            (Idle, Queued),
            (Queued, Preparing),
            (Preparing, Running),
            (Running, WaitingApproval),
            (WaitingApproval, Running),
            (Running, Idle),
        ] {
            assert!(a.can_transition_to(b), "{a:?} -> {b:?}");
        }
    }

    #[test]
    fn a_parked_session_can_still_be_answered() {
        assert!(WaitingApproval.can_transition_to(Parked));
        assert!(Parked.can_transition_to(Running));
        assert!(Parked.can_transition_to(Failed));
    }

    #[test]
    fn nothing_skips_preparing_and_archived_only_returns_to_idle() {
        assert!(!Idle.can_transition_to(Running));
        assert!(!Stopped.can_transition_to(WaitingApproval));
        assert_eq!(
            ALL_STATES
                .iter()
                .filter(|s| Archived.can_transition_to(**s))
                .count(),
            1
        );
    }

    #[test]
    fn names_are_the_specs_and_round_trip() {
        assert_eq!(WaitingApproval.as_str(), "waiting_approval");
        for s in ALL_STATES {
            assert_eq!(SessionState::parse(s.as_str()), Some(s));
            assert_eq!(serde_json::to_value(s).unwrap(), s.as_str());
        }
    }

    #[test]
    fn a_live_turn_is_queued_preparing_running_waiting_or_parked() {
        let live: Vec<_> = ALL_STATES
            .into_iter()
            .filter(|s| s.has_live_turn())
            .collect();
        assert_eq!(live, [Queued, Preparing, Running, WaitingApproval, Parked]);
    }
}
