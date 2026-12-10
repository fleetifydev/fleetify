//! Is a CLI agent installed, and is it signed in? One answer for every
//! surface that asks.
//!
//! Settings → Agents, onboarding, the per-account list and Auto routing all
//! read this module, so they can't disagree. Each agent is checked against
//! what the agent itself reads: its own `auth status` command where one
//! exists (Claude Code, Codex), otherwise the credential files, OS keychain
//! items, env vars and Fleetify-stored keys it authenticates with (the
//! catalog's `auth_indicators`). Usage artifacts such as `~/.claude/projects`
//! never count: a single signed-out run creates them.
//!
//! The login commands Fleetify runs on the user's behalf live here too
//! ([`login_spec`]), next to the binary resolution they share with the scan.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fleetify_core::process::tokio_command;
use serde::Serialize;
use serde_json::Value;

use crate::providers::{AuthIndicator, ProviderSpec};

mod files;
mod indicators;
mod install;
mod keychain;
mod login;
mod refusals;
mod status_probe;

use files::*;
use keychain::*;
use status_probe::*;

pub use indicators::indicators_fire;
pub use install::{
    detect_install, python_module_installed, resolve_agy_bin, resolve_bin, resolve_copilot_bin,
    resolve_grok_bin, resolve_hermes_bin, terminal_login_hint, PythonProbe,
};
pub use login::{
    hermes_key_var, login_spec, save_hermes_key, HermesKeyError, LoginKind, LoginSpec,
    HERMES_KEY_PROVIDERS,
};
pub use refusals::{
    apply_sign_in_verdicts, keys_fingerprint_given, note_sign_in_rejected,
    note_sign_in_rejected_with, note_signed_in, note_signed_in_with, sign_in_rejected,
};
pub use status_probe::{parse_status_output, status_probe_for, StatusProbe};

// ─── Where to look ───────────────────────────────────────────────────────

/// Where to evaluate an agent's sign-in state: the HOME its relative paths
/// resolve against, plus the env overrides the agent is spawned with (a
/// per-account `CLAUDE_CONFIG_DIR`, or the relocated HOME/XDG bundle).
#[derive(Debug, Clone)]
pub struct AuthCtx {
    pub home: PathBuf,
    pub env: HashMap<String, String>,
    /// Fall back to this process's environment for variables `env` doesn't
    /// set, as a spawned agent inherits it. Off in tests for hermetic checks.
    pub inherit_process_env: bool,
}

impl AuthCtx {
    /// The System account: the real HOME and the inherited environment.
    pub fn system() -> Self {
        Self {
            home: fleetify_core::user_home(),
            env: HashMap::new(),
            inherit_process_env: true,
        }
    }

    /// An account whose agent runs with `env` on top of the inherited
    /// environment. A `HOME` (or `USERPROFILE`) override relocates every
    /// home-relative path.
    pub fn with_env(env: impl IntoIterator<Item = (String, String)>) -> Self {
        let env: HashMap<String, String> = env.into_iter().collect();
        let home = env
            .get("HOME")
            .or_else(|| env.get("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(fleetify_core::user_home);
        Self {
            home,
            env,
            inherit_process_env: true,
        }
    }

    /// A variable as the agent would see it. Empty or blank counts as unset.
    pub fn var(&self, name: &str) -> Option<String> {
        let v = match self.env.get(name) {
            Some(v) => Some(v.clone()),
            None if self.inherit_process_env => std::env::var(name).ok(),
            None => None,
        };
        v.filter(|s| !s.trim().is_empty())
    }

    /// `$<env>/<env_subdir>` when `env` is set, else `~/<home_dir>`.
    fn config_dir(&self, env: &str, env_subdir: &str, home_dir: &str) -> PathBuf {
        match self.var(env) {
            Some(dir) if env_subdir.is_empty() => PathBuf::from(dir),
            Some(dir) => PathBuf::from(dir).join(env_subdir),
            None if home_dir.is_empty() => self.home.clone(),
            None => self.home.join(home_dir),
        }
    }
}

// ─── The verdict ─────────────────────────────────────────────────────────

/// Does the agent need a sign-in before it can answer? OpenCode and its
/// fork Kilo don't: their free models run with no credentials, and a paid
/// provider is an optional extra.
pub fn sign_in_required(id: &str) -> bool {
    !matches!(id, "opencode" | "kilo-cli")
}

/// Is `spec` signed in for `ctx`? `bin` is the resolved binary (the status
/// probe runs it); `None` means not installed, which is never signed in.
pub async fn agent_signed_in(spec: &ProviderSpec, bin: Option<&str>, ctx: &AuthCtx) -> bool {
    let Some(bin) = bin else {
        return false;
    };
    if !sign_in_required(spec.id) {
        return true;
    }
    if let Some(probe) = status_probe_for(spec.id) {
        if let Some(answer) = run_status_probe(bin, &probe, ctx).await {
            return answer;
        }
    }
    indicators_fire(ctx, spec.auth_indicators)
        || (spec.id == "github-copilot" && gh_cli_signed_in(ctx))
}

#[cfg(test)]
mod tests;
