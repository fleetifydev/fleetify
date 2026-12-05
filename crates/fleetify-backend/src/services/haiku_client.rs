//! Haiku one-shot caller. Wraps `claude --print --model
//! claude-haiku-4-5 …` for the helpers that make short one-shot model
//! calls; the prompts come from the caller.
//!
//! Uses the Claude CLI's built-in auth (OAuth `~/.claude/credentials.json`
//! or `ANTHROPIC_API_KEY` env) so no additional API-key plumbing lives
//! in the backend. The CLI must be installed (`npm install -g
//! @anthropic-ai/claude-code`); when it isn't, callers see a "claude
//! CLI not found" error and the haiku_breaker trips after a few
//! attempts (any orchestration falls back to its non-LLM path).

use std::time::Duration;

use anyhow::{anyhow, Result};

use super::haiku_breaker;

/// Default Haiku model id. Mirrors `meta_cost::HAIKU_MODEL`.
pub const DEFAULT_MODEL: &str = "claude-haiku-4-5";

/// Per-call timeout — keep agent's wallclock budget bounded; the
/// breaker handles cumulative slowness.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(25);

/// The folder a helper run starts in: the user's private helper folder
/// ([`fleetify_core::helper_cwd`]). When it can't be had, the run fails as a
/// spawn failure does.
fn helper_cwd() -> Result<std::path::PathBuf> {
    fleetify_core::helper_cwd::helper_cwd().map_err(|e| {
        haiku_breaker::record_haiku_failure();
        anyhow!("claude CLI helper folder: {e}")
    })
}

mod json;
mod oneshot;
mod streaming;

pub use json::extract_json_object;
pub use oneshot::{call_haiku, call_haiku_with_meta_cost};
pub use streaming::{call_model_streaming, call_model_streaming_with_meta_cost};

#[cfg(test)]
mod tests;
