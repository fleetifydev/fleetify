use super::*;

/// The two events a signed-out Claude Code 2.1 turn prints, captured
/// from `claude -p hi --output-format stream-json --verbose` with an
/// empty CLAUDE_CONFIG_DIR (trimmed to the fields that matter).
fn signed_out_events() -> (Value, Value) {
    (
        json!({
            "type": "assistant",
            "message": {
                "model": "<synthetic>",
                "role": "assistant",
                "content": [{"type": "text", "text": "Not logged in \u{b7} Please run /login"}],
            },
            "error": "authentication_failed",
            "is_api_error_message": true,
        }),
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "result": "Not logged in \u{b7} Please run /login",
            "total_cost_usd": 0,
            "usage": {"input_tokens": 0, "output_tokens": 0},
        }),
    )
}

#[test]
fn signed_out_turn_asks_for_a_sign_in_instead_of_replying() {
    let (assistant, result) = signed_out_events();
    let mut st = ParseState::new("s1");
    let evs = parse_event(&assistant, &mut st);
    assert_eq!(evs.len(), 1);
    match &evs[0] {
        BridgeEvent::LoginRequired { provider, detail } => {
            assert_eq!(provider, "claude-code");
            assert_eq!(
                detail.as_deref(),
                Some("Not logged in \u{b7} Please run /login")
            );
        }
        other => panic!("expected LoginRequired, got {:?}", other.to_json()),
    }
    assert!(st.login_required);
    // The error result that follows adds nothing: no second card, no cost.
    assert!(parse_event(&result, &mut st).is_empty());
}

#[test]
fn error_result_alone_still_asks_for_a_sign_in() {
    let (_, result) = signed_out_events();
    let mut st = ParseState::new("s1");
    let evs = parse_event(&result, &mut st);
    assert!(matches!(
        evs.as_slice(),
        [BridgeEvent::LoginRequired { provider, .. }] if provider == "claude-code"
    ));
}

#[test]
fn bad_external_api_key_is_not_a_sign_in_problem() {
    let ev = json!({
        "type": "assistant",
        "message": {"content": [{"type": "text", "text": "Invalid API key \u{b7} Fix external API key"}]},
        "error": "authentication_failed",
        "is_api_error_message": true,
    });
    let mut st = ParseState::new("s1");
    let evs = parse_event(&ev, &mut st);
    assert!(!st.login_required);
    assert!(matches!(evs.as_slice(), [BridgeEvent::MessageDelta { .. }]));
}

#[test]
fn expired_and_revoked_logins_ask_for_a_sign_in() {
    for text in [
        "Login expired \u{b7} Please run /login",
        "OAuth token revoked \u{b7} Please run /login",
        "Authentication required \u{b7} Sign in again to continue",
        // A claude.ai login whose refresh failed (captured 2026-11-29).
        "Failed to authenticate: OAuth session expired and could not be refreshed",
    ] {
        let ev = json!({
            "type": "assistant",
            "message": {"content": [{"type": "text", "text": text}]},
            "error": "authentication_failed",
        });
        assert!(sign_in_failure(&ev).is_some(), "{text}");
    }
    // A rejected API key is not fixed by signing in, OAuth or not.
    let bad_key = json!({
        "type": "assistant",
        "message": {"content": [{"type": "text", "text": "Failed to authenticate. API Error: 401 invalid x-api-key"}]},
        "error": "authentication_failed",
    });
    assert!(sign_in_failure(&bad_key).is_none());
    // An ordinary reply that happens to mention /login is not flagged.
    let reply = json!({
        "type": "assistant",
        "message": {"content": [{"type": "text", "text": "Run /login to switch accounts."}]},
    });
    assert!(sign_in_failure(&reply).is_none());
}

#[cfg(unix)]
#[test]
fn a_turns_mcp_config_is_created_readable_by_this_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let config = json!({"mcpServers": {"x": {"headers": {"Authorization": "Bearer s"}}}});
    let file = McpConfigFile::create_in(dir.path(), &config).unwrap();
    let mode = std::fs::metadata(file.path()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "mode {mode:o}");
    assert_eq!(
        std::fs::read_to_string(file.path()).unwrap(),
        config.to_string()
    );
}

#[test]
fn a_turns_mcp_config_is_removed_when_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let file = McpConfigFile::create_in(dir.path(), &json!({"mcpServers": {}})).unwrap();
    let path = file.path().to_path_buf();
    assert!(path.is_file());
    drop(file);
    assert!(!path.exists(), "the MCP config outlived its turn");
}

/// A whole turn against a stand-in `claude` on PATH, which records the
/// mode and path of the `--mcp-config` file it was given.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn the_cli_gets_a_private_mcp_config_that_is_gone_once_the_turn_ends() {
    use std::os::unix::fs::PermissionsExt;
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _logs = crate::test_support::LogCapture::start();
    let tmp = tempfile::tempdir().unwrap();
    let (bin, home) = (tmp.path().join("bin"), tmp.path().join("home"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let seen = tmp.path().join("seen");
    let script = format!(
        "#!/bin/sh\n\
             for arg in \"$@\"; do\n\
             case \"$arg\" in --mcp-config=*) config=\"${{arg#--mcp-config=}}\" ;; esac\n\
             done\n\
             if [ -n \"$config\" ]; then\n\
             ls -l \"$config\" | cut -c1-10 > '{seen}'\n\
             printf '%s\\n' \"$config\" >> '{seen}'\n\
             fi\n\
             printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}}'\n",
        seen = seen.display()
    );
    let claude = bin.join("claude");
    std::fs::write(&claude, script).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();

    let restore =
        crate::test_support::RestoreEnv::saving(&["PATH", "HOME", "USERPROFILE", "FLEETIFY_HOME"]);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin.clone()];
    dirs.extend(std::env::split_paths(&path));
    std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
    for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
        std::env::set_var(name, &home);
    }
    let bridge = ClaudeBridge::new("mcp-config-turn", tmp.path().to_string_lossy());
    let mut events = bridge
        .send_message("hi", super::super::BridgeContext::default())
        .await
        .expect("the turn starts");
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while events.recv().await.is_some() {}
    })
    .await
    .expect("the turn ends");
    drop(restore);

    let seen = std::fs::read_to_string(&seen).expect("the CLI got an --mcp-config");
    let mut lines = seen.lines();
    assert_eq!(lines.next(), Some("-rw-------"), "{seen}");
    let config = PathBuf::from(lines.next().expect("the config's path"));
    assert!(
        config
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("fleetify-mcp-")),
        "{config:?}"
    );
    assert!(!config.exists(), "{config:?} outlived the turn");
}

