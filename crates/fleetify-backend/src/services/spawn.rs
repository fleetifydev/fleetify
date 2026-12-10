//! Agent-spawn core. Turns a free-text spawn request (from Fleet or the
//! `spawn_agent` MCP tool) into a
//! validated, canonical `SpawnSpec` + a list of `Gap`s the user must
//! resolve, then creates the session via `session_manager::create_session`.
//!
//! Single source of truth shared by:
//!   • engine (staff directive → spawn_form WS event)
//!   • routers::sessions (POST /api/sessions/spawn — the form's Create)
//!   • routers::internal (POST /api/internal/spawn — the MCP tool)
//!
//! - `types`: the raw request, the spec and the gaps;
//! - `hints`: provider, model, template, effort and project hints;
//! - `perm`: permission modes and their hints;
//! - `resolve`: a request resolved into a spec, and its defaults;
//! - `server`: a request that names a saved server, its mode and folder;
//! - `place`: where the agent runs, checked: here, on a server or attached;
//! - `create`: the session and its first task.

mod create;
mod hints;
mod perm;
mod place;
mod resolve;
mod server;
mod types;

pub use create::create;
pub use hints::{
    default_model_for, match_known, resolve_effort, resolve_mode, resolve_model, resolve_project,
    resolve_template, resolve_tool, ModelResolution, ProjectResolution,
};
pub use perm::{resolve_permission, spawn_modes};
pub use place::{prepare, takes_server_tools, Placement, SpawnRefusal};
pub use resolve::{
    gaps_message, known_project_paths, known_server_folders, resolve, DEFAULT_KICKOFF_TASK,
};
pub use server::{match_server, resolve_for, server_tool, ServerMatch};
pub use types::{Gap, GapReason, RawSpawn, ResolvedSpawn, SpawnSpec};

#[cfg(test)]
mod tests;
