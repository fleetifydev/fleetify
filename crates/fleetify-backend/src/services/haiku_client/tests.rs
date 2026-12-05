use super::streaming::parse_stream_delta;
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