/// R43: Claude Code lists a running `claude -p` like a session in a
/// terminal, and that is how a turn runs. The turn's process is
/// registered as Fleetify's own from the moment it is started until it
/// has exited, so the listing can leave it out: against a stand-in
/// `claude` on PATH that waits to be let go.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn the_cli_of_a_turn_is_registered_as_fleetifys_own_until_it_has_exited() {
    use crate::services::cli_sessions::spawned;
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _logs = crate::test_support::LogCapture::start();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let cli = crate::test_support::StandInClaude::new(
        "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}\n",
    );

    let restore =
        crate::test_support::RestoreEnv::saving(&["HOME", "USERPROFILE", "FLEETIFY_HOME"]);
    for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
        std::env::set_var(name, &home);
    }
    let path = cli.on_path();
    let bridge = ClaudeBridge::new("own-process-turn", tmp.path().to_string_lossy());
    let mut events = bridge
        .send_message("hi", super::super::BridgeContext::default())
        .await
        .expect("the turn starts");
    let pid = cli.pid().await;
    let while_running = spawned::is_spawned_pid(pid);
    cli.release();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while events.recv().await.is_some() {}
    })
    .await
    .expect("the turn ends");
    drop(path);
    drop(restore);

    assert!(while_running, "the running turn's CLI was not registered");
    assert!(
        !spawned::is_spawned_pid(pid),
        "the CLI stayed registered after the turn ended"
    );
}

/// R47: Fleetify may itself run inside a Claude Code session, whose
/// environment says so. The CLI of a turn inherits none of that, or it
/// would stamp its transcript as a terminal session's (`"entrypoint":
/// "cli"`) instead of a print-mode run's. Against a stand-in `claude`
/// on PATH that records the names of its variables.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn the_cli_of_a_turn_inherits_nothing_of_a_claude_code_session() {
    use crate::services::cli_sessions::spawned::SESSION_ENV;
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _logs = crate::test_support::LogCapture::start();
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let cli = crate::test_support::StandInClaude::new(
        "{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}\n",
    );

    let restore = crate::test_support::RestoreEnv::saving(&[
        "HOME",
        "USERPROFILE",
        "FLEETIFY_HOME",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDECODE",
    ]);
    for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
        std::env::set_var(name, &home);
    }
    // What a Claude Code session started from a terminal sets.
    std::env::set_var("CLAUDE_CODE_ENTRYPOINT", "cli");
    std::env::set_var("CLAUDECODE", "1");
    let path = cli.on_path();
    let bridge = ClaudeBridge::new("session-env-turn", tmp.path().to_string_lossy());
    let mut events = bridge
        .send_message("hi", super::super::BridgeContext::default())
        .await
        .expect("the turn starts");
    cli.pid().await;
    cli.release();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while events.recv().await.is_some() {}
    })
    .await
    .expect("the turn ends");
    drop(path);
    drop(restore);

    let names = cli.env_names();
    assert!(
        names.iter().any(|name| name == "HOME"),
        "the stand-in recorded its environment: {names:?}"
    );
    for var in SESSION_ENV {
        assert!(
            !names.iter().any(|name| name == var),
            "the turn's CLI inherited {var}"
        );
    }
}

#[test]
fn resume_decision_never_heals_a_kept_upstream() {
    assert_eq!(resume_decision(true, false, true), ResumeDecision::Keep);
    assert_eq!(resume_decision(false, false, true), ResumeDecision::Fail);
    assert_eq!(resume_decision(false, true, false), ResumeDecision::Drop);
    assert_eq!(
        resume_decision(false, false, false),
        ResumeDecision::Continue
    );
    // Under an account of its own too: no new conversation in its place.
    assert_eq!(resume_decision(false, true, true), ResumeDecision::Fail);
    // A transcript that is there is resumed, whatever else holds.
    for (account_scoped, keep_upstream) in [(false, false), (true, false), (true, true)] {
        assert_eq!(
            resume_decision(true, account_scoped, keep_upstream),
            ResumeDecision::Keep
        );
    }
}

