//! The coding agents Fleetify runs: their accounts, what they have on disk
//! (skills, hooks, commands), Codex's config, and the Python runtime one of
//! them needs.

pub mod accounts;
pub mod codex_toml;
pub mod provider_inspector;
pub mod python_runtime;
