//! What tools are called in the app. An agent's name for one may be
//! `mcp__fleet_browser__read_page`: the user sees "Browser read page".

use crate::js;

/// The tools an attached server gives an agent.
const SERVER_TOOLS: [&str; 9] = [
    "run_command",
    "read_file",
    "write_file",
    "edit_file",
    "list_dir",
    "grep",
    "glob",
    "upload",
    "download",
];

/// A tool of an attached server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServerTool<'a> {
    /// The name the server is attached as.
    pub slug: &'a str,
    pub tool: &'a str,
}

/// Reads the name of an attached server's tool: `server_<slug>__<tool>` for
/// Fleetify's own agents, `mcp__server_<slug>__<tool>` for a CLI agent.
pub fn server_tool(name: &str) -> Option<ServerTool<'_>> {
    let bare = name.strip_prefix("mcp__").unwrap_or(name);
    // The last `__` parts them: a slug may hold one.
    let (slug, tool) = bare.strip_prefix("server_")?.rsplit_once("__")?;
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    (!slug.is_empty() && slug.chars().all(plain) && SERVER_TOOLS.contains(&tool))
        .then_some(ServerTool { slug, tool })
}

/// What an attached server's `tool` does, to go after "Allow this agent to".
pub fn server_action(tool: &str, server: &str) -> String {
    match tool {
        "run_command" => format!("run a command on {server}"),
        "write_file" | "edit_file" | "upload" => format!("change files on {server}"),
        _ => format!("read files on {server}"),
    }
}

/// A tool's name for the user. `server_name` names the server attached as a
/// slug.
pub fn humanized(name: &str, server_name: impl Fn(&str) -> String) -> String {
    if name.is_empty() {
        return "tool".to_owned();
    }
    if let Some(ServerTool { slug, tool }) = server_tool(name) {
        return format!("{} · {tool}", server_name(slug));
    }
    let Some(rest) = name.strip_prefix("mcp__") else {
        return name.to_owned();
    };
    let (server, action) = rest.split_once("__").unwrap_or((rest, ""));
    let label = match server {
        "fleet_browser" => "Browser".to_owned(),
        "fleet_memory" => "Memory".to_owned(),
        "fleet_dispatch" => "Dispatch".to_owned(),
        "fleet_reveng" => "Reverse-eng".to_owned(),
        "fleet_permission" => "Permission".to_owned(),
        other => other
            .strip_prefix("fleet_")
            .unwrap_or(other)
            .replace('_', " "),
    };
    let action = action.replace('_', " ");
    match js::trim(&action) {
        "" => label,
        action => format!("{label} {action}"),
    }
}

/// What a tool of Fleetify's own agents does, in a sentence.
pub fn described(name: &str, server_name: impl Fn(&str) -> String) -> String {
    if let Some(ServerTool { slug, tool }) = server_tool(name) {
        let action = server_action(tool, &server_name(slug));
        return format!("{}.", js::capitalised(&action));
    }
    match name {
        "edit_file" => "Replace text inside a file in your workspace.",
        "write_file" => "Create or overwrite a file in your workspace.",
        "run_command" => "Run a shell command in your workspace.",
        "read_file" => "Read a file from your workspace.",
        "list_dir" => "List the contents of a directory.",
        "grep" => "Search workspace files for a pattern.",
        "glob" => "Find workspace files matching a glob.",
        other => return format!("Run the {other} tool."),
    }
    .to_owned()
}
