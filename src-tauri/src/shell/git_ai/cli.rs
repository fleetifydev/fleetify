//! The one-shot CLI run behind every helper: which CLI, its arguments, the
//! helper folder it runs in, and the answer it leaves.

use super::*;

// Tuple is (binary, args). The provider id is "claude-code" (see cli_for's
// default) but the spawned binary stays "claude" — that's the executable the
// `@anthropic-ai/claude-code` npm package installs on PATH.
//
// Claude Code loads the user's own settings only (`--setting-sources user`),
// no MCP server (`--strict-mcp-config` with no `--mcp-config`), and no tool:
// `--tools ""` offers none, and `--disallowedTools` denies the ones that read
// files, run commands or reach the network should any be offered, ahead of
// any rule of the user's that allows them. The model answers from the prompt
// alone.
pub(super) const CLAUDE: (&str, &[&str]) = (
    "claude",
    &[
        "--print",
        "--setting-sources",
        "user",
        "--strict-mcp-config",
        "--tools",
        "",
        "--disallowedTools",
        HELPER_DISALLOWED_TOOLS,
    ],
);
// Codex runs read-only, and `--skip-git-repo-check` lets it run in the helper
// folder, which isn't a git repository. `--ignore-user-config` leaves out
// `config.toml` and the MCP servers it lists (auth still comes from
// `CODEX_HOME`), `--ephemeral` keeps no session file, the features off
// here are the tools that run a command or code, and web search is off. The
// user's model and provider come back as `-c` overrides
// (`codex_extra_args`). The answer comes from the
// file `--output-last-message` names, which `spawn_session_cli` adds.
pub(super) const CODEX: (&str, &[&str]) = (
    "codex",
    &[
        "exec",
        "--sandbox",
        "read-only",
        "--skip-git-repo-check",
        "--ignore-user-config",
        "--ephemeral",
        "-c",
        "features.shell_tool=false",
        "-c",
        "features.unified_exec=false",
        "-c",
        "features.js_repl=false",
        "-c",
        "web_search=\"disabled\"",
    ],
);

/// The Claude Code tools a helper run denies: every one that reads or writes
/// files, runs a command or reaches the network.
const HELPER_DISALLOWED_TOOLS: &str = "Bash,PowerShell,Edit,MultiEdit,Write,NotebookEdit,Read,Glob,Grep,WebFetch,WebSearch,Task,Agent";

// ── AI call budgets ───────────────────────────────────────────────────
// These CLIs are AGENTS, not completion endpoints: when a prompt doesn't
// fully answer itself they go and read the repo, and a long answer is a long
// generation. Measured on a Windows dev box against `claude --print`:
// commit message with a real diff ~6 s, PR summary with an empty commit range
// ~37 s, a 400-word review 30-39 s. The old 20/25/35 s budgets sat right on
// those numbers, so user-visible actions failed with "claude timed out" on
// perfectly healthy runs. Each of these is behind a spinner the user can
// cancel by closing the dialog, so waiting is strictly better than a
// false failure.
pub(super) const AI_COMMIT_TIMEOUT: Duration = Duration::from_secs(45);
pub(super) const AI_SUMMARY_TIMEOUT: Duration = Duration::from_secs(60);
pub(super) const AI_REVIEW_TIMEOUT: Duration = Duration::from_secs(90);

