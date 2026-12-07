//! What a provider tile shows: the tool matrix, effort, when changes apply,
//! and the bundle of all of it.

use super::*;
use crate::providers::{ProviderKind, ProviderSpec};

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
/// that take per-session MCP get them over MCP: Claude Code and Codex
/// mount each server's endpoint, and an ACP agent (its own bridge, or a
/// generic profile that takes MCP servers) is handed them in `session/new`.
/// One whose `initialize` doesn't take http MCP fails a turn that has
/// servers attached, saying so, rather than running without them
/// (`bridges::mcp::require_http_mcp`). Any other CLI isn't verified with
/// Attach and says so.
pub fn server_tools(spec: &ProviderSpec) -> ServerTools {
    let none = |reason: String| ServerTools::None { reason };
    match spec.id {
        // First: agy's generic profile takes MCP servers, but only into the
        // one list every session shares.
        "antigravity-cli" | "antigravity-sdk" => none(ANTIGRAVITY_NO_SERVERS.into()),
        "claude-code" | "codex-cli" | "grok-build" | "opencode" | "cursor-cli"
        | "github-copilot" | "kimi-code" | "hermes-agent" => ServerTools::Mcp,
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
        // A generic ACP agent that takes per-session MCP servers.
        id if crate::bridges::acp_agent::profile(id).is_some_and(|p| p.mcp_servers) => {
            ServerTools::Mcp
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
