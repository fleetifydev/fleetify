//! What an attached server's policy lets its tools do (spec §9.2). The
//! policy is a floor under the session's own permission mode:
//!
//! - `read_only`: write and command tools are neither offered nor run.
//! - `ask`: write and command tools ask on every call, whatever the
//!   session's mode; "Always allow" is neither offered nor honoured.
//! - `full`: no extra prompt; the agent's own permission mode applies.
//!
//! A session in plan mode gets the read tools alone. One call is asked
//! about once (ruling R48): under `ask` the server endpoint or the agentic
//! executor asks, so a CLI bridge's own ask for a server tool is approved
//! by itself ([`bridge_ask`]).

use super::model::Policy;

/// What a server tool does to the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolClass {
    /// Looks only. `download` counts: its local write stays in the
    /// session's folder.
    Read,
    /// Changes files.
    Write,
    /// Runs a command.
    Shell,
}

/// The class of server tool `tool` (a bare name); none for another name.
pub fn class_of(tool: &str) -> Option<ToolClass> {
    match tool {
        "read_file" | "list_dir" | "grep" | "glob" | "download" => Some(ToolClass::Read),
        "write_file" | "edit_file" | "upload" => Some(ToolClass::Write),
        "run_command" => Some(ToolClass::Shell),
        _ => None,
    }
}

/// Whether the agent is offered tools of `class` (and may run them): read
/// tools always, the others unless the server is read-only or the session
/// is in plan mode.
pub fn listed(policy: Policy, plan_mode: bool, class: ToolClass) -> bool {
    class == ToolClass::Read || !(plan_mode || policy == Policy::ReadOnly)
}

/// Whether a call of a tool of `class` asks the user first, on top of the
/// session's own mode: write and command tools of an `ask` server.
pub fn must_ask(policy: Policy, plan_mode: bool, class: ToolClass) -> bool {
    listed(policy, plan_mode, class) && class != ToolClass::Read && policy == Policy::Ask
}

/// What a CLI bridge does with its own ask for a server tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BridgeAsk {
    /// Approve it unasked: the server endpoint asks instead.
    AutoApprove,
    /// Turn it down: the tool may not run.
    Deny,
    /// Put it to the user as any other.
    PassThrough,
}

/// The one-asker rule (R48) for a bridge's ask about a tool of `class`.
pub fn bridge_ask(policy: Policy, plan_mode: bool, class: ToolClass) -> BridgeAsk {
    if class == ToolClass::Read {
        BridgeAsk::PassThrough
    } else if !listed(policy, plan_mode, class) {
        BridgeAsk::Deny
    } else if must_ask(policy, plan_mode, class) {
        BridgeAsk::AutoApprove
    } else {
        BridgeAsk::PassThrough
    }
}

/// `(slug, tool)` of a server tool's name, `server_<slug>__<tool>` or, as
/// Claude names MCP tools, `mcp__server_<slug>__<tool>`; split at the last
/// `__`. None for any other name.
pub fn split_tool_name(name: &str) -> Option<(&str, &str)> {
    let name = name.strip_prefix("mcp__").unwrap_or(name);
    let (slug, tool) = name.strip_prefix("server_")?.rsplit_once("__")?;
    (!slug.is_empty() && !tool.is_empty()).then_some((slug, tool))
}

/// Whether a session's permission mode is plan mode.
pub fn plan_mode(permission_mode: Option<&str>) -> bool {
    permission_mode == Some("plan")
}
