//! Haiku one-shot caller. Wraps `claude --print --model
//! claude-haiku-4-5 …` for the meta-LLM orchestration helpers
//! (task_enricher, auto_planner, query_expander, session_summarizer,
//! dump_session_memory, fleet_brain).
//!
//! Uses the Claude CLI's built-in auth (OAuth `~/.claude/credentials.json`
//! or `ANTHROPIC_API_KEY` env) so no additional API-key plumbing lives
//! in the backend. The CLI must be installed (`npm install -g
//! @anthropic-ai/claude-code`); when it isn't, callers see a "claude
//! CLI not found" error and the haiku_breaker trips after a few
//! attempts (any orchestration falls back to its non-LLM path).

use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::Value;

use super::cli_sessions::spawned;
use super::{haiku_breaker, meta_cost};

/// Default Haiku model id. Mirrors `meta_cost::HAIKU_MODEL`.
pub const DEFAULT_MODEL: &str = "claude-haiku-4-5";

/// Per-call timeout — keep agent's wallclock budget bounded; the
/// breaker handles cumulative slowness.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(25);

/// `(text, error?)`. On success returns the trimmed stdout text.
/// On failure logs + bumps the breaker + returns Err.
pub async fn call_haiku(
    prompt: &str,
    system: Option<&str>,
    timeout: Option<Duration>,
) -> Result<String> {
    if !haiku_breaker::is_haiku_available() {
        return Err(anyhow!("haiku_breaker: open (skipping meta call)"));
    }
    let bin = which::which("claude")
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "claude".to_string());

    // Build the CLI args. `--print` runs one-shot, `--model` pins the
    // model id, `--system-prompt` (if provided) is sent as the system
    // message. The prompt itself is piped on stdin to avoid the 32 KB
    // ARG_MAX cliff on Windows.
    //
    // ISOLATION (mirrors `call_model_streaming`): without these flags a
    // cold one-shot call inherits the backend's project cwd and the
    // user's full Claude config — it auto-discovers the project CLAUDE.md,
    // loads every MCP server, and runs the SessionStart hooks (the
    // superpowers hook alone injects ~19k tokens). That pushed each call
    // past the 8 s analyze budget (measured ~14 s from a project dir vs
    // ~7 s isolated), so every analyze timed out and tripped the breaker.
    // `--strict-mcp-config` drops MCP servers, `--setting-sources
    // project,local` skips the user's settings/hooks, and the cwd (set
    // below) is the user's private helper folder, which holds no project or
    // local settings and no CLAUDE.md. OAuth still works — only `--bare`
    // disables keychain auth, which we don't pass.
    let mut args: Vec<String> = vec![
        "--print".into(),
        "--strict-mcp-config".into(),
        // No built-in tools either: a helper answers from its prompt.
        "--tools".into(),
        "".into(),
        "--setting-sources".into(),
        "project,local".into(),
        "--model".into(),
        DEFAULT_MODEL.into(),
    ];
    if let Some(s) = system {
        args.push("--system-prompt".into());
        args.push(s.to_string());
    }

    let cwd = helper_cwd()?;
    let mut cmd = fleetify_core::process::tokio_command(&bin);
    cmd.args(&args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // A run that is given up on (the timeout below) is ended, not left
        // to finish unwatched and unregistered.
        .kill_on_drop(true);
    // A run of Fleetify's own, whatever Fleetify itself runs in: see
    // `spawned::clear_session_env`.
    spawned::clear_session_env(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI spawn failed: {e}"));
        }
    };
    // Fleetify's own process until this call returns: see `spawned`.
    let _own_process = spawned::SpawnedPid::register(child.id());

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        let _ = stdin.write_all(prompt.as_bytes()).await;
        drop(stdin);
    }

    let wait = tokio::time::timeout(timeout.unwrap_or(DEFAULT_TIMEOUT), child.wait_with_output());
    let out = match wait.await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI wait failed: {e}"));
        }
        Err(_) => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI timed out"));
        }
    };
    if !out.status.success() {
        haiku_breaker::record_haiku_failure();
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(anyhow!(
            "claude CLI exited {} ({err})",
            out.status.code().unwrap_or(-1)
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    haiku_breaker::record_haiku_success();
    Ok(text)
}

/// One-shot Haiku call + automatic meta-cost tracking. Same return
/// shape as `call_haiku`; on success also writes a `cost_events` row
/// keyed by `<HAIKU_MODEL>/meta-<kind>` so the dashboard's rollups
/// pick the spend up automatically.
pub async fn call_haiku_with_meta_cost(
    pool: &sqlx::SqlitePool,
    kind: &str,
    parent_session_id: &str,
    prompt: &str,
    system: Option<&str>,
    timeout: Option<Duration>,
) -> Result<String> {
    let text = call_haiku(prompt, system, timeout).await?;
    // Best-effort meta-cost accounting — failures inside this don't
    // propagate (caller already has the text it wanted).
    let _ = meta_cost::track_meta_call(
        pool,
        kind,
        parent_session_id,
        meta_cost::HAIKU_MODEL,
        prompt,
        &text,
    )
    .await;
    Ok(text)
}

/// Streaming variant of `call_haiku` that pins an explicit `model` and reads
/// the CLI's **stream-json** output, invoking `on_bytes(total_activity_bytes)`
/// as deltas arrive so the caller can drive a live progress %. Progress counts
/// BOTH thinking and text deltas (so the bar never stalls while the model
/// thinks), but only TEXT deltas form the returned summary.
///
/// The call is deliberately ISOLATED so it behaves like a clean meta-call:
/// `--strict-mcp-config` drops MCP servers, `--setting-sources project,local`
/// skips the user's settings/hooks (otherwise the superpowers SessionStart hook
/// injects ~19k tokens and makes the model deliberate about skills before
/// summarising), and the private helper folder as cwd leaves no project
/// settings or CLAUDE.md to discover (see `call_haiku`).
/// OAuth still works — only `--bare` disables keychain auth, so we don't use it.
pub async fn call_model_streaming<F>(
    model: &str,
    prompt: &str,
    system: Option<&str>,
    timeout: Option<Duration>,
    mut on_bytes: F,
) -> Result<String>
where
    F: FnMut(usize),
{
    if !haiku_breaker::is_haiku_available() {
        return Err(anyhow!("haiku_breaker: open (skipping meta call)"));
    }
    let bin = which::which("claude")
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "claude".to_string());

    let mut args: Vec<String> = vec![
        "--print".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--include-partial-messages".into(),
        "--strict-mcp-config".into(),
        "--tools".into(),
        "".into(),
        "--setting-sources".into(),
        "project,local".into(),
        "--model".into(),
        model.to_string(),
    ];
    if let Some(s) = system {
        args.push("--system-prompt".into());
        args.push(s.to_string());
    }

    let cwd = helper_cwd()?;
    let mut cmd = fleetify_core::process::tokio_command(&bin);
    cmd.args(&args)
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        // As in `call_haiku`: a run that is given up on is ended.
        .kill_on_drop(true);
    // As in `call_haiku`: a run of Fleetify's own.
    spawned::clear_session_env(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI spawn failed: {e}"));
        }
    };
    // Fleetify's own process until this call returns: see `spawned`.
    let _own_process = spawned::SpawnedPid::register(child.id());

    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        let _ = stdin.write_all(prompt.as_bytes()).await;
        drop(stdin);
    }

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            haiku_breaker::record_haiku_failure();
            return Err(anyhow!("claude CLI produced no stdout handle"));
        }
    };

    // Read line-delimited stream-json. Each text/thinking delta advances the
    // activity counter (progress); only text deltas build the summary.
    let read_loop = async move {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut summary = String::new();
        let mut activity = 0usize;
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(piece) = parse_stream_delta(&line) {
                activity += piece.text.len();
                if piece.is_text {
                    summary.push_str(&piece.text);
                }
                on_bytes(activity);
            }
        }
        summary
    };

    let summary = match tokio::time::timeout(timeout.unwrap_or(DEFAULT_TIMEOUT), read_loop).await {
        Ok(s) => s,
        Err(_) => {
            haiku_breaker::record_haiku_failure();
            let _ = child.start_kill();
            return Err(anyhow!("claude CLI timed out"));
        }
    };

    match child.wait().await {
        Ok(status) if status.success() => {
            haiku_breaker::record_haiku_success();
            Ok(summary.trim().to_string())
        }
        Ok(status) => {
            haiku_breaker::record_haiku_failure();
            Err(anyhow!("claude CLI exited {}", status.code().unwrap_or(-1)))
        }
        Err(e) => {
            haiku_breaker::record_haiku_failure();
            Err(anyhow!("claude CLI wait failed: {e}"))
        }
    }
}

