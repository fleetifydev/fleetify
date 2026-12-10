//! Pure execution of a single tool call. No streaming, no LLM, no
//! conversation state — just `(ToolCall, Workspace, Mode) -> ToolResult`.
//!
//! Why pure
//! --------
//!
//! The agentic loop calls the executor with each tool the model emitted.
//! Keeping the executor pure means:
//!   - Easy to unit-test (filesystem ops in a tempdir, no mocks needed).
//!   - Cheap to reuse from non-loop contexts (e.g. a future composer
//!     mode that lets the user manually pre-approve specific tools).
//!   - Permission decisions live ONE level up — the executor only knows
//!     "is this tool allowed in this mode?", not who clicked what in the
//!     renderer.

use std::fmt::Write as _;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};

use super::catalog::RemoteTools;
use super::permissions::{Disposition, Mode, PermissionGate};
use super::workspace::Workspace;
use crate::services::remote::policy::read_only_refusal;
use crate::services::remote::server_tools::{self, ToolEnv};

mod edit_file;
mod glob_search;
mod grep_search;
mod list_dir;
mod read_file;
mod run_command;
mod write_file;

use edit_file::*;
use glob_search::*;
use grep_search::*;
use list_dir::*;
use read_file::*;
use run_command::*;
use write_file::*;

// The pieces an attached server's tools share with the local ones.
pub(crate) use edit_file::{apply_edit, edited_text};
pub(crate) use read_file::number_lines;
pub(crate) use run_command::{render_output, Captured};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    /// Provider-emitted id. Echoed back in the matching `ToolResult` so
    /// the bridge can pair them when building the next request (Anthropic
    /// `tool_use_id`, OpenAI `tool_call_id`).
    pub id: String,
    pub name: String,
    pub input: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub content: String,
    pub is_error: bool,
}

