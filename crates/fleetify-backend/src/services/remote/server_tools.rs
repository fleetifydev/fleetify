//! The tools an agent gets for each server attached to its session:
//! [`TOOLS`], named `server_<slug>__<tool>` by the callers. They mirror the
//! agentic catalog (`agentic::catalog`), act on the server through
//! [`super::exec`], and describe themselves by the server's name, so the
//! agent knows where each one runs.
//!
//! Paths on the server: absolute ones as given, `~/…` in the home, anything
//! else in the attachment's folder, or the home when it has none.
//! `upload` and `download` move one file between the server and the
//! session's local folder, which contains the local path.
//!
//! On a Windows server the tools run PowerShell bodies
//! ([`super::win::tools`]), and paths are resolved here, against the home
//! the probe found, so every path a script gets is absolute.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::attachments::AttachedServer;
use super::errors::stderr_tail;
use super::exec::{
    exec, exec_windows, read_remote, write_remote, ExecInput, ExecLimits, ExecOutput, TRANSFER_CAP,
};
use super::manager::{Lease, RemoteManager};
use super::model::is_absolute_remote_path;
use super::platform::{shell_of, Shell};
use super::probe::{Platform, ProbeResult};
use super::ssh_cmd::{sh_quote, SshDest};
use super::win::{self, paths as win_paths};
use crate::agentic::executor::{
    apply_edit, cap_output, edited_text, number_lines, render_output, Captured, MAX_TOOL_OUTPUT,
    NOISE_DIRS,
};
use crate::agentic::workspace::Workspace;

/// Every server's tools, by their bare names.
pub const TOOLS: [&str; 9] = [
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

/// The result of a call that came while the session had no turn running.
pub const NO_TURN: &str = "This session has no turn running, so nothing ran.";
/// The result of a call that Stop or Interrupt ended while it ran.
pub const STOPPED: &str = "Stopped: the turn ended before this finished.";

/// Most matches `grep` and `glob` show.
const MAX_MATCHES: usize = 100;
/// Most bytes of a folder listing or of `glob`'s scan kept.
const LISTING_CAP: usize = 4 * 1024 * 1024;
/// Most bytes of a search's or a listing's errors kept.
const ERRORS_CAP: usize = 16 * 1024;
/// What a value no script can carry is refused with.
const NUL_REFUSED: &str = "A command can't contain a NUL character.";
/// Longest `list_dir` may take.
const LIST_WAIT: Duration = Duration::from_secs(30);
/// Longest `grep` or `glob` may take.
const SEARCH_WAIT: Duration = Duration::from_secs(120);

/// A tool as the agent sees it. `name` is bare: the callers add the
/// `server_<slug>__` prefix.
#[derive(Clone, Debug)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// What a call needs: the connections, the server, and the session's local
/// folder (none: `upload` and `download` are refused).
pub struct ToolEnv<'a> {
    pub mgr: &'a Arc<RemoteManager>,
    pub server: &'a AttachedServer,
    pub local: Option<&'a Workspace>,
}

/// A call's result for the agent, capped like the agentic tools' results.
#[derive(Clone, Debug)]
pub struct ToolOutcome {
    pub text: String,
    pub is_error: bool,
}

