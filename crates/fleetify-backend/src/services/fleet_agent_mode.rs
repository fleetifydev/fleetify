//! The mode Fleet starts its agents in: the user's choice of how much an
//! agent Fleet creates may do without asking.
//!
//! - [`AgentMode::Ask`] (the default): each agent Fleet spawns starts in its
//!   provider's ask mode, and asks before it edits or runs a command. Fleet
//!   may start or hand work only to agents that run with no more permission
//!   than its own session (`permission_clamp`), as before.
//! - [`AgentMode::Full`]: each agent Fleet spawns starts in its provider's
//!   full-auto mode, and the clamp lets Fleet start and hand work to agents
//!   that run with full access, which its own mode would refuse. The user
//!   granted it, as they grant any session its mode.
//!
//! Fleet's own tools keep its own session's mode either way: the choice is
//! about its agents, not about Fleet doing the work itself. An agent the
//! user started keeps the mode the user gave it.
//!
//! Kept in `<fleetify_home>/fleet-settings.json`, beside FLEET.md, and read
//! once into memory. The unit tests never read it: they see the default.

use std::path::Path;
use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Serialize};

/// The file the choice is kept in, under the Fleetify home.
const SETTINGS_FILE: &str = "fleet-settings.json";

/// How the agents Fleet starts run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentMode {
    /// Each agent asks before it edits or runs a command.
    #[default]
    Ask,
    /// Each agent runs without asking.
    Full,
}

impl AgentMode {
    /// The plain words `spawn::resolve_permission` maps to each provider's
    /// own mode id.
    pub fn hint(self) -> &'static str {
        match self {
            AgentMode::Ask => "ask",
            AgentMode::Full => "full auto",
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    agent_mode: AgentMode,
}

fn cell() -> &'static RwLock<AgentMode> {
    static MODE: OnceLock<RwLock<AgentMode>> = OnceLock::new();
    MODE.get_or_init(|| {
        #[cfg(test)]
        let mode = AgentMode::default();
        #[cfg(not(test))]
        let mode = read(&fleetify_core::fleetify_home());
        RwLock::new(mode)
    })
}

/// The mode the user picked; [`AgentMode::Ask`] until they pick one.
pub fn get() -> AgentMode {
    *cell().read().unwrap_or_else(|e| e.into_inner())
}

/// Keep `mode` under `home`, and use it from now on.
pub fn set(home: &Path, mode: AgentMode) -> std::io::Result<()> {
    std::fs::create_dir_all(home)?;
    let body = serde_json::to_string_pretty(&Settings { agent_mode: mode })
        .map_err(std::io::Error::other)?;
    std::fs::write(home.join(SETTINGS_FILE), body)?;
    *cell().write().unwrap_or_else(|e| e.into_inner()) = mode;
    Ok(())
}

/// The mode kept under `home`: the default when there is none, or it can't
/// be read.
pub fn read(home: &Path) -> AgentMode {
    std::fs::read_to_string(home.join(SETTINGS_FILE))
        .ok()
        .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
        .map(|s| s.agent_mode)
        .unwrap_or_default()
}

/// The mode id an agent of `provider_id` that Fleet spawns starts in, when
/// Fleet names none: the provider's own mode for the user's choice. `None`
/// when the provider has no such mode; it then starts in its default.
pub fn spawn_mode(provider_id: &str) -> Option<String> {
    crate::services::spawn::resolve_permission(provider_id, get().hint()).map(String::from)
}

/// What Fleet's prompt says of the choice.
pub fn prompt_line() -> &'static str {
    match get() {
        AgentMode::Ask => {
            "Ask first: agents you spawn start in their provider's ask mode, and you can't \
             start or give work to an agent that runs with more permission than your own \
             session"
        }
        AgentMode::Full => {
            "Full access: agents you spawn start in their provider's full-auto mode, and you \
             may start and give work to agents that run with full access"
        }
    }
}
