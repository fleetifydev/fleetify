//! Each provider's native permission modes, ranked.

use super::*;

pub(super) const CLAUDE_MODES: &[PermMode] = &[
    PermMode {
        id: "default",
        label: "Ask permissions",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "acceptEdits",
        label: "Accept edits",
        rank: PermissionRank::AcceptEdits,
    },
    PermMode {
        id: "plan",
        label: "Plan mode",
        rank: PermissionRank::ReadOnly,
    },
    PermMode {
        id: "bypassPermissions",
        label: "Bypass permissions",
        rank: PermissionRank::Auto,
    },
];
// The bridge auto-allows every tool in `agent` (`cursor_is_bypass`), and keeps
// `ask` on Cursor's agent mode behind the approval dialog.
pub(super) const CURSOR_MODES: &[PermMode] = &[
    PermMode {
        id: "agent",
        label: "Agent",
        rank: PermissionRank::Auto,
    },
    PermMode {
        id: "plan",
        label: "Plan",
        rank: PermissionRank::ReadOnly,
    },
    PermMode {
        id: "ask",
        label: "Ask (read-only)",
        rank: PermissionRank::Ask,
    },
];
// Grok Build's ACP permission tiers. Mirrors the Claude four — grok's bridge
// maps these onto its `--permission-mode` surface (plan → ACP `plan` mode;
// bypassPermissions/dontAsk/agent auto-allow via `grok_is_bypass`). The bridge
// also recognises `auto`/`dontAsk` bypass aliases, but they aren't distinct UI
// tiers, so the picker exposes the four that map cleanly. The bridge keeps
// `acceptEdits` behind the approval dialog for every tool, so it ranks as
// asking.
pub(super) const GROK_MODES: &[PermMode] = &[
    PermMode {
        id: "default",
        label: "Ask permissions",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "acceptEdits",
        label: "Accept edits",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "plan",
        label: "Plan mode",
        rank: PermissionRank::ReadOnly,
    },
    PermMode {
        id: "bypassPermissions",
        label: "Bypass permissions",
        rank: PermissionRank::Auto,
    },
];
// Copilot's CLI has no plan flag, so the bridge runs `plan` as `ask`.
pub(super) const COPILOT_MODES: &[PermMode] = &[
    PermMode {
        id: "ask",
        label: "Ask permissions",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "plan",
        label: "Plan mode",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "autopilot",
        label: "Autopilot",
        rank: PermissionRank::Auto,
    },
];
// OpenCode's own config decides whether its agents ask, and by default its
// `build` agent runs tools without asking, so `build` ranks with the
// auto-approve modes. Its `plan` agent asks before edits and commands.
pub(super) const OPENCODE_MODES: &[PermMode] = &[
    PermMode {
        id: "build",
        label: "Build",
        rank: PermissionRank::Auto,
    },
    PermMode {
        id: "plan",
        label: "Plan",
        rank: PermissionRank::Ask,
    },
];
// The bridge has no plan mode for Kimi: `plan` runs as `ask`.
pub(super) const KIMI_MODES: &[PermMode] = &[
    PermMode {
        id: "ask",
        label: "Ask permissions",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "plan",
        label: "Plan mode",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "yolo",
        label: "YOLO (bypass)",
        rank: PermissionRank::Auto,
    },
];
// The three native tiers in order: review asks, proceeding in the sandbox
// sits between asking and proceeding always.
pub(super) const ANTIGRAVITY_MODES: &[PermMode] = &[
    PermMode {
        id: "request-review",
        label: "Request review",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "proceed-in-sandbox",
        label: "Proceed in sandbox",
        rank: PermissionRank::AcceptEdits,
    },
    PermMode {
        id: "always-proceed",
        label: "Always proceed (YOLO)",
        rank: PermissionRank::Auto,
    },
];
/// The Antigravity CLI runs over ACP (`agy acp`), so it asks through Fleet's
/// dialog and takes Fleet's `acceptEdits` and `plan`. The two native ids stay,
/// so sessions saved with them keep working.
pub(super) const ANTIGRAVITY_CLI_MODES: &[PermMode] = &[
    PermMode {
        id: "request-review",
        label: "Request review",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "acceptEdits",
        label: "Accept edits",
        rank: PermissionRank::AcceptEdits,
    },
    // agy's own planning mode; the bridge also refuses every write in it.
    // Ranked with asking, as the clamps rank a plan they can't vouch for.
    PermMode {
        id: "plan",
        label: "Plan mode",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "always-proceed",
        label: "Always proceed (YOLO)",
        rank: PermissionRank::Auto,
    },
];
pub(super) const HTTP_MODES: &[PermMode] = &[
    PermMode {
        id: "default",
        label: "Ask permissions",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "acceptEdits",
        label: "Accept edits",
        rank: PermissionRank::AcceptEdits,
    },
    PermMode {
        id: "bypassPermissions",
        label: "Bypass permissions",
        rank: PermissionRank::Auto,
    },
];
pub(super) const HERMES_MODES: &[PermMode] = HTTP_MODES;
/// The agents the generic ACP bridge drives (Kilo, Cline, Qwen Code, Goose,
/// Kiro, oh-my-pi, OpenClaw): it asks through Fleet's dialog, and `plan`
/// takes the agent's planning mode, or asks and refuses every write for an
/// agent that has none.
pub(super) const ACP_MODES: &[PermMode] = &[
    PermMode {
        id: "default",
        label: "Ask permissions",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "acceptEdits",
        label: "Accept edits",
        rank: PermissionRank::AcceptEdits,
    },
    // Ranked with asking, as the clamps rank a plan they can't vouch for:
    // an agent may run reads without asking, and some run more.
    PermMode {
        id: "plan",
        label: "Plan mode",
        rank: PermissionRank::Ask,
    },
    PermMode {
        id: "bypassPermissions",
        label: "Bypass permissions",
        rank: PermissionRank::Auto,
    },
];
pub(super) const SANDBOX_TOGGLE: &[&str] = &["off", "on"];

