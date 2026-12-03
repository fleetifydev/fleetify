//! AI-driven git helpers = the Electron `git:generateCommitMessage`,
//! `git:generatePRSummary`, and `git:reviewDiff` handlers.
//!
//! Each spawns the session's CLI in one-shot mode (`claude --print`,
//! `codex exec`) with the prompt on
//! stdin and captures the stdout. No persistent session, no bridge —
//! these are renderer-driven one-shots used by the Quick Commit and
//! Create PR pipelines (and pre-PR Review dialog).
//!
//! The diff and the repository state reach the CLI on stdin, so it runs in
//! the user's private helper folder ([`fleetify_core::helper_cwd`]), not in
//! the repository: a CLI loads settings, hooks, MCP servers and instructions
//! from the folder it starts in, and a helper run loads only the user's own.
//!
//! Faithful with main.cjs: same prompts, same diff-prep, same parsing,
//! same truncation thresholds (30 kB commit diff, 60 kB PR diff,
//! 50/20 kB committed/working review diffs).

use std::path::{Path, PathBuf};
use std::time::Duration;

use fleetify_core::text::{prefix_within_bytes, truncate_chars};
use serde_json::{json, Value};

use crate::shell::git;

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
const CLAUDE: (&str, &[&str]) = (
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
const CODEX: (&str, &[&str]) = (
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
const AI_COMMIT_TIMEOUT: Duration = Duration::from_secs(45);
const AI_SUMMARY_TIMEOUT: Duration = Duration::from_secs(60);
const AI_REVIEW_TIMEOUT: Duration = Duration::from_secs(90);

fn cli_for(tool: Option<&str>) -> (&'static str, &'static [&'static str]) {
    match tool.unwrap_or("claude-code") {
        "codex-cli" => CODEX,
        _ => CLAUDE, // unknown → claude (parity with the Electron fallback)
    }
}

/// CLIs to try when the chosen tool's binary isn't on PATH. Order is
/// "most likely to be installed in a Fleetify dev environment" first,
/// then the others. We skip the originally-requested tool because the
/// caller already discovered it's missing.
fn cli_fallback_chain(skip: &str) -> Vec<(&'static str, &'static [&'static str])> {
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
async fn run_session_cli(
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
fn codex_extra_args(codex_home: &Path, last_message: &Path) -> Result<Vec<String>, String> {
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
fn session_cli_command(folder: &Path, bin: &str, args: &[&str]) -> tokio::process::Command {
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

async fn spawn_session_cli(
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

async fn git_out(folder: &Path, args: &[&str], timeout: Duration) -> (bool, String) {
    let (rc, out, _) = git::run("git", args, folder, timeout).await;
    (rc == 0, out)
}

/// Cut a diff to at most `max_bytes` for a prompt, marking the cut. The cut
/// backs off to a character boundary: diffs carry whatever the user's files
/// contain, and slicing inside a character panics.
fn cap_diff(diff: String, max_bytes: usize) -> String {
    let head = prefix_within_bytes(&diff, max_bytes);
    if head.len() == diff.len() {
        diff
    } else {
        format!("{head}\n…[truncated]")
    }
}

// ── generateCommitMessage ───────────────────────────────────────
pub async fn generate_commit_message(
    folder: String,
    tool: Option<String>,
    is_initial: bool,
) -> Value {
    let path = PathBuf::from(&folder);
    let context = if is_initial {
        let (ls_ok, ls_out) =
            git_out(&path, &["ls-files", "--cached"], Duration::from_secs(5)).await;
        let (st_ok, st_out) = git_out(
            &path,
            &["diff", "--cached", "--shortstat"],
            Duration::from_secs(5),
        )
        .await;
        let files = if ls_ok {
            ls_out.lines().take(80).collect::<Vec<_>>().join("\n")
        } else {
            String::new()
        };
        let files_block = if files.is_empty() {
            "(empty)".to_string()
        } else {
            files
        };
        format!(
            "# Files in initial commit\n{files_block}\n\n# Shortstat\n{}",
            if st_ok { st_out } else { String::new() }
        )
    } else {
        // The auto-commit step stages everything (`git add -A`) BEFORE calling
        // this, so read the STAGED diff — the plain unstaged `git diff` is empty
        // by then (and untracked work never shows up in it at all).
        let (st_ok, st_out) = git_out(
            &path,
            &["diff", "--cached", "--shortstat"],
            Duration::from_secs(5),
        )
        .await;
        let (fl_ok, fl_out) = git_out(
            &path,
            &["diff", "--cached", "--name-status"],
            Duration::from_secs(5),
        )
        .await;
        let (df_ok, df_out) = git_out(
            &path,
            &["diff", "--cached", "--unified=2"],
            Duration::from_secs(8),
        )
        .await;
        let truncated = if df_ok {
            cap_diff(df_out, 30_000)
        } else {
            String::new()
        };
        format!(
            "# Shortstat\n{}\n\n# Files\n{}\n\n# Diff\n{truncated}",
            if st_ok { st_out } else { String::new() },
            if fl_ok { fl_out } else { String::new() },
        )
    };

    let prompt = format!(
        "You are writing a git commit message in the Conventional Commits format. Emit a SINGLE LINE shaped as `<type>(<scope>): <description>` (omit the `(<scope>)` part when the scope is unclear). `type` MUST be one of: feat, fix, docs, style, refactor, perf, test, build, ci, chore. The description is imperative and lowercase; the whole line is ≤72 characters, with no trailing period, no quotes, and no Markdown. Focus on WHAT changed and WHY. Output ONLY the commit message line — no preamble, no body, no explanation.\n\n{context}\n"
    );

    let (ok, cli, out, err) = run_session_cli(tool.as_deref(), &prompt, AI_COMMIT_TIMEOUT).await;
    if !ok {
        return json!({ "ok": false, "error": err });
    }
    let message = clean_commit_message(&out);
    if message.is_empty() {
        return json!({ "ok": false, "error": format!("{cli} returned an empty message") });
    }
    json!({ "ok": true, "message": message })
}

/// Turn the CLI's raw output into a commit subject: the first non-empty
/// trimmed line, wrapping quotes stripped, at most 72 characters. The limit
/// counts characters, not bytes, and never splits one: the subject is often
/// Turkish.
fn clean_commit_message(out: &str) -> String {
    let mut message: String = out
        .split('\n')
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    while message.starts_with('"') || message.starts_with('\'') || message.starts_with('`') {
        message.remove(0);
    }
    while message.ends_with('"') || message.ends_with('\'') || message.ends_with('`') {
        message.pop();
    }
    truncate_chars(&mut message, 72);
    message
}

// ── generatePRSummary ───────────────────────────────────────────
/// Diff context for the PR summary prompt. `uncommitted` marks the fallback
/// case: the branch has no commits against the base yet, so the context came
/// from the working tree instead of the commit range.
#[derive(Debug, Default, PartialEq)]
pub struct PrSummaryContext {
    pub log: String,
    pub stat: String,
    pub files: String,
    pub diff: String,
    pub uncommitted: bool,
}

/// Build the diff context for {@link generate_pr_summary}.
///
/// The commit range is empty whenever the branch has no commits yet — the
/// normal state when the PR dialog is opened BEFORE `create_pr_via_gh` runs its
/// `git add -A` + auto-commit. Handing the CLI `(no commits)` plus an empty
/// diff doesn't make it fast: it makes it go read the repo itself to work out
/// what changed, which blew past the timeout every time (measured against
/// `claude --print`: 5.7 s with a real diff, 36.5 s with an empty one, on a
/// 25 s budget). So fall back to the working-tree diff — the same context
/// `review_diff` already uses — and the model answers from what it was given.
///
/// `None` means the range couldn't be read at all (not a repo / bad base).
pub async fn pr_summary_context(path: &Path, base: &str) -> Option<PrSummaryContext> {
    // The base comes from the renderer: git takes `--output=…` for an option.
    if !fleetify_core::git::is_valid_branch_name(base) {
        return None;
    }
    let range_dot3 = format!("{base}...HEAD");
    let range_dot2 = format!("{base}..HEAD");

    let (files_ok, files_out) = git_out(
        path,
        &[
            "diff",
            "--name-status",
            "--end-of-options",
            &range_dot3,
            "--",
        ],
        Duration::from_secs(5),
    )
    .await;
    let (log_ok, log_out) = git_out(
        path,
        &[
            "log",
            "--oneline",
            "--no-decorate",
            "--end-of-options",
            &range_dot2,
            "--",
        ],
        Duration::from_secs(5),
    )
    .await;
    let (stat_ok, stat_out) = git_out(
        path,
        &["diff", "--shortstat", "--end-of-options", &range_dot3, "--"],
        Duration::from_secs(5),
    )
    .await;
    let (diff_ok, diff_out) = git_out(
        path,
        &["diff", "--unified=2", "--end-of-options", &range_dot3, "--"],
        Duration::from_secs(8),
    )
    .await;
    if !files_ok || !log_ok {
        return None;
    }

    let mut ctx = PrSummaryContext {
        log: log_out,
        stat: if stat_ok { stat_out } else { String::new() },
        files: files_out,
        diff: if diff_ok { diff_out } else { String::new() },
        uncommitted: false,
    };
    if ctx.diff.trim().is_empty() {
        let (wd_ok, wd_out) = git_out(
            path,
            &["diff", "--unified=2", "HEAD"],
            Duration::from_secs(8),
        )
        .await;
        if wd_ok && !wd_out.trim().is_empty() {
            ctx.uncommitted = true;
            ctx.diff = wd_out;
            let (wf_ok, wf_out) = git_out(
                path,
                &["diff", "--name-status", "HEAD"],
                Duration::from_secs(5),
            )
            .await;
            if wf_ok && !wf_out.trim().is_empty() {
                ctx.files = wf_out;
            }
            let (ws_ok, ws_out) = git_out(
                path,
                &["diff", "--shortstat", "HEAD"],
                Duration::from_secs(5),
            )
            .await;
            if ws_ok {
                ctx.stat = ws_out;
            }
        }
    }
    Some(ctx)
}

pub async fn generate_pr_summary(
    folder: String,
    base_branch: Option<String>,
    tool: Option<String>,
) -> Value {
    let base = base_branch.unwrap_or_else(|| "main".to_string());
    let path = PathBuf::from(&folder);

    let Some(ctx) = pr_summary_context(&path, &base).await else {
        return json!({ "ok": false, "error": "couldn't read diff" });
    };
    let PrSummaryContext {
        log: log_out,
        stat: stat_out,
        files: files_out,
        diff,
        uncommitted,
    } = ctx;
    let truncated = cap_diff(diff, 60_000);

    let prompt = format!(
        "You are drafting a GitHub pull request. Read the diff below and emit STRICT JSON with two keys:\n\
- \"title\": ≤72 characters, imperative voice, no trailing period\n\
- \"body\":  Markdown. Lead with a 1-2 sentence summary of what changed and why. Then a \"## Changes\" section with 3–6 bullet points grouping related edits. Do not list every file. End with \"## Test plan\" listing what should be verified, as a bulleted checklist of TODOs.\n\n\
Output ONLY the JSON object, no prose around it, no code fence.\n\n\
# Commits since {base}\n{}\n\n\
# Shortstat\n{}\n\n\
# Files\n{}\n\n\
# {}\n{truncated}\n",
        if log_out.is_empty() { "(no commits)".to_string() } else { log_out },
        stat_out,
        if files_out.is_empty() { "(no files)".to_string() } else { files_out },
        if uncommitted { "Diff (uncommitted working tree — this is what the PR will contain)" } else { "Diff" },
    );

    let (ok, cli, raw, err) = run_session_cli(tool.as_deref(), &prompt, AI_SUMMARY_TIMEOUT).await;
    if !ok {
        return json!({ "ok": false, "error": err });
    }

    // Strip ```json ... ``` fence if present, then extract the first
    // balanced {...} block in case the model wrapped chatter around it.
    let mut s = raw;
    if let Some(start) = s.find("```") {
        if let Some(rel_end) = s[start + 3..].find("```") {
            let mut inner = &s[start + 3..start + 3 + rel_end];
            // Drop a leading "json\n" tag if present.
            if let Some(stripped) = inner.strip_prefix("json") {
                inner = stripped.trim_start_matches(['\n', '\r', ' ']);
            } else if let Some(stripped) = inner.strip_prefix("JSON") {
                inner = stripped.trim_start_matches(['\n', '\r', ' ']);
            }
            s = inner.trim().to_string();
        }
    }
    if let (Some(obj_start), Some(obj_end)) = (s.find('{'), s.rfind('}')) {
        if obj_end > obj_start {
            s = s[obj_start..=obj_end].to_string();
        }
    }
    let parsed: Result<Value, _> = serde_json::from_str(&s);
    if let Ok(v) = parsed {
        let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
        let body = v.get("body").and_then(|x| x.as_str()).unwrap_or("");
        if !title.is_empty() && !body.is_empty() {
            let t = if title.chars().count() > 72 {
                title.chars().take(72).collect::<String>()
            } else {
                title.to_string()
            };
            return json!({ "ok": true, "title": t, "body": body });
        }
    }
    json!({ "ok": false, "error": format!("{cli} output wasn't valid JSON") })
}

// ── reviewDiff ──────────────────────────────────────────────────
pub async fn review_diff(
    folder: String,
    base_branch: Option<String>,
    tool: Option<String>,
) -> Value {
    let base = base_branch.unwrap_or_else(|| "main".to_string());
    if let Some(bad) = git::bad_branch_name(&base) {
        return bad;
    }
    let path = PathBuf::from(&folder);
    let range = format!("{base}...HEAD");

    let (cf_ok, cf_out) = git_out(
        &path,
        &["diff", "--name-status", "--end-of-options", &range, "--"],
        Duration::from_secs(5),
    )
    .await;
    let (cd_ok, cd_out) = git_out(
        &path,
        &["diff", "--unified=3", "--end-of-options", &range, "--"],
        Duration::from_secs(8),
    )
    .await;
    let (wd_ok, wd_out) = git_out(&path, &["diff", "--unified=3"], Duration::from_secs(8)).await;
    let (st_ok, st_out) = git_out(
        &path,
        &["diff", "--shortstat", "--end-of-options", &range, "--"],
        Duration::from_secs(5),
    )
    .await;

    let committed = if cd_ok { cd_out } else { String::new() };
    let working = if wd_ok { wd_out } else { String::new() };
    let trunc_committed = cap_diff(committed, 50_000);
    let trunc_working = cap_diff(working, 20_000);

    if trunc_committed.is_empty() && trunc_working.is_empty() {
        return json!({ "ok": false, "error": format!("No diff to review against {base}.") });
    }

    let prompt = format!(
        "You are doing a code review for a Fleetify session before the user opens a pull request. Read the diff below and produce a focused review in Markdown.\n\n\
Structure:\n\
- Lead with a 1–2 sentence summary of what changed.\n\
- \"## Findings\" — bullet list grouped as **Must fix** / **Should consider** / **Looks good**. Cite file paths + line numbers when relevant. Skip categories that are empty (don't write \"Must fix: none\").\n\
- \"## Tests\" — 1–2 sentences on test coverage and what remains untested.\n\
- Keep it under 400 words total. Be direct; no filler.\n\n\
Do NOT wrap the output in code fences. Output Markdown directly.\n\n\
# Shortstat\n{}\n\n\
# Files\n{}\n\n\
# Committed diff (since {base})\n{}\n\n\
# Working-tree diff (uncommitted)\n{}\n",
        if st_ok { st_out } else { String::new() },
        if cf_ok { cf_out } else { String::new() },
        if trunc_committed.is_empty() { "(no committed changes)".to_string() } else { trunc_committed },
        if trunc_working.is_empty() { "(none)".to_string() } else { trunc_working },
    );

    let (ok, cli, out, err) = run_session_cli(tool.as_deref(), &prompt, AI_REVIEW_TIMEOUT).await;
    if !ok {
        return json!({ "ok": false, "error": err });
    }
    json!({ "ok": true, "review": out, "cli": cli })
}

// ── diagnoseFailure ──────────────────────────────────────────────
// Recovery verbs the agent is allowed to suggest. Anything outside
// this set is coerced to "manual" downstream. Whitelist applies to
// applyRecovery too (kept in shell::ipc::git_apply_recovery).
pub const RECOVERY_ACTIONS: &[&str] = &[
    "pull-rebase",
    "force-with-lease",
    "set-upstream",
    "custom-command",
    "manual",
];
pub const RECOVERY_BINARIES: &[&str] = &["git", "gh"];

/// Tokens that disqualify a `custom-command` string from auto-apply.
/// We never spawn through a shell, so these can't be interpreted as
/// shell ops at the spawn site — the regex check is here so the user
/// sees a clean rejection upstream of execFile.
pub fn has_shell_meta(s: &str) -> bool {
    // |, ;, &, <, >, `, $, (, ), \, and multi-char compounds.
    if s.contains('|')
        || s.contains(';')
        || s.contains('&')
        || s.contains('<')
        || s.contains('>')
        || s.contains('`')
        || s.contains('$')
        || s.contains('(')
        || s.contains(')')
        || s.contains('\\')
    {
        return true;
    }
    s.contains("&&") || s.contains("||") || s.contains(">>") || s.contains("<<")
}

/// `git remote -v` for `diagnose_failure`'s prompt, without the credentials
/// a remote URL can hold (`https://user:token@…`): the prompt goes to the
/// user's AI provider. `None` when git can't list the remotes.
async fn remotes_for_prompt(folder: &Path) -> Option<String> {
    let (ok, out) = git_out(folder, &["remote", "-v"], Duration::from_secs(5)).await;
    ok.then(|| git::redact_url_credentials(&out))
}

/// The error `diagnose_failure` asks about, as its prompt carries it: without
/// the credentials a URL quoted in it can hold, as the prompt goes to the
/// user's AI provider.
fn error_for_prompt(message: &str) -> String {
    git::redact_url_credentials(message)
}

pub async fn diagnose_failure(
    folder: String,
    error_message: String,
    tool: Option<String>,
    context: Option<String>,
    base_branch: Option<String>,
) -> Value {
    if error_message.trim().is_empty() {
        return json!({ "ok": false, "error": "no error message to diagnose" });
    }
    let base = base_branch.unwrap_or_else(|| "main".to_string());
    let path = PathBuf::from(&folder);
    let (br_ok, br_out) = git_out(
        &path,
        &["rev-parse", "--abbrev-ref", "HEAD"],
        Duration::from_secs(5),
    )
    .await;
    let (st_ok, st_out) = git_out(
        &path,
        &["status", "--porcelain", "-b"],
        Duration::from_secs(5),
    )
    .await;
    let (lg_ok, lg_out) = git_out(
        &path,
        &["log", "--oneline", "--no-decorate", "-n", "5"],
        Duration::from_secs(5),
    )
    .await;
    let remotes = remotes_for_prompt(&path).await;
    let raw_error = error_for_prompt(&error_message);
    let forms = recovery_forms_for_prompt();

    let prompt = format!(
        "You are diagnosing a Git / GitHub failure inside a Fleetify session. Read the error message and the repository state below, then emit STRICT JSON with these keys:\n\n\
- \"summary\":    1-2 sentence diagnosis of what went wrong.\n\
- \"action\":     ONE of: \"pull-rebase\" | \"force-with-lease\" | \"set-upstream\" | \"custom-command\" | \"manual\"\n\
- \"rationale\":  1-2 sentences explaining why the chosen action is the right one.\n\
- \"command\":    The single command the action runs (REQUIRED for \"custom-command\", null for \"manual\"). MUST start with \"git \" or \"gh \" — no other binaries. NO shell pipes, redirects, &&, ||, ;, backticks, $(…). One process invocation only.\n\
- \"risk\":       ONE of: \"low\" | \"medium\" | \"high\"  — your honest estimate of blast radius. Force-pushing is at least \"medium\". History rewrites are \"high\". Pull-rebase on a clean tree is \"low\".\n\n\
Rules:\n\
- Prefer the named verbs when they fit:\n\
  - \"pull-rebase\" → assumes base \"{base}\".\n\
  - \"force-with-lease\" → only when the user clearly intended to overwrite (rebased locally, remote has the pre-rebase commits).\n\
  - \"set-upstream\" → \"no upstream branch\" / \"no remote tracking\" errors.\n\
- \"custom-command\" is the escape hatch when none of the named verbs fit but a single `git` or `gh` invocation would resolve it. Examples: `gh auth refresh`, `git rebase --abort`, `git fetch origin`, `git lfs install`. Always pair it with rationale + an honest risk rating. The app runs only these commands, with remotes from the list below, plain branch names, `gh auth refresh` scopes from repo, workflow and read:org, and no global options such as `-c` or `-C`: {forms}. Anything else is shown as \"manual\".\n\
- \"manual\" is for cases that need user judgement, multiple steps, or non-git tooling (install a binary, edit a config, contact admin). Set command to null.\n\
- Be honest about risk. Conservative is better. The user sees the EXACT command before approving — no surprises.\n\n\
Output ONLY the JSON object, no prose around it, no code fence.\n\n\
# Context\n{}\n\n\
# Raw error\n{raw_error}\n\n\
# Repo state\n\
current branch: {}\n\n\
## git status -sb\n{}\n\n\
## last 5 commits\n{}\n\n\
## remotes\n{}\n",
        context.as_deref().filter(|s| !s.is_empty()).unwrap_or("Create PR failed"),
        if br_ok && !br_out.is_empty() { br_out.clone() } else { "(unknown)".to_string() },
        if st_ok { st_out } else { "(unavailable)".to_string() },
        if lg_ok { lg_out } else { "(unavailable)".to_string() },
        remotes.unwrap_or_else(|| "(unavailable)".to_string()),
    );

    let (ok, cli, raw, err) =
        run_session_cli(tool.as_deref(), &prompt, Duration::from_secs(25)).await;
    if !ok {
        return json!({ "ok": false, "error": err });
    }

    let ctx = recovery_context(&path, &base).await;
    diagnosis_from_output(&raw, &cli, &base, &ctx)
}

/// The diagnosis the renderer gets from the CLI's raw answer `raw`: its
/// JSON, with the action coerced to one of [`RECOVERY_ACTIONS`] and planned
/// by [`plan_recovery`] (else "manual"), the command it will run as
/// `command`, and the risk from [`recovery_risk`]. `base` is the branch a
/// pull-rebase pulls, and `ctx` what the checks know of the repository.
fn diagnosis_from_output(raw: &str, cli: &str, base: &str, ctx: &RecoveryContext) -> Value {
    // Same JSON extraction as generate_pr_summary.
    let mut s = raw.to_string();
    if let Some(start) = s.find("```") {
        if let Some(rel_end) = s[start + 3..].find("```") {
            let mut inner = &s[start + 3..start + 3 + rel_end];
            for tag in ["json", "JSON"] {
                if let Some(stripped) = inner.strip_prefix(tag) {
                    inner = stripped.trim_start_matches(['\n', '\r', ' ']);
                    break;
                }
            }
            s = inner.trim().to_string();
        }
    }
    if let (Some(obj_start), Some(obj_end)) = (s.find('{'), s.rfind('}')) {
        if obj_end > obj_start {
            s = s[obj_start..=obj_end].to_string();
        }
    }
    let parsed: Value = match serde_json::from_str(&s) {
        Ok(v) => v,
        Err(_) => return json!({ "ok": false, "error": format!("{cli} output wasn't valid JSON") }),
    };
    let summary = match parsed.get("summary").and_then(|v| v.as_str()) {
        Some(s) if !s.is_empty() => s.chars().take(500).collect::<String>(),
        _ => return json!({ "ok": false, "error": format!("{cli} response missing 'summary'") }),
    };
    let requested = parsed
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("manual");
    let mut action = if RECOVERY_ACTIONS.contains(&requested) {
        requested.to_string()
    } else {
        "manual".to_string()
    };
    let suggested = parsed
        .get("command")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    // What the action will run. The dialog shows that, never the model's
    // own text: for a named action the app's command, for a custom one the
    // arguments it vetted.
    let planned = if action == "manual" {
        None
    } else {
        match plan_recovery(&action, base, suggested, ctx) {
            Ok(planned) => Some(planned),
            Err(_) => {
                action = "manual".to_string();
                None
            }
        }
    };
    let command = planned.as_ref().map(RecoveryCommand::display);
    let risk = recovery_risk(
        planned.as_ref(),
        parsed.get("risk").and_then(|v| v.as_str()),
    );
    let rationale = parsed
        .get("rationale")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(500).collect::<String>())
        .unwrap_or_default();
    json!({
        "ok": true,
        "summary": summary,
        "action": action,
        "rationale": rationale,
        "command": command,
        "risk": risk.as_str(),
        "cli": cli,
    })
}

/// How much a recovery can change, as the approval dialog shows it. The app
/// rates it ([`recovery_risk`]); the model's own rating can only raise it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RecoveryRisk {
    Low,
    Medium,
    High,
}

impl RecoveryRisk {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

/// What a value in a recovery command may be.
#[derive(Debug, Clone, Copy)]
enum Arg {
    /// A remote the repository has configured with a URL
    /// ([`RecoveryContext::remotes`]).
    Remote,
    /// A branch or `HEAD` ([`is_ref_name`]).
    Ref,
    /// What `git push` pushes: a ref, or `<ref>:<ref>`. Never `+<ref>`
    /// (a force) nor `:<ref>` (a deletion).
    PushRef,
    /// A host name, for `gh --hostname`.
    Host,
    /// OAuth scopes from [`ALLOWED_SCOPES`], comma-separated, for
    /// `gh auth refresh --scopes`.
    Scopes,
    /// `OWNER/REPO`.
    Repo,
}

impl Arg {
    fn accepts(self, value: &str) -> bool {
        match self {
            Self::Remote => is_remote_name(value),
            Self::Ref => is_ref_name(value),
            Self::PushRef => match value.split_once(':') {
                Some((src, dst)) => is_ref_name(src) && is_ref_name(dst),
                None => is_ref_name(value),
            },
            Self::Host => is_host_name(value),
            Self::Scopes => value
                .split(',')
                .all(|scope| ALLOWED_SCOPES.contains(&scope)),
            Self::Repo => value.split_once('/').is_some_and(|(owner, name)| {
                is_repo_part(owner) && is_repo_part(name) && !owner.starts_with('.')
            }),
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Remote => "remote name",
            Self::Ref => "branch name",
            Self::PushRef => "branch to push",
            Self::Host => "host name",
            Self::Scopes => "list of scopes",
            Self::Repo => "OWNER/REPO",
        }
    }
}

/// One shape of recovery command the app runs: `bin sub…`, then any of
/// `flags`, each at most once, any of `options` with its value (`--name
/// value`, or `--name=value` for a long one), and up to `positional.len()`
/// values in that order, at least `min_positional`. With `needs_option`, one
/// of the options must be given. With `needs_lfs`, git-lfs must be on PATH.
/// A form that `pushes` is rated high when it pushes to a protected branch
/// ([`push_risk`]).
struct RecoveryForm {
    bin: &'static str,
    sub: &'static [&'static str],
    flags: &'static [&'static str],
    options: &'static [(&'static str, Arg)],
    positional: &'static [Arg],
    min_positional: usize,
    needs_option: bool,
    needs_lfs: bool,
    pushes: bool,
    default_remote: DefaultRemote,
    risk: RecoveryRisk,
}

/// The remote a form uses when it is given none: git picks it from the
/// repository's config ([`RecoveryContext::push_remote`],
/// [`RecoveryContext::fetch_remote`]), and it must be a configured remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DefaultRemote {
    /// The form takes no remote.
    None,
    /// A push's.
    Push,
    /// A fetch's or a pull's; `git fetch --all` fetches every listed one.
    Fetch,
}

impl RecoveryForm {
    const fn new(bin: &'static str, sub: &'static [&'static str], risk: RecoveryRisk) -> Self {
        Self {
            bin,
            sub,
            flags: &[],
            options: &[],
            positional: &[],
            min_positional: 0,
            needs_option: false,
            needs_lfs: false,
            pushes: false,
            default_remote: DefaultRemote::None,
            risk,
        }
    }
}

const HOST_OPTIONS: &[(&str, Arg)] = &[("--hostname", Arg::Host), ("-h", Arg::Host)];

/// The `custom-command` recoveries the app runs, and nothing else: each
/// subcommand with the flags, options and values it may take. Every other
/// option, those that change what git or gh runs or where among them, is
/// refused.
const RECOVERY_FORMS: &[RecoveryForm] = &[
    RecoveryForm {
        flags: &["--prune", "--all", "--tags"],
        positional: &[Arg::Remote, Arg::Ref],
        default_remote: DefaultRemote::Fetch,
        ..RecoveryForm::new("git", &["fetch"], RecoveryRisk::Low)
    },
    RecoveryForm {
        flags: &["--rebase", "--ff-only", "--no-rebase"],
        positional: &[Arg::Remote, Arg::Ref],
        default_remote: DefaultRemote::Fetch,
        ..RecoveryForm::new("git", &["pull"], RecoveryRisk::Medium)
    },
    RecoveryForm {
        flags: &["-u", "--set-upstream", "--force-with-lease"],
        positional: &[Arg::Remote, Arg::PushRef],
        pushes: true,
        default_remote: DefaultRemote::Push,
        ..RecoveryForm::new("git", &["push"], RecoveryRisk::Medium)
    },
    RecoveryForm {
        options: &[("--set-upstream-to", Arg::Ref), ("-u", Arg::Ref)],
        positional: &[Arg::Ref],
        needs_option: true,
        ..RecoveryForm::new("git", &["branch"], RecoveryRisk::Low)
    },
    RecoveryForm::new("git", &["rebase", "--abort"], RecoveryRisk::Medium),
    RecoveryForm::new("git", &["merge", "--abort"], RecoveryRisk::Medium),
    RecoveryForm::new("git", &["cherry-pick", "--abort"], RecoveryRisk::Medium),
    RecoveryForm::new("git", &["revert", "--abort"], RecoveryRisk::Medium),
    RecoveryForm::new("git", &["am", "--abort"], RecoveryRisk::Medium),
    RecoveryForm {
        needs_lfs: true,
        ..RecoveryForm::new("git", &["lfs", "install"], RecoveryRisk::Medium)
    },
    RecoveryForm {
        needs_lfs: true,
        ..RecoveryForm::new("git", &["lfs", "pull"], RecoveryRisk::Low)
    },
    RecoveryForm {
        needs_lfs: true,
        ..RecoveryForm::new("git", &["lfs", "fetch"], RecoveryRisk::Low)
    },
    RecoveryForm {
        options: HOST_OPTIONS,
        ..RecoveryForm::new("gh", &["auth", "status"], RecoveryRisk::Low)
    },
    RecoveryForm {
        options: &[
            ("--hostname", Arg::Host),
            ("-h", Arg::Host),
            ("--scopes", Arg::Scopes),
            ("-s", Arg::Scopes),
        ],
        ..RecoveryForm::new("gh", &["auth", "refresh"], RecoveryRisk::Medium)
    },
    // It changes how git authenticates, for every repository.
    RecoveryForm {
        options: HOST_OPTIONS,
        ..RecoveryForm::new("gh", &["auth", "setup-git"], RecoveryRisk::High)
    },
    RecoveryForm {
        positional: &[Arg::Repo],
        min_positional: 1,
        ..RecoveryForm::new("gh", &["repo", "set-default"], RecoveryRisk::Low)
    },
];

/// Flags and options that make a command riskier than its form: a force
/// push, and a request for more scopes.
const RISKIER_FLAGS: &[(&str, RecoveryRisk)] = &[
    ("--force-with-lease", RecoveryRisk::High),
    ("--scopes", RecoveryRisk::High),
    ("-s", RecoveryRisk::High),
];

/// The scopes `gh auth refresh --scopes` may ask for.
const ALLOWED_SCOPES: &[&str] = &["repo", "workflow", "read:org"];

/// Options and words refused wherever they appear, with a message of their
/// own: they set configuration, a folder, or a program for git or gh to
/// run. None is in [`RECOVERY_FORMS`] either.
const REFUSED_ARGS: &[&str] = &[
    "-c",
    "-C",
    "--config-env",
    "--exec-path",
    "--upload-pack",
    "--receive-pack",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "alias",
];

/// Longest `custom-command` the app considers.
const MAX_RECOVERY_COMMAND: usize = 300;

/// What the recovery checks know of the repository a recovery runs in.
#[derive(Debug, Default, Clone)]
pub struct RecoveryContext {
    /// The remotes configured in it with a URL ([`remotes_with_a_url`]).
    pub remotes: Vec<String>,
    /// The branches a push to which is rated high: the base branch, and the
    /// default branch of `origin`.
    pub protected_branches: Vec<String>,
    /// The branch checked out, if any.
    pub current_branch: Option<String>,
    /// Whether `git-lfs` is on PATH.
    pub lfs_installed: bool,
    /// `push.default`, when it is set.
    pub push_default: Option<String>,
    /// The branch the checked-out branch tracks (`branch.<name>.merge`,
    /// without `refs/heads/`), if any.
    pub upstream_branch: Option<String>,
    /// The remote a push without a remote argument goes to, resolved as git
    /// does; `None` when it can't be told.
    pub push_remote: Option<String>,
    /// The remote a fetch or pull without a remote argument uses, resolved
    /// as git does; `None` when it can't be told.
    pub fetch_remote: Option<String>,
    /// Every name `git remote` lists, with a URL or not: what
    /// `git fetch --all` fetches.
    pub listed_remotes: Vec<String>,
}

/// What the checks need to know of the repository in `folder`, whose base
/// branch is `base`.
pub async fn recovery_context(folder: &Path, base: &str) -> RecoveryContext {
    let timeout = Duration::from_secs(5);
    let (ok, out) = git_out(
        folder,
        &["config", "--get-regexp", r"^remote\..*\.url$"],
        timeout,
    )
    .await;
    let remotes = if ok {
        remotes_with_a_url(&out)
    } else {
        Vec::new()
    };
    let (ok, out) = git_out(folder, &["rev-parse", "--abbrev-ref", "HEAD"], timeout).await;
    let current_branch = ok
        .then(|| out.trim().to_string())
        .filter(|branch| !branch.is_empty() && branch != "HEAD");
    let mut protected_branches = vec![base.to_string()];
    let (ok, out) = git_out(
        folder,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
        timeout,
    )
    .await;
    if let Some(default) = out.trim().strip_prefix("origin/").filter(|_| ok) {
        if !protected_branches.iter().any(|b| b == default) {
            protected_branches.push(default.to_string());
        }
    }
    let (ok, out) = git_out(folder, &["config", "--get", "push.default"], timeout).await;
    let push_default = ok
        .then(|| out.trim().to_ascii_lowercase())
        .filter(|mode| !mode.is_empty());
    let mut upstream_branch = None;
    let mut branch_remote = None;
    let mut branch_push_remote = None;
    if let Some(branch) = current_branch.as_deref() {
        upstream_branch = config_value(folder, &format!("branch.{branch}.merge"))
            .await
            .map(|merge| branch_name(&merge).to_string());
        branch_remote = config_value(folder, &format!("branch.{branch}.remote")).await;
        branch_push_remote = config_value(folder, &format!("branch.{branch}.pushRemote")).await;
    }
    // The remote git picks for a push given none: the branch's
    // `pushRemote`, `remote.pushDefault`, the branch's `remote`, else
    // `origin`; for a fetch or pull, the branch's `remote`, else `origin`.
    let push_remote = match branch_push_remote {
        Some(remote) => Some(remote),
        None => config_value(folder, "remote.pushDefault")
            .await
            .or_else(|| branch_remote.clone()),
    }
    .or_else(|| Some("origin".to_string()));
    let fetch_remote = branch_remote.or_else(|| Some("origin".to_string()));
    let (ok, out) = git_out(folder, &["remote"], timeout).await;
    let listed_remotes = if ok {
        out.lines()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(String::from)
            .collect()
    } else {
        Vec::new()
    };
    RecoveryContext {
        remotes,
        protected_branches,
        current_branch,
        lfs_installed: which::which("git-lfs").is_ok(),
        push_default,
        upstream_branch,
        push_remote,
        fetch_remote,
        listed_remotes,
    }
}

/// The value of git config `key` in the repository in `folder`, when it is
/// set and not empty.
async fn config_value(folder: &Path, key: &str) -> Option<String> {
    let (ok, out) = git_out(folder, &["config", "--get", key], Duration::from_secs(5)).await;
    ok.then(|| out.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// The remotes `git config --get-regexp '^remote\..*\.url$'` lists with a
/// URL (`remote.<name>.url <url>`, one a line): only those count as
/// configured remotes.
fn remotes_with_a_url(config: &str) -> Vec<String> {
    let mut remotes: Vec<String> = Vec::new();
    for line in config.lines() {
        let Some((key, url)) = line.split_once(' ') else {
            continue;
        };
        let name = key
            .strip_prefix("remote.")
            .and_then(|rest| rest.strip_suffix(".url"));
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            if !url.trim().is_empty() && !remotes.iter().any(|r| r == name) {
                remotes.push(name.to_string());
            }
        }
    }
    remotes
}

/// A recovery the app agreed to run: what it runs, and the risk the app
/// rates it at.
#[derive(Debug, PartialEq, Eq)]
pub struct RecoveryCommand {
    pub bin: &'static str,
    pub args: Vec<String>,
    pub risk: RecoveryRisk,
}

impl RecoveryCommand {
    /// The command as the approval dialog shows it. No argument holds a
    /// space or a quote (the checks allow none), so this is exactly what
    /// runs, and [`vet_recovery_command`] reads it back the same.
    pub fn display(&self) -> String {
        std::iter::once(self.bin)
            .chain(self.args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The command recovery `action` runs: a named action's own, or a
/// `custom-command`'s `command` once [`vet_recovery_command`] passed it.
/// The named actions pull from or push to `origin`, which must be a remote
/// the repository has configured; a pull-rebase pulls `base`, which must be
/// a branch name. `Err` says why it is refused.
pub fn plan_recovery(
    action: &str,
    base: &str,
    command: Option<&str>,
    ctx: &RecoveryContext,
) -> Result<RecoveryCommand, String> {
    let named = |args: &[&str], risk: RecoveryRisk| {
        if !ctx.remotes.iter().any(|remote| remote == "origin") {
            return Err("the repository has no remote named origin".to_string());
        }
        Ok(RecoveryCommand {
            bin: "git",
            args: args.iter().map(|arg| arg.to_string()).collect(),
            risk,
        })
    };
    match action {
        "pull-rebase" => {
            if !is_ref_name(base) || !fleetify_core::git::is_valid_branch_name(base) {
                return Err(format!("base branch {base:?} is not a branch name"));
            }
            named(
                &["pull", "--rebase", "--end-of-options", "origin", base],
                RecoveryRisk::Medium,
            )
        }
        "force-with-lease" => named(
            &["push", "--force-with-lease", "origin", "HEAD"],
            RecoveryRisk::High,
        ),
        "set-upstream" => named(
            &["push", "-u", "origin", "HEAD"],
            push_risk(RecoveryRisk::Low, Some("HEAD"), ctx),
        ),
        "custom-command" => vet_recovery_command(command.unwrap_or(""), ctx),
        _ => Err(format!("unsupported recovery action: {action}")),
    }
}

/// `rated`, or high when the push of `refspec` (`None`: none given) goes to
/// one of [`RecoveryContext::protected_branches`], or to a branch the app
/// can't tell.
fn push_risk(rated: RecoveryRisk, refspec: Option<&str>, ctx: &RecoveryContext) -> RecoveryRisk {
    let target = match refspec {
        Some("HEAD") => ctx.current_branch.as_deref(),
        Some(spec) => Some(spec.split_once(':').map_or(spec, |(_, dst)| dst)),
        None => default_push_target(ctx),
    }
    .map(branch_name)
    .filter(|branch| *branch != "HEAD");
    match target {
        Some(branch)
            if !ctx
                .protected_branches
                .iter()
                .any(|b| branch_name(b) == branch) =>
        {
            rated
        }
        _ => RecoveryRisk::High,
    }
}

/// The branch a push with no refspec updates, as `push.default` and the
/// checked-out branch's upstream say: `None` when they don't show one
/// branch. `simple` (git's default) pushes to the upstream only when it has
/// the same name, `current` to the same name, `upstream` to the upstream;
/// `matching` pushes every branch with a namesake there.
fn default_push_target(ctx: &RecoveryContext) -> Option<&str> {
    let current = ctx.current_branch.as_deref()?;
    let upstream = ctx.upstream_branch.as_deref();
    match ctx.push_default.as_deref().unwrap_or("simple") {
        "current" => Some(current),
        "simple" => (upstream == Some(current)).then_some(current),
        "upstream" | "tracking" => upstream,
        _ => None,
    }
}

/// A branch as a refspec may name it, `main`, `heads/main` or
/// `refs/heads/main`, as `main`.
fn branch_name(spec: &str) -> &str {
    spec.strip_prefix("refs/heads/")
        .or_else(|| spec.strip_prefix("heads/"))
        .unwrap_or(spec)
}

/// Check a `custom-command` against [`RECOVERY_FORMS`]: the binary, the
/// subcommand, and every option and value. `Err` says why it is refused.
pub fn vet_recovery_command(
    command: &str,
    ctx: &RecoveryContext,
) -> Result<RecoveryCommand, String> {
    let command = command.trim();
    if command.is_empty() {
        return Err("custom-command requires a command string".into());
    }
    if command.len() > MAX_RECOVERY_COMMAND {
        return Err("command is too long (refused)".into());
    }
    if command.chars().any(char::is_control) {
        return Err("command contains control characters (refused)".into());
    }
    if has_shell_meta(command) {
        return Err("command contains shell metacharacters (refused)".into());
    }
    let tokens = tokenize_command(command);
    let Some((head, rest)) = tokens.split_first() else {
        return Err("command parsed to zero tokens".into());
    };
    let Some(bin) = RECOVERY_BINARIES
        .iter()
        .copied()
        .find(|b| *b == head.as_str())
    else {
        return Err(format!(
            "binary not allowed: {head}. Only {} are supported.",
            RECOVERY_BINARIES.join(", ")
        ));
    };
    if let Some(arg) = rest.iter().find(|arg| is_refused_arg(arg)) {
        return Err(format!("{arg} is not allowed in a recovery command"));
    }
    let Some(form) = RECOVERY_FORMS
        .iter()
        .filter(|form| {
            form.bin == bin
                && form.sub.len() <= rest.len()
                && form.sub.iter().zip(rest).all(|(want, got)| want == got)
        })
        .max_by_key(|form| form.sub.len())
    else {
        return Err(format!(
            "`{command}` is not a recovery command the app runs"
        ));
    };

    if form.needs_lfs && !ctx.lfs_installed {
        return Err("git-lfs is not installed".into());
    }

    let mut risk = form.risk;
    let mut flags_seen: Vec<&str> = Vec::new();
    let mut option_given = false;
    let mut positionals: Vec<&str> = Vec::new();
    let mut args = rest[form.sub.len()..].iter();
    while let Some(arg) = args.next() {
        if !arg.starts_with('-') {
            let Some(kind) = form.positional.get(positionals.len()) else {
                return Err(format!("unexpected argument {arg}"));
            };
            if !kind.accepts(arg) {
                return Err(format!("{arg} is not a valid {}", kind.describe()));
            }
            if matches!(kind, Arg::Remote) && !ctx.remotes.iter().any(|remote| remote == arg) {
                return Err(format!("{arg} is not a remote of this repository"));
            }
            positionals.push(arg);
        } else if let Some(flag) = form.flags.iter().copied().find(|f| *f == arg.as_str()) {
            if flags_seen.contains(&flag) {
                return Err(format!("{flag} is given twice"));
            }
            flags_seen.push(flag);
            if let Some((_, raised)) = RISKIER_FLAGS.iter().find(|(f, _)| *f == flag) {
                risk = risk.max(*raised);
            }
        } else if let Some((name, kind, value)) = option_value(form, arg, &mut args) {
            let Some(value) = value else {
                return Err(format!("{name} needs a value"));
            };
            if !kind.accepts(&value) {
                return Err(format!("{value} is not a valid {}", kind.describe()));
            }
            if let Some((_, raised)) = RISKIER_FLAGS.iter().find(|(f, _)| *f == name) {
                risk = risk.max(*raised);
            }
            option_given = true;
        } else {
            return Err(format!("{arg} is not an option this command may take"));
        }
    }
    if positionals.len() < form.min_positional {
        return Err(format!("`{command}` is missing an argument"));
    }
    if positionals.is_empty() {
        check_default_remote(form.default_remote, flags_seen.contains(&"--all"), ctx)?;
    }
    if form.pushes {
        risk = push_risk(risk, positionals.get(1).copied(), ctx);
    }
    if form.needs_option && !option_given {
        return Err(format!(
            "`{command}` is not a recovery command the app runs"
        ));
    }
    Ok(RecoveryCommand {
        bin,
        args: rest.to_vec(),
        risk,
    })
}

/// That the remote a form given no remote uses is a configured one
/// ([`DefaultRemote`]); with `all` (`git fetch --all`), that every remote
/// `git remote` lists is.
fn check_default_remote(
    default: DefaultRemote,
    all: bool,
    ctx: &RecoveryContext,
) -> Result<(), String> {
    let configured = |name: &str| ctx.remotes.iter().any(|remote| remote == name);
    let resolved = match default {
        DefaultRemote::None => return Ok(()),
        DefaultRemote::Fetch if all => {
            return match ctx.listed_remotes.iter().find(|name| !configured(name)) {
                Some(name) => Err(format!(
                    "--all would fetch {name}, which is not a remote of this repository with a URL"
                )),
                None => Ok(()),
            };
        }
        DefaultRemote::Push => ctx.push_remote.as_deref(),
        DefaultRemote::Fetch => ctx.fetch_remote.as_deref(),
    };
    match resolved {
        Some(name) if configured(name) => Ok(()),
        Some(name) => Err(format!(
            "it would use {name}, which is not a remote of this repository with a URL"
        )),
        None => Err("the remote it would use can't be told".into()),
    }
}

/// `arg` as one of `form`'s options: its name, what its value may be, and the
/// value, from `--name=value` or from the argument after it (`None` when
/// there is none). `None` when `arg` is none of them.
fn option_value<'a>(
    form: &RecoveryForm,
    arg: &str,
    rest: &mut impl Iterator<Item = &'a String>,
) -> Option<(&'static str, Arg, Option<String>)> {
    form.options.iter().find_map(|&(name, kind)| {
        if arg == name {
            Some((name, kind, rest.next().cloned()))
        } else if name.starts_with("--") {
            let value = arg.strip_prefix(name)?.strip_prefix('=')?;
            Some((name, kind, Some(value.to_string())))
        } else {
            None
        }
    })
}

/// Whether `arg` is one of [`REFUSED_ARGS`]: alone, as `--name=value` for a
/// long option, or with its value attached for a short one (`-cname=value`).
fn is_refused_arg(arg: &str) -> bool {
    REFUSED_ARGS.iter().any(|refused| {
        if arg == *refused {
            return true;
        }
        let Some(rest) = arg.strip_prefix(refused) else {
            return false;
        };
        if refused.starts_with("--") {
            rest.starts_with('=')
        } else {
            refused.starts_with('-')
        }
    })
}

/// A remote's name: letters, digits, `.`, `_` and `-`, not starting with
/// `-` or `.`. Never a URL (`:`) or a path (`/`), which git would push to or
/// fetch from as given.
fn is_remote_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A branch name git accepts (a stricter `check-ref-format --branch`), or
/// `HEAD`: letters, digits, `.`, `_`, `-` and `/`, not starting with `-`,
/// with no `..`, `//` or `@{`, no part starting with `.`, and not ending in
/// `/`, `.` or `.lock`.
pub fn is_ref_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
        && !s.contains("..")
        && !s.contains("//")
        && !s.contains("/.")
        && !s.ends_with('/')
        && !s.ends_with('.')
        && !s.ends_with(".lock")
}

/// A host name: letters, digits, `.` and `-`, starting with a letter or
/// digit, with no `..`.
fn is_host_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 253
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
        && !s.contains("..")
}

/// One half of `OWNER/REPO`: letters, digits, `.`, `_` and `-`, not starting
/// with `-`, and neither `.` nor `..`.
fn is_repo_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with('-')
        && s != "."
        && s != ".."
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The risk the approval dialog shows: the app's own rating of what the
/// recovery runs (`planned`; `None` runs nothing), raised to `model`'s when
/// the model rated it higher, never lowered.
pub fn recovery_risk(planned: Option<&RecoveryCommand>, model: Option<&str>) -> RecoveryRisk {
    let rated = planned.map_or(RecoveryRisk::Low, |planned| planned.risk);
    rated.max(
        model
            .and_then(RecoveryRisk::parse)
            .unwrap_or(RecoveryRisk::Low),
    )
}

/// The custom commands the app runs, for the diagnosis prompt: `git fetch`,
/// `gh auth refresh`, …
fn recovery_forms_for_prompt() -> String {
    RECOVERY_FORMS
        .iter()
        .map(|form| format!("`{} {}`", form.bin, form.sub.join(" ")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Tokenise a `custom-command` string the same way the Electron build's
/// tokenizeCommand() does: whitespace splits, double quotes with
/// backslash escapes, single quotes as literals. Used by applyRecovery
/// only — its caller has already ruled out shell-meta.
pub fn tokenize_command(input: &str) -> Vec<String> {
    enum Mode {
        Ws,
        Tok,
        Dq,
        Sq,
    }
    let mut out: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut mode = Mode::Ws;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match mode {
            Mode::Ws => {
                if c.is_whitespace() {
                    continue;
                }
                if c == '"' {
                    mode = Mode::Dq;
                    buf.clear();
                    continue;
                }
                if c == '\'' {
                    mode = Mode::Sq;
                    buf.clear();
                    continue;
                }
                mode = Mode::Tok;
                buf.push(c);
            }
            Mode::Tok => {
                if c.is_whitespace() {
                    out.push(std::mem::take(&mut buf));
                    mode = Mode::Ws;
                    continue;
                }
                if c == '"' {
                    mode = Mode::Dq;
                    continue;
                }
                if c == '\'' {
                    mode = Mode::Sq;
                    continue;
                }
                buf.push(c);
            }
            Mode::Dq => {
                if c == '"' {
                    mode = Mode::Tok;
                    continue;
                }
                if c == '\\' {
                    if let Some(next) = chars.next() {
                        buf.push(next);
                    }
                    continue;
                }
                buf.push(c);
            }
            Mode::Sq => {
                if c == '\'' {
                    mode = Mode::Tok;
                    continue;
                }
                buf.push(c);
            }
        }
    }
    if !buf.is_empty() {
        out.push(buf);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A base branch from the renderer that git would take for an option
    /// (`--output=<file>` writes a file) is refused before git sees it.
    #[tokio::test]
    async fn a_base_git_could_take_for_an_option_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("r");
        std::fs::create_dir(&repo).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "i",
            ],
        ] {
            let out = fleetify_core::git::trap::isolated(&repo)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
        }
        let evil = format!("--output={}", tmp.path().join("written").display());
        assert!(pr_summary_context(&repo, &evil).await.is_none());
        let r = review_diff(repo.to_string_lossy().into_owned(), Some(evil), None).await;
        assert_eq!(r["ok"], false, "{r}");
        let written: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("written"))
            .collect();
        assert!(written.is_empty(), "git wrote {written:?}");
    }

    async fn git_ok(args: &[&str], p: &Path) -> bool {
        git::run("git", args, p, Duration::from_secs(10)).await.0 == 0
    }

    async fn seed_repo(p: &Path) -> bool {
        if !git_ok(&["init", "-b", "main"], p).await {
            return false;
        }
        let _ = git_ok(&["config", "user.email", "t@x"], p).await;
        let _ = git_ok(&["config", "user.name", "T"], p).await;
        std::fs::write(
            p.join("app.js"),
            "export const a = 1;
",
        )
        .unwrap();
        git_ok(&["add", "-A"], p).await && git_ok(&["commit", "-m", "init"], p).await
    }

    /// Regression: the PR dialog calls this BEFORE anything commits, so on a
    /// freshly carved branch `main...HEAD` is empty. Feeding the CLI an empty
    /// diff didn't make it cheap — it went and read the repo instead, and the
    /// call timed out ("claude timed out") every single time. The context must
    /// fall back to the working tree so the model has something to summarise.
    #[tokio::test]
    async fn pr_summary_context_falls_back_to_the_working_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("proj");
        std::fs::create_dir_all(&repo).unwrap();
        if !seed_repo(&repo).await {
            return; // no usable git in this sandbox
        }
        // A carved branch with NO commits of its own, and an uncommitted edit.
        assert!(git_ok(&["checkout", "-b", "fleet/topic-abc12345"], &repo).await);
        std::fs::write(
            repo.join("app.js"),
            "export const a = 2;
",
        )
        .unwrap();

        let ctx = pr_summary_context(&repo, "main").await.expect("context");
        assert!(
            ctx.uncommitted,
            "should have flagged the working-tree fallback"
        );
        assert!(
            ctx.diff.contains("export const a = 2"),
            "working-tree diff missing from context: {:?}",
            ctx.diff
        );
        assert!(
            ctx.files.contains("app.js"),
            "files missing: {:?}",
            ctx.files
        );
    }

    /// The committed range still wins when the branch HAS commits — the
    /// fallback must not shadow a real PR diff with unrelated local edits.
    #[tokio::test]
    async fn pr_summary_context_prefers_the_commit_range() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("proj");
        std::fs::create_dir_all(&repo).unwrap();
        if !seed_repo(&repo).await {
            return;
        }
        assert!(git_ok(&["checkout", "-b", "fleet/topic-abc12345"], &repo).await);
        std::fs::write(
            repo.join("app.js"),
            "export const a = 3;
",
        )
        .unwrap();
        assert!(git_ok(&["commit", "-am", "bump"], &repo).await);

        let ctx = pr_summary_context(&repo, "main").await.expect("context");
        assert!(!ctx.uncommitted, "committed range should be used as-is");
        assert!(ctx.diff.contains("export const a = 3"));
        assert!(!ctx.log.trim().is_empty(), "commit log should be populated");
    }

    /// The failure diagnosis sends `git remote -v` to the user's AI provider.
    #[tokio::test]
    async fn the_diagnosis_prompt_lists_remotes_without_credentials() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("proj");
        std::fs::create_dir_all(&repo).unwrap();
        if !seed_repo(&repo).await {
            return;
        }
        let origin = "https://u:t@github.com/o/r.git";
        assert!(git_ok(&["remote", "add", "origin", origin], &repo).await);

        assert_eq!(
            remotes_for_prompt(&repo).await.as_deref(),
            Some(
                "origin\thttps://github.com/o/r.git (fetch)\n\
                 origin\thttps://github.com/o/r.git (push)\n"
            )
        );
    }

    /// The failure diagnosis sends the error it is asked about to the user's
    /// AI provider too, and git or gh output can quote a remote URL.
    #[test]
    fn the_diagnosis_prompt_carries_the_error_without_credentials() {
        assert_eq!(
            error_for_prompt(
                "fatal: unable to access 'https://u:t@github.com/o/r.git/': denied\n\
                 remote: https://token@github.com/o/r/pull/new/x"
            ),
            "fatal: unable to access 'https://github.com/o/r.git/': denied\n\
             remote: https://github.com/o/r/pull/new/x"
        );
    }

    /// Regression: Fleetify is Türkiye-first, so AI-written subjects are often
    /// Turkish. Cutting at byte 72 landed inside a two-byte letter and
    /// panicked, crashing "generate commit message" and "Create PR".
    #[test]
    fn commit_message_keeps_72_characters_of_a_turkish_subject() {
        let subject =
            "fix(git): uzun Türkçe commit başlığı kısaltılırken uygulama çökmesin güvenle kes";
        assert_eq!(subject.chars().count(), 80);
        assert!(
            !subject.is_char_boundary(72),
            "fixture must put byte 72 inside a letter"
        );

        let message = clean_commit_message(&format!("\n  `{subject}`  \nbody text\n"));

        assert_eq!(message.chars().count(), 72);
        assert_eq!(
            message,
            "fix(git): uzun Türkçe commit başlığı kısaltılırken uygulama çökmesin güv"
        );
    }

    /// Diffs carry whatever the user's files contain, Turkish comments
    /// included, so the prompt budget must not cut through a letter either.
    #[test]
    fn diff_cap_never_splits_a_turkish_letter() {
        let diff = "+// çğış\n".repeat(3000); // 13 bytes a line, 39 000 in all
        assert!(
            !diff.is_char_boundary(30_000),
            "fixture must put byte 30 000 inside a letter"
        );

        let capped = cap_diff(diff.clone(), 30_000);

        let head = capped
            .strip_suffix("\n…[truncated]")
            .expect("cut is marked");
        // Backs off one byte, to the start of the ı that byte 30 000 is in.
        assert_eq!(head.len(), 29_999);
        assert!(diff.starts_with(head));
        assert_eq!(cap_diff("+kısa\n".to_string(), 30_000), "+kısa\n");
    }

    /// A stand-in CLI named `name`: it writes its process id to `pid`,
    /// waits for the file `release`, and prints "ok".
    #[cfg(unix)]
    fn stand_in_cli(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let bin = dir.join(name);
        // It gives up after a minute, so a failed test never leaves it
        // running.
        let script = format!(
            "#!/bin/sh\n\
             echo $$ > '{dir}/pid.tmp' && mv '{dir}/pid.tmp' '{dir}/pid'\n\
             tries=0\n\
             while [ ! -e '{dir}/release' ] && [ $tries -lt 600 ]; do\n\
             sleep 0.1\n\
             tries=$((tries + 1))\n\
             done\n\
             echo ok\n",
            dir = dir.display()
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    /// What a codex run adds to [`CODEX`]: the model and provider of the
    /// user's own `config.toml` as `-c` overrides, then the file its last
    /// message goes to. Against a `CODEX_HOME` of the test's own.
    #[test]
    fn a_codex_run_keeps_the_users_model_and_provider() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            "model = \"local-model\"\nmodel_provider = \"ollama\"\n",
        )
        .unwrap();
        let file = home.path().join("last-message.txt");

        assert_eq!(
            codex_extra_args(home.path(), &file).unwrap(),
            [
                "-c".to_string(),
                "model=\"local-model\"".to_string(),
                "-c".to_string(),
                "model_provider=\"ollama\"".to_string(),
                "--output-last-message".to_string(),
                file.to_string_lossy().into_owned(),
            ]
        );

        // A provider that can't be passed on fails the run.
        std::fs::write(
            home.path().join("config.toml"),
            "model = \"m\"\nmodel_provider = \"my.provider\"\n",
        )
        .unwrap();
        assert!(codex_extra_args(home.path(), &file).is_err());
    }

    /// A codex run writes its last message to the file named after
    /// `--output-last-message`, and that is the answer, whatever else it
    /// printed. The file is gone once the call returns. Against a stand-in
    /// `codex` that writes one and prints something else.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_codex_run_answers_with_its_last_message() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("codex");
        std::fs::write(
            &bin,
            "#!/bin/sh\n\
             while [ $# -gt 0 ]; do\n\
             if [ \"$1\" = --output-last-message ]; then printf 'the answer\\n' > \"$2\"; fi\n\
             shift\n\
             done\n\
             echo 'progress, not the answer'\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let folder = tmp.path().join("helper");
        std::fs::create_dir(&folder).unwrap();

        let (ok, _, out, err) = spawn_session_cli(
            &folder,
            bin.to_str().unwrap(),
            CODEX.1,
            "hi",
            Duration::from_secs(30),
        )
        .await;

        assert!(ok, "{err}");
        assert_eq!(out, "the answer");
        assert_eq!(
            std::fs::read_dir(&folder).unwrap().count(),
            0,
            "the file stayed"
        );
    }

    /// Runs the stand-in through `spawn_session_cli` and says whether its
    /// process was registered as Fleetify's own while it ran, and whether
    /// it still is once the call has returned.
    #[cfg(unix)]
    async fn registered_while_and_after(name: &str) -> (bool, bool) {
        use fleetify_backend::services::cli_sessions::spawned;
        let tmp = tempfile::tempdir().unwrap();
        let bin = stand_in_cli(tmp.path(), name);
        let call = spawn_session_cli(
            tmp.path(),
            bin.to_str().unwrap(),
            &["--print"],
            "hi",
            Duration::from_secs(30),
        );
        let watch = async {
            // It gives up after 30 s, so a stand-in that never started
            // fails the test rather than hanging it.
            let mut pid = None;
            for _ in 0..1500 {
                if let Ok(text) = std::fs::read_to_string(tmp.path().join("pid")) {
                    pid = Some(text.trim().parse::<u32>().unwrap());
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let pid = pid.expect("the stand-in CLI was never started");
            let while_running = spawned::is_spawned_pid(pid);
            std::fs::write(tmp.path().join("release"), "").unwrap();
            (pid, while_running)
        };
        let ((ok, _, out, err), (pid, while_running)) = tokio::join!(call, watch);
        assert!(ok, "{err}");
        assert_eq!(out, "ok");
        (while_running, spawned::is_spawned_pid(pid))
    }

    /// Claude Code lists a running `claude --print` like a session in a
    /// terminal. The one behind a commit message or a review is Fleetify's
    /// own process, and is registered as that for as long as it runs.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_claude_one_shot_is_registered_as_fleetifys_own_until_it_has_exited() {
        assert_eq!(registered_while_and_after("claude").await, (true, false));
    }

    /// The registry is for `claude` processes alone: no other CLI is ever
    /// in a listing of Claude Code sessions.
    #[cfg(unix)]
    #[tokio::test]
    async fn another_clis_one_shot_is_not_registered() {
        assert_eq!(registered_while_and_after("codex").await, (false, false));
    }

    /// The variables a command takes out of what its child inherits, besides
    /// the internal secret, which every command Fleetify builds drops.
    fn removed_env(cmd: &tokio::process::Command) -> Vec<String> {
        let mut removed: Vec<String> = cmd
            .as_std()
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .filter(|key| key != fleetify_core::process::INTERNAL_SECRET_ENV)
            .collect();
        removed.sort();
        removed
    }

    /// R47: the app may itself run inside a Claude Code session, whose
    /// environment says so. The `claude` behind a commit message or a
    /// review inherits none of that, or its transcript would read as a
    /// terminal session's, and get a row. Another CLI's environment stays
    /// as it is.
    #[test]
    fn a_claude_one_shot_inherits_nothing_of_a_claude_code_session() {
        let folder = std::env::temp_dir();
        let mut expected: Vec<String> =
            fleetify_backend::services::cli_sessions::spawned::SESSION_ENV
                .iter()
                .map(|var| var.to_string())
                .collect();
        expected.sort();

        for bin in ["claude", "/usr/local/bin/claude"] {
            let cmd = session_cli_command(&folder, bin, &["--print"]);
            assert_eq!(removed_env(&cmd), expected, "{bin}");
        }
        let codex = session_cli_command(&folder, "codex", CODEX.1);
        assert!(removed_env(&codex).is_empty());
    }

    /// A helper CLI starts in the folder it is given: `run_session_cli`
    /// gives it the user's private helper folder, and takes no repository
    /// folder at all.
    #[test]
    fn a_helper_cli_starts_in_the_folder_it_is_given() {
        let folder = tempfile::tempdir().unwrap();
        for (bin, args) in [CLAUDE, CODEX] {
            let cmd = session_cli_command(folder.path(), bin, args);
            assert_eq!(cmd.as_std().get_current_dir(), Some(folder.path()), "{bin}");
            assert_eq!(
                cmd.as_std().get_args().collect::<Vec<_>>(),
                args.iter().map(std::ffi::OsStr::new).collect::<Vec<_>>(),
                "{bin}"
            );
        }
    }

    /// The helper CLIs load no project or shared-folder configuration.
    /// Claude Code reads the user's own settings only, with no MCP server
    /// and no tools.
    /// Codex runs read-only, and outside any repository, as the folder it
    /// starts in isn't one.
    #[test]
    fn the_helper_clis_load_no_project_configuration() {
        let (bin, args) = cli_for(Some("claude-code"));
        assert_eq!(bin, "claude");
        assert!(
            args.windows(2).any(|w| w == ["--setting-sources", "user"]),
            "{args:?}"
        );
        assert!(args.contains(&"--strict-mcp-config"), "{args:?}");
        assert!(
            !args.iter().any(|a| a.starts_with("--mcp-config")),
            "{args:?}"
        );
        assert!(args.windows(2).any(|w| w == ["--tools", ""]), "{args:?}");
        let denied = args
            .windows(2)
            .find(|w| w[0] == "--disallowedTools")
            .map(|w| w[1])
            .expect("--disallowedTools");
        for tool in ["Bash", "Edit", "Write", "WebFetch", "Read"] {
            assert!(denied.split(',').any(|t| t == tool), "{tool}: {denied}");
        }

        let (bin, args) = cli_for(Some("codex-cli"));
        assert_eq!(bin, "codex");
        assert_eq!(args.first(), Some(&"exec"), "{args:?}");
        assert!(
            args.windows(2).any(|w| w == ["--sandbox", "read-only"]),
            "{args:?}"
        );
        assert!(args.contains(&"--skip-git-repo-check"), "{args:?}");
        // No MCP server or other setting from the user's config.toml, no
        // session file, and no tool that runs a command or code.
        assert!(args.contains(&"--ignore-user-config"), "{args:?}");
        assert!(args.contains(&"--ephemeral"), "{args:?}");
        for feature in ["shell_tool", "unified_exec", "js_repl"] {
            let off = format!("features.{feature}=false");
            assert!(
                args.windows(2).any(|w| w[0] == "-c" && w[1] == off),
                "{feature}: {args:?}"
            );
        }
        // `codex exec` has no such flag: the run would stop at it.
        assert!(!args.contains(&"--quiet"), "{args:?}");
        assert!(
            args.windows(2)
                .any(|w| w[0] == "-c" && w[1] == "web_search=\"disabled\""),
            "{args:?}"
        );

        // A fallback runs the same command as when it is chosen.
        for (bin, args) in cli_fallback_chain("") {
            let chosen = if bin == "codex" {
                cli_for(Some("codex-cli"))
            } else {
                cli_for(Some("claude-code"))
            };
            assert_eq!((bin, args), chosen);
        }
    }

    #[test]
    fn cli_for_picks_per_tool() {
        assert_eq!(cli_for(Some("claude-code")).0, "claude");
        assert_eq!(cli_for(Some("codex-cli")).0, "codex");
        // Unknown → claude (parity with Electron fallback).
        assert_eq!(cli_for(Some("does-not-exist")).0, "claude");
        assert_eq!(cli_for(None).0, "claude");
    }

    /// A repository with `origin` configured, on branch `feat/x`, whose
    /// base branch is `main`, with git-lfs installed.
    fn recovery_ctx() -> RecoveryContext {
        RecoveryContext {
            remotes: vec!["origin".into()],
            protected_branches: vec!["main".into()],
            current_branch: Some("feat/x".into()),
            lfs_installed: true,
            push_default: None,
            upstream_branch: Some("feat/x".into()),
            push_remote: Some("origin".into()),
            fetch_remote: Some("origin".into()),
            listed_remotes: vec!["origin".into()],
        }
    }

    /// A push, fetch or pull given no remote goes to the one git picks for
    /// it, which must be a remote the repository has configured; one that
    /// can't be told is refused.
    #[test]
    fn a_recovery_given_no_remote_uses_a_configured_one() {
        let refused =
            |ctx: &RecoveryContext, command: &str| vet_recovery_command(command, ctx).is_err();
        let ctx = RecoveryContext {
            remotes: vec!["origin".into(), "fork".into()],
            push_remote: Some("fork".into()),
            fetch_remote: Some("origin".into()),
            ..recovery_ctx()
        };
        for command in ["git push", "git push -u", "git fetch", "git pull --rebase"] {
            assert!(!refused(&ctx, command), "{command}");
        }

        let elsewhere = RecoveryContext {
            push_remote: Some("upstream".into()),
            fetch_remote: Some("upstream".into()),
            ..ctx.clone()
        };
        let untold = RecoveryContext {
            push_remote: None,
            fetch_remote: None,
            ..ctx.clone()
        };
        for ctx in [&elsewhere, &untold] {
            for command in ["git push", "git push -u", "git fetch", "git pull --rebase"] {
                assert!(refused(ctx, command), "{command} with {ctx:?}");
            }
            // A remote given is checked on its own.
            assert!(!refused(ctx, "git push origin HEAD"));
        }
    }

    /// `git fetch --all` fetches every remote `git remote` lists, so it runs
    /// only when each of them has a URL.
    #[test]
    fn fetching_all_remotes_needs_each_to_have_a_url() {
        let ctx = recovery_ctx();
        assert!(vet_recovery_command("git fetch --all", &ctx).is_ok());
        let listed_without_a_url = RecoveryContext {
            listed_remotes: vec!["origin".into(), "vendor".into()],
            ..recovery_ctx()
        };
        assert!(vet_recovery_command("git fetch --all", &listed_without_a_url).is_err());
        assert!(vet_recovery_command("git fetch --prune --all", &listed_without_a_url).is_err());
    }

    /// A `custom-command` the diagnosis suggests runs only in a form the app
    /// knows. Options that set configuration, a folder or a program for git
    /// or gh to run are refused, and so are subcommands outside the list,
    /// values that aren't plain remote or branch names, remotes the
    /// repository doesn't have, scopes outside the short list, and control
    /// characters, which the approval dialog wouldn't show.
    #[test]
    fn a_recovery_command_outside_the_known_forms_is_refused() {
        let ctx = recovery_ctx();
        for command in [
            "git -c \"alias.x=!sh -c id\" x",
            "git -c core.sshCommand=id fetch origin",
            "git -ccore.sshCommand=id fetch origin",
            "git fetch -c core.sshCommand=id origin",
            "git --config-env=core.sshCommand=X fetch",
            "git -C /tmp fetch",
            "git --exec-path=/tmp fetch",
            "git fetch --upload-pack=id origin",
            "git fetch --upload-pack id origin",
            "git push --receive-pack=id origin HEAD",
            "git --git-dir=/tmp/x fetch",
            // An abbreviation git would expand to --upload-pack.
            "git fetch --upl=id origin",
            "gh alias set x y",
            "gh extension install someone/x",
            "gh gist create x --public",
            "gh api /user",
            "git config core.fsmonitor id",
            "git rebase --exec id main",
            "git rebase -i main",
            "git rebase main",
            "git reset --hard",
            "git push --force origin HEAD",
            "git push origin +main",
            "git push origin :main",
            "git push https://example.com/x.git HEAD",
            "git push ../elsewhere HEAD",
            // Names of no remote the repository has configured.
            "git push upstream HEAD",
            "git fetch upstream",
            "git pull --rebase upstream main",
            "git fetch origin -- main",
            "git fetch --prune --prune",
            "git branch topic",
            "git branch -u",
            "gh repo set-default",
            "gh repo set-default a/b/c",
            "gh auth refresh -h -x",
            "gh auth refresh -s admin:org",
            "gh auth refresh --scopes=repo,delete_repo",
            "git fetch origin\nsh /tmp/a",
            "git fetch\torigin",
            "git fetch origin\u{7}",
            "git log | sh",
            "sh -c id",
            "",
        ] {
            assert!(
                vet_recovery_command(command, &ctx).is_err(),
                "{command:?} was accepted"
            );
        }
    }

    /// Only a remote with a URL counts: a section that sets other keys
    /// alone, or an empty URL, configures none.
    #[test]
    fn only_remotes_with_a_url_count() {
        let config = "remote.origin.url https://github.com/o/r.git\n\
                      remote.fork.url git@github.com:me/r.git\n\
                      remote.my.mirror.url /srv/mirror.git\n\
                      remote.empty.url \n\
                      remote.origin.url https://github.com/o/r.git\n";
        assert_eq!(remotes_with_a_url(config), ["origin", "fork", "my.mirror"]);
        assert!(remotes_with_a_url("").is_empty());
    }

    /// `git lfs` runs only where git-lfs is installed: without it, git
    /// would look for an alias of that name.
    #[test]
    fn the_lfs_recoveries_need_git_lfs() {
        let ctx = RecoveryContext {
            lfs_installed: false,
            ..recovery_ctx()
        };
        for command in ["git lfs install", "git lfs pull", "git lfs fetch"] {
            assert!(vet_recovery_command(command, &ctx).is_err(), "{command}");
            assert!(
                vet_recovery_command(command, &recovery_ctx()).is_ok(),
                "{command}"
            );
        }
    }

    /// The forms the app runs, with the risk it rates each at, and the
    /// arguments it runs them with. A push to the base branch or to the
    /// remote's default branch, a push whose branch can't be told, a request
    /// for more scopes and a change to git's credential setup are high.
    #[test]
    fn the_known_recovery_commands_run_at_the_apps_rating() {
        use RecoveryRisk::{High, Low, Medium};
        let ctx = recovery_ctx();
        for (command, risk) in [
            ("git fetch origin", Low),
            ("git fetch --prune --all", Low),
            ("git pull --rebase origin main", Medium),
            ("git push -u origin HEAD", Medium),
            ("git push", Medium),
            ("git push origin fleet/topic-1:fleet/topic-1", Medium),
            ("git push --force-with-lease origin feat/x", High),
            ("git push origin main", High),
            ("git push origin HEAD:main", High),
            // The same branch, however the refspec names it.
            ("git push origin heads/main", High),
            ("git push origin refs/heads/main", High),
            ("git push origin HEAD:heads/main", High),
            ("git push origin HEAD:refs/heads/main", High),
            ("git push origin feat/x:refs/heads/feat/x", Medium),
            ("git rebase --abort", Medium),
            ("git merge --abort", Medium),
            ("git branch --set-upstream-to=origin/main", Low),
            ("git branch -u origin/main feat/x", Low),
            ("git lfs install", Medium),
            ("gh auth status", Low),
            ("gh auth refresh", Medium),
            ("gh auth refresh -h github.com -s workflow", High),
            (
                "gh auth refresh --hostname=github.com --scopes=repo,workflow,read:org",
                High,
            ),
            ("gh auth setup-git", High),
            ("gh repo set-default owner/repo.js", Low),
        ] {
            let vetted = vet_recovery_command(command, &ctx)
                .unwrap_or_else(|e| panic!("{command:?} was refused: {e}"));
            assert_eq!(vetted.risk, risk, "{command}");
            let mut tokens = command.split(' ');
            assert_eq!(Some(vetted.bin), tokens.next(), "{command}");
            assert_eq!(vetted.args, tokens.collect::<Vec<_>>(), "{command}");
        }

        // On the base branch, or with no branch checked out, a push of HEAD
        // is a push to the base branch, or to one that can't be told.
        for current in [Some("main".to_string()), None] {
            let ctx = RecoveryContext {
                current_branch: current.clone(),
                ..recovery_ctx()
            };
            for command in ["git push -u origin HEAD", "git push"] {
                let vetted = vet_recovery_command(command, &ctx).unwrap();
                assert_eq!(vetted.risk, High, "{command} on {current:?}");
            }
        }
    }

    /// A push with no refspec goes where `push.default` and the branch's
    /// upstream send it. It is rated as a push of the checked-out branch
    /// only when they show that is what it pushes, to a branch of the same
    /// name; anything else is high.
    #[test]
    fn a_push_without_a_refspec_is_rated_by_where_it_goes() {
        use RecoveryRisk::{High, Medium};
        let ctx = |push_default: Option<&str>, upstream: Option<&str>| RecoveryContext {
            push_default: push_default.map(String::from),
            upstream_branch: upstream.map(String::from),
            ..recovery_ctx()
        };
        for (push_default, upstream, risk) in [
            // `simple`, git's default: the upstream, which must be of the
            // same name.
            (None, Some("feat/x"), Medium),
            (Some("simple"), Some("feat/x"), Medium),
            (None, None, High),
            (None, Some("feat/y"), High),
            // `current`: a branch of the same name.
            (Some("current"), None, Medium),
            // `upstream`: the upstream, whatever its name.
            (Some("upstream"), Some("feat/y"), Medium),
            (Some("upstream"), Some("main"), High),
            (Some("tracking"), None, High),
            // `matching` pushes every branch of the same name as one there.
            (Some("matching"), Some("feat/x"), High),
            (Some("nothing"), Some("feat/x"), High),
        ] {
            let ctx = ctx(push_default, upstream);
            for command in ["git push", "git push origin", "git push -u origin"] {
                let vetted = vet_recovery_command(command, &ctx).unwrap();
                assert_eq!(
                    vetted.risk, risk,
                    "{command} with push.default {push_default:?}, upstream {upstream:?}"
                );
            }
        }
    }

    /// The diagnosis' JSON for `action`, suggesting `command`, rated `risk`.
    fn model_answer(action: &str, command: &str, risk: &str) -> String {
        serde_json::json!({
            "summary": "s", "action": action, "command": command,
            "risk": risk, "rationale": "r",
        })
        .to_string()
    }

    /// The approval dialog shows the risk the app rates the recovery at.
    /// The model's own rating can raise it, never lower it.
    #[test]
    fn the_recovery_risk_is_the_apps_rating_or_higher() {
        let ctx = recovery_ctx();
        for (action, command, model, shown) in [
            ("force-with-lease", "", "low", "high"),
            ("pull-rebase", "", "low", "medium"),
            ("pull-rebase", "", "high", "high"),
            ("set-upstream", "", "bogus", "low"),
            (
                "custom-command",
                "git push --force-with-lease origin HEAD",
                "low",
                "high",
            ),
            ("manual", "", "low", "low"),
        ] {
            let diagnosis = diagnosis_from_output(
                &model_answer(action, command, model),
                "claude",
                "main",
                &ctx,
            );
            assert_eq!(diagnosis["action"], action, "{action}");
            assert_eq!(diagnosis["risk"], shown, "{action} {command} {model}");
        }
    }

    /// The dialog shows the command the app will run, as it will run it:
    /// for a named action its own command, whatever the model wrote, and
    /// for a custom command the arguments it vetted.
    #[test]
    fn the_diagnosis_shows_the_command_that_will_run() {
        let ctx = recovery_ctx();
        for (action, command, shown) in [
            (
                "pull-rebase",
                "git pull",
                "git pull --rebase --end-of-options origin main",
            ),
            (
                "force-with-lease",
                "git push --force",
                "git push --force-with-lease origin HEAD",
            ),
            ("set-upstream", "anything", "git push -u origin HEAD"),
            (
                "custom-command",
                "git  fetch \"origin\"",
                "git fetch origin",
            ),
        ] {
            let diagnosis = diagnosis_from_output(
                &model_answer(action, command, "low"),
                "claude",
                "main",
                &ctx,
            );
            assert_eq!(diagnosis["action"], action, "{action}");
            assert_eq!(diagnosis["command"], shown, "{action}");
        }
    }

    /// A suggested command outside the known forms falls back to "manual",
    /// with no command to approve, and so does a named action when the
    /// repository has no `origin`: git would take the name as a path.
    #[test]
    fn a_diagnosis_with_a_refused_command_falls_back_to_manual() {
        let ctx = recovery_ctx();
        for command in [
            "git -c alias.x=!id x",
            "git fetch origin\nsh /tmp/a",
            "gh extension install someone/x",
            "git push upstream HEAD",
        ] {
            let raw = model_answer("custom-command", command, "low");
            let diagnosis = diagnosis_from_output(&raw, "claude", "main", &ctx);
            assert_eq!(diagnosis["ok"], true, "{command}");
            assert_eq!(diagnosis["action"], "manual", "{command}");
            assert!(diagnosis["command"].is_null(), "{command}");
        }

        let no_origin = RecoveryContext {
            remotes: vec!["upstream".into()],
            ..recovery_ctx()
        };
        for action in ["pull-rebase", "force-with-lease", "set-upstream"] {
            let raw = model_answer(action, "", "low");
            let diagnosis = diagnosis_from_output(&raw, "claude", "main", &no_origin);
            assert_eq!(diagnosis["action"], "manual", "{action}");
            assert!(diagnosis["command"].is_null(), "{action}");
        }
        // A base that is no branch name falls back too.
        let raw = model_answer("pull-rebase", "", "low");
        let diagnosis = diagnosis_from_output(&raw, "claude", "--upload-pack=x", &ctx);
        assert_eq!(diagnosis["action"], "manual");
    }

    #[test]
    fn shell_meta_detector_catches_compounds() {
        assert!(has_shell_meta("git status | grep foo"));
        assert!(has_shell_meta("git log; rm -rf /"));
        assert!(has_shell_meta("git rev-parse `whoami`"));
        assert!(has_shell_meta("git log $(echo HEAD)"));
        assert!(has_shell_meta("git log && rm"));
        assert!(has_shell_meta("git push --force-with-lease > out"));
        // Clean commands should pass.
        assert!(!has_shell_meta("git pull --rebase origin main"));
        assert!(!has_shell_meta("gh auth refresh"));
        assert!(!has_shell_meta("git rebase --abort"));
    }

    #[test]
    fn tokenize_command_quoted_strings() {
        assert_eq!(
            tokenize_command("git commit -m \"fix: x\""),
            vec!["git", "commit", "-m", "fix: x"]
        );
        assert_eq!(
            tokenize_command("git commit -m 'literal $var stays'"),
            vec!["git", "commit", "-m", "literal $var stays"]
        );
        assert_eq!(
            tokenize_command("  gh   auth   refresh  "),
            vec!["gh", "auth", "refresh"]
        );
        assert_eq!(
            tokenize_command(r#"git config user.name "Doe, J.""#),
            vec!["git", "config", "user.name", "Doe, J."]
        );
        // Backslash escape inside double quotes.
        assert_eq!(
            tokenize_command(r#"echo "say \"hi\"""#),
            vec!["echo", "say \"hi\""]
        );
    }
}
