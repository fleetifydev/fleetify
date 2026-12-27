//! What the page of an agent says that the user dived into: the run in one line
//! over its conversation (`StatusLine` in `fleet/cockpit.tsx`).

use super::bar::IDLE;
use super::control::About;
use super::layout::NodeState;

/// What the line says where the pointer rests on it.
pub const WORKSPACE_HINT: &str = "Its workspace (I)";

/// What stands after Fleet's name over its own conversation.
pub fn fleet_says(is_running: bool) -> &'static str {
    if is_running {
        "On it…"
    } else {
        IDLE
    }
}

/// How an agent stands.
pub fn word(state: NodeState) -> &'static str {
    match state {
        NodeState::Needs => "Needs you",
        NodeState::Failed => "Failed",
        NodeState::Working => "Working",
        NodeState::Done => "Done",
    }
}

/// Something that the run amounts to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bit {
    pub text: String,
    pub is_failed: bool,
}

/// What the run amounts to so far.
pub fn bits(about: &About) -> Vec<Bit> {
    let s = |count: usize| if count == 1 { "" } else { "s" };
    let (steps, failed, files) = (about.steps, about.failed, about.files);
    let plan = about.plan.as_ref();
    let bits = [
        (steps > 0).then(|| (format!("{steps} step{}", s(steps)), false)),
        (failed > 0).then(|| (format!("{failed} failed"), true)),
        plan.map(|plan| (format!("plan {}/{}", plan.done, plan.total), false)),
        (files > 0).then(|| (format!("{files} file{} changed", s(files)), false)),
    ];
    let bits = bits.into_iter().flatten();
    bits.map(|(text, is_failed)| Bit { text, is_failed })
        .collect()
}