/// `tool`'s definition for `server`, described with what `probe` found
/// there; none for a name that isn't one of [`TOOLS`].
pub fn tool_def(
    tool: &str,
    server: &AttachedServer,
    probe: Option<&ProbeResult>,
) -> Option<ToolDef> {
    let on = server_text(server, probe);
    let wd = workdir_text(server, probe);
    let noise = NOISE_DIRS.join(", ");
    let windows = probe.is_some_and(|p| p.platform == Platform::Windows);
    let (description, input_schema) = match tool {
        "run_command" => (
            if windows {
                format!(
                    "Run a PowerShell command on {on}, in {wd} unless cwd is given. Returns \
                     stdout, stderr and the exit code. Default timeout 60s (max 300s); a \
                     command that times out is stopped together with the processes it started."
                )
            } else {
                format!(
                    "Run a shell command on {on}, in {wd} unless cwd is given. Returns stdout, \
                     stderr and the exit code. Default timeout 60s (max 300s); a command that \
                     times out is stopped together with the processes it started."
                )
            },
            json!({
                "type": "object",
                "properties": {
                    "command": {
                        "type": "string",
                        "description": if windows {
                            "PowerShell command, run with Windows PowerShell 5.1 on the server. Use PowerShell syntax, not sh."
                        } else {
                            "Shell command, run with `sh -c` on the server."
                        }
                    },
                    "cwd": {
                        "type": "string",
                        "description": format!("Working folder on the server. Defaults to {wd}; relative paths are in it.")
                    },
                    "timeout_secs": {
                        "type": "integer",
                        "default": 60,
                        "minimum": 1,
                        "maximum": 300
                    }
                },
                "required": ["command"]
            }),
        ),
        "read_file" => (
            format!(
                "Read a file on {on}. Relative paths are in {wd}. Returns up to `limit` lines \
                 starting at `offset`, each prefixed with its line number, so edit_file calls \
                 can refer back unambiguously. Files over 16 MiB can't be read."
            ),
            json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "File path on the server, absolute or relative."
                    },
                    "offset": {
                        "type": "integer",
                        "minimum": 0,
                        "default": 0,
                        "description": "Line number to start from (0-indexed)."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 2000,
                        "default": 2000,
                        "description": "Max lines to read."
                    }
                },
                "required": ["path"]
            }),
        ),
        "write_file" => (
            format!(
                "Write a file on {on}, overwriting it if it exists. Relative paths are in {wd}. \
                 Use edit_file for surgical changes; reserve this for full rewrites or new \
                 files. Parent folders are created automatically."
            ),
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["path", "content"]
            }),
        ),
        "edit_file" => (
            format!(
                "Edit a file on {on} by exact-string replacement. Relative paths are in {wd}. \
                 `old_string` MUST appear exactly once in the file unless `replace_all=true`. \
                 Include enough surrounding context in `old_string` to make it unique."
            ),
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "old_string": {
                        "type": "string",
                        "description": "The exact text to replace. Include surrounding context to make it unique."
                    },
                    "new_string": {
                        "type": "string",
                        "description": "The replacement text."
                    },
                    "replace_all": {
                        "type": "boolean",
                        "default": false,
                        "description": "Replace every occurrence of old_string instead of requiring a unique match."
                    }
                },
                "required": ["path", "old_string", "new_string"]
            }),
        ),
        "list_dir" => (
            format!(
                "List a folder on {on}. Relative paths are in {wd}. Hidden entries (starting \
                 with `.`) are left out unless include_hidden is set. Folders come first, with \
                 a trailing `/`, then files."
            ),
            json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "default": ".",
                        "description": "Folder path on the server, absolute or relative."
                    },
                    "include_hidden": {
                        "type": "boolean",
                        "default": false
                    }
                }
            }),
        ),
        "grep" => (
            format!(
                "Search files on {on} for a pattern: POSIX extended regular expressions \
                 (grep -E). Relative paths are in {wd}. Returns matching lines prefixed with \
                 `path:line_number:`. Skips {noise}. Capped at 100 matches."
            ),
            json!({
                "type": "object",
                "properties": {
                    "pattern": {
                        "type": "string",
                        "description": "POSIX extended regular expression to search for."
                    },
                    "path": {
                        "type": "string",
                        "default": ".",
                        "description": "Folder or file to search in."
                    },
                    "glob": {
                        "type": "string",
                        "description": "Optional file-name pattern to search only matching files (e.g. '*.py')."
                    }
                },
                "required": ["pattern"]
            }),
        ),
        "glob" => (
            format!(
                "Find files on {on} by path: shell-style patterns, results sorted by path. \
                 Paths are relative to {wd}. Skips {noise}. Capped at 100 results."
            ),
            json!({
                "type": "object",
                "properties": {
                    "pattern": {
                        "type": "string",
                        "description": "Glob pattern (e.g. 'src/**/*.tsx', '**/Cargo.toml')."
                    }
                },
                "required": ["pattern"]
            }),
        ),
        "upload" => (
            format!(
                "Upload a file from this session's local folder to {on}. local_path is in the \
                 local folder; remote_path is relative to {wd} unless absolute. Parent folders \
                 are created. Up to 16 MiB."
            ),
            json!({
                "type": "object",
                "properties": {
                    "local_path": {
                        "type": "string",
                        "description": "File in this session's local folder."
                    },
                    "remote_path": {
                        "type": "string",
                        "description": "Where to write it on the server."
                    }
                },
                "required": ["local_path", "remote_path"]
            }),
        ),
        "download" => (
            format!(
                "Download a file from {on} into this session's local folder. remote_path is \
                 relative to {wd} unless absolute; local_path is in the local folder. Up to \
                 16 MiB."
            ),
            json!({
                "type": "object",
                "properties": {
                    "remote_path": {
                        "type": "string",
                        "description": "File on the server."
                    },
                    "local_path": {
                        "type": "string",
                        "description": "Where to write it in this session's local folder."
                    }
                },
                "required": ["remote_path", "local_path"]
            }),
        ),
        _ => return None,
    };
    Some(ToolDef {
        name: tool.to_owned(),
        description,
        input_schema,
    })
}

