//! Fleet: every agent on one map around the hub (`fleet/fleet-roots.tsx`).

mod bar;
mod body;
mod card;
mod cards;
mod cockpit;
mod control;
mod deeds;
mod dive;
mod dock;
mod empty;
mod facts;
mod feed;
mod gauge;
mod help;
mod island;
mod mention;
mod menu;
mod notes;
mod open;
mod overlay;
mod own;
mod page;
mod panel;
mod peek;
mod planner;
mod questions;
mod scene;
mod talk;
mod unavailable;
mod welcome;
mod wires;

pub(crate) use bar::Toolbar;
pub(crate) use control::parts::key_chip;
pub(crate) use mention::mention_sign;
pub(crate) use overlay::mark;
pub(crate) use own::{Access, Own};
pub use page::{bind_keys, FleetPage, NextWaiting, PreviousWaiting, CONTEXT};
pub use panel::FleetPanel;
pub use planner::{PlanBox, Planner};
pub(crate) use scene::Scene;
pub use unavailable::unavailable;

use fleetify_viewmodel::fleet::layout::{NodeState, Placed};
use gpui::{prelude::*, px, rgb, Bounds, Div, Hsla, Pixels, Stateful};

use crate::settings::parts::filled;
use crate::theme::Palette;
use crate::ui::button::pressable;

/// What waits for the user, what broke and what was written, in both themes.
pub(crate) const AMBER: u32 = 0x00fb_923c;
pub(crate) const RED: u32 = 0x00f8_7171;
const GREEN: u32 = 0x004a_de80;
/// What Fleet itself says and learns.
const BLUE: u32 = 0x0060_a5fa;

/// The key that finds a session or a command.
const FIND: &str = if cfg!(target_os = "macos") {
    "⌘K"
} else {
    "Ctrl+K"
};

pub(crate) fn colored(hex: u32) -> Hsla {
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

/// A small button for an icon, quiet until the pointer is on it.
fn small_button(id: &'static str, name: &'static str, palette: Palette) -> Stateful<Div> {
    pressable(id, name)
        .flex_none()
        .size(px(22.0))
        .justify_center()
        .rounded(px(6.0))
        .text_color(palette.dim())
        .hover(|style| style.bg(filled(palette)).text_color(palette.high()))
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
