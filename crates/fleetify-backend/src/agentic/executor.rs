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

/// Largest file `read_file` loads. It reads the whole file to number its
/// lines, so a multi-gigabyte log would be pulled into memory for a
/// 2000-line window; the model can page through such a file with
/// `run_command` (`sed -n`, `tail`) or search it with `grep`.
const MAX_READ_FILE_BYTES: u64 = 32 * 1024 * 1024;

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

// ----- per-tool implementations ---------------------------------------

async fn exec_read_file(input: &Value, ws: &Workspace) -> Result<String> {
    let path = input
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `path`"))?;
    let offset = input.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let limit = input.get("limit").and_then(|v| v.as_u64()).unwrap_or(2000) as usize;

    let resolved = ws.resolve(path)?;
    let size = tokio::fs::metadata(&resolved)
        .await
        .map_err(|e| anyhow!("read {}: {e}", resolved.display()))?
        .len();
    if size > MAX_READ_FILE_BYTES {
        return Err(anyhow!(
            "{path} is {size} bytes, over the {MAX_READ_FILE_BYTES}-byte read_file limit; \
             search it with grep or read part of it with run_command (e.g. sed -n '1,200p')"
        ));
    }
    let bytes = tokio::fs::read(&resolved)
        .await
        .map_err(|e| anyhow!("read {}: {e}", resolved.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(number_lines(&text, offset, limit))
}

/// `read_file`'s view of `text`: up to `limit` lines from line `offset`
/// (0-based), each after its 1-based number, then a note when there is
/// more, or `(empty file)`.
pub(crate) fn number_lines(text: &str, offset: usize, limit: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let start = offset.min(total);
    let end = (start.saturating_add(limit)).min(total);
    let slice = &lines[start..end];

    // Prefix each line with its 1-indexed number so subsequent edit_file
    // calls can refer back unambiguously when picking old_string.
    let slice_bytes: usize = slice.iter().map(|line| line.len() + 8).sum();
    let mut out = String::with_capacity(slice_bytes.min(MAX_TOOL_OUTPUT + 1024));
    for (i, line) in slice.iter().enumerate() {
        let lineno = start + i + 1;
        let _ = writeln!(out, "{lineno:>6}\t{line}");
    }
    if end < total {
        let _ = writeln!(
            out,
            "\n[truncated: showing lines {}–{} of {}; pass offset+limit to read more]",
            start + 1,
            end,
            total
        );
    }
    if total == 0 {
        out.push_str("(empty file)\n");
    }
    out
}

async fn exec_edit_file(input: &Value, ws: &Workspace) -> Result<String> {
    let path = input
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `path`"))?;
    let old_string = input
        .get("old_string")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `old_string`"))?;
    let new_string = input
        .get("new_string")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `new_string`"))?;
    let replace_all = input
        .get("replace_all")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let resolved = ws.resolve(path)?;
    let content = tokio::fs::read_to_string(&resolved)
        .await
        .map_err(|e| anyhow!("read {}: {e}", resolved.display()))?;

    let (new_content, replacements) =
        apply_edit(&content, path, old_string, new_string, replace_all)?;
    tokio::fs::write(&resolved, &new_content)
        .await
        .map_err(|e| anyhow!("write {}: {e}", resolved.display()))?;
    Ok(edited_text(path, replacements))
}

/// `edit_file`'s rules, applied to `content` (the file at `path`): the new
/// content and how many replacements it made.
pub(crate) fn apply_edit(
    content: &str,
    path: &str,
    old_string: &str,
    new_string: &str,
    replace_all: bool,
) -> Result<(String, usize)> {
    // An empty `old_string` matches between every pair of characters: with
    // `replace_all` it would splice `new_string` throughout the file. Only
    // an empty file has exactly one such spot, so allow it there alone.
    if old_string.is_empty() && !content.is_empty() {
        return Err(anyhow!(
            "`old_string` must not be empty; quote the text to replace, or use write_file to rewrite {path}"
        ));
    }

    let count = content.matches(old_string).count();
    if count == 0 {
        return Err(anyhow!("`old_string` not found in {}", path));
    }
    if count > 1 && !replace_all {
        return Err(anyhow!(
            "`old_string` appears {count} times in {}; pass replace_all=true or add more surrounding context to disambiguate",
            path
        ));
    }
    let new_content = if replace_all {
        content.replace(old_string, new_string)
    } else {
        // Single match: replacen(_, _, 1) == replace(_, _).
        content.replacen(old_string, new_string, 1)
    };
    let replacements = if replace_all { count } else { 1 };
    Ok((new_content, replacements))
}

/// What `edit_file` says once it made `replacements` in `path`.
pub(crate) fn edited_text(path: &str, replacements: usize) -> String {
    format!(
        "edited {} ({replacements} replacement{})",
        path,
        if replacements == 1 { "" } else { "s" }
    )
}

async fn exec_write_file(input: &Value, ws: &Workspace) -> Result<String> {
    let path = input
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `path`"))?;
    let content = input
        .get("content")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `content`"))?;

    let resolved = ws.resolve(path)?;
    if let Some(parent) = resolved.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| anyhow!("mkdir -p {}: {e}", parent.display()))?;
    }
    tokio::fs::write(&resolved, content)
        .await
        .map_err(|e| anyhow!("write {}: {e}", resolved.display()))?;
    Ok(format!("wrote {} ({} bytes)", path, content.len()))
}