/// Runs `tool` with `args` on the server: connects first if it must (asking
/// nothing; a connect that needs the user shows as "Needs you").
pub async fn call(env: &ToolEnv<'_>, tool: &str, args: &Value) -> ToolOutcome {
    match run(env, tool, args).await {
        Ok(text) => ToolOutcome {
            text: cap_output(text),
            is_error: false,
        },
        Err(text) => ToolOutcome {
            text: cap_output(text),
            is_error: true,
        },
    }
}

/// The lease and the server a call acts on: its shell, and the home its
/// last probe found (paths on a Windows server are resolved against it).
struct Cx<'a> {
    mgr: &'a Arc<RemoteManager>,
    lease: &'a Lease,
    server: &'a AttachedServer,
    shell: Shell,
    home: Option<String>,
}

impl Cx<'_> {
    /// `path` on the server as the scripts take it: [`resolve`], or on
    /// Windows [`win_resolve`].
    fn path(&self, path: &str) -> Result<String, String> {
        match self.shell {
            Shell::Posix => Ok(resolve(self.server, path)),
            Shell::Windows(_) => {
                win_resolve(self.server, self.home.as_deref(), path).ok_or_else(|| self.no_home())
            }
        }
    }

    /// Where commands run and relative paths start: [`default_dir`], or on
    /// Windows [`win_default_dir`].
    fn dir(&self) -> Result<String, String> {
        match self.shell {
            Shell::Posix => Ok(default_dir(self.server)),
            Shell::Windows(_) => {
                win_default_dir(self.server, self.home.as_deref()).ok_or_else(|| self.no_home())
            }
        }
    }

    fn no_home(&self) -> String {
        format!(
            "Fleetify doesn't know your home folder on {} yet. Check the server again in \
             Settings → Remote.",
            self.server.connection.name
        )
    }
}