/// Turns against a stand-in `claude` on PATH that records the arguments
/// it is started with, on a session whose conversation has no transcript
/// until the last of them.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn a_kept_upstream_without_a_transcript_fails_the_turn_and_starts_no_cli() {
    use std::os::unix::fs::PermissionsExt;
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _logs = crate::test_support::LogCapture::start();
    let tmp = tempfile::tempdir().unwrap();
    let (bin, home, project) = (
        tmp.path().join("bin"),
        tmp.path().join("home"),
        tmp.path().join("project"),
    );
    for dir in [&bin, &home, &project] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let started_with = tmp.path().join("started-with");
    let script = format!(
        "#!/bin/sh\n\
             printf '%s\\n' \"$@\" > '{started_with}'\n\
             printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}}'\n",
        started_with = started_with.display()
    );
    let claude = bin.join("claude");
    std::fs::write(&claude, script).unwrap();
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();

    let restore = crate::test_support::RestoreEnv::saving(&[
        "PATH",
        "HOME",
        "USERPROFILE",
        "FLEETIFY_HOME",
        "CLAUDE_CONFIG_DIR",
    ]);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin.clone()];
    dirs.extend(std::env::split_paths(&path));
    std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
    for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
        std::env::set_var(name, &home);
    }
    // A session with no account of its own resumes from the System
    // account's config dir, which is `<home>/.claude` only while
    // `CLAUDE_CONFIG_DIR` is unset.
    std::env::remove_var("CLAUDE_CONFIG_DIR");
    // One turn on a session whose conversation is `gone`, and what came
    // of it: the turn's events, and the arguments the CLI was started
    // with, if it was started.
    let turn = |keep_upstream: bool| {
        let mut bridge = ClaudeBridge::new("resume-turn", project.to_string_lossy());
        bridge.claude_session_id = Some("gone".into());
        bridge.keep_upstream = keep_upstream;
        let started_with = started_with.clone();
        async move {
            let _ = std::fs::remove_file(&started_with);
            let mut events = bridge
                .send_message("hi", super::super::BridgeContext::default())
                .await
                .expect("the turn starts");
            let mut seen = Vec::new();
            tokio::time::timeout(std::time::Duration::from_secs(30), async {
                while let Some(event) = events.recv().await {
                    seen.push(event);
                }
            })
            .await
            .expect("the turn ends");
            let args = std::fs::read_to_string(&started_with)
                .ok()
                .map(|args| args.lines().map(String::from).collect::<Vec<_>>());
            (seen, args)
        }
    };

    // A session that may move on is healed: the newest conversation in
    // its folder is continued.
    let (_, healed) = turn(false).await;
    // One that has to stay on its conversation gets the reason instead.
    let (events, kept) = turn(true).await;
    // And with the transcript there, that conversation is resumed.
    let transcripts = home.join(".claude").join("projects").join(
        crate::services::claude_history::encode_project_dir(&project.to_string_lossy()),
    );
    std::fs::create_dir_all(&transcripts).unwrap();
    std::fs::write(transcripts.join("gone.jsonl"), "{}\n").unwrap();
    let (_, resumed) = turn(true).await;
    drop(restore);

    let healed = healed.expect("the CLI is started for a session that may move on");
    assert!(healed.contains(&"--continue".to_string()), "{healed:?}");
    assert!(!healed.contains(&"--resume".to_string()), "{healed:?}");

    assert_eq!(kept, None, "the CLI was started");
    assert_eq!(
        events,
        vec![
            BridgeEvent::Error {
                error: "The Claude Code conversation for this session wasn't found on this \
                            computer."
                    .into()
            },
            BridgeEvent::Status {
                status: "done".into()
            },
        ]
    );

    let resumed = resumed.expect("the CLI is started when the transcript is there");
    let at = resumed.iter().position(|arg| arg == "--resume");
    assert_eq!(
        at.and_then(|at| resumed.get(at + 1)).map(String::as_str),
        Some("gone"),
        "{resumed:?}"
    );
}

/// A stand-in `claude` first on PATH: a `/bin/sh` script with the given
/// body. HOME, USERPROFILE and FLEETIFY_HOME point into the same temp
/// directory, and the script can leave files in `$FLEETIFY_HOME` for the
/// test to read. Use it under `home_lock`; dropping it puts the
/// environment back.
#[cfg(unix)]
struct StandInClaude {
    tmp: tempfile::TempDir,
    _restore: crate::test_support::RestoreEnv,
}