async fn exec_list_dir(input: &Value, ws: &Workspace) -> Result<String> {
    let path = input.get("path").and_then(|v| v.as_str()).unwrap_or(".");
    let include_hidden = input
        .get("include_hidden")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let resolved = ws.resolve(path)?;
    let mut entries = tokio::fs::read_dir(&resolved)
        .await
        .map_err(|e| anyhow!("read_dir {}: {e}", resolved.display()))?;

    let mut items: Vec<(String, bool)> = Vec::new();
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| anyhow!("next_entry: {e}"))?
    {
        let name = entry.file_name().to_string_lossy().to_string();
        if !include_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry
            .file_type()
            .await
            .map(|ft| ft.is_dir())
            .unwrap_or(false);
        items.push((name, is_dir));
    }
    // Dirs first, then files, both alphabetical — readable for the model
    // and predictable for snapshot-style tests.
    items.sort_by(|a, b| match (a.1, b.1) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.0.cmp(&b.0),
    });

    if items.is_empty() {
        return Ok(format!("(empty: {path})"));
    }
    let mut out = String::with_capacity(items.len() * 16);
    for (name, is_dir) in items {
        out.push_str(&name);
        if is_dir {
            out.push('/');
        }
        out.push('\n');
    }
    Ok(out)
}

async fn exec_grep(input: &Value, ws: &Workspace) -> Result<String> {
    let pattern = input
        .get("pattern")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `pattern`"))?;
    let path = input.get("path").and_then(|v| v.as_str()).unwrap_or(".");
    let glob_pattern = input.get("glob").and_then(|v| v.as_str());

    let resolved_root = ws.resolve(path)?;
    let re = regex::Regex::new(pattern).map_err(|e| anyhow!("invalid regex `{pattern}`: {e}"))?;
    let glob_matcher = glob_pattern
        .map(|g| glob::Pattern::new(g).map_err(|e| anyhow!("invalid glob `{g}`: {e}")))
        .transpose()?;

    // Walk synchronously on a blocking thread — walkdir is sync and the
    // I/O might be heavy on large trees.
    let ws_root = ws.root().to_path_buf();
    let result = tokio::task::spawn_blocking(move || -> Result<String> {
        let mut matches: Vec<String> = Vec::new();
        let mut visited = 0usize;
        const MAX_MATCHES: usize = 100;
        const MAX_FILES: usize = 5000;

        for entry in walkdir::WalkDir::new(&resolved_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| !is_noise_dir(e))
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            if let Some(m) = &glob_matcher {
                let rel = entry.path().strip_prefix(&ws_root).unwrap_or(entry.path());
                if !m.matches(&rel.to_string_lossy()) {
                    continue;
                }
            }
            visited += 1;
            if visited > MAX_FILES {
                matches.push(format!("[stopped after scanning {MAX_FILES} files]"));
                break;
            }
            let Ok(content) = std::fs::read_to_string(entry.path()) else {
                continue; // Binary or unreadable — skip silently.
            };
            for (lineno, line) in content.lines().enumerate() {
                if re.is_match(line) {
                    let rel = entry.path().strip_prefix(&ws_root).unwrap_or(entry.path());
                    matches.push(format!("{}:{}: {}", rel.display(), lineno + 1, line));
                    if matches.len() >= MAX_MATCHES {
                        break;
                    }
                }
            }
            if matches.len() >= MAX_MATCHES {
                matches.push(format!("[truncated at {MAX_MATCHES} matches]"));
                break;
            }
        }
        if matches.is_empty() {
            Ok("(no matches)".into())
        } else {
            Ok(matches.join("\n"))
        }
    })
    .await
    .map_err(|e| anyhow!("grep task panicked: {e}"))??;
    Ok(result)
}