async fn run(env: &ToolEnv<'_>, tool: &str, args: &Value) -> Result<String, String> {
    // What the local side checks comes first: a refused transfer never
    // connects.
    let local = match tool {
        "upload" => Some(upload_source(env.local, args).await?),
        "download" => Some(download_target(env.local, args)?),
        _ if TOOLS.contains(&tool) => None,
        _ => {
            return Err(format!(
                "Server '{}' has no tool `{tool}`.",
                env.server.connection.name
            ))
        }
    };
    let lease = env
        .mgr
        .lease(&env.server.connection, false)
        .await
        .map_err(|e| e.to_string())?;
    let shell = shell_of(env.mgr, &lease).await.map_err(|e| e.to_string())?;
    let home = env
        .mgr
        .last_probe(&env.server.connection.id)
        .await
        .map(|probe| probe.home)
        .filter(|home| !home.is_empty());
    let cx = Cx {
        mgr: env.mgr,
        lease: &lease,
        server: env.server,
        shell,
        home,
    };
    match (tool, local) {
        ("run_command", _) => run_command(&cx, args).await,
        ("read_file", _) => read_file(&cx, args).await,
        ("write_file", _) => write_file(&cx, args).await,
        ("edit_file", _) => edit_file(&cx, args).await,
        ("list_dir", _) => list_dir(&cx, args).await,
        ("grep", _) => grep(&cx, args).await,
        ("glob", _) => glob_files(&cx, args).await,
        ("upload", Some(Local::Source(bytes))) => upload(&cx, args, &bytes).await,
        ("download", Some(Local::Target(path))) => download(&cx, args, &path).await,
        _ => Err(format!("`{tool}` got arguments it can't use.")),
    }
}

async fn run_command(cx: &Cx<'_>, args: &Value) -> Result<String, String> {
    let command = str_arg(args, "command")?;
    let timeout_secs = args
        .get("timeout_secs")
        .and_then(Value::as_u64)
        .unwrap_or(60)
        .clamp(1, 300);
    let cwd = match args.get("cwd").and_then(Value::as_str) {
        Some(cwd) if !cwd.is_empty() => cx.path(cwd)?,
        _ => cx.dir()?,
    };
    let body = match cx.shell {
        Shell::Posix if cwd == "." => command.to_owned(),
        Shell::Posix => format!("cd {} || exit 1\n{command}", sh_quote(&cwd)),
        Shell::Windows(_) => win::tools::run_command(&cwd, command).ok_or(NUL_REFUSED)?,
    };
    let limits = ExecLimits {
        timeout: Duration::from_secs(timeout_secs),
        max_stdout: MAX_TOOL_OUTPUT,
        max_stderr: MAX_TOOL_OUTPUT,
    };
    let out = run_body(cx, &body, ExecInput::None, limits).await?;
    let stdout = captured(out.stdout, out.stdout_dropped);
    let stderr = captured(out.stderr, out.stderr_dropped);
    let rendered = render_output(&stdout, &stderr);
    if out.timed_out {
        return Err(format!(
            "command timed out after {timeout_secs}s; it and the processes it started were stopped\n{rendered}"
        ));
    }
    let code = out
        .status
        .map_or_else(|| "(signal)".to_owned(), |c| c.to_string());
    Ok(format!("{rendered}exit code: {code}\n"))
}

async fn read_file(cx: &Cx<'_>, args: &Value) -> Result<String, String> {
    let path = str_arg(args, "path")?;
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(2000) as usize;
    let bytes = read_remote(cx.mgr, cx.lease, &cx.path(path)?, TRANSFER_CAP)
        .await
        .map_err(|e| e.to_string())?;
    Ok(number_lines(
        &String::from_utf8_lossy(&bytes),
        offset,
        limit,
    ))
}