/// The folder a helper run starts in: the user's private helper folder
/// ([`fleetify_core::helper_cwd`]). When it can't be had, the run fails as a
/// spawn failure does.
fn helper_cwd() -> Result<std::path::PathBuf> {
    fleetify_core::helper_cwd::helper_cwd().map_err(|e| {
        haiku_breaker::record_haiku_failure();
        anyhow!("claude CLI helper folder: {e}")
    })
}

/// One delta extracted from a claude stream-json line.
struct StreamDelta {
    /// true = assistant text (part of the summary); false = thinking.
    is_text: bool,
    text: String,
}

/// Parse one stream-json line into its text/thinking delta, if any. Mirrors the
/// bridge's `content_block_delta` handling. Lines that are not a
/// text_delta/thinking_delta (init, message_start, tool deltas, …) → None.
fn parse_stream_delta(line: &str) -> Option<StreamDelta> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if v.get("type")?.as_str()? != "stream_event" {
        return None;
    }
    let ev = v.get("event")?;
    if ev.get("type")?.as_str()? != "content_block_delta" {
        return None;
    }
    let delta = ev.get("delta")?;
    match delta.get("type")?.as_str()? {
        "text_delta" => Some(StreamDelta {
            is_text: true,
            text: delta.get("text")?.as_str()?.to_string(),
        }),
        "thinking_delta" => Some(StreamDelta {
            is_text: false,
            text: delta.get("thinking")?.as_str()?.to_string(),
        }),
        _ => None,
    }
}

