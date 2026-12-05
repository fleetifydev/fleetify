//! What a provider tile shows: the tool matrix, effort, when changes apply,
//! and the bundle of all of it.

use super::*;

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
    }
}