/// Native permission surface per provider (§9).
pub fn permission_capability(provider_id: &str) -> PermissionCapability {
    match provider_id {
        "claude-code" => PermissionCapability::Modes {
            modes: CLAUDE_MODES,
            sandbox: None,
        },
        "codex-cli" => PermissionCapability::ApprovalSandbox {
            approvals: &["untrusted", "on-request", "never"],
            sandboxes: CODEX_SANDBOXES,
        },
        "antigravity-cli" => PermissionCapability::Modes {
            modes: ANTIGRAVITY_CLI_MODES,
            sandbox: None,
        },
        "antigravity-sdk" => PermissionCapability::Modes {
            modes: ANTIGRAVITY_MODES,
            sandbox: Some(SANDBOX_TOGGLE),
        },
        "cursor-cli" => PermissionCapability::Modes {
            modes: CURSOR_MODES,
            sandbox: None,
        },
        "grok-build" => PermissionCapability::Modes {
            modes: GROK_MODES,
            sandbox: None,
        },
        "github-copilot" => PermissionCapability::Modes {
            modes: COPILOT_MODES,
            sandbox: None,
        },
        "opencode" => PermissionCapability::Modes {
            modes: OPENCODE_MODES,
            sandbox: None,
        },
        "kimi-code" => PermissionCapability::Modes {
            modes: KIMI_MODES,
            sandbox: None,
        },
        "hermes-agent" => PermissionCapability::Modes {
            modes: HERMES_MODES,
            sandbox: None,
        },
        "perplexity" => PermissionCapability::None,
        id if crate::bridges::acp_agent::profile(id).is_some() => PermissionCapability::Modes {
            modes: ACP_MODES,
            sandbox: None,
        },
        // All HTTP providers → Fleetify agentic-runner tiers.
        _ => PermissionCapability::Modes {
            modes: HTTP_MODES,
            sandbox: None,
        },
    }
}
