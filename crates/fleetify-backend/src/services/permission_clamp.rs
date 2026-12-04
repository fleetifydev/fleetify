//! The spawn and dispatch clamps: an agent may only start, or hand work to,
//! an agent that runs with no more permission than it has itself.
//!
//! Ranks come per provider from `providers::capabilities::rank_for`, so one
//! provider's auto-approve mode can't stand in for another's ask mode. The
//! caller is ranked by what the user granted it: its mode, and Codex's
//! sandbox override, with a mode its provider doesn't list or the routing
//! sentinel ranked low. The target is ranked by what it will actually do,
//! with doubt ranked high, which for a session in a container also counts
//! what the container changes (Claude and agy skip every prompt there, and
//! Codex runs without its own sandbox), and which counts the tools its
//! per-tool overrides allow.

use crate::models::session::Session;
use crate::providers::capabilities::{
    codex_policy, codex_rank, rank_for, PermissionRank, RankSide,
};
use crate::services::container::providers::CODEX_CONTAINER_SANDBOX;
use crate::services::exec_target::{parse as parse_target, ExecTarget};

/// The rank of `tool` in `mode` running inside a container, as a target.
fn container_rank(tool: &str, mode: &str, codex_sandbox: Option<&str>) -> PermissionRank {
    match tool {
        "claude-code" | "antigravity-cli" => PermissionRank::Auto,
        "codex-cli" => codex_policy(mode)
            .map(|(approval, _)| codex_rank(approval, CODEX_CONTAINER_SANDBOX))
            .unwrap_or(PermissionRank::Auto),
        _ => rank_for(RankSide::Target, tool, mode, codex_sandbox),
    }
}

/// What a session's per-tool overrides let it run without asking, which a
/// dispatched turn honours whatever the mode: an allowed shell, MCP or
/// unrecognised tool runs anything, an allowed edit or write edits. Allowed
/// reads, searches and fetches raise nothing.
fn overrides_rank(raw: Option<&str>) -> PermissionRank {
    crate::bridges::parse_tool_overrides(raw)
        .iter()
        .filter(|(_, decision)| decision.as_str() == "allow")
        .map(|(tool, _)| match tool.as_str() {
            "read" | "glob" | "grep" | "search" | "webfetch" | "websearch" | "fetch" => {
                PermissionRank::ReadOnly
            }
            "edit" | "write" | "multiedit" => PermissionRank::AcceptEdits,
            _ => PermissionRank::Auto,
        })
        .max()
        .unwrap_or(PermissionRank::ReadOnly)
}

/// Whether the agent in `s` runs in a container. A docker session with no
/// container recorded yet counts: a dispatched turn provisions one first.
fn in_container(s: &Session) -> bool {
    s.exec_mode.starts_with("docker") || matches!(s.exec_target(), ExecTarget::Container { .. })
}

/// Why `tool` in `mode` ranks as it does as a target, when its mode alone
/// doesn't say: a Codex session in approval `never` runs MCP tools without
/// asking, outside its sandbox (`capabilities::codex_known_rank`).
fn target_note(tool: &str, mode: &str) -> &'static str {
    match (tool, codex_policy(mode)) {
        ("codex-cli", Some(("never", _))) => {
            " (Codex in approval `never` runs MCP tools without asking, outside its sandbox)"
        }
        _ => "",
    }
}

/// What the user granted the agent in `s`, as the agent asking.
fn caller_rank(s: &Session) -> PermissionRank {
    // Fleet's agents may run with full access when the user picked that for
    // them (`fleet_agent_mode`): what Fleet starts or hands work to is then
    // held to the user's grant, not to the mode of Fleet's own tools.
    if s.title == "Staff Agent"
        && crate::services::fleet_agent_mode::get()
            == crate::services::fleet_agent_mode::AgentMode::Full
    {
        return PermissionRank::Auto;
    }
    rank_for(
        RankSide::Caller,
        &s.tool,
        &s.permission_mode,
        s.sandbox.as_deref(),
    )
}

/// What the agent in `s` will do when it runs, as the agent started or
/// handed work: its mode where it runs, raised by any tool it may run
/// without asking.
fn target_rank(s: &Session) -> PermissionRank {
    let mode = if in_container(s) {
        container_rank(&s.tool, &s.permission_mode, s.sandbox.as_deref())
    } else {
        rank_for(
            RankSide::Target,
            &s.tool,
            &s.permission_mode,
            s.sandbox.as_deref(),
        )
    };
    mode.max(overrides_rank(s.tool_overrides.as_deref()))
}

/// Refuses a spawn whose new agent, `tool` in `mode`, would rank above
/// `caller`. The new agent is ranked where `project_path` runs: a container
/// marker makes a docker session, where the container changes what some
/// providers do, as for a dispatch target. The error reads as the refusal
/// the caller sees.
pub fn check_spawn(
    caller: &Session,
    tool: &str,
    mode: &str,
    project_path: Option<&str>,
) -> Result<(), String> {
    let in_container =
        project_path.is_some_and(|p| matches!(parse_target(p), ExecTarget::Container { .. }));
    let rank = if in_container {
        container_rank(tool, mode, None)
    } else {
        rank_for(RankSide::Target, tool, mode, None)
    };
    if rank <= caller_rank(caller) {
        return Ok(());
    }
    let place = if in_container { " in a container" } else { "" };
    Err(format!(
        "permission clamp: a {} agent in `{}` mode cannot spawn a {tool} agent in `{mode}` \
         mode{place}, which runs with more permissions{}",
        caller.tool,
        caller.permission_mode,
        target_note(tool, mode)
    ))
}

