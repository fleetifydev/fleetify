//! Which agents may run on a server, and how each signs in there (spec
//! §9.3). Claude Code, Codex, the ACP agents (OpenCode, Cursor, Grok Build,
//! GitHub Copilot, Kimi Code, Hermes and the generic ACP ones), Pi, and API
//! agents with tools run on a server; Antigravity is refused by name.
//!
//! The binary is the one the server's probe found. The API-key env comes
//! from the agent's container profile (`container::spec_for`), where it has
//! one: a server, like a container, sits on the other side of a boundary.
//! The install commands come from that profile or the catalog's install
//! hints ([`RemoteProfile::install_posix`], [`RemoteProfile::install_windows`]).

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
    /// the install terminal, over the catalog's; none to use the catalog's
    /// ([`install_windows`](Self::install_windows)).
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

    /// What installs the agent on a Linux or macOS server, run by `/bin/sh`:
    /// its container profile's install, else the catalog's Linux hint, else
    /// its one hint. None where Fleetify knows none.
    pub fn install_posix(&self) -> Option<&'static str> {
        if !matches!(self.support, RemoteSupport::Supported) {
            return None;
        }
        self.container()
            .and_then(|c| c.install_sh)
            .or_else(|| {
                let spec = find_provider(self.provider_id)?;
                Some(spec.install_hints.map_or(spec.install_hint, |h| h.linux))
            })
            .filter(|cmd| !cmd.is_empty())
    }

    /// What installs the agent on a Windows server, run in PowerShell: the
    /// profile's own, else the catalog's Windows hint, else its one hint
    /// when that is an npm install (which PowerShell runs as is). None
    /// where Fleetify knows none.
    pub fn install_windows(&self) -> Option<&'static str> {
        if !matches!(self.support, RemoteSupport::Supported) {
            return None;
        }
        self.install_ps
            .or_else(|| {
                let spec = find_provider(self.provider_id)?;
                match spec.install_hints {
                    Some(hints) => Some(hints.windows),
                    None => Some(spec.install_hint).filter(|h| h.starts_with("npm ")),
                }
            })
            .filter(|cmd| !cmd.is_empty())
    }
}

/// The refusal of an Antigravity agent.
const ANTIGRAVITY_REFUSED: &str =
    "Antigravity can't run on a server. Pick another agent for this session, or run it here.";

/// What an Auto session is told.
pub const AUTO_REFUSED: &str = "Auto can't run on a server yet. Pick an agent for this session.";

/// A CLI agent that asks on its own stdio (ACP, Pi's RPC) and installs as
/// the catalog says: what most server profiles are.
const fn stdio_agent(
    provider_id: &'static str,
    label: &'static str,
    login_args: &'static [&'static str],
) -> RemoteProfile {
    RemoteProfile {
        provider_id,
        label,
        login_args,
        login_forward: None,
        asks_over_tunnel: false,
        support: RemoteSupport::Supported,
        install_ps: None,
        needs_git_bash: false,
    }
}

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
    // The ACP agents with a bridge of their own. Sign-ins run in the
    // visible sign-in terminal (`cli_auth::login_spec`, the catalog's
    // login hints); an interactive one (Hermes' `model`) works there too.
    stdio_agent("opencode", "OpenCode", &["auth", "login"]),
    stdio_agent("cursor-cli", "Cursor CLI", &["login"]),
    stdio_agent("grok-build", "Grok Build", &["login", "--device-auth"]),
    stdio_agent("github-copilot", "GitHub Copilot CLI", &["login"]),
    stdio_agent("kimi-code", "Kimi Code", &["login"]),
    stdio_agent("hermes-agent", "Hermes Agent", &["model"]),
    // The generic ACP agents (`bridges::acp_agent`). Qwen Code signs in
    // inside its own UI (`/auth`), so its terminal just starts it.
    stdio_agent(
        "kilo-cli",
        "Kilo CLI",
        &["auth", "login", "--provider", "kilo"],
    ),
    stdio_agent("kiro-cli", "Kiro CLI", &["login"]),
    stdio_agent("cline-cli", "Cline", &["auth"]),
    stdio_agent("qwen-code", "Qwen Code", &[]),
    stdio_agent("goose", "Goose", &["configure"]),
    stdio_agent("oh-my-pi", "oh-my-pi", &["login"]),
    // No `--install-daemon` on a server: that would leave a service behind.
    stdio_agent("openclaw", "OpenClaw", &["onboard"]),
    // Pi over its RPC mode; it signs in inside its own UI (`/login`).
    stdio_agent("pi-agent", "Pi", &[]),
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
            "{} can't run on a server yet. Pick another agent for this session, or run it here.",
            agent_label(provider_id)
        ),
    }
}

/// Why an API model can't work on a server: the turn would give it no
/// tools there (`model` is its name, as the session has it).
pub fn no_tools_reason(model: &str) -> String {
    format!(
        "{model} can't work on a server: it has no tools. Pick a CLI agent or a model with tools."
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