#[cfg(unix)]
impl StandInClaude {
    fn install(body: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let (bin, home) = (tmp.path().join("bin"), tmp.path().join("home"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let claude = bin.join("claude");
        std::fs::write(&claude, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();

        let restore = crate::test_support::RestoreEnv::saving(&[
            "PATH",
            "HOME",
            "USERPROFILE",
            "FLEETIFY_HOME",
        ]);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs = vec![bin];
        dirs.extend(std::env::split_paths(&path));
        std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
        for name in ["HOME", "USERPROFILE", "FLEETIFY_HOME"] {
            std::env::set_var(name, &home);
        }
        Self {
            tmp,
            _restore: restore,
        }
    }

    /// A file the script left in `$FLEETIFY_HOME`.
    fn left(&self, name: &str) -> String {
        let path = self.tmp.path().join("home").join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}"))
    }

    /// One whole turn: every event up to the end of the stream.
    async fn turn(&self, bridge: &ClaudeBridge, message: &str) -> Vec<BridgeEvent> {
        let mut rx = bridge
            .send_message(message, super::super::BridgeContext::default())
            .await
            .expect("the turn starts");
        tokio::time::timeout(std::time::Duration::from_secs(20), async {
            let mut events = Vec::new();
            while let Some(event) = rx.recv().await {
                events.push(event);
            }
            events
        })
        .await
        .expect("the turn ends")
    }
}

/// Regression: the prompt was the last argument, so the CLI's option
/// parser took a message that starts with `-` (a pasted bullet list) for
/// an unknown option and the turn died with exit 1. It goes in on stdin.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn the_prompt_reaches_the_cli_on_stdin_and_stays_out_of_its_arguments() {
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _logs = crate::test_support::LogCapture::start();
    let cli = StandInClaude::install(
        "printf '%s\\n' \"$@\" > \"$FLEETIFY_HOME/args\"\n\
             cat > \"$FLEETIFY_HOME/stdin\"\n\
             printf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"ok\"}'\n",
    );
    let prompt = "- first bullet\n- second, with \"quotes\" and a ş";
    let bridge = ClaudeBridge::new("stdin-turn", cli.tmp.path().to_string_lossy());
    cli.turn(&bridge, prompt).await;

    assert_eq!(cli.left("stdin"), prompt);
    let args = cli.left("args");
    assert!(!args.contains("first bullet"), "{args}");
}

/// Regression: stderr was read only after the CLI exited. A CLI that
/// writes more than a pipe buffer to stderr before it finishes blocked on
/// the full pipe, never closed stdout, and the turn hung for good.
#[cfg(unix)]
#[allow(clippy::await_holding_lock)]
#[tokio::test]
async fn a_cli_that_floods_stderr_still_finishes_its_turn() {
    let _env = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let _logs = crate::test_support::LogCapture::start();
    let cli = StandInClaude::install(
        "cat > /dev/null\n\
             head -c 200000 /dev/zero | tr '\\0' x >&2\n\
             echo 'final: upstream refused' >&2\n\
             exit 1\n",
    );
    let bridge = ClaudeBridge::new("stderr-flood", cli.tmp.path().to_string_lossy());
    let events = cli.turn(&bridge, "hi").await;

    assert!(
        events.iter().any(|e| matches!(
            e,
            BridgeEvent::Error { error } if error.ends_with("final: upstream refused")
                && error.len() <= STDERR_KEEP
        )),
        "the failure is reported, ending with its last line"
    );
    assert!(events
        .iter()
        .any(|e| matches!(e, BridgeEvent::Status { status } if status == "done")));
}

/// Regression: stderr can quote Turkish text (the prompt, a path, an
/// upstream error). A byte-2048 cut inside a letter panicked the task
/// that reports the error, so the session never heard about it.
#[test]
fn stderr_preview_backs_off_to_a_character_boundary() {
    let t = format!("a{}", "ş".repeat(1500)); // 3001 bytes
    assert!(
        !t.is_char_boundary(2048),
        "fixture must put byte 2048 inside a letter"
    );

    let preview = stderr_log_preview(&t);

    // Keeps 2047 bytes and reports the 954 it dropped.
    assert_eq!(preview, format!("{}…[truncated 954b]", &t[..2047]));
    assert_eq!(stderr_log_preview("kısa hata"), "kısa hata");
}

#[test]
fn send_message_accepts_bridge_context() {
    // Compile-only — just construct a default ctx and assert its shape.
    let ctx = crate::bridges::BridgeContext::default();
    assert!(ctx.base_url_override.is_none());
    assert!(ctx.extra_headers.is_empty());
    assert!(ctx.model_override.is_none());
}

#[test]
fn system_init_emits_init_with_our_session_id() {
    let mut st = ParseState::new("our-sid");
    let evs = parse_event(
        &json!({"type":"system","subtype":"init","session_id":"claude-123",
                    "model":"claude-opus-4-7","tools":[1,2,3]}),
        &mut st,
    );
    // Init first; the session's environment follows it (see init_says_what_the_session_runs_with)
    assert_eq!(
        evs[0],
        BridgeEvent::Init {
            session_id: "our-sid".into(),
            claude_session_id: Some("claude-123".into()),
            model: "claude-opus-4-7".into(),
            tools_count: 3
        }
    );
    assert!(matches!(evs.get(1), Some(BridgeEvent::Env { .. })));
    assert_eq!(st.claude_session_id.as_deref(), Some("claude-123"));
}

#[test]
fn user_message_tool_result_emits_tool_end() {
    // Claude Code streams tool OUTPUTS back as a `user` message. Regression
    // guard: this arm was missing, so 23 tool_use blocks persisted with 0
    // tool_result blocks (cards showed commands, never their output).
    let mut st = ParseState::new("s");
    let evs = parse_event(
        &json!({"type":"user","message":{"role":"user","content":[
                {"type":"tool_result","tool_use_id":"t1",
                 "content":[{"type":"text","text":"file contents here"}]}]}}),
        &mut st,
    );
    assert_eq!(
        evs,
        vec![BridgeEvent::ToolEnd {
            tool_id: "t1".into(),
            output: "file contents here".into(),
            is_error: false,
        }]
    );
}

#[test]
fn user_message_tool_result_string_content_and_error() {
    let mut st = ParseState::new("s");
    let evs = parse_event(
        &json!({"type":"user","message":{"content":[
                {"type":"tool_result","tool_use_id":"t2",
                 "content":"boom","is_error":true}]}}),
        &mut st,
    );
    assert_eq!(
        evs,
        vec![BridgeEvent::ToolEnd {
            tool_id: "t2".into(),
            output: "boom".into(),
            is_error: true,
        }]
    );
}

#[test]
fn streamed_tool_then_assistant_dedup() {
    let mut st = ParseState::new("s");
    // content_block_start (tool_use) → ToolStart, tracked.
    let e1 = parse_event(
        &json!({"type":"stream_event","event":{"type":"content_block_start",
                "index":0,"content_block":{"type":"tool_use","id":"t1","name":"Bash","input":{}}}}),
        &mut st,
    );
    assert_eq!(
        e1,
        vec![BridgeEvent::ToolStart {
            tool_id: "t1".into(),
            name: "Bash".into(),
            input: json!({})
        }]
    );
    // input_json_delta accumulates, content_block_stop → ToolUpdate.
    parse_event(
        &json!({"type":"stream_event","event":{"type":"content_block_delta",
                "index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"ls\"}"}}}),
        &mut st,
    );
    let e3 = parse_event(
        &json!({"type":"stream_event","event":{"type":"content_block_stop","index":0}}),
        &mut st,
    );
    assert_eq!(
        e3,
        vec![BridgeEvent::ToolUpdate {
            tool_id: "t1".into(),
            input: json!({"command":"ls"})
        }]
    );
    // Trailing assistant tool_use with SAME id+input → deduped (no event).
    let e4 = parse_event(
        &json!({"type":"assistant","message":{"content":[
                {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}),
        &mut st,
    );
    assert!(
        e4.is_empty(),
        "duplicate tool_use must be suppressed: {e4:?}"
    );
}

#[test]
fn streamed_text_suppresses_assistant_summary_text() {
    let mut st = ParseState::new("s");
    let d = parse_event(
        &json!({"type":"stream_event","event":{"type":"content_block_delta",
                "index":0,"delta":{"type":"text_delta","text":"Hello"}}}),
        &mut st,
    );
    assert_eq!(
        d,
        vec![BridgeEvent::MessageDelta {
            text: "Hello".into()
        }]
    );
    let a = parse_event(
        &json!({"type":"assistant","message":{"content":[
                {"type":"text","text":"Hello world"}]}}),
        &mut st,
    );
    assert!(
        a.is_empty(),
        "summary text must be suppressed after streaming"
    );
}

#[test]
fn result_emits_cost_with_usage_mapping() {
    let mut st = ParseState::new("s");
    parse_event(
        &json!({"type":"system","subtype":"init","session_id":"c","model":"claude-opus-4-7","tools":[]}),
        &mut st,
    );
    let evs = parse_event(
        &json!({"type":"result","total_cost_usd":0.0123,"usage":{
                "input_tokens":10,"output_tokens":20,
                "cache_read_input_tokens":5,"cache_creation_input_tokens":3}}),
        &mut st,
    );
    assert_eq!(
        evs,
        vec![BridgeEvent::Cost {
            usage: json!({"input_tokens":10,"output_tokens":20,
                          "cache_read_tokens":5,"cache_write_tokens":3}),
            cost_usd: 0.0123,
            model: "claude-opus-4-7".into()
        }]
    );
}

/// Regression: on an API failure the CLI ends the turn with a synthetic
/// assistant message ("API Error: …", model `<synthetic>`, not streamed)
/// and a `result` with `is_error: true`, exits 1 and writes nothing to
/// stderr. After any streamed text the synthetic text was deduped away
/// and `is_error` ignored, so the turn just stopped. The error must
/// reach the user once, as an error.
#[test]
fn an_api_error_after_streamed_text_is_reported_once_as_an_error() {
    let mut st = ParseState::new("s");
    let mut events = parse_event(
        &json!({"type": "stream_event", "event": {
            "type": "content_block_delta", "index": 0,
            "delta": {"type": "text_delta", "text": "Looking at it"}
        }}),
        &mut st,
    );
    events.extend(parse_event(
        &json!({"type": "assistant", "message": {
            "model": "<synthetic>",
            "content": [{"type": "text", "text": "API Error: 529 overloaded"}]
        }}),
        &mut st,
    ));
    events.extend(parse_event(
        &json!({"type": "result", "subtype": "success", "is_error": true,
                    "result": "API Error: 529 overloaded"}),
        &mut st,
    ));

    let errors: Vec<&String> = events
        .iter()
        .filter_map(|e| match e {
            BridgeEvent::Error { error } => Some(error),
            _ => None,
        })
        .collect();
    assert_eq!(errors, ["API Error: 529 overloaded"]);
    assert!(!events.iter().any(|e| matches!(
        e,
        BridgeEvent::MessageDelta { text } if text.contains("API Error")
    )));
}

#[test]
fn a_synthetic_error_message_before_any_text_is_reported_as_an_error_only() {
    let mut st = ParseState::new("s");
    let mut events = parse_event(
        &json!({"type": "assistant", "message": {
            "model": "<synthetic>",
            "content": [{"type": "text", "text": "API Error: Connection error."}]
        }}),
        &mut st,
    );
    events.extend(parse_event(
        &json!({"type": "result", "is_error": true, "result": "API Error: Connection error."}),
        &mut st,
    ));
    assert!(!events
        .iter()
        .any(|e| matches!(e, BridgeEvent::MessageDelta { .. })));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, BridgeEvent::Error { .. }))
            .count(),
        1
    );
}