async fn write_file(cx: &Cx<'_>, args: &Value) -> Result<String, String> {
    let path = str_arg(args, "path")?;
    let content = str_arg(args, "content")?;
    write_remote(cx.mgr, cx.lease, &cx.path(path)?, content.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    Ok(format!("wrote {path} ({} bytes)", content.len()))
}

async fn edit_file(cx: &Cx<'_>, args: &Value) -> Result<String, String> {
    let path = str_arg(args, "path")?;
    let old_string = str_arg(args, "old_string")?;
    let new_string = str_arg(args, "new_string")?;
    let replace_all = args
        .get("replace_all")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let target = cx.path(path)?;
    let bytes = read_remote(cx.mgr, cx.lease, &target, TRANSFER_CAP)
        .await
        .map_err(|e| e.to_string())?;
    let content = String::from_utf8(bytes)
        .map_err(|_| format!("{path} isn't UTF-8 text; use write_file to replace it"))?;
    let edit = apply_edit(&content, path, old_string, new_string, replace_all);
    let (new_content, replacements) = edit.map_err(|e| e.to_string())?;
    write_remote(cx.mgr, cx.lease, &target, new_content.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    Ok(edited_text(path, replacements))
}

async fn list_dir(cx: &Cx<'_>, args: &Value) -> Result<String, String> {
    let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
    let include_hidden = args
        .get("include_hidden")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let dir = cx.path(path)?;
    let script = match cx.shell {
        Shell::Posix => crate::routers::list_dir_script(&sh_quote(&dir)),
        Shell::Windows(_) => win::tools::list_dir(&dir).ok_or(NUL_REFUSED)?,
    };
    let limits = ExecLimits {
        timeout: LIST_WAIT,
        max_stdout: LISTING_CAP,
        max_stderr: ERRORS_CAP,
    };
    let out = run_body(cx, &script, ExecInput::None, limits).await?;
    if out.timed_out {
        return Err(format!("Listing {path} took too long, so it was stopped."));
    }
    if out.status != Some(0) {
        return Err(format!("Couldn't open {path}."));
    }
    let entries = crate::routers::parse_dir_listing(&String::from_utf8_lossy(&out.stdout));
    let mut listing = String::new();
    for entry in &entries {
        let Some(name) = entry.get("name").and_then(Value::as_str) else {
            continue;
        };
        if !include_hidden && name.starts_with('.') {
            continue;
        }
        listing.push_str(name);
        if entry.get("type").and_then(Value::as_str) == Some("folder") {
            listing.push('/');
        }
        listing.push('\n');
    }
    if listing.is_empty() {
        return Ok(format!("(empty: {path})"));
    }
    Ok(listing)
}

async fn grep(cx: &Cx<'_>, args: &Value) -> Result<String, String> {
    let pattern = str_arg(args, "pattern")?;
    let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
    let glob = args
        .get("glob")
        .and_then(Value::as_str)
        .filter(|g| !g.is_empty());
    let root = cx.path(path)?;
    let body = match cx.shell {
        Shell::Posix => posix_grep(&root, pattern, glob),
        Shell::Windows(_) => {
            win::tools::grep(&root, pattern, glob, MAX_MATCHES).ok_or(NUL_REFUSED)?
        }
    };
    let limits = ExecLimits {
        timeout: SEARCH_WAIT,
        max_stdout: MAX_TOOL_OUTPUT,
        max_stderr: ERRORS_CAP,
    };
    let out = run_body(cx, &body, ExecInput::None, limits).await?;
    if out.timed_out {
        return Err(format!("grep in {path} took too long, so it was stopped."));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    if lines.is_empty() {
        let errors = String::from_utf8_lossy(&out.stderr);
        let errors = stderr_tail(&errors);
        return if errors.is_empty() {
            Ok("(no matches)".into())
        } else {
            Err(errors)
        };
    }
    let mut matches: Vec<String> = lines
        .iter()
        .copied()
        .take(MAX_MATCHES)
        .map(match_line)
        .collect();
    if lines.len() > MAX_MATCHES {
        matches.push(format!("[truncated at {MAX_MATCHES} matches]"));
    }
    Ok(matches.join("\n"))
}

/// `grep`'s body on a POSIX server, searching `root`.
fn posix_grep(root: &str, pattern: &str, glob: Option<&str>) -> String {
    // GNU and BSD grep search the tree themselves; busybox's has neither
    // `--exclude-dir` nor `-I`, so `find` walks it there.
    let mut grep = String::from("grep -rnHIE");
    for dir in NOISE_DIRS {
        grep.push_str(" --exclude-dir=");
        grep.push_str(&sh_quote(dir));
    }
    let mut find = format!("find \"$r\" {} -type f", prune_noise());
    if let Some(glob) = glob {
        grep.push_str(" --include=");
        grep.push_str(&sh_quote(glob));
        find.push_str(" -name ");
        find.push_str(&sh_quote(glob));
    }
    let pattern = sh_quote(pattern);
    format!(
        "r={}\n\
         if [ -d \"$r\" ]; then cd \"$r\" || exit 2; r=.; fi\n\
         if grep -rnIE --exclude-dir=x --include=x -e x -- /dev/null >/dev/null 2>&1; [ $? -le 1 ]; then\n\
         \t{grep} -e {pattern} -- \"$r\"\n\
         else\n\
         \t{find} -exec grep -nHE -e {pattern} {{}} +\n\
         fi | head -n {}\n",
        sh_quote(root),
        MAX_MATCHES + 1
    )
}

async fn glob_files(cx: &Cx<'_>, args: &Value) -> Result<String, String> {
    let pattern = str_arg(args, "pattern")?;
    let pat = glob::Pattern::new(pattern).map_err(|e| format!("invalid glob `{pattern}`: {e}"))?;
    let dir = cx.dir()?;
    let body = match cx.shell {
        Shell::Posix => format!(
            "cd {} || exit 1\nfind . {} -type f -print\n",
            sh_quote(&dir),
            prune_noise()
        ),
        Shell::Windows(_) => win::tools::glob_walk(&dir).ok_or(NUL_REFUSED)?,
    };
    let limits = ExecLimits {
        timeout: SEARCH_WAIT,
        max_stdout: LISTING_CAP,
        max_stderr: ERRORS_CAP,
    };
    let out = run_body(cx, &body, ExecInput::None, limits).await?;
    if out.timed_out {
        return Err("glob took too long, so it was stopped.".into());
    }
    let listing = String::from_utf8_lossy(&out.stdout);
    let mut paths: Vec<&str> = listing.lines().collect();
    let cut = out.stdout_dropped > 0;
    if cut {
        // The last line may be half a path.
        paths.pop();
    }
    if paths.is_empty() && out.status != Some(0) {
        let errors = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "Couldn't search {}: {}",
            workdir_text(cx.server, None),
            stderr_tail(&errors)
        ));
    }
    let mut hits: Vec<&str> = paths
        .into_iter()
        .map(|p| p.strip_prefix("./").unwrap_or(p))
        .filter(|p| pat.matches(p))
        .collect();
    hits.sort_unstable();
    let truncated = hits.len() > MAX_MATCHES;
    hits.truncate(MAX_MATCHES);
    let mut out_text = String::new();
    for hit in &hits {
        out_text.push_str(hit);
        out_text.push('\n');
    }
    if truncated {
        out_text.push_str(&format!("[truncated at {MAX_MATCHES} matches]\n"));
    }
    if cut {
        out_text.push_str("[stopped after listing 4 MiB of paths]\n");
    }
    if hits.is_empty() && !cut {
        return Ok("(no matches)".into());
    }
    Ok(out_text)
}

/// What `upload` and `download` prepared before connecting.
enum Local {
    /// The bytes to upload.
    Source(Vec<u8>),
    /// The local file to write.
    Target(PathBuf),
}

async fn upload_source(local: Option<&Workspace>, args: &Value) -> Result<Local, String> {
    let ws = local.ok_or("This session has no local folder to upload from.")?;
    let local_path = str_arg(args, "local_path")?;
    str_arg(args, "remote_path")?;
    let file = contained(ws, local_path)?;
    let meta = tokio::fs::metadata(&file)
        .await
        .map_err(|e| format!("Couldn't read {local_path}: {e}"))?;
    if meta.is_dir() {
        return Err(format!("{local_path} is a folder; upload takes one file."));
    }
    if meta.len() > TRANSFER_CAP as u64 {
        return Err(format!("{local_path} is larger than 16 MiB."));
    }
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|e| format!("Couldn't read {local_path}: {e}"))?;
    if bytes.len() > TRANSFER_CAP {
        return Err(format!("{local_path} is larger than 16 MiB."));
    }
    Ok(Local::Source(bytes))
}