async fn exec_glob(input: &Value, ws: &Workspace) -> Result<String> {
    let pattern = input
        .get("pattern")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `pattern`"))?;
    let ws_root = ws.root().to_path_buf();
    let pat = glob::Pattern::new(pattern).map_err(|e| anyhow!("invalid glob `{pattern}`: {e}"))?;

    let result = tokio::task::spawn_blocking(move || -> Result<String> {
        let mut hits: Vec<(std::time::SystemTime, std::path::PathBuf)> = Vec::new();
        const MAX_HITS: usize = 100;

        for entry in walkdir::WalkDir::new(&ws_root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| !is_noise_dir(e))
            .filter_map(Result::ok)
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let rel = entry.path().strip_prefix(&ws_root).unwrap_or(entry.path());
            if !pat.matches(&rel.to_string_lossy()) {
                continue;
            }
            let mtime = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            hits.push((mtime, entry.path().to_path_buf()));
        }
        hits.sort_by_key(|h| std::cmp::Reverse(h.0)); // newest first
        let truncated = hits.len() > MAX_HITS;
        hits.truncate(MAX_HITS);

        if hits.is_empty() {
            return Ok("(no matches)".into());
        }
        let mut out = String::with_capacity(hits.len() * 64);
        for (_, p) in &hits {
            let rel = p.strip_prefix(&ws_root).unwrap_or(p);
            out.push_str(&rel.to_string_lossy());
            out.push('\n');
        }
        if truncated {
            out.push_str(&format!("[truncated at {MAX_HITS} matches]\n"));
        }
        Ok(out)
    })
    .await
    .map_err(|e| anyhow!("glob task panicked: {e}"))??;
    Ok(result)
}

async fn exec_run_command(input: &Value, ws: &Workspace) -> Result<String> {
    let command = input
        .get("command")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("missing `command`"))?;
    let cwd_rel = input.get("cwd").and_then(|v| v.as_str()).unwrap_or(".");
    let timeout_secs = input
        .get("timeout_secs")
        .and_then(|v| v.as_u64())
        .unwrap_or(60)
        .clamp(1, 300);

    let cwd = ws.resolve(cwd_rel)?;
    if !cwd.is_dir() {
        return Err(anyhow!("cwd `{}` is not a directory", cwd_rel));
    }

    let mut cmd = if cfg!(windows) {
        let mut c = fleetify_core::process::tokio_command("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = fleetify_core::process::tokio_command("sh");
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Belt and braces for the shell itself; `ProcessTree` below stops
        // what the shell started.
        .kill_on_drop(true);
    // Lead a process group of its own, so a timeout or Stop can kill what
    // the shell started (a dev server, a build), not just the shell.
    #[cfg(unix)]
    cmd.process_group(0);
    // cmd.exe truncates an inherited PATH over 8191 chars, after which not
    // even System32 programs are found; the dev launch chain grows PATH past
    // that. Give the shell the user's canonical PATH. No-op off Windows.
    crate::bridges::apply_clean_path(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| anyhow!("spawn failed: {e}"))?;
    // Declared after `child`, so it drops (and kills the tree) first, while
    // the shell is still unreaped and its pid still names the group.
    let tree = ProcessTree::new(child.id());
    let stdout = Arc::new(Mutex::new(Captured::default()));
    let stderr = Arc::new(Mutex::new(Captured::default()));
    let mut readers = Readers(Vec::with_capacity(2));
    if let Some(pipe) = child.stdout.take() {
        readers.0.push(tokio::spawn(capture(pipe, stdout.clone())));
    }
    if let Some(pipe) = child.stderr.take() {
        readers.0.push(tokio::spawn(capture(pipe, stderr.clone())));
    }

    // Wait for the shell, not for EOF on its pipes: a process it put in the
    // background keeps them open and would hold the call to the timeout.
    let status = match tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait()).await {
        Ok(status) => status.map_err(|e| anyhow!("command failed: {e}"))?,
        Err(_) => {
            drop(tree);
            readers.settle(Duration::from_millis(500)).await;
            let partial = render_output(&stdout.lock(), &stderr.lock());
            return Err(anyhow!(
                "command timed out after {timeout_secs}s; it and the processes it started were stopped\n{partial}"
            ));
        }
    };
    // The shell finished on its own: leave anything it deliberately put in
    // the background running, and give the pipes a moment to drain.
    tree.disarm();
    readers.settle(Duration::from_secs(1)).await;

    let mut s = render_output(&stdout.lock(), &stderr.lock());
    let code = status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "(signal)".into());
    let _ = writeln!(s, "exit code: {code}");
    Ok(s)
}

