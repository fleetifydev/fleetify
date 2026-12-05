//! Codex's two permission axes: approval policy and sandbox.

use super::*;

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
pub(super) fn codex_known_rank(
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
