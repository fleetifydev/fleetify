//! Per-provider / per-model capability descriptors for the native
//! effort + permission UI. Lookup module (not fields on the catalog
//! literals) so each provider is an independent, testable unit. See
//! docs/superpowers/specs/2026-06-05-effort-permission-architecture-design.md.

use serde::{Deserialize, Serialize};

use crate::providers::{ProviderKind, ProviderSpec};

/// When a config change for a provider's bridge takes effect.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Apply {
    /// Read at process start; a change re-spawns on the next message.
    Spawn,
    /// Applied mid-session via ACP `session/set_config_option`.
    Live,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct ConfigTiming {
    pub permission: Apply,
    pub effort: Apply,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct PermMode {
    pub id: &'static str,
    pub label: &'static str,
    /// What this mode lets the agent do without asking, for the spawn and
    /// dispatch clamps. Backend-only: the picker doesn't need it.
    #[serde(skip)]
    pub rank: PermissionRank,
}

/// How much an agent may do without asking the user, least to most. The
/// spawn and dispatch clamps compare ranks across providers: an agent may
/// only start, or hand work to, an agent at its own rank or below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PermissionRank {
    /// Reads only; no edits, no commands.
    ReadOnly,
    /// Asks before edits and commands.
    Ask,
    /// Edits without asking, or another tier between asking and running
    /// freely.
    AcceptEdits,
    /// Runs tools without asking. Unknown modes rank here too.
    Auto,
}

/// A provider's native permission surface.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PermissionCapability {
    /// A single mode enum, optionally with an independent OS-sandbox
    /// toggle (Antigravity/Qwen). `sandbox` is the list of
    /// sandbox values, or `None` when the provider has no sandbox axis.
    Modes {
        modes: &'static [PermMode],
        sandbox: Option<&'static [&'static str]>,
    },
    /// Two orthogonal axes — a true cross-product (Codex only).
    ApprovalSandbox {
        approvals: &'static [&'static str],
        sandboxes: &'static [&'static str],
    },
    /// No tool-authorization concept (Perplexity).
    None,
}

/// Optional per-tool allow/deny matrix overlay for agents that have one
/// (Cursor, Copilot, OpenCode, Kimi).
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct ToolMatrixCapability {
    pub tools: &'static [&'static str],
    pub decisions: &'static [&'static str],
    pub supports_glob: bool,
}

/// A model's native effort surface.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EffortCapability {
    /// Discrete level set (subset of low|medium|high|xhigh|max).
    Levels {
        levels: Vec<String>,
        default: String,
    },
    /// Gemini 3 style thinking-level (low|high|…).
    ThinkingLevel {
        levels: Vec<String>,
        default: String,
    },
    /// Token thinking-budget (Gemini 2.5). `default` `-1` = dynamic.
    Budget {
        min: i64,
        max: i64,
        default: i64,
        can_disable: bool,
    },
    /// On/off thinking switch (Kimi, DeepSeek V3.2, Qwen).
    Toggle { default: bool },
    /// Intrinsic / non-reasoning — no effort control.
    None,
}

impl EffortCapability {
    /// Build from a registry `effort` JSON object (renderer-identical shape).
    pub fn from_json(v: &serde_json::Value) -> Option<EffortCapability> {
        serde_json::from_value(v.clone()).ok()
    }
}