pub(super) fn cli_for(tool: Option<&str>) -> (&'static str, &'static [&'static str]) {
    match tool.unwrap_or("claude-code") {
        "codex-cli" => CODEX,
        _ => CLAUDE, // unknown → claude
    }
}

/// CLIs to try when the chosen tool's binary isn't on PATH. Order is
/// "most likely to be installed in a Fleetify dev environment" first,
/// then the others. We skip the originally-requested tool because the
/// caller already discovered it's missing.
pub(super) fn cli_fallback_chain(skip: &str) -> Vec<(&'static str, &'static [&'static str])> {
    [CLAUDE, CODEX]
        .into_iter()
        .filter(|(bin, _)| *bin != skip)
        .collect()
}

/// Cheap PATH probe via `which` (Unix) / `where` (Windows). Used to
/// detect "binary missing" without paying the spawn cost.
async fn binary_on_path(bin: &str) -> bool {
    let probe_cmd = if cfg!(windows) { "where" } else { "which" };
    let out = fleetify_core::process::tokio_command(probe_cmd)
        .arg(bin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await;
    matches!(out, Ok(s) if s.success())
}

/// `(ok, cli, out, err)`. Mirrors `runSessionCli` — stdout/stderr
/// captured, soft-killed on timeout, non-zero exit treated as failure.
///
/// If the requested tool's binary isn't on PATH, transparently falls
/// back through the remaining CLIs in `cli_fallback_chain` order so a
/// user with only `claude` installed still gets a working AI summary
/// when their session was created with `tool: "codex-cli"`.
///
/// The CLI runs in the user's private helper folder, never in the
/// repository the prompt is about (see the module docs).
pub(super) async fn run_session_cli(
    tool: Option<&str>,
    prompt: &str,
    timeout: Duration,
) -> (bool, String, String, String) {
    let (bin, args) = cli_for(tool);
    let folder = match fleetify_core::helper_cwd::helper_cwd() {
        Ok(folder) => folder,
        Err(e) => {
            return (
                false,
                bin.to_string(),
                String::new(),
                format!("{bin}: helper folder: {e}"),
            )
        }
    };
    let folder = folder.as_path();
    if !binary_on_path(bin).await {
        tracing::info!(
            target: "fleetify.ai_git",
            "{bin} not on PATH — trying fallback CLIs"
        );
        for (alt_bin, alt_args) in cli_fallback_chain(bin) {
            if binary_on_path(alt_bin).await {
                tracing::info!(
                    target: "fleetify.ai_git",
                    "falling back from {bin} to {alt_bin}"
                );
                return spawn_session_cli(folder, alt_bin, alt_args, prompt, timeout).await;
            }
        }
        return (
            false,
            bin.to_string(),
            String::new(),
            format!("{bin} not on PATH — install claude/codex CLI to enable AI summaries"),
        );
    }
    spawn_session_cli(folder, bin, args, prompt, timeout).await
}

/// Whether `bin` is the Claude Code CLI, by its name or by a path to it.
fn is_claude(bin: &str) -> bool {
    Path::new(bin)
        .file_stem()
        .is_some_and(|stem| stem == CLAUDE.0)
}

/// Whether `bin` is the Codex CLI, by its name or by a path to it.
fn is_codex(bin: &str) -> bool {
    Path::new(bin)
        .file_stem()
        .is_some_and(|stem| stem == CODEX.0)
}

/// The file a codex run writes its last message to (`--output-last-message`):
/// a new file, private to the user, in the helper folder. Removed when
/// dropped.
struct LastMessageFile(PathBuf);

impl LastMessageFile {
    fn create(folder: &Path) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let name = format!(
                "codex-last-message-{}-{}.txt",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = folder.join(name);
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(_) => return Ok(Self(path)),
                // Left by a run of an earlier process with this id.
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }

    /// What the run wrote, trimmed, unless it wrote nothing.
    fn read(&self) -> Option<String> {
        let text = std::fs::read_to_string(&self.0).ok()?;
        Some(text.trim().to_string()).filter(|text| !text.is_empty())
    }
}

/// What a codex run adds to [`CODEX`]'s arguments: the model and provider
/// of the user's own config in `codex_home`, which `--ignore-user-config`
/// would leave out (`codex_toml::helper_overrides`), then the file its last
/// message goes to.
pub(super) fn codex_extra_args(
    codex_home: &Path,
    last_message: &Path,
) -> Result<Vec<String>, String> {
    let mut args = fleetify_backend::services::codex_toml::helper_overrides(codex_home)?;
    args.push("--output-last-message".to_string());
    args.push(last_message.to_string_lossy().into_owned());
    Ok(args)
}

impl Drop for LastMessageFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The command that runs `bin` once in `folder`, with the prompt to come on
/// stdin.
pub(super) fn session_cli_command(
    folder: &Path,
    bin: &str,
    args: &[&str],
) -> tokio::process::Command {
    let mut cmd = fleetify_core::process::tokio_command(bin);
    cmd.args(args)
        .current_dir(folder)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // A run that is given up on (the timeout in `spawn_session_cli`) is
        // ended, not left to finish unwatched.
        .kill_on_drop(true);
    if is_claude(bin) {
        // A run of Fleetify's own, even when Fleetify itself runs inside a
        // Claude Code session: see `clear_session_env`.
        fleetify_backend::services::cli_sessions::spawned::clear_session_env(&mut cmd);
    }
    cmd
}

pub(super) async fn spawn_session_cli(
    folder: &Path,
    bin: &str,
    args: &[&str],
    prompt: &str,
    timeout: Duration,
) -> (bool, String, String, String) {
    let mut cmd = session_cli_command(folder, bin, args);
    // Codex says more than its answer on stdout; the answer is the last
    // message, which it writes to a file of its own.
    let last_message = if is_codex(bin) {
        match LastMessageFile::create(folder) {
            Ok(file) => {
                let codex_home = fleetify_backend::services::codex_toml::codex_home();
                match codex_extra_args(&codex_home, &file.0) {
                    Ok(args) => cmd.args(args),
                    Err(e) => {
                        return (false, bin.to_string(), String::new(), format!("{bin}: {e}"))
                    }
                };
                Some(file)
            }
            Err(e) => return (false, bin.to_string(), String::new(), format!("{bin}: {e}")),
        }
    } else {
        None
    };
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (false, bin.to_string(), String::new(), format!("{bin}: {e}")),
    };
    // Claude Code lists a running `claude --print` like a session in one of
    // the user's terminals. This one is Fleetify's own, and says so until
    // this call returns, so the listing of sessions open elsewhere leaves it
    // out.
    let _own_process = is_claude(bin).then(|| {
        fleetify_backend::services::cli_sessions::spawned::SpawnedPid::register(child.id())
    });
    // Write the prompt and close stdin so the CLI sees EOF.
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        let _ = stdin.write_all(prompt.as_bytes()).await;
        let _ = stdin.flush().await;
        drop(stdin);
    }
    let wait_with_output = child.wait_with_output();
    let out = match tokio::time::timeout(timeout, wait_with_output).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            return (false, bin.to_string(), String::new(), e.to_string());
        }
        Err(_) => {
            return (
                false,
                bin.to_string(),
                String::new(),
                format!("{bin} timed out"),
            );
        }
    };
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() {
        let code = out.status.code().unwrap_or(-1);
        let err = if stderr.is_empty() {
            format!("{bin} exited {code}")
        } else {
            stderr
        };
        return (false, bin.to_string(), String::new(), err);
    }
    let answer = last_message
        .as_ref()
        .and_then(LastMessageFile::read)
        .unwrap_or(stdout);
    (true, bin.to_string(), answer, String::new())
}

pub(super) async fn git_out(folder: &Path, args: &[&str], timeout: Duration) -> (bool, String) {
    let (rc, out, _) = git::run("git", args, folder, timeout).await;
    (rc == 0, out)
}

/// Cut a diff to at most `max_bytes` for a prompt, marking the cut. The cut
/// backs off to a character boundary: diffs carry whatever the user's files
/// contain, and slicing inside a character panics.
pub(super) fn cap_diff(diff: String, max_bytes: usize) -> String {
    let head = prefix_within_bytes(&diff, max_bytes);
    if head.len() == diff.len() {
        diff
    } else {
        format!("{head}\n…[truncated]")
    }
}