/// What `run_command` keeps of one output stream: the first
/// [`MAX_TOOL_OUTPUT`] bytes, plus a count of what it dropped after that.
#[derive(Default)]
pub(crate) struct Captured {
    pub(crate) bytes: Vec<u8>,
    pub(crate) dropped: usize,
}

impl Captured {
    fn push(&mut self, data: &[u8]) {
        let keep = MAX_TOOL_OUTPUT
            .saturating_sub(self.bytes.len())
            .min(data.len());
        self.bytes.extend_from_slice(&data[..keep]);
        self.dropped += data.len() - keep;
    }
}

/// Read `pipe` to EOF into `into`. Past the cap it keeps reading and
/// discards, so the child never blocks on a full pipe.
async fn capture(mut pipe: impl AsyncRead + Unpin, into: Arc<Mutex<Captured>>) {
    let mut chunk = vec![0u8; 8192];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => into.lock().push(&chunk[..n]),
        }
    }
}

pub(crate) fn render_output(stdout: &Captured, stderr: &Captured) -> String {
    let mut s = String::new();
    for (label, stream) in [("stdout", stdout), ("stderr", stderr)] {
        if stream.bytes.is_empty() && stream.dropped == 0 {
            continue;
        }
        let text = String::from_utf8_lossy(&stream.bytes);
        let _ = writeln!(s, "{label}:");
        s.push_str(&text);
        if !text.ends_with('\n') {
            s.push('\n');
        }
        if stream.dropped > 0 {
            let _ = writeln!(
                s,
                "[{label} truncated: {} more bytes not shown]",
                stream.dropped
            );
        }
    }
    s
}

/// The pipe readers of one `run_command`. Dropping it aborts them, so a
/// background process that keeps a pipe open can't keep a task alive.
struct Readers(Vec<tokio::task::JoinHandle<()>>);

impl Readers {
    /// Wait up to `grace` for the readers to reach EOF.
    async fn settle(&mut self, grace: Duration) {
        let _ = tokio::time::timeout(grace, async {
            for reader in &mut self.0 {
                let _ = reader.await;
            }
        })
        .await;
    }
}

impl Drop for Readers {
    fn drop(&mut self) {
        for reader in &self.0 {
            reader.abort();
        }
    }
}

/// Kills a `run_command` shell and every process it started when dropped,
/// unless disarmed first: on a timeout, and when the agent loop drops the
/// call because the user pressed Stop. `kill_on_drop` alone reaches only
/// the shell, and a build or dev server it started would keep running.
struct ProcessTree {
    pid: Option<u32>,
}

impl ProcessTree {
    fn new(pid: Option<u32>) -> Self {
        Self { pid }
    }

    /// The shell exited by itself; kill nothing.
    fn disarm(mut self) {
        self.pid = None;
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        if let Some(pid) = self.pid {
            kill_process_tree(pid);
        }
    }
}

/// The shell leads its own process group (`process_group(0)`), whose id is
/// its pid: signal the whole group.
#[cfg(unix)]
fn kill_process_tree(pid: u32) {
    let Ok(group) = libc::pid_t::try_from(pid) else {
        return;
    };
    // SAFETY: `killpg` takes plain integers and touches none of our memory.
    // The shell is not reaped yet (we only get here before `wait` returned),
    // so `group` still names the group it leads, not a recycled id.
    unsafe {
        libc::killpg(group, libc::SIGKILL);
    }
}