fn download_target(local: Option<&Workspace>, args: &Value) -> Result<Local, String> {
    let ws = local.ok_or("This session has no local folder to download to.")?;
    str_arg(args, "remote_path")?;
    let local_path = str_arg(args, "local_path")?;
    let file = contained(ws, local_path)?;
    if file.is_dir() {
        return Err(format!(
            "{local_path} is a folder; give the path of a file."
        ));
    }
    Ok(Local::Target(file))
}

async fn upload(cx: &Cx<'_>, args: &Value, bytes: &[u8]) -> Result<String, String> {
    let local_path = str_arg(args, "local_path")?;
    let remote_path = str_arg(args, "remote_path")?;
    write_remote(cx.mgr, cx.lease, &cx.path(remote_path)?, bytes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "uploaded {local_path} to {remote_path} ({} bytes)",
        bytes.len()
    ))
}

async fn download(cx: &Cx<'_>, args: &Value, file: &Path) -> Result<String, String> {
    let remote_path = str_arg(args, "remote_path")?;
    let local_path = str_arg(args, "local_path")?;
    let bytes = read_remote(cx.mgr, cx.lease, &cx.path(remote_path)?, TRANSFER_CAP)
        .await
        .map_err(|e| e.to_string())?;
    write_local(file, &bytes)
        .await
        .map_err(|e| format!("Couldn't write {local_path}: {e}"))?;
    Ok(format!(
        "downloaded {remote_path} to {local_path} ({} bytes)",
        bytes.len()
    ))
}