#[test]
fn a_successful_result_adds_no_error() {
    let mut st = ParseState::new("s");
    let events = parse_event(
        &json!({"type": "result", "subtype": "success", "is_error": false, "result": "done"}),
        &mut st,
    );
    assert!(!events
        .iter()
        .any(|e| matches!(e, BridgeEvent::Error { .. })));
}

#[test]
fn init_says_what_the_session_runs_with() {
    let mut st = ParseState::new("s");
    let evs = parse_event(
        &json!({"type":"system","subtype":"init","session_id":"c","model":"m","tools":["Read","Bash"],
            "mcp_servers":[{"name":"github","status":"connected"},{"name":"db","status":"failed"}],
            "permissionMode":"default","claude_code_version":"2.1.187","skills":["pdf"],"plugins":[{"name":"x","path":"/p"}],"agents":["reviewer"],"slash_commands":["a","b"]}),
        &mut st,
    );
    let env = evs
        .iter()
        .find_map(|e| {
            if let BridgeEvent::Env { detail } = e {
                Some(detail.clone())
            } else {
                None
            }
        })
        .expect("env");
    assert_eq!(env["version"], "2.1.187");
    assert_eq!(env["mcp"][1]["status"], "failed");
    assert_eq!(env["tools"], json!(["Read", "Bash"]));
    assert_eq!(env["plugins"], json!(["x"]));
    assert_eq!(env["slash_commands"], 2);
}

#[test]
fn result_says_how_the_turn_went() {
    let mut st = ParseState::new("s");
    let evs = parse_event(
        &json!({"type":"result","duration_ms":134000,"duration_api_ms":100000,"ttft_ms":1200,"num_turns":12,"stop_reason":"end_turn","is_error":false,
            "permission_denials":[{"tool_name":"Bash","tool_use_id":"t","tool_input":{}}],
            "total_cost_usd":0.5,"usage":{},"modelUsage":{"claude-opus-4-7":{"inputTokens":10,"outputTokens":20,"cacheReadInputTokens":30,"cacheCreationInputTokens":40,"webSearchRequests":3,"costUSD":0.5,"contextWindow":200000}}}),
        &mut st,
    );
    let ts = evs
        .iter()
        .find_map(|e| {
            if let BridgeEvent::TurnStats { detail } = e {
                Some(detail.clone())
            } else {
                None
            }
        })
        .expect("turn stats");
    assert_eq!(ts["duration_ms"], 134000);
    assert_eq!(ts["turns"], 12);
    assert_eq!(ts["denied"], json!(["Bash"]));
    assert_eq!(ts["models"][0]["web_searches"], 3);
    assert_eq!(
        BridgeEvent::TurnStats { detail: ts }.to_json()["type"],
        "turn_stats"
    );
}