/// Execute one tool call. Disposition dispatch:
///
/// - `AutoAllow`: run the tool directly.
/// - `Ask`: call the gate; on Allow run the tool, on Deny return a
///   tool error the model sees as a normal `tool_result` and can adapt
///   to ("user declined — here's the code instead, apply it yourself").
/// - `Deny`: unknown tool — error out without touching the gate.
///
/// A tool of a server in `remote` follows that server's policy
/// ([`RemoteTools::disposition`]) and runs on the server.
pub async fn execute(
    call: &ToolCall,
    workspace: &Workspace,
    mode: Mode,
    gate: &dyn PermissionGate,
    remote: Option<&RemoteTools>,
) -> ToolResult {
    let make_result = |content: String, is_error: bool| ToolResult {
        tool_call_id: call.id.clone(),
        content,
        is_error,
    };

    // Before the gate: no approval makes such a write fine below Autonomous,
    // so the user isn't asked about one.
    if mode != Mode::Autonomous && matches!(call.name.as_str(), "edit_file" | "write_file") {
        let path = call
            .input
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if let Ok(resolved) = workspace.resolve(path) {
            let protected = match workspace.protected_dir(&resolved) {
                Some(name) => Some(name.to_string()),
                None => workspace
                    .hooks_folders()
                    .await
                    .into_iter()
                    .find(|folder| resolved.starts_with(folder))
                    .map(|folder| {
                        let below = folder.strip_prefix(workspace.root()).unwrap_or(&folder);
                        format!("{}/", below.display())
                    }),
            };
            if let Some(name) = protected {
                return make_result(
                    format!(
                        "`{path}` is under `{name}`, which holds configuration git or an agent CLI runs commands from. Writes there need Autonomous mode: ask the user to make this change themselves or to switch modes."
                    ),
                    true,
                );
            }
        }
    }

    let server_call = remote.and_then(|r| {
        let (server, tool) = r.resolve(&call.name)?;
        Some((r, server, tool))
    });
    let disposition = remote
        .and_then(|r| r.disposition(&call.name, mode))
        .unwrap_or_else(|| mode.disposition(&call.name));
    match disposition {
        Disposition::Deny => {
            if let Some((remote, server, _)) = server_call {
                return make_result(
                    read_only_refusal(&server.connection.name, remote.plan_mode),
                    true,
                );
            }
            return make_result(
                format!(
                    "Tool `{}` is not in the catalog (or denied by mode {:?}).",
                    call.name, mode
                ),
                true,
            );
        }
        Disposition::AutoAllow => {}
        // An MCP tool the user set to run without asking.
        Disposition::Ask if crate::agentic::mcp_tools::auto_approved(&call.name) => {}
        Disposition::Ask => {
            let allowed = gate.ask(&call.id, &call.name, &call.input).await;
            if !allowed {
                return make_result(
                    format!(
                        "User denied permission for `{}`. Describe what you would have done so they can decide whether to retry with a different choice or switch to a higher autonomy mode.",
                        call.name
                    ),
                    true,
                );
            }
        }
    }

    if let Some((remote, server, tool)) = server_call {
        let env = ToolEnv {
            mgr: &remote.mgr,
            server,
            local: Some(workspace),
        };
        let call_on_server = server_tools::call(&env, tool, &call.input);
        let outcome = match &remote.scope {
            // Stop and Interrupt end the call: dropping it kills its command
            // on the server.
            Some(scope) => tokio::select! {
                biased;
                () = scope.halted() => return make_result(server_tools::STOPPED.to_owned(), true),
                outcome = call_on_server => outcome,
            },
            None => call_on_server.await,
        };
        return make_result(outcome.text, outcome.is_error);
    }

    let outcome: Result<String> = match call.name.as_str() {
        "read_file" => exec_read_file(&call.input, workspace).await,
        "edit_file" => exec_edit_file(&call.input, workspace).await,
        "write_file" => exec_write_file(&call.input, workspace).await,
        "list_dir" => exec_list_dir(&call.input, workspace).await,
        "grep" => exec_grep(&call.input, workspace).await,
        "glob" => exec_glob(&call.input, workspace).await,
        "run_command" => exec_run_command(&call.input, workspace).await,
        // One of the user's MCP servers' tools, through the turn's toolset.
        name if crate::agentic::mcp_tools::is_mcp_tool(name) => {
            crate::agentic::mcp_tools::call(name, &call.input).await
        }
        // Unreachable: Disposition::Deny upstream short-circuits any
        // unknown tool before we get here. Kept as a defence-in-depth
        // catch in case the catalog grows out of step with disposition.
        other => Err(anyhow!(
            "tool `{other}` reached executor without a match arm"
        )),
    };

    match outcome {
        Ok(content) => make_result(cap_output(content), false),
        Err(e) => make_result(cap_output(format!("Tool error: {e}")), true),
    }
}

/// Most bytes of one tool result. The result goes to the renderer and back
/// to the provider with every later turn of the loop, so one huge command
/// output or minified line would bloat memory and each request after it.
pub(crate) const MAX_TOOL_OUTPUT: usize = 100 * 1024;

/// Cut `content` to [`MAX_TOOL_OUTPUT`] bytes (on a char boundary) and say so.
pub(crate) fn cap_output(mut content: String) -> String {
    if content.len() <= MAX_TOOL_OUTPUT {
        return content;
    }
    let total = content.len();
    let mut cut = MAX_TOOL_OUTPUT;
    while !content.is_char_boundary(cut) {
        cut -= 1;
    }
    content.truncate(cut);
    let _ = write!(
        content,
        "\n[output truncated: showing the first {cut} of {total} bytes]"
    );
    content
}

/// Centralised noise-dir filter for grep + glob walks. Skipping these
/// avoids drowning the model in dependency / build / vcs files and keeps
/// scans fast on large repos. If a tool genuinely needs to see e.g.
/// `node_modules`, the user can pass an explicit `path` under it.
fn is_noise_dir(entry: &walkdir::DirEntry) -> bool {
    if !entry.file_type().is_dir() {
        return false;
    }
    let name = entry.file_name().to_string_lossy();
    NOISE_DIRS.contains(&name.as_ref())
}

/// The folders grep and glob skip.
pub(crate) const NOISE_DIRS: [&str; 8] = [
    ".git",
    "node_modules",
    "target",
    ".venv",
    "__pycache__",
    ".next",
    "dist",
    "build",
];

#[cfg(test)]
mod tests;