/// `path` inside the session's local folder `ws`; a `..` is refused
/// outright, as a folder that doesn't exist yet could hide one from the
/// containment check.
fn contained(ws: &Workspace, path: &str) -> Result<PathBuf, String> {
    if Path::new(path)
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "{path} must stay inside this session's local folder."
        ));
    }
    ws.resolve(path).map_err(|e| e.to_string())
}

/// Writes `bytes` to `file` atomically: a temporary file next to it, then a
/// rename. Creates its folders.
async fn write_local(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = file.parent().unwrap_or_else(|| Path::new("."));
    tokio::fs::create_dir_all(dir).await?;
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = dir.join(format!(".{name}.fleetify-{}.tmp", uuid::Uuid::new_v4()));
    if let Err(e) = tokio::fs::write(&temp, bytes).await {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(e);
    }
    if let Err(e) = tokio::fs::rename(&temp, file).await {
        let _ = tokio::fs::remove_file(&temp).await;
        return Err(e);
    }
    Ok(())
}

/// Runs `body`, written for the server's shell, over the call's lease; a
/// failure is the error's words.
async fn run_body(
    cx: &Cx<'_>,
    body: &str,
    input: ExecInput,
    limits: ExecLimits,
) -> Result<ExecOutput, String> {
    let run = match cx.shell {
        Shell::Posix => exec(cx.mgr, cx.lease, body, input, limits).await,
        Shell::Windows(_) => exec_windows(cx.mgr, cx.lease, body, input, limits).await,
    };
    run.map_err(|e| e.to_string())
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing `{key}`"))
}

/// One kept output stream, as the agentic `run_command` renders it.
fn captured(bytes: Vec<u8>, dropped: u64) -> Captured {
    Captured {
        bytes,
        dropped: usize::try_from(dropped).unwrap_or(usize::MAX),
    }
}

/// The `find` expression that skips the [`NOISE_DIRS`]; an action follows.
fn prune_noise() -> String {
    let names = NOISE_DIRS
        .iter()
        .map(|dir| format!("-name {}", sh_quote(dir)))
        .collect::<Vec<_>>()
        .join(" -o ");
    format!("\\( -type d \\( {names} \\) \\) -prune -o")
}

