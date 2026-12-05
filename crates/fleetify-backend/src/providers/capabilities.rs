//! Per-provider / per-model capability descriptors for the native
//! effort + permission UI. Lookup module (not fields on the catalog
//! literals) so each provider is an independent, testable unit. See
//! docs/superpowers/specs/2026-06-05-effort-permission-architecture-design.md.

use serde::{Deserialize, Serialize};

mod codex;
mod permission_modes;
mod rank;
mod tile;

pub use codex::{codex_policy, codex_rank, codex_session_rank, CODEX_SANDBOXES};
pub use permission_modes::permission_capability;
pub use rank::{permission_rank, rank_for, RankSide, AUTO_ROUTE_TOOLS};
pub use tile::{
    config_timing, effort_capability, server_tools, tile_capabilities, tool_matrix, ModelEffort,
    ServerTools, TileCapabilities,
};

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

#[cfg(test)]
mod tests;