/// Refuses a dispatch whose target would run above `caller`.
pub fn check_dispatch(caller: &Session, target: &Session) -> Result<(), String> {
    if target_rank(target) <= caller_rank(caller) {
        return Ok(());
    }
    let place = if in_container(target) {
        " in a container"
    } else {
        ""
    };
    Err(format!(
        "permission clamp: a {} agent in `{}` mode cannot dispatch to {:?}, a {} agent in `{}` \
         mode{place}, which runs with more permissions{}",
        caller.tool,
        caller.permission_mode,
        target.title,
        target.tool,
        target.permission_mode,
        target_note(&target.tool, &target.permission_mode)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use PermissionRank::*;

    fn granted_rank(tool: &str, mode: &str, codex_sandbox: Option<&str>) -> PermissionRank {
        rank_for(RankSide::Caller, tool, mode, codex_sandbox)
    }

    #[test]
    fn the_caller_keeps_its_codex_sandbox_override() {
        assert_eq!(granted_rank("codex-cli", "plan", None), ReadOnly);
        assert_eq!(
            granted_rank("codex-cli", "plan", Some("danger-full-access")),
            Auto
        );
        // Only Codex has the override; anyone else's sandbox column is not it.
        assert_eq!(
            granted_rank("claude-code", "plan", Some("danger-full-access")),
            ReadOnly
        );
    }

    /// A container skips prompts for some providers, which the target's rank
    /// must count.
    #[test]
    fn a_container_changes_what_some_providers_do() {
        assert_eq!(container_rank("claude-code", "plan", None), Auto);
        assert_eq!(
            container_rank("antigravity-cli", "request-review", None),
            Auto
        );
        // Codex keeps its approval policy, without its own sandbox.
        assert_eq!(container_rank("codex-cli", "plan", None), Auto);
        assert_eq!(container_rank("codex-cli", "default", None), Ask);
        assert_eq!(container_rank("codex-cli", "acceptEdits", None), Auto);
        assert_eq!(container_rank("codex-cli", "nope", None), Auto);
        // The ACP agents still ask over their own protocol.
        assert_eq!(container_rank("cursor-cli", "ask", None), Ask);
        assert_eq!(container_rank("kimi-code", "yolo", None), Auto);
    }

    #[test]
    fn allowed_overrides_raise_the_rank_by_what_they_run() {
        assert_eq!(overrides_rank(None), ReadOnly);
        assert_eq!(
            overrides_rank(Some(r#"{"bash":"deny","read":"allow"}"#)),
            ReadOnly
        );
        assert_eq!(
            overrides_rank(Some(r#"{"glob":"allow","webfetch":"allow"}"#)),
            ReadOnly
        );
        assert_eq!(overrides_rank(Some(r#"{"Write":"allow"}"#)), AcceptEdits);
        assert_eq!(
            overrides_rank(Some(r#"{"edit":"allow","read":"allow"}"#)),
            AcceptEdits
        );
        for shell in ["bash", "Shell", "shell", "Mcp", "mcp_tool", "something_new"] {
            let raw = format!(r#"{{"{shell}":"allow"}}"#);
            assert_eq!(overrides_rank(Some(&raw)), Auto, "{shell}");
        }
        assert_eq!(overrides_rank(Some(r#"{"bash":"ask"}"#)), ReadOnly);
    }

    /// A refusal over a Codex target in approval `never` says why it ranks
    /// so high whatever its sandbox.
    #[test]
    fn a_codex_never_refusal_says_mcp_tools_run_without_asking() {
        assert!(target_note("codex-cli", "plan").contains("MCP tools"));
        assert!(target_note("codex-cli", "never").contains("MCP tools"));
        assert_eq!(target_note("codex-cli", "untrusted"), "");
        assert_eq!(target_note("claude-code", "plan"), "");
    }

    #[test]
    fn rank_comparisons_cross_providers() {
        // Bypass reaches any provider's auto-approve mode.
        assert!(
            granted_rank("kimi-code", "yolo", None)
                <= granted_rank("claude-code", "bypassPermissions", None)
        );
        // Ask reaches a plan that only reads.
        assert!(
            granted_rank("cursor-cli", "plan", None)
                <= granted_rank("claude-code", "default", None)
        );
        // Codex's ask reaches Claude's.
        assert!(
            granted_rank("claude-code", "default", None)
                <= granted_rank("codex-cli", "untrusted", None)
        );
        // Ask does not reach auto-approve under another name.
        for (tool, mode) in [
            ("kimi-code", "yolo"),
            ("github-copilot", "autopilot"),
            ("antigravity-cli", "always-proceed"),
            ("codex-cli", "never"),
            ("cursor-cli", "agent"),
        ] {
            assert!(
                granted_rank(tool, mode, None) > granted_rank("claude-code", "default", None),
                "{tool} {mode}"
            );
        }
    }
}