/// `path` on the server, as the scripts take it: absolute as given; `~`
/// and `~/…` relative to the home, where the scripts start; anything else
/// in the attachment's folder, or the home when it has none. A relative
/// result never starts with `-`.
fn resolve(server: &AttachedServer, path: &str) -> String {
    if is_absolute_remote_path(path) {
        return path.to_owned();
    }
    if path == "~" {
        return ".".into();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return home_relative(rest);
    }
    match &server.workdir {
        Some(dir) if path.is_empty() || path == "." => dir.clone(),
        Some(dir) => format!("{}/{path}", dir.trim_end_matches('/')),
        None => home_relative(path),
    }
}

fn home_relative(path: &str) -> String {
    if path.is_empty() {
        ".".into()
    } else if path.starts_with('-') {
        format!("./{path}")
    } else {
        path.to_owned()
    }
}

/// Where commands run and relative paths start: the attachment's folder,
/// or the home (`.`).
fn default_dir(server: &AttachedServer) -> String {
    server.workdir.clone().unwrap_or_else(|| ".".into())
}

/// `path` on a Windows server, always absolute: a drive path normalized;
/// `~` the `home`; `~/…` or `~\…` in it; anything else in the
/// attachment's folder, or the home. None when that needs a home the probe
/// didn't find.
fn win_resolve(server: &AttachedServer, home: Option<&str>, path: &str) -> Option<String> {
    if win_paths::is_drive_path(path) {
        return Some(win_paths::normalize_dir(path));
    }
    if path == "~" {
        return home.map(win_paths::normalize_dir);
    }
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        return home.map(|home| win_paths::join(&win_paths::normalize_dir(home), rest));
    }
    let base = win_default_dir(server, home)?;
    if path.is_empty() || path == "." {
        return Some(base);
    }
    Some(win_paths::join(&base, path))
}

/// Where commands run on a Windows server: the attachment's folder when it
/// is a drive path, else the `home`.
fn win_default_dir(server: &AttachedServer, home: Option<&str>) -> Option<String> {
    server
        .workdir
        .as_deref()
        .filter(|dir| win_paths::is_drive_path(dir))
        .or(home)
        .map(win_paths::normalize_dir)
}

/// `server '<name>' (<destination>, <os> <arch>)`, the system left out
/// without a probe.
fn server_text(server: &AttachedServer, probe: Option<&ProbeResult>) -> String {
    let name = &server.connection.name;
    let dest = SshDest::from_connection(&server.connection).label();
    let system = probe
        .map(|p| format!("{} {}", p.os, p.arch).trim().to_owned())
        .filter(|s| !s.is_empty());
    match system {
        Some(system) => format!("server '{name}' ({dest}, {system})"),
        None => format!("server '{name}' ({dest})"),
    }
}

/// The attachment's folder, else the home the probe found, else words.
fn workdir_text(server: &AttachedServer, probe: Option<&ProbeResult>) -> String {
    server
        .workdir
        .clone()
        .or_else(|| probe.map(|p| p.home.clone()).filter(|h| !h.is_empty()))
        .unwrap_or_else(|| "the home folder".into())
}

/// A grep match as the agentic grep prints it: `path:line: text`, without
/// a leading `./`.
fn match_line(line: &str) -> String {
    let line = line.strip_prefix("./").unwrap_or(line);
    match split_match(line) {
        Some((at, text)) => format!("{at}: {text}"),
        None => line.to_owned(),
    }
}

/// `path:N:text` split into `path:N` and `text`, at the first `:N:`.
fn split_match(line: &str) -> Option<(&str, &str)> {
    for (i, _) in line.match_indices(':') {
        let rest = &line[i + 1..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && rest.as_bytes().get(digits) == Some(&b':') {
            let end = i + 1 + digits;
            return Some((&line[..end], &line[end + 1..]));
        }
    }
    None
}
