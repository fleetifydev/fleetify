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

use serde_json::Value;

use super::attachments::AttachedServer;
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

/// The modes a server's policy puts agent `tool` in: `(read-only server,
/// ask server)`. Claude Code, Codex, Pi, the generic ACP agents and the API
/// agents take `plan` and `default`; the CLIs that name theirs otherwise
/// take their own. OpenCode runs in `build` on an ask server: its bridge
/// makes every edit, shell command and fetch ask there
/// (`bridges::opencode::SERVER_ASKING_CONFIG`), which its plan mode alone
/// doesn't do for shell commands. Hermes has no plan mode: on a read-only server it runs in
/// `default`, which asks before every edit and command, and its bridge
/// turns down whatever isn't a read (`AcpClient::deny_writes`), as every
/// ACP bridge does there.
pub fn server_modes(tool: &str) -> (&'static str, &'static str) {
    match tool {
        "github-copilot" | "kimi-code" => ("plan", "ask"),
        "opencode" => ("plan", "build"),
        "hermes-agent" => ("default", "default"),
        _ => ("plan", "default"),
    }
}

/// Whether agent `tool` is known to stay read only on a read-only server:
/// Claude Code (plan mode), Codex (a read-only sandbox), OpenCode (every
/// edit, command and fetch asks there, and the ACP client turns down
/// what isn't a read), Pi (read-only tools only) and the API agents
/// (Fleetify's own loop, read-only tools in plan mode). The other CLIs
/// aren't checked yet: one whose plan mode runs commands without asking
/// would get past both its mode and Fleetify, so a read-only server
/// refuses them ([`read_only_unverified`]).
pub fn stays_read_only(tool: &str) -> bool {
    match tool {
        "claude-code" | "codex-cli" | "opencode" | "pi-agent" => true,
        _ => crate::providers::find_agent(tool).is_none(),
    }
}

/// What a session of `agent` on read-only server `server` is told when
/// the agent isn't known to stay read only there ([`stays_read_only`]).
pub fn read_only_unverified(agent: &str, server: &str) -> String {
    format!(
        "{agent} hasn't been checked to stay read only yet, so it can't run on {server}, which \
         is read only. Pick Claude Code, Codex, OpenCode or Pi for this session, or set the \
         server's commands to Ask first in Settings → Remote."
    )
}

/// The permission mode a session running on a server with `policy` must
/// drop to, or None when `mode` is within the policy (spec §9.3):
///
/// - `read_only`: the agent's read-only mode ([`server_modes`]), plan mode
///   for most.
/// - `ask`: the agent's asking mode ([`server_modes`]) when `mode` would
///   let it act without asking. Plan mode stays: it acts less than asking
///   does, whatever rank a CLI gives it (Codex runs plan as approval
///   `never` in a read-only sandbox).
/// - `full`: no cap.
pub fn cap_mode(policy: Policy, tool: &str, mode: &str) -> Option<&'static str> {
    use crate::providers::capabilities::{permission_rank, PermissionRank};
    let (read_only, asking) = server_modes(tool);
    match policy {
        Policy::ReadOnly => (mode != read_only).then_some(read_only),
        Policy::Ask => {
            (mode != "plan" && mode != asking && permission_rank(tool, mode) > PermissionRank::Ask)
                .then_some(asking)
        }
        Policy::Full => None,
    }
}

/// The sandbox override a server session with `policy` must take, or None
/// when `sandbox` may stay: `read_only` forces `read-only`, and `ask` turns
/// `danger-full-access` into `workspace-write`. `Some(None)` would clear
/// the override; no policy asks for that today.
pub fn cap_sandbox(policy: Policy, sandbox: Option<&str>) -> Option<Option<&'static str>> {
    match policy {
        Policy::ReadOnly => (sandbox != Some("read-only")).then_some(Some("read-only")),
        Policy::Ask => (sandbox == Some("danger-full-access")).then_some(Some("workspace-write")),
        Policy::Full => None,
    }
}

/// What the user is told when a server's policy caps a session's mode:
/// none for a `full` server.
pub fn cap_reason(policy: Policy, server: &str) -> Option<String> {
    match policy {
        Policy::ReadOnly => Some(format!(
            "{server} is read only, so this session stays in plan mode."
        )),
        Policy::Ask => Some(format!(
            "Commands on {server} ask first, so this session can't skip approvals."
        )),
        Policy::Full => None,
    }
}

