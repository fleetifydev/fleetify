//! Which agents may run on a server, and how each signs in there (spec
//! §9.3). Only Claude Code, Codex and API agents with tools run on a
//! server; every other CLI is refused, Antigravity by name.
//!
//! The binary, the API-key env and the install command come from the
//! agent's container profile (`container::spec_for`): a server, like a
//! container, sits on the other side of a boundary.

use crate::providers::{find_agent, find_provider};
use crate::services::container::{spec_for, ProviderContainerSpec};

/// Whether an agent can run on a server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteSupport {
    Supported,
    /// Refused, with what the user is told.
    Unsupported(&'static str),
}

/// How an agent runs and signs in on a server.
#[derive(Clone, Copy, Debug)]
pub struct RemoteProfile {
    /// Canonical provider id (`claude-code`, `codex-cli`, …).
    pub provider_id: &'static str,
    /// The name the user sees in refusals and buttons.
    pub label: &'static str,
    /// `<binary> <login_args…>` signs the CLI in on the server.
    pub login_args: &'static [&'static str],
    /// The port the sign-in's browser callback listens on, on the server.
    /// The sign-in terminal forwards it from this machine, so the browser
    /// here reaches it.
    pub login_forward: Option<u16>,
    /// The agent asks the user through Fleetify's permission tool, which it
    /// reaches over the reverse forward. Codex asks over its own protocol,
    /// on the agent's stdio.
    pub asks_over_tunnel: bool,
    pub support: RemoteSupport,
    /// What installs the agent on a Windows server, run in PowerShell in
    /// the install terminal; none where Fleetify knows no install there.
    pub install_ps: Option<&'static str>,
    /// The agent needs Git for Windows' `bash.exe` on a Windows server
    /// (Claude Code runs its shell commands in it).
    pub needs_git_bash: bool,
}

impl RemoteProfile {
    /// The agent's container profile, which names its binary, its API-key
    /// env and its install command.
    pub fn container(&self) -> Option<&'static ProviderContainerSpec> {
        spec_for(self.provider_id)
    }
}

/// The refusal of an Antigravity agent.
const ANTIGRAVITY_REFUSED: &str =
    "Antigravity can't run on a server. Pick Claude Code or Codex for this session, or run it here.";

/// What an Auto session is told.
pub const AUTO_REFUSED: &str =
    "Auto can't run on a server yet. Pick Claude Code or Codex for this session.";

const PROFILES: &[RemoteProfile] = &[
    RemoteProfile {
        provider_id: "claude-code",
        label: "Claude Code",
        login_args: &["auth", "login"],
        login_forward: None,
        asks_over_tunnel: true,
        support: RemoteSupport::Supported,
        install_ps: Some("irm https://claude.ai/install.ps1 | iex"),
        needs_git_bash: true,
    },
    RemoteProfile {
        provider_id: "codex-cli",
        label: "Codex",
        login_args: &["login"],
        // `codex login` waits for the browser on localhost:1455.
        login_forward: Some(1455),
        asks_over_tunnel: false,
        support: RemoteSupport::Supported,
        install_ps: Some("npm install -g @openai/codex"),
        needs_git_bash: false,
    },
    RemoteProfile {
        provider_id: "antigravity-cli",
        label: "Antigravity",
        login_args: &[],
        login_forward: None,
        asks_over_tunnel: false,
        support: RemoteSupport::Unsupported(ANTIGRAVITY_REFUSED),
        install_ps: None,
        needs_git_bash: false,
    },
    RemoteProfile {
        provider_id: "antigravity-sdk",
        label: "Antigravity",
        login_args: &[],
        login_forward: None,
        asks_over_tunnel: false,
        support: RemoteSupport::Unsupported(ANTIGRAVITY_REFUSED),
        install_ps: None,
        needs_git_bash: false,
    },
];

/// The server profile of `provider_id`. None for any CLI that has none,
/// and for API providers.
pub fn profile_for(provider_id: &str) -> Option<&'static RemoteProfile> {
    PROFILES.iter().find(|p| p.provider_id == provider_id)
}

/// The agent's name for the user: its server profile's label, else the
/// catalog's name, else the id itself.
pub fn agent_label(provider_id: &str) -> String {
    if let Some(p) = profile_for(provider_id) {
        return p.label.to_string();
    }
    find_provider(provider_id)
        .map(|p| p.display_name.to_string())
        .unwrap_or_else(|| provider_id.to_string())
}

/// Why `provider_id` can't run on a server: its profile's own refusal, or
/// the `agent_unsupported` copy with its name.
pub fn unsupported_reason(provider_id: &str) -> String {
    match profile_for(provider_id).map(|p| p.support) {
        Some(RemoteSupport::Unsupported(reason)) => reason.to_string(),
        _ => format!(
            "{} can't run on a server yet. Pick Claude Code or Codex for this session, or run it here.",
            agent_label(provider_id)
        ),
    }
}

/// Why an API model can't work on a server: the turn would give it no
/// tools there (`model` is its name, as the session has it).
pub fn no_tools_reason(model: &str) -> String {
    format!(
        "{model} can't work on a server: it has no tools. Pick Claude Code, Codex or a model with tools."
    )
}

/// Whether a session with `tool` may run on a server. Auto and the CLIs
/// without a supported profile are refused with what the user is told. An
/// API provider passes here; whether its model has tools is checked per
/// turn.
pub fn check_tool(tool: &str) -> Result<(), String> {
    if tool == "auto" {
        return Err(AUTO_REFUSED.to_string());
    }
    if find_agent(tool).is_none() {
        return Ok(());
    }
    match profile_for(tool).map(|p| p.support) {
        Some(RemoteSupport::Supported) => Ok(()),
        _ => Err(unsupported_reason(tool)),
    }
}