const CLAUDE_MODES: &[PermMode] = &[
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
const CURSOR_MODES: &[PermMode] = &[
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
const GROK_MODES: &[PermMode] = &[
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
const COPILOT_MODES: &[PermMode] = &[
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
const OPENCODE_MODES: &[PermMode] = &[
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
const KIMI_MODES: &[PermMode] = &[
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
const ANTIGRAVITY_MODES: &[PermMode] = &[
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
const ANTIGRAVITY_CLI_MODES: &[PermMode] = &[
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
const HTTP_MODES: &[PermMode] = &[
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
const HERMES_MODES: &[PermMode] = HTTP_MODES;
/// The agents the generic ACP bridge drives (Kilo, Cline, Qwen Code, Goose,
/// Kiro, oh-my-pi, OpenClaw): it asks through Fleet's dialog, and `plan`
/// takes the agent's planning mode, or asks and refuses every write for an
/// agent that has none.
const ACP_MODES: &[PermMode] = &[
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
const SANDBOX_TOGGLE: &[&str] = &["off", "on"];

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

/// The Fleet-canonical ids a provider's bridge still accepts besides its own
/// (docs/PERMISSIONS.md), ranked by what that bridge does with them,
/// bypass ids included: an id a provider doesn't list ranks by the side of
/// the clamp ([`rank_for`]), so the ones a bridge honours are listed.
fn canonical_mode_ranks(provider_id: &str) -> &'static [(&'static str, PermissionRank)] {
    use PermissionRank::*;
    match provider_id {
        // `dontAsk` denies what Claude's permission rules don't allow,
        // rather than ask: it ranks with asking.
        "claude-code" => &[("dangerouslySkipPermissions", Auto), ("dontAsk", Ask)],
        "grok-build" => &[
            ("dontAsk", Auto),
            ("dangerouslySkipPermissions", Auto),
            ("agent", Auto),
        ],
        // The bridge keeps `acceptEdits` behind the approval dialog too.
        "cursor-cli" => &[
            ("default", Ask),
            ("acceptEdits", Ask),
            ("bypassPermissions", Auto),
            ("dontAsk", Auto),
            ("dangerouslySkipPermissions", Auto),
        ],
        "kimi-code" => &[
            ("default", Ask),
            ("acceptEdits", Ask),
            ("bypassPermissions", Auto),
            ("dontAsk", Auto),
        ],
        "github-copilot" => &[
            ("default", Ask),
            ("acceptEdits", AcceptEdits),
            ("bypassPermissions", Auto),
            ("dontAsk", Auto),
        ],
        // `proceed-in-sandbox` is no longer offered, but sessions saved with
        // it run as `request-review`; as a target it keeps the rank it had.
        "antigravity-cli" => &[
            ("default", Ask),
            ("proceed-in-sandbox", AcceptEdits),
            ("bypassPermissions", Auto),
            ("dontAsk", Auto),
        ],
        // The SDK runs `plan` as its chat tier.
        "antigravity-sdk" => &[
            ("default", Ask),
            ("acceptEdits", AcceptEdits),
            ("plan", Ask),
            ("bypassPermissions", Auto),
        ],
        // OpenCode runs every id but `plan` in its `build` agent.
        "opencode" => &[
            ("default", Auto),
            ("acceptEdits", Auto),
            ("bypassPermissions", Auto),
            ("dontAsk", Auto),
            ("dangerouslySkipPermissions", Auto),
        ],
        // Hermes has no plan mode: `plan` runs as `default`.
        "hermes-agent" => &[
            ("plan", Ask),
            ("dontAsk", Auto),
            ("dangerouslySkipPermissions", Auto),
        ],
        // The agentic runner has no plan mode either.
        _ => &[("plan", Ask)],
    }
}

/// Which side of a clamp a rank is for. It decides what a mode a provider
/// doesn't list, and the routing sentinel, rank as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RankSide {
    /// The agent asking to start or hand work to another: ranked low when in
    /// doubt.
    Caller,
    /// The agent being started or handed work: ranked high when in doubt.
    Target,
}

impl RankSide {
    fn unknown(self) -> PermissionRank {
        match self {
            RankSide::Caller => PermissionRank::ReadOnly,
            RankSide::Target => PermissionRank::Auto,
        }
    }
}

/// The tools the routing sentinel `auto` can run a turn on: every tool
/// `services::routing::persist::agent_kind_to_str` names, and every
/// execution tool `services::routing::auto_pool::select_routes` picks.
pub const AUTO_ROUTE_TOOLS: &[&str] = &[
    "claude-code",
    "anthropic",
    "openai",
    "gemini-api",
    "codex-cli",
    "kimi-code",
    "github-copilot",
];

/// The rank of `mode` on `provider_id`: what an agent there may do without
/// asking. Modes come from the provider's own list, then the canonical ids
/// its bridge accepts; Codex ranks its approval policy in the sandbox it
/// gets (`codex_sandbox` is the session's override). Any other id ranks by
/// `side`: high for a target, low for a caller. A tool that isn't a provider
/// (the routing sentinel `auto`) runs each turn on one of
/// [`AUTO_ROUTE_TOOLS`], so it takes the highest rank there for a target
/// and the lowest for a caller.
pub fn rank_for(
    side: RankSide,
    provider_id: &str,
    mode: &str,
    codex_sandbox: Option<&str>,
) -> PermissionRank {
    if crate::providers::find_provider(provider_id).is_none() {
        let ranks = AUTO_ROUTE_TOOLS
            .iter()
            .map(|tool| known_rank(side, tool, mode, codex_sandbox).unwrap_or(side.unknown()));
        let rank = match side {
            RankSide::Caller => ranks.min(),
            RankSide::Target => ranks.max(),
        };
        return rank.unwrap_or(side.unknown());
    }
    known_rank(side, provider_id, mode, codex_sandbox).unwrap_or(side.unknown())
}

/// The rank of `mode` as a target, with no sandbox override.
pub fn permission_rank(provider_id: &str, mode: &str) -> PermissionRank {
    rank_for(RankSide::Target, provider_id, mode, None)
}

/// The rank of `mode` on `provider_id` for `side`, or `None` when the
/// provider doesn't know it.
fn known_rank(
    side: RankSide,
    provider_id: &str,
    mode: &str,
    codex_sandbox: Option<&str>,
) -> Option<PermissionRank> {
    match permission_capability(provider_id) {
        // No tools to authorize.
        PermissionCapability::None => Some(PermissionRank::ReadOnly),
        PermissionCapability::ApprovalSandbox { .. } => codex_known_rank(side, mode, codex_sandbox),
        // Neither Antigravity bridge acts on `proceed-in-sandbox` (the CLI
        // runs it as `request-review`, the SDK as its chat tier), so the
        // agent asking gets no more than asking from it. As a target it keeps
        // the native tier's rank.
        PermissionCapability::Modes { .. }
            if side == RankSide::Caller
                && mode == "proceed-in-sandbox"
                && provider_id.starts_with("antigravity-") =>
        {
            Some(PermissionRank::Ask)
        }
        PermissionCapability::Modes { modes, .. } => modes
            .iter()
            .find(|m| m.id == mode)
            .map(|m| m.rank)
            .or_else(|| {
                canonical_mode_ranks(provider_id)
                    .iter()
                    .find(|(id, _)| *id == mode)
                    .map(|(_, rank)| *rank)
            }),
    }
}

/// Codex's sandbox tiers, least to most access.
pub const CODEX_SANDBOXES: &[&str] = &["read-only", "workspace-write", "danger-full-access"];

/// Codex's approval policy and sandbox for a stored permission mode, or
/// `None` for an id Codex doesn't know. Codex's own approval ids pass
/// through; the Fleet-canonical ids map onto both axes.
pub fn codex_policy(mode: &str) -> Option<(&'static str, &'static str)> {
    Some(match mode {
        "default" | "untrusted" => ("untrusted", "workspace-write"),
        "acceptEdits" | "on-request" => ("on-request", "workspace-write"),
        "bypassPermissions" | "dontAsk" | "never" => ("never", "danger-full-access"),
        "plan" => ("never", "read-only"),
        _ => return None,
    })
}

/// The rank of one Codex approval policy in one sandbox.
pub fn codex_rank(approval: &str, sandbox: &str) -> PermissionRank {
    use PermissionRank::*;
    match (approval, sandbox) {
        // Never asks, and the sandbox blocks every write.
        ("never", "read-only") => ReadOnly,
        // Asks before anything but a few known read-only commands.
        ("untrusted", _) => Ask,
        // Runs inside the sandbox without asking, and asks to leave it.
        ("on-request", "read-only") => Ask,
        ("on-request", "workspace-write") => AcceptEdits,
        // Never asks outside a read-only sandbox, or runs with no sandbox.
        _ => Auto,
    }
}

/// The rank of a Codex session in `mode`, in the sandbox it gets: the
/// session's override when Codex knows it, as the bridge applies it, else
/// the mode's own. `None` for a mode Codex doesn't know.
///
/// As a target, approval `never` ranks auto whatever the sandbox. Codex's
/// sandbox covers its commands and edits, not MCP tools, which run outside
/// it; every non-staff Codex session mounts `fleet_browser` and the user's
/// MCP servers, and under `never` Codex calls them without asking (its MCP
/// approvals never reach Fleetify's handler). As a caller it keeps the rank
/// of what the user granted.
fn codex_known_rank(
    side: RankSide,
    mode: &str,
    sandbox_override: Option<&str>,
) -> Option<PermissionRank> {
    let (approval, derived) = codex_policy(mode)?;
    if side == RankSide::Target && approval == "never" {
        return Some(PermissionRank::Auto);
    }
    let sandbox = sandbox_override
        .filter(|s| CODEX_SANDBOXES.contains(s))
        .unwrap_or(derived);
    Some(codex_rank(approval, sandbox))
}

/// The rank of a Codex session as a target. An unknown mode ranks highest.
pub fn codex_session_rank(mode: &str, sandbox_override: Option<&str>) -> PermissionRank {
    rank_for(RankSide::Target, "codex-cli", mode, sandbox_override)
}

/// Per-tool allow/deny matrix for agents that expose one (§9). Tool
/// names are each agent's real vocabulary; they differ per agent.
pub fn tool_matrix(provider_id: &str) -> Option<ToolMatrixCapability> {
    match provider_id {
        "opencode" => Some(ToolMatrixCapability {
            tools: &[
                "read",
                "edit",
                "bash",
                "glob",
                "grep",
                "webfetch",
                "websearch",
            ],
            decisions: &["allow", "ask", "deny"],
            supports_glob: true,
        }),
        "cursor-cli" => Some(ToolMatrixCapability {
            tools: &["Read", "Write", "Shell", "WebFetch", "Mcp"],
            decisions: &["allow", "deny"],
            supports_glob: true,
        }),
        "github-copilot" => Some(ToolMatrixCapability {
            tools: &["shell", "write", "read"],
            decisions: &["allow", "deny"],
            supports_glob: true,
        }),
        "kimi-code" => Some(ToolMatrixCapability {
            tools: &["mcp_tool"],
            decisions: &["allow", "deny"],
            supports_glob: true,
        }),
        _ => None,
    }
}

/// Native effort surface for one provider+model — resolved from the embedded
/// registry snapshot (single source of truth; see `catalog_snapshot`).
pub fn effort_capability(provider_id: &str, model_id: &str) -> EffortCapability {
    crate::providers::catalog_snapshot::snapshot_effort(provider_id, model_id)
}

/// When permission/effort changes apply for a provider's bridge (§8).
pub fn config_timing(provider_id: &str) -> ConfigTiming {
    match provider_id {
        "opencode" | "cursor-cli" | "grok-build" | "hermes-agent" => ConfigTiming {
            permission: Apply::Live,
            effort: Apply::Live,
        },
        "github-copilot" => ConfigTiming {
            permission: Apply::Spawn,
            effort: Apply::Live,
        },
        _ => ConfigTiming {
            permission: Apply::Spawn,
            effort: Apply::Spawn,
        },
    }
}

/// One model's id paired with its native effort surface — serialized
/// alongside the tile so the renderer can gate the effort control per
/// model without a second round-trip.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ModelEffort {
    pub id: &'static str,
    pub effort: EffortCapability,
}

/// Everything the renderer needs to render native permission + effort
/// controls for one provider tile. CLI agents have empty `default_models`
/// so their `model_efforts` is empty — those models live in the renderer's
/// static `CLI_MODELS` and carry their own descriptors.
#[derive(Debug, Clone, Serialize)]
pub struct TileCapabilities {
    pub permission: PermissionCapability,
    pub tool_matrix: Option<ToolMatrixCapability>,
    pub timing: ConfigTiming,
    pub model_efforts: Vec<ModelEffort>,
    pub server_tools: ServerTools,
}

/// Whether a provider's agent gets the tools of the servers attached to
/// its session, and how.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServerTools {
    /// Over MCP: the CLI mounts each server's endpoint.
    Mcp,
    /// In-process, in Fleetify's own agentic loop.
    Agentic,
    /// Not at all, for the reason the UI shows.
    None { reason: String },
}

/// Why Antigravity can't take attached servers.
const ANTIGRAVITY_NO_SERVERS: &str =
    "Antigravity keeps one MCP list for every session, so it can't take per-session servers.";
/// Why a provider that runs without tools can't use attached servers.
const NO_TOOLS_NO_SERVERS: &str = "This model runs without tools, so it can't use servers.";

/// How provider `spec`'s agent can use attached servers. The CLI agents
/// that take per-session MCP get them over MCP once Attach is verified
/// with them; until then they say so.
pub fn server_tools(spec: &ProviderSpec) -> ServerTools {
    let none = |reason: String| ServerTools::None { reason };
    match spec.id {
        "claude-code" | "codex-cli" | "grok-build" => ServerTools::Mcp,
        "antigravity-cli" | "antigravity-sdk" => none(ANTIGRAVITY_NO_SERVERS.into()),
        // The plain chat bridges: Ollama's models can't be trusted with
        // tool calls, and Perplexity answers searches.
        "ollama" | "ollama-cloud" | "perplexity" => none(NO_TOOLS_NO_SERVERS.into()),
        // An agent that takes no MCP servers at all.
        id if id == "pi-agent"
            || crate::bridges::acp_agent::profile(id).is_some_and(|p| !p.mcp_servers) =>
        {
            none(format!(
                "{} takes no MCP servers, so it can't use servers.",
                spec.display_name
            ))
        }
        _ if spec.kind == ProviderKind::Cli => none(format!(
            "Attach isn't verified for {} yet.",
            spec.display_name
        )),
        // Every other HTTP provider runs Fleetify's agentic loop.
        _ => ServerTools::Agentic,
    }
}

/// Capability bundle for one provider spec. Pure — safe to call per tile.
pub fn tile_capabilities(spec: &'static crate::providers::ProviderSpec) -> TileCapabilities {
    TileCapabilities {
        permission: permission_capability(spec.id),
        tool_matrix: tool_matrix(spec.id),
        timing: config_timing(spec.id),
        model_efforts: spec
            .default_models
            .iter()
            .map(|m| ModelEffort {
                id: m.id,
                effort: effort_capability(spec.id, m.id),
            })
            .collect(),
        server_tools: server_tools(spec),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_capability_serializes_with_kind_tag() {
        let cap = PermissionCapability::Modes {
            modes: &[PermMode {
                id: "default",
                label: "Ask permissions",
                rank: PermissionRank::Ask,
            }],
            sandbox: None,
        };
        let v = serde_json::to_value(cap).unwrap();
        assert_eq!(v["kind"], "modes");
        assert_eq!(v["modes"][0]["id"], "default");
        // The rank stays in the backend; the picker's payload is unchanged.
        assert_eq!(
            v["modes"][0],
            serde_json::json!({"id": "default", "label": "Ask permissions"})
        );
    }

    /// Each provider's own bypass and auto-approve modes rank with Claude's
    /// `bypassPermissions`, so the clamps can't be stepped around through
    /// another provider's vocabulary.
    #[test]
    fn auto_approve_modes_rank_highest_on_every_provider() {
        for (provider, mode) in [
            ("claude-code", "bypassPermissions"),
            ("grok-build", "bypassPermissions"),
            ("grok-build", "agent"),
            ("cursor-cli", "agent"),
            ("github-copilot", "autopilot"),
            ("kimi-code", "yolo"),
            ("antigravity-cli", "always-proceed"),
            ("antigravity-sdk", "always-proceed"),
            ("opencode", "build"),
            ("hermes-agent", "bypassPermissions"),
            ("codex-cli", "never"),
            ("codex-cli", "bypassPermissions"),
            ("openai", "bypassPermissions"),
        ] {
            assert_eq!(
                permission_rank(provider, mode),
                PermissionRank::Auto,
                "{provider} {mode}"
            );
        }
    }

    /// Claude's `dontAsk` denies any tool its permission rules don't allow,
    /// rather than ask: it ranks with asking on both sides.
    #[test]
    fn claude_dont_ask_ranks_ask_on_both_sides() {
        for side in [RankSide::Caller, RankSide::Target] {
            assert_eq!(
                rank_for(side, "claude-code", "dontAsk", None),
                PermissionRank::Ask
            );
        }
    }

    #[test]
    fn unknown_modes_rank_highest() {
        for provider in [
            "claude-code",
            "codex-cli",
            "cursor-cli",
            "kimi-code",
            "openai",
        ] {
            for mode in [
                "",
                "nope",
                "dontAsk",
                "Default",
                "dangerouslySkipPermissions",
            ] {
                // Claude knows `dontAsk` as its own mode.
                if provider == "claude-code" && mode == "dontAsk" {
                    continue;
                }
                assert_eq!(
                    permission_rank(provider, mode),
                    PermissionRank::Auto,
                    "{provider} {mode:?}"
                );
            }
        }
    }

    #[test]
    fn modes_rank_by_what_their_bridge_does() {
        use PermissionRank::*;
        for (provider, mode, rank) in [
            ("claude-code", "plan", ReadOnly),
            ("claude-code", "default", Ask),
            ("claude-code", "acceptEdits", AcceptEdits),
            ("cursor-cli", "plan", ReadOnly),
            ("cursor-cli", "ask", Ask),
            ("cursor-cli", "default", Ask),
            // Copilot and Kimi run `plan` as ask; so do Hermes and the
            // agentic runner, which have no plan mode.
            ("github-copilot", "plan", Ask),
            ("github-copilot", "ask", Ask),
            ("github-copilot", "acceptEdits", AcceptEdits),
            ("kimi-code", "plan", Ask),
            ("hermes-agent", "plan", Ask),
            ("openai", "plan", Ask),
            ("openai", "default", Ask),
            ("opencode", "plan", Ask),
            // OpenCode runs the canonical ids in its `build` agent.
            ("opencode", "default", Auto),
            ("antigravity-cli", "request-review", Ask),
            ("antigravity-cli", "proceed-in-sandbox", AcceptEdits),
            ("antigravity-cli", "default", Ask),
            // Codex, by approval policy in the mode's own sandbox; as a
            // target, `never` (plan's policy) ranks auto.
            ("codex-cli", "plan", Auto),
            ("codex-cli", "untrusted", Ask),
            ("codex-cli", "default", Ask),
            ("codex-cli", "on-request", AcceptEdits),
            ("codex-cli", "acceptEdits", AcceptEdits),
            // No tools at all.
            ("perplexity", "bypassPermissions", ReadOnly),
        ] {
            assert_eq!(permission_rank(provider, mode), rank, "{provider} {mode}");
        }
    }

    /// As a target, Codex in approval `never` runs MCP tools without asking,
    /// outside its own sandbox, so it ranks auto whatever its sandbox. As a
    /// caller it keeps what the user granted.
    #[test]
    fn codex_never_ranks_auto_as_a_target_whatever_its_sandbox() {
        use PermissionRank::*;
        use RankSide::*;
        for (mode, sandbox) in [
            ("plan", None),
            ("never", Some("read-only")),
            ("plan", Some("read-only")),
            ("never", None),
        ] {
            assert_eq!(
                rank_for(Target, "codex-cli", mode, sandbox),
                Auto,
                "{mode} {sandbox:?}"
            );
        }
        assert_eq!(rank_for(Caller, "codex-cli", "plan", None), ReadOnly);
        assert_eq!(
            rank_for(Caller, "codex-cli", "never", Some("read-only")),
            ReadOnly
        );
        // The other policies keep their rank on both sides.
        assert_eq!(rank_for(Target, "codex-cli", "untrusted", None), Ask);
        assert_eq!(
            rank_for(Target, "codex-cli", "on-request", None),
            AcceptEdits
        );
    }

    /// Neither Antigravity bridge acts on `proceed-in-sandbox`, so the agent
    /// asking gets no more than asking from it; as a target it keeps the
    /// native tier's rank.
    #[test]
    fn proceed_in_sandbox_ranks_ask_for_a_caller() {
        for provider in ["antigravity-cli", "antigravity-sdk"] {
            assert_eq!(
                rank_for(RankSide::Caller, provider, "proceed-in-sandbox", None),
                PermissionRank::Ask,
                "{provider}"
            );
            assert_eq!(
                rank_for(RankSide::Target, provider, "proceed-in-sandbox", None),
                PermissionRank::AcceptEdits,
                "{provider}"
            );
        }
    }

    /// Codex's sandbox override is half of its permission: `never` asks
    /// nothing, and only the read-only sandbox keeps that harmless.
    #[test]
    fn codex_ranks_the_sandbox_it_actually_gets() {
        use PermissionRank::*;
        assert_eq!(codex_session_rank("plan", Some("danger-full-access")), Auto);
        assert_eq!(codex_session_rank("plan", Some("workspace-write")), Auto);
        assert_eq!(
            codex_session_rank("on-request", Some("danger-full-access")),
            Auto
        );
        assert_eq!(codex_session_rank("on-request", Some("read-only")), Ask);
        // As a target `never` ranks auto in any sandbox; as a caller the
        // read-only sandbox keeps it read-only.
        assert_eq!(codex_session_rank("never", Some("read-only")), Auto);
        assert_eq!(
            rank_for(RankSide::Caller, "codex-cli", "never", Some("read-only")),
            ReadOnly
        );
        assert_eq!(
            codex_session_rank("untrusted", Some("danger-full-access")),
            Ask
        );
        // An override Codex doesn't know is ignored, as the bridge ignores it.
        assert_eq!(
            rank_for(RankSide::Caller, "codex-cli", "plan", Some("bogus")),
            ReadOnly
        );
        assert_eq!(codex_session_rank("nope", None), Auto);
    }

    /// `auto` runs each turn on one of the tools routing picks, so as a
    /// target a mode ranks as high as it does on any of them, and as a
    /// caller as low.
    #[test]
    fn the_routing_sentinel_ranks_by_the_tools_it_routes_to() {
        use PermissionRank::*;
        use RankSide::*;
        assert_eq!(permission_rank("auto", "default"), Ask);
        // Codex's plan runs MCP tools without asking.
        assert_eq!(permission_rank("auto", "plan"), Auto);
        assert_eq!(permission_rank("auto", "bypassPermissions"), Auto);
        assert_eq!(rank_for(Caller, "auto", "default", None), Ask);
        assert_eq!(rank_for(Caller, "auto", "plan", None), ReadOnly);
        assert_eq!(rank_for(Caller, "auto", "bypassPermissions", None), Auto);
        assert_eq!(rank_for(Caller, "auto", "nope", None), ReadOnly);
        assert_eq!(rank_for(Target, "auto", "nope", None), Auto);
    }

    /// A mode a provider doesn't list ranks high for the agent being started
    /// or handed work, and low for the agent asking.
    #[test]
    fn an_unknown_mode_ranks_high_as_a_target_and_low_as_a_caller() {
        use PermissionRank::*;
        use RankSide::*;
        for provider in [
            "claude-code",
            "codex-cli",
            "cursor-cli",
            "kimi-code",
            "openai",
        ] {
            assert_eq!(rank_for(Target, provider, "nope", None), Auto, "{provider}");
            assert_eq!(
                rank_for(Caller, provider, "nope", None),
                ReadOnly,
                "{provider}"
            );
        }
    }

    /// The bypass ids each bridge still honours are listed, so a caller in
    /// one keeps its rank.
    #[test]
    fn the_bypass_aliases_each_bridge_honours_rank_auto_for_callers() {
        for (provider, mode) in [
            ("claude-code", "dangerouslySkipPermissions"),
            ("grok-build", "agent"),
            ("grok-build", "dontAsk"),
            ("cursor-cli", "bypassPermissions"),
            ("cursor-cli", "dangerouslySkipPermissions"),
            ("github-copilot", "bypassPermissions"),
            ("github-copilot", "dontAsk"),
            ("kimi-code", "bypassPermissions"),
            ("kimi-code", "dontAsk"),
            ("opencode", "bypassPermissions"),
            ("opencode", "default"),
            ("hermes-agent", "dontAsk"),
            ("antigravity-cli", "bypassPermissions"),
            ("antigravity-cli", "dontAsk"),
            ("antigravity-sdk", "bypassPermissions"),
            ("codex-cli", "dontAsk"),
        ] {
            assert_eq!(
                rank_for(RankSide::Caller, provider, mode, None),
                PermissionRank::Auto,
                "{provider} {mode}"
            );
        }
    }

    /// Cursor, Kimi and Grok keep `acceptEdits` behind the approval dialog
    /// for every tool, so it ranks as asking there.
    #[test]
    fn accept_edits_ranks_ask_where_the_bridge_asks_for_everything() {
        for provider in ["cursor-cli", "kimi-code", "grok-build"] {
            for side in [RankSide::Caller, RankSide::Target] {
                assert_eq!(
                    rank_for(side, provider, "acceptEdits", None),
                    PermissionRank::Ask,
                    "{provider}"
                );
            }
        }
        assert_eq!(
            permission_rank("github-copilot", "acceptEdits"),
            PermissionRank::AcceptEdits
        );
    }

    /// The tools listed for `auto` are every tool routing can pick.
    #[test]
    fn the_auto_route_tools_cover_routing() {
        use crate::services::routing::traits::AgentKind::*;
        for agent in [Claude, OpenAI, Gemini, Codex, Kimi, GitHubCopilot] {
            let tool = crate::services::routing::persist::agent_kind_to_str(agent);
            assert!(AUTO_ROUTE_TOOLS.contains(&tool), "{tool}");
        }
        for (cli, key) in [(true, true), (false, true), (true, false)] {
            for route in
                crate::services::routing::auto_pool::select_routes(&|_| cli, &|_| key, true)
            {
                assert!(
                    AUTO_ROUTE_TOOLS.contains(&route.execution_tool.as_str()),
                    "{}",
                    route.execution_tool
                );
            }
        }
        for tool in AUTO_ROUTE_TOOLS {
            assert!(crate::providers::find_provider(tool).is_some(), "{tool}");
        }
    }

    #[test]
    fn ranks_order_least_to_most() {
        use PermissionRank::*;
        assert!(ReadOnly < Ask && Ask < AcceptEdits && AcceptEdits < Auto);
    }

    #[test]
    fn effort_capability_serializes_with_kind_tag() {
        let none = serde_json::to_value(EffortCapability::None).unwrap();
        assert_eq!(none["kind"], "none");
        let levels = serde_json::to_value(EffortCapability::Levels {
            levels: vec!["low".into(), "high".into()],
            default: "high".into(),
        })
        .unwrap();
        assert_eq!(levels["kind"], "levels");
        assert_eq!(levels["default"], "high");
    }

    #[test]
    fn effort_from_json_roundtrips_each_kind() {
        use super::EffortCapability::*;
        let levels = serde_json::json!({"kind":"levels","levels":["low","high"],"default":"high"});
        assert_eq!(
            super::EffortCapability::from_json(&levels),
            Some(Levels {
                levels: vec!["low".into(), "high".into()],
                default: "high".into()
            })
        );
        assert_eq!(
            super::EffortCapability::from_json(&serde_json::json!({"kind":"none"})),
            Some(None)
        );
        assert_eq!(
            super::EffortCapability::from_json(
                &serde_json::json!({"kind":"toggle","default":true})
            ),
            Some(Toggle { default: true })
        );
        assert_eq!(
            super::EffortCapability::from_json(
                &serde_json::json!({"kind":"budget","min":0,"max":10,"default":-1,"can_disable":true})
            ),
            Some(Budget {
                min: 0,
                max: 10,
                default: -1,
                can_disable: true
            })
        );
        assert_eq!(
            super::EffortCapability::from_json(&serde_json::json!({"bad":1})),
            Option::None
        );
    }

    #[test]
    fn timing_serializes_snake_case() {
        let t = ConfigTiming {
            permission: Apply::Spawn,
            effort: Apply::Live,
        };
        let v = serde_json::to_value(t).unwrap();
        assert_eq!(v["permission"], "spawn");
        assert_eq!(v["effort"], "live");
    }

    #[test]
    fn config_timing_marks_acp_bridges_live() {
        assert_eq!(
            config_timing("opencode"),
            ConfigTiming {
                permission: Apply::Live,
                effort: Apply::Live
            }
        );
        assert_eq!(
            config_timing("cursor-cli"),
            ConfigTiming {
                permission: Apply::Live,
                effort: Apply::Live
            }
        );
        assert_eq!(
            config_timing("grok-build"),
            ConfigTiming {
                permission: Apply::Live,
                effort: Apply::Live
            }
        );
        assert_eq!(
            config_timing("hermes-agent"),
            ConfigTiming {
                permission: Apply::Live,
                effort: Apply::Live
            }
        );
        // Copilot: tools at spawn, effort live.
        assert_eq!(
            config_timing("github-copilot"),
            ConfigTiming {
                permission: Apply::Spawn,
                effort: Apply::Live
            }
        );
        // Spawn-fixed.
        assert_eq!(
            config_timing("claude-code"),
            ConfigTiming {
                permission: Apply::Spawn,
                effort: Apply::Spawn
            }
        );
        assert_eq!(
            config_timing("codex-cli"),
            ConfigTiming {
                permission: Apply::Spawn,
                effort: Apply::Spawn
            }
        );
        assert_eq!(
            config_timing("openai"),
            ConfigTiming {
                permission: Apply::Spawn,
                effort: Apply::Spawn
            }
        );
    }

    #[test]
    fn permission_capability_per_provider() {
        // Claude: 4 modes (default/acceptEdits/plan/bypassPermissions), no sandbox.
        match permission_capability("claude-code") {
            PermissionCapability::Modes { modes, sandbox } => {
                assert!(modes.iter().any(|m| m.id == "plan"));
                assert_eq!(modes.len(), 4);
                assert!(sandbox.is_none());
            }
            _ => panic!("claude must be Modes"),
        }
        // Codex: two-axis cross-product.
        match permission_capability("codex-cli") {
            PermissionCapability::ApprovalSandbox {
                approvals,
                sandboxes,
            } => {
                assert_eq!(approvals, &["untrusted", "on-request", "never"]);
                assert_eq!(
                    sandboxes,
                    &["read-only", "workspace-write", "danger-full-access"]
                );
            }
            _ => panic!("codex must be ApprovalSandbox"),
        }
        // Antigravity CLI: ACP modes, no sandbox toggle; the SDK keeps both.
        match permission_capability("antigravity-cli") {
            PermissionCapability::Modes { modes, sandbox } => {
                assert_eq!(modes.len(), 4);
                assert!(sandbox.is_none());
            }
            _ => panic!("agy must be Modes"),
        }
        match permission_capability("antigravity-sdk") {
            PermissionCapability::Modes { modes, sandbox } => {
                assert_eq!(modes.len(), 3);
                assert!(sandbox.is_some());
            }
            _ => panic!("the Antigravity SDK must be Modes + sandbox"),
        }
        // Perplexity: None.
        assert_eq!(
            permission_capability("perplexity"),
            PermissionCapability::None
        );
        // An HTTP provider: agentic tiers, 3 modes.
        match permission_capability("openai") {
            PermissionCapability::Modes { modes, sandbox } => {
                assert_eq!(modes.len(), 3);
                assert!(!modes.iter().any(|m| m.id == "plan"));
                assert!(sandbox.is_none());
            }
            _ => panic!("openai must be Modes"),
        }
        // Grok Build: the Claude-style four (default/acceptEdits/plan/
        // bypassPermissions), no sandbox.
        match permission_capability("grok-build") {
            PermissionCapability::Modes { modes, sandbox } => {
                assert_eq!(modes.len(), 4);
                assert!(modes.iter().any(|m| m.id == "plan"));
                assert!(modes.iter().any(|m| m.id == "bypassPermissions"));
                assert!(sandbox.is_none());
            }
            _ => panic!("grok-build must be Modes"),
        }
        // HTTP-tier providers (incl. the *-api siblings of CLI agents) fall to the agentic tiers.
        assert_eq!(
            permission_capability("kimi-api"),
            PermissionCapability::Modes {
                modes: HTTP_MODES,
                sandbox: None
            }
        );
        assert_eq!(
            permission_capability("gemini-api"),
            PermissionCapability::Modes {
                modes: HTTP_MODES,
                sandbox: None
            }
        );
    }

    #[test]
    fn tool_matrix_for_allow_deny_agents() {
        let oc = tool_matrix("opencode").expect("opencode has a matrix");
        assert!(oc.tools.contains(&"bash"));
        assert_eq!(oc.decisions, &["allow", "ask", "deny"]);
        assert!(oc.supports_glob);

        let cop = tool_matrix("github-copilot").expect("copilot has a matrix");
        assert!(cop.tools.contains(&"shell"));
        assert_eq!(cop.decisions, &["allow", "deny"]);

        // Non-matrix agents → None.
        assert!(tool_matrix("claude-code").is_none());
        assert!(tool_matrix("codex-cli").is_none());
        assert!(tool_matrix("openai").is_none());
    }

    #[test]
    fn tile_capabilities_bundles_provider_and_model_caps() {
        let openai = crate::providers::CATALOG
            .iter()
            .find(|s| s.id == "openai")
            .expect("openai in catalog");
        let caps = tile_capabilities(openai);
        assert!(matches!(
            caps.permission,
            PermissionCapability::Modes { .. }
        ));
        assert!(matches!(caps.timing.permission, Apply::Spawn));
        assert!(
            !caps.model_efforts.is_empty(),
            "openai ships curated models"
        );
        let claude = crate::providers::CATALOG
            .iter()
            .find(|s| s.id == "claude-code")
            .expect("claude in catalog");
        let ccaps = tile_capabilities(claude);
        assert!(
            matches!(ccaps.permission, PermissionCapability::Modes { modes, .. } if modes.len() == 4)
        );
        assert!(ccaps.model_efforts.is_empty());
    }

    #[test]
    fn effort_capability_is_model_specific() {
        use EffortCapability::*;
        // Every assertion pins a (provider id, model id) pair that EXISTS in
        // the embedded registry snapshot (assets/models-snapshot.json), so the
        // value is the snapshot's effort descriptor — not a hardcoded default.

        // levels — Claude: full set (xhigh + max), default high.
        assert_eq!(
            effort_capability("claude-code", "claude-opus-5"),
            Levels {
                levels: vec![
                    "low".into(),
                    "medium".into(),
                    "high".into(),
                    "xhigh".into(),
                    "max".into(),
                    "ultra_code".into()
                ],
                default: "high".into(),
            }
        );
        // levels — Claude Sonnet: xhigh + max, but no ultra_code.
        assert_eq!(
            effort_capability("claude-code", "claude-sonnet-5"),
            Levels {
                levels: vec![
                    "low".into(),
                    "medium".into(),
                    "high".into(),
                    "xhigh".into(),
                    "max".into()
                ],
                default: "high".into(),
            }
        );
        // levels — OpenAI GPT-5.5: `none` up to `xhigh`, no `minimal`; default medium.
        assert_eq!(
            effort_capability("openai", "gpt-5.5"),
            Levels {
                levels: vec![
                    "none".into(),
                    "low".into(),
                    "medium".into(),
                    "high".into(),
                    "xhigh".into()
                ],
                default: "medium".into(),
            }
        );
        // levels — Codex: no `minimal`, adds `xhigh`.
        assert!(matches!(effort_capability("codex-cli", "gpt-5.5"),
            Levels { levels, .. } if !levels.iter().any(|s| s == "minimal") && levels.iter().any(|s| s == "xhigh")));

        // budget — Gemini 2.5: flash can disable, pro cannot.
        assert!(matches!(
            effort_capability("gemini-api", "gemini-2.5-flash"),
            Budget {
                can_disable: true,
                ..
            }
        ));
        assert!(matches!(
            effort_capability("gemini-api", "gemini-2.5-pro"),
            Budget {
                can_disable: false,
                ..
            }
        ));

        // thinking_level — Gemini 3.x: [low, high], default high.
        assert_eq!(
            effort_capability("gemini-api", "gemini-3.6-flash"),
            ThinkingLevel {
                levels: vec!["low".into(), "high".into()],
                default: "high".into(),
            }
        );

        // levels — Grok: 4.3 is graded; the non-reasoning sibling is none.
        assert!(matches!(
            effort_capability("grok", "grok-4.3"),
            Levels { .. }
        ));
        assert_eq!(
            effort_capability("grok", "grok-4.20-0309-non-reasoning"),
            None
        );

        // none — non-reasoning models resolve to None even when present.
        assert_eq!(
            effort_capability("claude-code", "claude-haiku-4-5-20251001"),
            None
        );
        assert_eq!(effort_capability("openai", "gpt-4.1"), None);
        // Anthropic HTTP compat advertises no effort → None (CLI-only).
        assert_eq!(effort_capability("anthropic", "claude-opus-5-5"), None);
        // Unknown provider/model (absent from snapshot) → None.
        assert_eq!(effort_capability("ollama", "llama3"), None);
    }
}