/// Whether a session's permission mode is plan mode.
pub fn plan_mode(permission_mode: Option<&str>) -> bool {
    permission_mode == Some("plan")
}

/// Why a tool of a server the session may only read from is refused:
/// "<server> is read-only for this session." or, in plan mode,
/// "Plan mode: <server> can only read.".
pub fn read_only_refusal(server_name: &str, plan_mode: bool) -> String {
    if plan_mode {
        format!("Plan mode: {server_name} can only read.")
    } else {
        format!("{server_name} is read-only for this session.")
    }
}

/// Object keys under which agents put the name of the tool an approval is
/// about.
const TOOL_NAME_KEYS: [&str; 5] = ["tool_name", "toolName", "name", "title", "tool"];
/// Object keys under which agents put the MCP server a call goes to.
const SERVER_KEYS: [&str; 3] = ["server", "serverName", "server_name"];
/// How deep [`server_of_request`] looks into a request's input.
const INPUT_DEPTH: usize = 6;

/// The server and tool a whole tool name stands for, in any of the forms
/// agents give an MCP tool: `[mcp__]server_<slug>__<tool>`,
/// `server_<slug>_<tool>`, or `<tool> (server_<slug> MCP Server)`. The tool
/// must be one of the nine.
fn named_tool<'a>(
    servers: &'a [AttachedServer],
    name: &str,
) -> Option<(&'a AttachedServer, ToolClass)> {
    let name = name.trim();
    if let Some((tool, rest)) = name.split_once(" (server_") {
        let slug = rest.strip_suffix(" MCP Server)")?;
        let server = servers.iter().find(|s| s.slug == slug)?;
        return class_of(tool).map(|c| (server, c));
    }
    let bare = name.strip_prefix("mcp__").unwrap_or(name);
    let rest = bare.strip_prefix("server_")?;
    servers.iter().find_map(|s| {
        let tool = rest.strip_prefix(s.slug.as_str())?.strip_prefix('_')?;
        let tool = tool.strip_prefix('_').unwrap_or(tool);
        class_of(tool).map(|c| (s, c))
    })
}

/// The server and tool an object in a request's input names, at most
/// `depth` levels down: a tool-name field holding a whole server-tool name,
/// or a server field holding `server_<slug>` next to a tool field holding
/// one of the nine.
fn named_in<'a>(
    servers: &'a [AttachedServer],
    v: &Value,
    depth: usize,
) -> Option<(&'a AttachedServer, ToolClass)> {
    match v {
        Value::Object(m) => {
            for key in TOOL_NAME_KEYS {
                let found = m
                    .get(key)
                    .and_then(Value::as_str)
                    .and_then(|n| named_tool(servers, n));
                if found.is_some() {
                    return found;
                }
            }
            let server = SERVER_KEYS.iter().find_map(|k| {
                let slug = m.get(*k)?.as_str()?.strip_prefix("server_")?;
                servers.iter().find(|s| s.slug == slug)
            });
            if let Some(server) = server {
                let class = TOOL_NAME_KEYS
                    .iter()
                    .find_map(|k| class_of(m.get(*k)?.as_str()?));
                if let Some(class) = class {
                    return Some((server, class));
                }
            }
            if depth == 0 {
                return None;
            }
            m.values().find_map(|x| named_in(servers, x, depth - 1))
        }
        Value::Array(items) if depth > 0 => {
            items.iter().find_map(|x| named_in(servers, x, depth - 1))
        }
        _ => None,
    }
}

/// Which of `servers`, and which class of its tools, a bridge's permission
/// request is about: its tool name is a server-tool name, or its input names
/// one in a tool-name field (or a server field next to a tool field), as
/// Codex and ACP agents describe an MCP call. Only whole field values count,
/// so a local command that merely mentions a server's tool is never taken
/// for it. None when the request is about none of them.
pub fn server_of_request<'a>(
    servers: &'a [AttachedServer],
    tool_name: &str,
    input: &Value,
) -> Option<(&'a AttachedServer, ToolClass)> {
    if servers.is_empty() {
        return None;
    }
    named_tool(servers, tool_name).or_else(|| named_in(servers, input, INPUT_DEPTH))
}
