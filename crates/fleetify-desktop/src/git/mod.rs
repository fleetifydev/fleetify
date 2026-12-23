//! Git / gh helpers. Each #[tauri::command] in `shell::ipc` is a thin
//! wrapper around a pure helper here (testable with real git in a tempdir).
//!
//! One module per part (`exec`, `guards`, `tools`, `repo`, `redact`,
//! `attribution`, `pr_create`, `pr_create_gh`, `pr_status`, `rounds`); this
//! module re-exports them, so callers keep using `shell::git::<item>`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use fleetify_backend::services::clone::{self, CloneAuth};
use fleetify_core::git::Profile as GitProfile;
use fleetify_core::process::tokio_command;
use serde_json::{json, Value};

mod attribution;
mod exec;
mod guards;
mod pr_create;
mod pr_create_gh;
mod pr_status;
mod redact;
mod repo;
mod rounds;
mod tools;

use attribution::*;
pub use exec::*;
pub(crate) use guards::*;
pub use pr_create::*;
pub use pr_create_gh::*;
pub use pr_status::*;
pub(crate) use redact::*;
pub use repo::*;
pub use rounds::*;
pub use tools::*;

#[cfg(test)]
mod tests;
