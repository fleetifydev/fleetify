//! Building the Anthropic CLI and Codex bridges for a session row.

use super::*;

/// The effort a bridge really runs `model` with when the session asks for
/// `requested`, in the session vocabulary (`extra_high`, not `xhigh`).
/// `None` when the bridge sends no effort at all, so the agent's own default
/// applies. Mirrors each bridge's own mapping (`effort_to_claude`,
/// `effort_to_codex`, the OpenAI-compatible clamp); for the bridges that pass
/// the value through unchanged it is the requested effort.
pub(super) fn applied_effort(tool: &str, model: &str, requested: &str) -> Option<String> {
    if requested.is_empty() {
        return None;
    }
    let level = match tool {
        "claude-code" => crate::bridges::claude::effort_to_claude(requested, model)?,
        "codex-cli" => match crate::bridges::codex::effort_to_codex(requested) {
            "" => return None,
            l => l,
        },
        "openai" | "gemini-api" | "anthropic" => {
            if !matches!(
                crate::providers::capabilities::effort_capability(tool, model),
                crate::providers::capabilities::EffortCapability::Levels { .. }
            ) {
                return None;
            }
            match requested {
                "extra_high" | "xhigh" | "max" | "ultra_code" => "high",
                other => other,
            }
        }
        _ => requested,
    };
    Some(
        if level == "xhigh" {
            "extra_high"
        } else {
            level
        }
        .to_string(),
    )
}

/// The Claude bridge for a turn on `row`, run in `cwd`, as both senders
/// build it: the composer ([`run_send_flow`]) and a dispatch
/// ([`run_dispatched_task`]). Each sets what is its own afterwards: staff or
/// not, the system prompt, the handlers.
///
/// This is where the turn's conversation is decided: the row's upstream id,
/// `keep_upstream` for a terminal-linked row, and the mode of
/// [`turn_mode`]. The guard judges the same row by the same rules
/// (`cli_sessions::guard`), so a turn it clears as a new conversation runs
/// as one.
pub(super) fn claude_bridge_for(row: &Session, cwd: String) -> ClaudeBridge {
    let mut b = ClaudeBridge::new(row.id.clone(), cwd);
    b.claude_session_id = row.claude_session_id.clone();
    b.keep_upstream = cli_sessions::is_terminal_linked(row);
    b.session_mode = turn_mode(row);
    b.permission_mode = row.permission_mode.clone();
    b.model_name = row.model_name.clone();
    b.session_title = Some(row.title.clone());
    b.agent_template = row.agent_template.clone();
    b
}

/// The Codex bridge for `row`, run from `cwd`. Both senders build it here,
/// so a dispatched turn gets the row's sandbox override as a live turn does.
pub(super) fn codex_bridge_for(row: &Session, cwd: String, is_staff: bool) -> CodexBridge {
    let mut b = CodexBridge::new(
        row.id.clone(),
        cwd,
        row.permission_mode.clone(),
        row.model_name.clone(),
        row.effort.clone().unwrap_or_default(),
        is_staff,
        row.agent_template.clone(),
    );
    // The independent sandbox axis: the row's override, else the sandbox
    // its approval mode implies.
    b.sandbox = row.sandbox.clone();
    b
}