/// Streaming call + meta-cost accounting, mirroring
/// `call_haiku_with_meta_cost`.
#[allow(clippy::too_many_arguments)]
pub async fn call_model_streaming_with_meta_cost<F>(
    pool: &sqlx::SqlitePool,
    kind: &str,
    parent_session_id: &str,
    model: &str,
    prompt: &str,
    system: Option<&str>,
    timeout: Option<Duration>,
    on_bytes: F,
) -> Result<String>
where
    F: FnMut(usize),
{
    let text = call_model_streaming(model, prompt, system, timeout, on_bytes).await?;
    let _ = meta_cost::track_meta_call(pool, kind, parent_session_id, model, prompt, &text).await;
    Ok(text)
}

/// Extract a `{...}` JSON object from a CLI response that may be
/// wrapped in ```json … ``` fences or have leading/trailing chatter.
/// Returns None when no balanced object can be located. Faithful with
/// the per-call extractor block used in fleet_brain / prompt_enhancer.
pub fn extract_json_object(text: &str) -> Option<Value> {
    let mut s = text.to_string();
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
    if let (Some(o), Some(c)) = (s.find('{'), s.rfind('}')) {
        if c > o {
            return serde_json::from_str::<Value>(&s[o..=c]).ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extract_json_handles_fenced_object() {
        let raw = "Here you go:\n```json\n{\"x\": 1, \"y\": \"hello\"}\n```\nThanks!";
        let v = extract_json_object(raw).unwrap();
        assert_eq!(v["x"], 1);
        assert_eq!(v["y"], "hello");
    }

    #[test]
    fn extract_json_handles_bare_object_with_chatter() {
        let raw = "Sure! {\"decision\":\"continue\",\"reasoning\":\"ok\"} Done.";
        let v = extract_json_object(raw).unwrap();
        assert_eq!(v["decision"], "continue");
    }

    #[test]
    fn extract_json_returns_none_on_no_braces() {
        assert!(extract_json_object("just text").is_none());
    }

    #[test]
    fn extract_json_handles_uppercase_json_tag() {
        let raw = "```JSON\n{\"a\":1}\n```";
        let v = extract_json_object(raw).unwrap();
        assert_eq!(v["a"], 1);
    }

    #[test]
    fn extract_json_value_matches_json_macro_shape() {
        let raw = r#"{"foo": [1,2,3], "bar": {"baz": true}}"#;
        let v = extract_json_object(raw).unwrap();
        assert_eq!(v, json!({ "foo": [1, 2, 3], "bar": { "baz": true } }));
    }

    #[test]
    fn parse_stream_delta_extracts_text_and_thinking() {
        let text = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}}"#;
        let d = parse_stream_delta(text).expect("text delta");
        assert!(d.is_text);
        assert_eq!(d.text, "Hello");

        let think = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hmm"}}}"#;
        let t = parse_stream_delta(think).expect("thinking delta");
        assert!(!t.is_text);
        assert_eq!(t.text, "hmm");

        // Non-deltas → None (init, message_start, tool deltas, junk).
        assert!(parse_stream_delta(r#"{"type":"system","subtype":"init"}"#).is_none());
        assert!(parse_stream_delta(
            r#"{"type":"stream_event","event":{"type":"message_start","message":{}}}"#
        )
        .is_none());
        assert!(
            parse_stream_delta(r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"input_json_delta","partial_json":"{}"}}}"#)
                .is_none()
        );
        assert!(parse_stream_delta("not json").is_none());
    }

    /// In a test build the helper folder is never made in the developer's
    /// own Fleetify home: `helper_cwd` refuses while `FLEETIFY_HOME` isn't
    /// pinned, whichever test reaches it.
    #[test]
    fn the_helper_folder_needs_a_pinned_home_in_tests() {
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let restore = crate::test_support::RestoreEnv::saving(&["FLEETIFY_HOME"]);
        std::env::remove_var("FLEETIFY_HOME");
        let unpinned = fleetify_core::helper_cwd::helper_cwd();
        std::env::set_var("FLEETIFY_HOME", "");
        let empty = fleetify_core::helper_cwd::helper_cwd();
        drop(restore);

        assert!(unpinned.is_err(), "{unpinned:?}");
        assert!(empty.is_err(), "{empty:?}");
    }

    /// R43: Claude Code lists a running `claude --print` like a session in
    /// a terminal. A helper run is Fleetify's own process, and is
    /// registered as that for as long as it runs: both ways of running one,
    /// against a stand-in `claude` on PATH that waits to be let go.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_helper_run_is_registered_as_fleetifys_own_until_it_has_exited() {
        use crate::services::cli_sessions::spawned;
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        // The calls go through the breaker, which the breaker's own tests
        // open and close.
        let _breaker = haiku_breaker::TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        haiku_breaker::record_haiku_success();
        let budget = Some(Duration::from_secs(30));

        for streaming in [false, true] {
            let cli = crate::test_support::StandInClaude::new("ok\n");
            let path = cli.on_path();
            let call = async {
                if streaming {
                    call_model_streaming("claude-haiku-4-5", "hi", None, budget, |_| {}).await
                } else {
                    call_haiku("hi", None, budget).await
                }
            };
            let watch = async {
                let pid = cli.pid().await;
                let while_running = spawned::is_spawned_pid(pid);
                cli.release();
                (pid, while_running)
            };
            let (answer, (pid, while_running)) = tokio::join!(call, watch);
            drop(path);

            answer.expect("the helper run succeeds");
            assert!(
                while_running,
                "streaming={streaming}: the running helper was not registered"
            );
            assert!(
                !spawned::is_spawned_pid(pid),
                "streaming={streaming}: the helper stayed registered after it exited"
            );
        }
    }

    /// A helper run starts in the user's private helper folder under
    /// Fleetify's home. It keeps the flags that load no MCP server and no
    /// settings of the user's, and offers the model no tools. Both ways of running one, against a stand-in
    /// `claude` on PATH that records its folder and its arguments.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_helper_run_starts_in_the_private_helper_folder() {
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _breaker = haiku_breaker::TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        haiku_breaker::record_haiku_success();
        let budget = Some(Duration::from_secs(30));

        let mut seen = Vec::new();
        for streaming in [false, true] {
            let cli = crate::test_support::StandInClaude::new("ok\n");
            let path = cli.on_path();
            let call = async {
                if streaming {
                    call_model_streaming("claude-haiku-4-5", "hi", None, budget, |_| {}).await
                } else {
                    call_haiku("hi", None, budget).await
                }
            };
            let release = async {
                cli.pid().await;
                cli.release();
            };
            let (answer, ()) = tokio::join!(call, release);
            drop(path);
            // The stand-in pins FLEETIFY_HOME while it is on PATH.
            let expected = cli
                .fleetify_home()
                .canonicalize()
                .unwrap()
                .join(fleetify_core::helper_cwd::DIR_NAME);
            seen.push((streaming, answer.is_ok(), cli.cwd(), expected, cli.args()));
        }

        for (streaming, answered, cwd, expected, args) in seen {
            assert!(answered, "streaming={streaming}: the helper run failed");
            assert_eq!(cwd, expected, "streaming={streaming}");
            assert!(
                args.iter().any(|a| a == "--strict-mcp-config"),
                "streaming={streaming}: {args:?}"
            );
            assert!(
                args.windows(2)
                    .any(|w| w == ["--setting-sources", "project,local"]),
                "streaming={streaming}: {args:?}"
            );
            // No tools: a helper answers from its prompt alone.
            assert!(
                args.windows(2).any(|w| w == ["--tools", ""]),
                "streaming={streaming}: {args:?}"
            );
        }
    }

    /// R47: Fleetify may itself run inside a Claude Code session, whose
    /// environment says so. A helper run inherits none of that: it would
    /// stamp its transcript as a terminal session's, and a session that no
    /// row has would get one. Both ways of running one, against a stand-in
    /// `claude` on PATH that records the names of its variables.
    #[cfg(unix)]
    #[allow(clippy::await_holding_lock)]
    #[tokio::test]
    async fn a_helper_run_inherits_nothing_of_a_claude_code_session() {
        use crate::services::cli_sessions::spawned::SESSION_ENV;
        let _env = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let _breaker = haiku_breaker::TEST_LOCK
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        haiku_breaker::record_haiku_success();
        let budget = Some(Duration::from_secs(30));
        let restore = crate::test_support::RestoreEnv::saving(&SESSION_ENV);
        // What a Claude Code session started from a terminal sets.
        std::env::set_var("CLAUDE_CODE_ENTRYPOINT", "cli");
        std::env::set_var("CLAUDECODE", "1");

        let mut seen = Vec::new();
        for streaming in [false, true] {
            let cli = crate::test_support::StandInClaude::new("ok\n");
            let path = cli.on_path();
            let call = async {
                if streaming {
                    call_model_streaming("claude-haiku-4-5", "hi", None, budget, |_| {}).await
                } else {
                    call_haiku("hi", None, budget).await
                }
            };
            let release = async {
                cli.pid().await;
                cli.release();
            };
            let (answer, ()) = tokio::join!(call, release);
            drop(path);
            seen.push((streaming, answer.is_ok(), cli.env_names()));
        }
        drop(restore);

        for (streaming, answered, names) in seen {
            assert!(answered, "streaming={streaming}: the helper run failed");
            assert!(
                names.iter().any(|name| name == "PATH"),
                "streaming={streaming}: the stand-in recorded its environment: {names:?}"
            );
            for var in SESSION_ENV {
                assert!(
                    !names.iter().any(|name| name == var),
                    "streaming={streaming}: the helper run inherited {var}"
                );
            }
        }
    }
}
