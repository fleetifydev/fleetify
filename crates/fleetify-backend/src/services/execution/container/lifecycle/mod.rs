//! Container lifecycle: probing, provisioning, aborting, tearing down.
//!
//! Two flavours share one code path, and the difference matters at every
//! step here:
//!
//! * `docker-attach` — the user's own container. We exec into it and touch
//!   nothing else. Deleting the session must NOT stop it.
//! * `docker-run` — Fleetify provisions it from an image with the session's
//!   host workdir bind-mounted, so the agent edits the user's real checkout
//!   and host git keeps working. We own it, so we tear it down.
//!
//! The argv builders are pure so the whole shape is unit-testable with no
//! daemon; only the thin `async` wrappers talk to `docker`.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::recipe::{ComposeService, ContainerFile, ContainerImage};
use crate::services::execution::container::docker_cli::{
    container_id_re, run_docker, run_docker_with_input,
};
use crate::services::execution::target::DOCKER_SCHEME as DOCKER_MARKER;

mod argv;
mod cache;
mod compose;
mod credential_copy;
mod image;
mod install;
mod ready;
mod teardown;

pub use argv::*;
pub use cache::*;
use compose::*;
use credential_copy::*;
use image::*;
use install::*;
pub use ready::*;
pub use teardown::*;

/// Last non-blank line of a docker error, which is where its actual message
/// lives — the rest is usually a usage dump.
fn last_line(text: &str) -> Option<String> {
    text.trim()
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
}

/// The path a provisioned container's workspace is mounted at. Fixed rather
/// than mirroring the host path: host paths are frequently Windows
/// (`C:\Users\…`), which is not a legal container path at all.
pub const WORKSPACE_MOUNT: &str = "/workspace";

#[cfg(test)]
mod pull_progress_tests;

#[cfg(test)]
mod build_source_tests;

#[cfg(test)]
mod pull_hint_tests;

#[cfg(test)]
mod install_failure_tests;

#[cfg(test)]
mod install_memory_tests;

#[cfg(test)]
mod tests;
