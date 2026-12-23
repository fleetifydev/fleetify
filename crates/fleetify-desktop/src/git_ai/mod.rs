//! AI-driven git helpers: the commit message, PR summary, review and
//! failure diagnosis behind the `git_generate_*`, `git_review_diff` and
//! `git_diagnose_failure` commands.
//!
//! Each spawns the session's CLI in one-shot mode (`claude --print`,
//! `codex exec`) with the prompt on
//! stdin and captures the stdout. No persistent session, no bridge —
//! these are renderer-driven one-shots used by the Quick Commit and
//! Create PR pipelines (and pre-PR Review dialog).
//!
//! The diff and the repository state reach the CLI on stdin, so it runs in
//! the user's private helper folder ([`fleetify_core::helper_cwd`]), not in
//! the repository: a CLI loads settings, hooks, MCP servers and instructions
//! from the folder it starts in, and a helper run loads only the user's own.
//!
//! Truncation thresholds: 30 kB commit diff, 60 kB PR diff, 50/20 kB
//! committed/working review diffs.
//!
//! One module per helper (`commit_message`, `pr_summary`, `review`,
//! `diagnose`), the CLI run they share (`cli`), the recovery policy
//! (`recovery`) and what carries it out (`apply`); this module re-exports
//! them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use fleetify_core::text::{prefix_within_bytes, truncate_chars};
use serde_json::{json, Value};

use crate::git;

mod apply;
mod cli;
mod commit_message;
mod diagnose;
mod pr_summary;
mod recovery;
mod review;

pub use apply::*;
use cli::*;
pub use commit_message::*;
pub use diagnose::*;
pub use pr_summary::*;
pub use recovery::*;
pub use review::*;

#[cfg(test)]
mod tests;
