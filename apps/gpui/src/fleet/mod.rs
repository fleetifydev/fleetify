//! Fleet: every agent on one map around the hub (`fleet/fleet-roots.tsx`).

mod body;
mod card;
mod cards;
mod menu;
mod open;
mod overlay;
mod page;
mod questions;
mod scene;
mod unavailable;
mod wires;

pub use page::{bind_keys, FleetPage, NextWaiting, PreviousWaiting, CONTEXT};
pub use unavailable::unavailable;

use fleetify_viewmodel::fleet::layout::{NodeState, Placed};
use gpui::{px, rgb, Bounds, Hsla, Pixels};

/// What waits for the user, what broke and what was written, in both themes.
const AMBER: u32 = 0x00fb_923c;
const RED: u32 = 0x00f8_7171;
const GREEN: u32 = 0x004a_de80;

fn colored(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// The colour of a state that calls for the user.
fn urgent(state: NodeState) -> Option<Hsla> {
    match state {
        NodeState::Needs => Some(colored(AMBER)),
        NodeState::Failed => Some(colored(RED)),
        NodeState::Working | NodeState::Done => None,
    }
}

fn length(at: f64) -> Pixels {
    px(at as f32)
}

fn bounds(at: Placed) -> Bounds<Pixels> {
    Bounds {
        origin: gpui::point(length(at.x), length(at.y)),
        size: gpui::size(length(at.w), length(at.h)),
    }
}
