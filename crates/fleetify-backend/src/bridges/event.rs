//! The normalized event every bridge emits. The event and its wire shape
//! live in `fleetify_agents`, which the Claude Code and Codex drivers share;
//! this module keeps what only the backend reads from it.

pub use fleetify_agents::BridgeEvent;

/// The sign-in verdict of a turn so far, after one more event: `Some(false)`
/// once the agent has asked for a sign-in (that wins, even after output: a
/// session can lapse mid-turn), else `Some(true)` once the model answered.
pub fn turn_sign_in(verdict: Option<bool>, ev: &BridgeEvent) -> Option<bool> {
    match (verdict, ev.sign_in_evidence()) {
        (Some(false), _) => Some(false),
        (verdict, None) => verdict,
        (_, evidence) => evidence,
    }
}