#[test]
fn system_events_become_live_status() {
    let mut st = ParseState::new("s");
    let evs = parse_event(
        &json!({"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"retry_delay_ms":8000,"error_status":529,"error":"overloaded"}),
        &mut st,
    );
    let BridgeEvent::Live { kind, detail } = &evs[0] else {
        panic!("{evs:?}")
    };
    assert_eq!(kind, "retry");
    assert_eq!(detail["error"], "overloaded");
    assert_eq!(detail["attempt"], 2);
    let evs = parse_event(
        &json!({"type":"system","subtype":"status","status":"compacting"}),
        &mut st,
    );
    assert!(matches!(&evs[0], BridgeEvent::Live { kind, .. } if kind == "compacting"));
    let evs = parse_event(
        &json!({"type":"system","subtype":"status","status":null,"compact_result":"success"}),
        &mut st,
    );
    assert!(
        matches!(&evs[0], BridgeEvent::Live { kind, detail } if kind == "compacted" && detail["ok"] == true)
    );
    // thinking goes out in steps, not per delta
    assert_eq!(
        parse_event(
            &json!({"type":"system","subtype":"thinking_tokens","estimated_tokens":120}),
            &mut st
        )
        .len(),
        1
    );
    assert!(parse_event(
        &json!({"type":"system","subtype":"thinking_tokens","estimated_tokens":300}),
        &mut st
    )
    .is_empty());
    assert_eq!(
        parse_event(
            &json!({"type":"system","subtype":"thinking_tokens","estimated_tokens":700}),
            &mut st
        )
        .len(),
        1
    );
}

#[test]
fn result_says_how_full_the_context_is() {
    let mut st = ParseState::new("s");
    parse_event(
        &json!({"type":"system","subtype":"init","session_id":"c","model":"claude-opus-4-7","tools":[]}),
        &mut st,
    );
    parse_event(
        &json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_start","message":{"usage":{"input_tokens":1000,"cache_read_input_tokens":50000,"cache_creation_input_tokens":2000}}}}),
        &mut st,
    );
    // a sub-agent's request does not count
    parse_event(
        &json!({"type":"stream_event","parent_tool_use_id":"t1","event":{"type":"message_start","message":{"usage":{"input_tokens":9,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}}),
        &mut st,
    );
    parse_event(
        &json!({"type":"stream_event","parent_tool_use_id":null,"event":{"type":"message_delta","usage":{"output_tokens":3000}}}),
        &mut st,
    );
    let evs = parse_event(
        &json!({"type":"result","total_cost_usd":0.1,"usage":{},"modelUsage":{"claude-opus-4-7":{"contextWindow":200000}}}),
        &mut st,
    );
    assert!(
        evs.contains(&BridgeEvent::Context {
            used: 56000,
            window: 200000
        }),
        "{evs:?}"
    );
}

#[test]
fn init_says_how_the_account_is_billed() {
    let mut st = ParseState::new("s");
    let evs = parse_event(
        &json!({"type":"system","subtype":"init","session_id":"c","model":"m","tools":[],"apiKeySource":"none"}),
        &mut st,
    );
    assert!(evs.contains(&BridgeEvent::Usage {
        provider: "claude".into(),
        billing: Some("subscription".into()),
        plan: None,
        windows: json!([]),
    }));
    // without apiKeySource nothing is claimed
    let evs = parse_event(
        &json!({"type":"system","subtype":"init","session_id":"c","model":"m","tools":[]}),
        &mut st,
    );
    assert!(!evs.iter().any(|e| matches!(e, BridgeEvent::Usage { .. })));
}

#[test]
fn rate_limit_event_emits_a_usage_window() {
    let mut st = ParseState::new("s");
    let evs = parse_event(
        &json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","rateLimitType":"five_hour","utilization":0.9,"resetsAt":1764400000},"uuid":"u","session_id":"c"}),
        &mut st,
    );
    let BridgeEvent::Usage {
        provider, windows, ..
    } = &evs[0]
    else {
        panic!("expected usage, got {evs:?}")
    };
    assert_eq!(provider, "claude");
    assert_eq!(windows[0]["id"], "five_hour");
    assert_eq!(windows[0]["status"], "warning");
    assert_eq!(windows[0]["resets_at"], 1764400000000i64);
}

#[test]
fn build_command_is_faithful() {
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.model_name = Some("claude-opus-4-7".into());
    b.permission_mode = "acceptEdits".into();
    let c = b.build_command(None);
    assert_eq!(
        &c[..6],
        &[
            "claude",
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages"
        ]
    );
    assert!(c.windows(2).any(|w| w == ["--model", "claude-opus-4-7"]));
    assert!(c
        .windows(2)
        .any(|w| w == ["--permission-mode", "acceptEdits"]));
}

/// `--name` renames the CLI session. On a session of Fleetify's own
/// that keeps the CLI's name in step with the row's title. A
/// terminal-linked session is the user's: the name they gave it in
/// their terminal stays.
#[test]
fn build_command_names_only_a_session_that_is_fleetifys_own() {
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.claude_session_id = Some("c0ffee".into());
    b.session_title = Some("Fix the login page".into());
    let c = b.build_command(None);
    assert!(c.windows(2).any(|w| w == ["--name", "Fix the login page"]));

    b.keep_upstream = true;
    let c = b.build_command(None);
    assert!(!c.iter().any(|a| a == "--name"), "{c:?}");
    assert!(
        !c.iter().any(|a| a == "Fix the login page"),
        "the title is passed nowhere else: {c:?}"
    );
    // It is still the same turn on the same conversation.
    assert!(c.windows(2).any(|w| w == ["--resume", "c0ffee"]));
}

/// No MCP config can be mounted in a container — the stdio sidecars
/// are host `.exe` files and the in-process HTTP loopback lives on
/// 127.0.0.1, which inside a container is the container itself. With
/// no permission tool there is nothing to answer a prompt, so any
/// mode other than bypass would hang the turn rather than fail it.
#[test]
fn container_session_forces_permission_bypass() {
    for mode in ["default", "plan", "acceptEdits"] {
        let mut b = ClaudeBridge::new("s", "docker://abc123/work");
        b.permission_mode = mode.into();
        let c = b.build_command(None);
        assert!(
            c.iter().any(|a| a == "--dangerously-skip-permissions"),
            "mode {mode} did not force bypass: {c:?}"
        );
        assert!(
            !c.iter().any(|a| a == "--permission-mode"),
            "mode {mode} still emitted --permission-mode: {c:?}"
        );
    }
}

#[test]
fn local_session_keeps_its_permission_mode() {
    let mut b = ClaudeBridge::new("s", r"C:\proj");
    b.permission_mode = "plan".into();
    let c = b.build_command(None);
    assert!(c.windows(2).any(|w| w == ["--permission-mode", "plan"]));
    assert!(!c.iter().any(|a| a == "--dangerously-skip-permissions"));
}

#[test]
fn container_session_mounts_no_mcp_config() {
    let b = ClaudeBridge::new("s", "docker://abc123/work");
    // Even when a path is offered, container mode must not mount it.
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(
        !c.iter().any(|a| a.starts_with("--mcp-config")),
        "container session mounted an MCP config: {c:?}"
    );
    assert!(!c.iter().any(|a| a == "--permission-prompt-tool"), "{c:?}");
}

/// Disabling AskUserQuestion while pointing the model at an `ask_user`
/// tool that was never mounted is worse than doing neither: the model
/// is told to call something that does not exist AND has its builtin
/// taken away. Both halves must stay off together in a container.
#[test]
fn container_session_does_not_disable_ask_user_question() {
    let mut b = ClaudeBridge::new("s", "docker://abc123/work");
    b.ask_user_enabled = true;
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(!c.iter().any(|a| a == "--disallowedTools"), "{c:?}");
    assert!(!c.iter().any(|a| a == "AskUserQuestion"), "{c:?}");
}

#[test]
fn local_session_still_disables_ask_user_question() {
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.ask_user_enabled = true;
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(c
        .windows(2)
        .any(|w| w == ["--disallowedTools", "AskUserQuestion"]));
}

#[test]
fn local_session_still_mounts_the_mcp_config() {
    let b = ClaudeBridge::new("s", "/tmp/x");
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(c.iter().any(|a| a == "--mcp-config=/tmp/mcp.json"), "{c:?}");
}

#[test]
fn swap_resume_for_continue_replaces_resume_pair() {
    let cmd = vec![
        "claude".to_string(),
        "--resume".to_string(),
        "ghost-id".to_string(),
        "--model".to_string(),
        "claude-opus-4-8".to_string(),
        "hi".to_string(),
    ];
    let healed = swap_resume_for_continue(cmd);
    // --resume and its orphaned id are gone; --continue took their place.
    assert!(!healed.iter().any(|a| a == "--resume"));
    assert!(!healed.iter().any(|a| a == "ghost-id"));
    assert!(healed.iter().any(|a| a == "--continue"));
    // Surrounding args + order preserved.
    assert_eq!(healed.first().unwrap(), "claude");
    assert_eq!(healed.last().unwrap(), "hi");
    assert!(healed
        .windows(2)
        .any(|w| w == ["--model", "claude-opus-4-8"]));
}

#[test]
fn swap_resume_for_continue_noop_without_resume() {
    let cmd = vec![
        "claude".to_string(),
        "--continue".to_string(),
        "hi".to_string(),
    ];
    let out = swap_resume_for_continue(cmd.clone());
    assert_eq!(out, cmd);
}

#[test]
fn build_command_passes_mcp_config_path_through() {
    let b = ClaudeBridge::new("s", "/tmp/x");
    let c = b.build_command(Some("/tmp/mcp.json"));
    // `=` form prevents the claude CLI's variadic --mcp-config
    // <configs...> from slurping the trailing prompt as a second
    // MCP path. See the comment in build_command itself.
    assert!(c.iter().any(|a| a == "--mcp-config=/tmp/mcp.json"));
    assert!(
        !c.iter().any(|a| a == "--mcp-config"),
        "must NOT use space-separated form which slurps positional message"
    );
}

/// A staff bridge without sub-agents (the build without Fleet's) keeps its
/// constrained tool set and passes no `--agents`.
#[test]
fn build_command_staff_without_subagents_passes_no_agents() {
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.is_staff = true;
    let c = b.build_command(Some("/tmp/fleetify-mcp-test.json"));
    assert!(c.iter().any(|s| s == "--allowedTools"));
    assert!(!c.iter().any(|s| s == "--agents"));
}

#[test]
fn build_command_non_staff_has_no_tool_restriction() {
    let b = ClaudeBridge::new("s", "/tmp/x");
    let c = b.build_command(None);
    assert!(!c.iter().any(|s| s == "--allowedTools"));
    assert!(!c.iter().any(|s| s == "--agents"));
}

#[test]
fn permission_handler_in_default_mode_emits_prompt_tool_flag() {
    // With handler attached + default mode + an mcp config path,
    // the CLI gets `--permission-prompt-tool mcp__fleet_permission__permission_prompt`
    // so claude calls the fleet MCP instead of stalling on its
    // interactive prompt.
    let handler: super::super::permission::PermissionHandler =
        std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
    let b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(c.windows(2).any(|w| w
        == [
            "--permission-prompt-tool",
            "mcp__fleet_permission__permission_prompt"
        ]));
}

#[test]
fn no_handler_means_no_prompt_tool_flag() {
    // The flag must NOT appear when no handler is wired — claude
    // would otherwise fail with "MCP tool not found".
    let b = ClaudeBridge::new("s", "/tmp/x");
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(!c.iter().any(|a| a == "--permission-prompt-tool"));
}

#[test]
fn ask_user_enabled_disables_builtin_and_allowlists_ask_user() {
    // With ask_user_enabled + an mcp config path, the CLI must DISABLE the
    // built-in AskUserQuestion (it can't render headlessly in 2.1.x) and
    // the allow-list must include the model-facing ask_user MCP tool so it
    // doesn't hit a permission gate.
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.ask_user_enabled = true;
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(
        c.windows(2)
            .any(|w| w == ["--disallowedTools", "AskUserQuestion"]),
        "ask_user_enabled must disable the built-in AskUserQuestion"
    );
    assert!(
        c.iter().any(|a| a == "--append-system-prompt"),
        "must inject the ask_user usage instruction"
    );
    assert!(
        b.mcp_tool_names()
            .contains(&"mcp__fleet_permission__ask_user"),
        "ask_user tool must be allow-listed"
    );
}

#[test]
fn no_ask_user_leaves_builtin_ask_question_untouched() {
    let b = ClaudeBridge::new("s", "/tmp/x");
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(!c.iter().any(|a| a == "AskUserQuestion"));
    assert!(!b
        .mcp_tool_names()
        .contains(&"mcp__fleet_permission__ask_user"));
}

#[test]
fn permission_handler_in_accept_edits_mode_still_emits_prompt_tool_flag() {
    // acceptEdits auto-allows edits via the CLI's `--permission-mode`
    // flag, but the fleet_permission tool is STILL mounted so the
    // AskUserQuestion fallback path works (and non-edit tools can
    // round-trip through the renderer dialog).
    let handler: super::super::permission::PermissionHandler =
        std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
    let mut b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
    b.permission_mode = "acceptEdits".into();
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(c.iter().any(|a| a == "--permission-mode"));
    assert!(c.windows(2).any(|w| w
        == [
            "--permission-prompt-tool",
            "mcp__fleet_permission__permission_prompt"
        ]));
}

#[test]
fn permission_handler_in_bypass_mode_still_emits_prompt_tool_flag() {
    // Bypass auto-allows ordinary tools, but AskUserQuestion can't run
    // headlessly so the CLI falls back to fleet_permission for it.
    // Verified empirically that --dangerously-skip-permissions and
    // --permission-prompt-tool coexist; the tool is only hit for
    // AskUserQuestion under bypass.
    let handler: super::super::permission::PermissionHandler =
        std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
    let mut b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
    b.permission_mode = "bypassPermissions".into();
    let c = b.build_command(Some("/tmp/mcp.json"));
    assert!(c.iter().any(|a| a == "--dangerously-skip-permissions"));
    assert!(c.windows(2).any(|w| w
        == [
            "--permission-prompt-tool",
            "mcp__fleet_permission__permission_prompt"
        ]));
}

#[test]
fn build_mcp_config_splices_fleet_permission_in_default_mode() {
    let handler: super::super::permission::PermissionHandler =
        std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
    let b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
    let cfg = b.build_mcp_config().expect("mcp config must exist");
    let servers = cfg.get("mcpServers").and_then(|v| v.as_object()).unwrap();
    assert!(servers.contains_key("fleet_permission"));
}

#[test]
fn build_mcp_config_splices_fleet_permission_in_bypass_mode_too() {
    // fleet_permission is now mounted in ALL modes so the
    // AskUserQuestion fallback works under bypass.
    let handler: super::super::permission::PermissionHandler =
        std::sync::Arc::new(|_n, _i| Box::pin(async { false }));
    let mut b = ClaudeBridge::new("s", "/tmp/x").with_permission_handler(handler);
    b.permission_mode = "bypassPermissions".into();
    let cfg = b.build_mcp_config().expect("mcp config must exist");
    let servers = cfg.get("mcpServers").and_then(|v| v.as_object()).unwrap();
    assert!(servers.contains_key("fleet_permission"));
}

#[test]
fn mcp_tool_names_align_with_role_and_template() {
    // Non-staff baseline: memory + dispatch.
    let b = ClaudeBridge::new("s", "/tmp/x");
    let names = b.mcp_tool_names();
    assert!(names.contains(&"mcp__fleet_memory__recall"));
    assert!(names.contains(&"mcp__fleet_dispatch__dispatch_to_agent"));
    assert!(!names.contains(&"mcp__fleet_reveng__fetch_url"));

    // Staff: memory only.
    let mut s = ClaudeBridge::new("s", "/tmp/x");
    s.is_staff = true;
    let names = s.mcp_tool_names();
    assert!(names.contains(&"mcp__fleet_memory__recall"));
    assert!(!names.contains(&"mcp__fleet_dispatch__dispatch_to_agent"));
}

#[test]
fn effort_to_claude_maps_fleet_vocab() {
    assert_eq!(effort_to_claude("low", "claude-opus-4-8"), Some("low"));
    assert_eq!(
        effort_to_claude("extra_high", "claude-opus-4-8"),
        Some("xhigh")
    );
    assert_eq!(effort_to_claude("max", "claude-opus-4-8"), Some("max"));
    // ULTRA CODE (Fleetify-only top tier) maps to Claude's max reasoning.
    assert_eq!(
        effort_to_claude("ultra_code", "claude-opus-4-8"),
        Some("max")
    );
    // Sonnet lacks xhigh but Claude Code auto-falls-back, so we still pass it.
    assert_eq!(
        effort_to_claude("extra_high", "claude-sonnet-4-6"),
        Some("xhigh")
    );
    // Haiku has no effort lever.
    assert_eq!(effort_to_claude("high", "claude-haiku-4-5"), None);
    // Empty / unknown → omit the flag.
    assert_eq!(effort_to_claude("", "claude-opus-4-8"), None);
    assert_eq!(effort_to_claude("bogus", "claude-opus-4-8"), None);
}

#[test]
fn build_command_includes_effort_flag() {
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.model_name = Some("claude-opus-4-8".into());
    b.effort = "high".into();
    let c = b.build_command(None);
    assert!(c.windows(2).any(|w| w == ["--effort", "high"]));
}

#[test]
fn build_command_omits_effort_when_unset() {
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.model_name = Some("claude-opus-4-8".into());
    let c = b.build_command(None);
    assert!(!c.iter().any(|a| a == "--effort"));
}

#[test]
fn build_command_default_mode_names_default_mode() {
    // Without a flag, a `defaultMode` in the user's or the project's
    // Claude settings picks the mode, and can raise it. Default (and any
    // mode the bridge doesn't map) names `default` on the command line.
    for mode in ["default", "something-else"] {
        let mut b = ClaudeBridge::new("s", "/tmp/x");
        b.permission_mode = mode.into();
        let c = b.build_command(None);
        assert!(
            c.windows(2).any(|w| w == ["--permission-mode", "default"]),
            "{mode}: {c:?}"
        );
    }
}

#[test]
fn build_command_dont_ask_mode_names_dont_ask() {
    // Claude's own `dontAsk`: deny any tool its permission rules don't
    // allow, rather than ask.
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.permission_mode = "dontAsk".into();
    let c = b.build_command(None);
    assert!(
        c.windows(2).any(|w| w == ["--permission-mode", "dontAsk"]),
        "{c:?}"
    );
}

#[test]
fn build_command_plan_mode_sets_permission_mode_plan() {
    let mut b = ClaudeBridge::new("s", "/tmp/x");
    b.permission_mode = "plan".into();
    let c = b.build_command(None);
    assert!(c.windows(2).any(|w| w == ["--permission-mode", "plan"]));
}

/// Advertising a tool whose server never started is how the model ends
/// up calling something that cannot answer, and the failure reads as a
/// hallucinated tool rather than a missing mount. In a container none of
/// the fleet sidecars start — they resolve to host `.exe` paths — so the
/// names must not appear in --allowedTools either.
#[test]
fn staff_in_a_container_advertises_no_fleet_tools() {
    let mut b = ClaudeBridge::new("s1", "docker://abc123/work");
    b.is_staff = true;
    // Even when a config path IS handed in, the container branch drops
    // it — so the names must be dropped with it.
    let c = b.build_command(Some("/tmp/fleetify-mcp-test.json"));
    let idx = c
        .iter()
        .position(|s| s == "--allowedTools")
        .expect("--allowedTools");
    let names = &c[idx + 1];
    assert!(names.contains("Agent"), "names: {names}");
    assert!(
        !names.contains("mcp__fleet_"),
        "no fleet server is mounted in a container, so none may be advertised: {names}"
    );
    assert!(
        !c.iter().any(|a| a.starts_with("--mcp-config")),
        "a host mcp-config path must never reach a container turn"
    );
}
