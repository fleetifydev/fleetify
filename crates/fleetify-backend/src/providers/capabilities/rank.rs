//! Ranking a stored permission mode, for the permission clamp.

use super::codex::codex_known_rank;
use super::*;

/// The Fleet-canonical ids a provider's bridge still accepts besides its own
/// (docs/PERMISSIONS.md), ranked by what that bridge does with them,
/// bypass ids included: an id a provider doesn't list ranks by the side of
/// the clamp ([`rank_for`]), so the ones a bridge honours are listed.
pub(super) fn canonical_mode_ranks(provider_id: &str) -> &'static [(&'static str, PermissionRank)] {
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
/// execution tool Auto routing can pick.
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
pub(super) fn known_rank(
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