/// `taskkill /T` walks the child-process tree from the shell down.
#[cfg(windows)]
fn kill_process_tree(pid: u32) {
    let _ = fleetify_core::process::command("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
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
mod tests {
    use super::*;
    use crate::agentic::permissions::StaticGate;
    use tempfile::tempdir;

    fn call(name: &str, input: serde_json::Value) -> ToolCall {
        ToolCall {
            id: "tc-1".into(),
            name: name.into(),
            input,
        }
    }

    /// Convenience wrapper: every test that doesn't care about the gate
    /// passes `StaticGate(true)` so Mode-allowed AND Mode-Ask both
    /// proceed. Tests that exercise the Ask + Deny path use the explicit
    /// `execute(...)` call with their own `StaticGate(false)`.
    async fn ex(call: &ToolCall, ws: &Workspace, mode: Mode) -> ToolResult {
        execute(call, ws, mode, &StaticGate(true), None).await
    }

    #[tokio::test]
    async fn chat_mode_write_blocked_when_gate_denies() {
        // Mode::Chat asks for write; gate=StaticGate(false) refuses.
        // No filesystem mutation; clear error in the tool_result.
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = execute(
            &call(
                "write_file",
                serde_json::json!({"path": "x.txt", "content": "x"}),
            ),
            &ws,
            Mode::Chat,
            &StaticGate(false),
            None,
        )
        .await;
        assert!(r.is_error);
        assert!(r.content.contains("denied permission"));
        assert!(
            !dir.path().join("x.txt").exists(),
            "deny must not write to disk"
        );
    }

    #[tokio::test]
    async fn chat_mode_write_succeeds_when_gate_approves() {
        // Same Mode::Chat + write_file, but gate=StaticGate(true) — the
        // user clicked Approve in the dialog. File lands.
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = execute(
            &call(
                "write_file",
                serde_json::json!({"path": "x.txt", "content": "x"}),
            ),
            &ws,
            Mode::Chat,
            &StaticGate(true),
            None,
        )
        .await;
        assert!(!r.is_error, "got: {}", r.content);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("x.txt")).unwrap(),
            "x"
        );
    }

    /// `.git/` holds the config git runs commands from (hooks, fsmonitor,
    /// filters), and `.claude/`, `.codex/` and `.gemini/` the hooks, servers
    /// and settings agent CLIs load from the project. Below Autonomous the
    /// agent writes none of them, approved or not.
    #[tokio::test]
    async fn writes_into_git_and_agent_config_folders_need_autonomous_mode() {
        let dir = tempdir().unwrap();
        for sub in [".git", ".claude", ".codex", ".gemini", "pkg/.git"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
            std::fs::write(dir.path().join(sub).join("config"), "old\n").unwrap();
        }
        let ws = Workspace::new(dir.path()).unwrap();
        let targets = [
            ".git/config",
            ".git/hooks/pre-commit",
            ".claude/settings.json",
            ".codex/config.toml",
            ".gemini/settings.json",
            "pkg/.git/config",
            "./.git/config",
            ".GIT/config",
            ".git./config",
        ];
        for mode in [Mode::Chat, Mode::AcceptEdits] {
            for path in targets {
                let write = call(
                    "write_file",
                    serde_json::json!({"path": path, "content": "new\n"}),
                );
                let r = execute(&write, &ws, mode, &StaticGate(true), None).await;
                assert!(r.is_error, "{mode:?} wrote {path}: {}", r.content);
                assert!(r.content.contains("Autonomous"), "{}", r.content);
            }
            let edit = call(
                "edit_file",
                serde_json::json!({"path": ".git/config", "old_string": "old", "new_string": "new"}),
            );
            let r = execute(&edit, &ws, mode, &StaticGate(true), None).await;
            assert!(r.is_error, "{mode:?} edited .git/config: {}", r.content);
        }
        for sub in [".git", ".claude", ".codex", ".gemini", "pkg/.git"] {
            let config = std::fs::read_to_string(dir.path().join(sub).join("config")).unwrap();
            assert_eq!(config, "old\n", "{sub}/config changed");
        }
        assert!(!dir.path().join(".git/hooks").exists());

        // Names that only look alike are ordinary files.
        for path in [
            ".gitignore",
            ".github/workflows/ci.yml",
            "docs/.claude-notes.md",
        ] {
            let write = call(
                "write_file",
                serde_json::json!({"path": path, "content": "x"}),
            );
            let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
            assert!(!r.is_error, "{path}: {}", r.content);
        }
        // Autonomous mode may.
        let write = call(
            "write_file",
            serde_json::json!({"path": ".git/config", "content": "new\n"}),
        );
        let r = execute(&write, &ws, Mode::Autonomous, &StaticGate(true), None).await;
        assert!(!r.is_error, "{}", r.content);
    }

    /// Agent CLIs also load `.mcp.json`, `.cursor/`, `.opencode/`,
    /// `opencode.json`, `.grok/` and `.kimi/` from the project.
    #[tokio::test]
    async fn writes_into_other_agent_config_need_autonomous_mode() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        for path in [
            ".mcp.json",
            "sub/.mcp.json",
            ".cursor/mcp.json",
            ".opencode/plugin/x.js",
            "opencode.json",
            "opencode.jsonc",
            ".grok/settings.json",
            ".kimi/config.toml",
        ] {
            let write = call(
                "write_file",
                serde_json::json!({"path": path, "content": "{}"}),
            );
            let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
            assert!(r.is_error, "wrote {path}: {}", r.content);
            assert!(r.content.contains("Autonomous"), "{}", r.content);
            assert!(!dir.path().join(path).exists(), "{path} was written");
        }
    }

    /// The folder the repo's `core.hooksPath` names holds the hooks git runs
    /// on the user's own commits, and for husky's `.husky/_` the scripts in
    /// `.husky/` are what those hooks run: below Autonomous the agent writes
    /// into neither. Other files next to them are ordinary.
    #[tokio::test]
    async fn writes_into_the_repos_hooks_folder_need_autonomous_mode() {
        for (hooks_path, refused, allowed) in [
            (
                ".husky/_",
                &[".husky/pre-commit", ".husky/_/h"][..],
                "src/main.rs",
            ),
            (
                "tools/hooks",
                &["tools/hooks/pre-commit"][..],
                "tools/build.sh",
            ),
        ] {
            let dir = tempdir().unwrap();
            let git = |args: &[&str]| {
                let out = fleetify_core::git::trap::isolated(dir.path())
                    .args(args)
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{args:?}");
            };
            git(&["init", "-q"]);
            git(&["config", "core.hooksPath", hooks_path]);
            let ws = Workspace::new(dir.path()).unwrap();
            for path in refused {
                let write = call(
                    "write_file",
                    serde_json::json!({"path": path, "content": "x"}),
                );
                let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
                assert!(r.is_error, "{hooks_path}: wrote {path}: {}", r.content);
                assert!(!dir.path().join(path).exists(), "{path} was written");
            }
            let write = call(
                "write_file",
                serde_json::json!({"path": allowed, "content": "x"}),
            );
            let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
            assert!(!r.is_error, "{hooks_path}: {allowed}: {}", r.content);
        }
    }

    /// A link to `.git/` inside the project doesn't get a write into it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_to_the_git_folder_gets_no_write_into_it() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::os::unix::fs::symlink(".git", dir.path().join("gitdir")).unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let write = call(
            "write_file",
            serde_json::json!({"path": "gitdir/config", "content": "x"}),
        );
        let r = execute(&write, &ws, Mode::AcceptEdits, &StaticGate(true), None).await;
        assert!(r.is_error, "{}", r.content);
        assert!(!dir.path().join(".git/config").exists());
    }

    #[tokio::test]
    async fn read_file_returns_numbered_lines_within_offset_limit() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "line1\nline2\nline3\nline4\n").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();

        let r = ex(
            &call(
                "read_file",
                serde_json::json!({"path": "a.txt", "offset": 1, "limit": 2}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error, "got: {}", r.content);
        assert!(r.content.contains("line2"));
        assert!(r.content.contains("line3"));
        assert!(!r.content.contains("line1"));
        assert!(r.content.contains("truncated"), "expected truncation note");
    }

    #[tokio::test]
    async fn edit_file_unique_match_succeeds_ambiguous_fails() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "foo bar foo\n").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();

        // Two "foo" → ambiguous without replace_all.
        let r = ex(
            &call(
                "edit_file",
                serde_json::json!({"path": "a.txt", "old_string": "foo", "new_string": "baz"}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(r.is_error);
        assert!(r.content.contains("appears 2 times"));

        // replace_all=true rewrites every match.
        let r = ex(
            &call(
                "edit_file",
                serde_json::json!({
                    "path": "a.txt",
                    "old_string": "foo",
                    "new_string": "baz",
                    "replace_all": true,
                }),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error);
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(content, "baz bar baz\n");
    }

    #[tokio::test]
    async fn write_file_creates_parent_dirs() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call(
                "write_file",
                serde_json::json!({"path": "a/b/c.txt", "content": "hi"}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error);
        let content = std::fs::read_to_string(dir.path().join("a/b/c.txt")).unwrap();
        assert_eq!(content, "hi");
    }

    #[tokio::test]
    async fn list_dir_excludes_hidden_by_default_sorts_dirs_first() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("visible.txt"), "").unwrap();
        std::fs::write(dir.path().join(".secret"), "").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call("list_dir", serde_json::json!({})),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error);
        assert!(r.content.contains("visible.txt"));
        assert!(r.content.contains("sub/"));
        assert!(!r.content.contains(".secret"));
        // Dirs-first invariant: "sub/" comes before "visible.txt".
        let sub_idx = r.content.find("sub/").unwrap();
        let vis_idx = r.content.find("visible.txt").unwrap();
        assert!(sub_idx < vis_idx);
    }

    #[tokio::test]
    async fn grep_finds_pattern_with_relative_paths_and_line_numbers() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "alpha\nbeta\nalpha2\n").unwrap();
        std::fs::write(dir.path().join("b.txt"), "no match here\n").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call("grep", serde_json::json!({"pattern": "alpha"})),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error);
        assert!(r.content.contains("a.txt:1:"));
        assert!(r.content.contains("a.txt:3:"));
        assert!(!r.content.contains("b.txt"));
    }

    #[tokio::test]
    async fn grep_filters_by_glob() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("a.rs"), "needle\n").unwrap();
        std::fs::write(dir.path().join("a.txt"), "needle\n").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call(
                "grep",
                serde_json::json!({"pattern": "needle", "glob": "*.rs"}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error);
        assert!(r.content.contains("a.rs"));
        assert!(!r.content.contains("a.txt"));
    }

    #[tokio::test]
    async fn glob_finds_files_by_pattern() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), "").unwrap();
        std::fs::write(dir.path().join("src/b.ts"), "").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call("glob", serde_json::json!({"pattern": "**/*.rs"})),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error);
        assert!(r.content.contains("a.rs"));
        assert!(!r.content.contains("b.ts"));
    }

    #[tokio::test]
    async fn run_command_echo_returns_stdout_and_exit_code() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call("run_command", serde_json::json!({"command": "echo hello"})),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error, "got: {}", r.content);
        assert!(r.content.contains("hello"));
        assert!(r.content.contains("exit code: 0"));
    }

    #[tokio::test]
    async fn run_command_times_out_cleanly() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let cmd = if cfg!(windows) {
            // `ping -n N` waits N-1 seconds; 30 pings = 29s wall. Plenty
            // to exceed our 1s timeout. Named by full path: cmd.exe
            // truncates a long PATH (the next test covers that), and the
            // full path keeps this test about the timeout alone.
            r"%SystemRoot%\System32\ping.exe -n 30 127.0.0.1 >NUL"
        } else {
            "sleep 30"
        };
        let r = ex(
            &call(
                "run_command",
                serde_json::json!({"command": cmd, "timeout_secs": 1}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(r.is_error, "expected timeout error, got: {}", r.content);
        assert!(r.content.contains("timed out"));
    }

    #[cfg(windows)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn run_command_finds_programs_when_inherited_path_is_too_long() {
        // cmd.exe truncates a PATH over 8191 chars, and then even System32
        // programs are "not recognized". The dev launch chain grows PATH
        // past that, so run_command must not hand the shell the inherited one.
        //
        // PATH is process-wide: hold the env lock across the run, and put
        // the original back on the way out, even if an assertion fails.
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        struct RestorePath(Option<std::ffi::OsString>);
        impl Drop for RestorePath {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(path) => std::env::set_var("PATH", path),
                    None => std::env::remove_var("PATH"),
                }
            }
        }
        let original = std::env::var_os("PATH");
        let _restore = RestorePath(original.clone());

        // Junk entries alone go past the limit; the real PATH follows them.
        let mut long = std::ffi::OsString::new();
        let mut i = 0;
        while long.len() <= 8191 {
            long.push(format!(r"C:\fleetify-test-path-padding\{i:04};"));
            i += 1;
        }
        if let Some(path) = &original {
            long.push(path);
        }
        std::env::set_var("PATH", &long);

        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call("run_command", serde_json::json!({"command": "where cmd"})),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error, "got: {}", r.content);
        assert!(r.content.contains("exit code: 0"), "got: {}", r.content);
        assert!(
            r.content.to_ascii_lowercase().contains("cmd.exe"),
            "got: {}",
            r.content
        );
    }

    #[tokio::test]
    async fn unknown_tool_returns_clear_error() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call("frobnicate", serde_json::json!({})),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(r.is_error);
        assert!(r.content.contains("not in the catalog"));
    }

    #[tokio::test]
    async fn path_escape_attempt_is_rejected() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join("inner")).unwrap();
        let ws = Workspace::new(dir.path().join("inner")).unwrap();
        let r = ex(
            &call(
                "read_file",
                serde_json::json!({"path": "../../../etc/passwd"}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(r.is_error);
    }

    #[tokio::test]
    async fn grep_skips_noise_dirs() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join("node_modules")).unwrap();
        std::fs::write(dir.path().join("node_modules/x.js"), "needle\n").unwrap();
        std::fs::write(dir.path().join("ok.txt"), "needle\n").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call("grep", serde_json::json!({"pattern": "needle"})),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error);
        assert!(r.content.contains("ok.txt"));
        assert!(!r.content.contains("node_modules"));
    }

    #[tokio::test]
    async fn edit_file_rejects_empty_old_string_on_a_non_empty_file() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "abc").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call(
                "edit_file",
                serde_json::json!({
                    "path": "a.txt", "old_string": "", "new_string": "x", "replace_all": true
                }),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(r.is_error, "got: {}", r.content);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "abc"
        );
    }

    #[tokio::test]
    async fn edit_file_with_empty_old_string_fills_an_empty_file() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call(
                "edit_file",
                serde_json::json!({"path": "a.txt", "old_string": "", "new_string": "hello"}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error, "got: {}", r.content);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "hello"
        );
    }

    #[tokio::test]
    async fn read_file_refuses_a_file_over_the_size_limit() {
        let dir = tempdir().unwrap();
        let big = std::fs::File::create(dir.path().join("big.log")).unwrap();
        big.set_len(MAX_READ_FILE_BYTES + 1).unwrap(); // sparse: no real disk use
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call("read_file", serde_json::json!({"path": "big.log"})),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(r.is_error, "got: {}", r.content);
        assert!(r.content.contains("read_file limit"), "got: {}", r.content);
    }

    #[test]
    fn cap_output_truncates_on_a_char_boundary_and_says_so() {
        let long = "ş".repeat(MAX_TOOL_OUTPUT); // 2 bytes each: twice the cap
        let capped = cap_output(long);
        assert!(capped.len() < MAX_TOOL_OUTPUT + 100);
        assert!(
            capped.contains("[output truncated"),
            "{}",
            &capped[capped.len() - 80..]
        );
        assert_eq!(cap_output("short".into()), "short");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_command_caps_a_huge_output() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call(
                "run_command",
                serde_json::json!({"command": "head -c 5000000 /dev/zero | tr '\\0' a"}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(
            !r.is_error,
            "got: {}",
            &r.content[..200.min(r.content.len())]
        );
        assert!(
            r.content.len() <= MAX_TOOL_OUTPUT + 200,
            "len {}",
            r.content.len()
        );
        assert!(r.content.contains("truncated"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_command_returns_when_the_shell_exits_despite_a_background_process() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let started = std::time::Instant::now();
        let r = ex(
            &call(
                "run_command",
                serde_json::json!({"command": "sleep 30 & echo started", "timeout_secs": 20}),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(!r.is_error, "got: {}", r.content);
        assert!(r.content.contains("started"), "got: {}", r.content);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "waited {:?} for a pipe the background sleep held open",
            started.elapsed()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_command_timeout_kills_what_the_shell_started() {
        let dir = tempdir().unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        let r = ex(
            &call(
                "run_command",
                serde_json::json!({
                    "command": "sleep 30 & echo $! > bg.pid; wait",
                    "timeout_secs": 1
                }),
            ),
            &ws,
            Mode::Autonomous,
        )
        .await;
        assert!(
            r.is_error && r.content.contains("timed out"),
            "got: {}",
            r.content
        );

        let pid = std::fs::read_to_string(dir.path().join("bg.pid")).unwrap();
        let pid = pid.trim();
        let mut alive = true;
        for _ in 0..40 {
            alive = fleetify_core::process::command("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success();
            if !alive {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(
            !alive,
            "the backgrounded sleep (pid {pid}) outlived the timeout"
        );
    }
}
