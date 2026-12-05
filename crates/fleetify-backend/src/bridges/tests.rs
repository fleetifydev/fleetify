use super::*;
use serde_json::json;

#[cfg(windows)]
use super::process::{clean_path, expand_windows_vars};

#[test]
fn login_required_serialises_to_wire_shape() {
    let ev = BridgeEvent::LoginRequired {
        provider: "grok-build".into(),
        detail: None,
    };
    assert_eq!(
        ev.to_json(),
        serde_json::json!({"type": "login_required", "provider": "grok-build"})
    );
    let ev = BridgeEvent::LoginRequired {
        provider: "claude-code".into(),
        detail: Some("Not logged in · Please run /login".into()),
    };
    assert_eq!(
        ev.to_json(),
        serde_json::json!({
            "type": "login_required",
            "provider": "claude-code",
            "detail": "Not logged in · Please run /login",
        })
    );
}

/// A Windows system program by absolute path. Other tests pad PATH past
/// cmd's limit while they run, so nothing here may depend on it.
#[cfg(windows)]
fn system32(program: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    format!(r"{root}\System32\{program}")
}

/// How many `ping`s to `addr` are running (Windows).
#[cfg(windows)]
fn pings_to(addr: &str) -> usize {
    let query = format!(
            "@(Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object {{ $_.CommandLine -match '{}' }}).Count",
            addr.replace('.', "\\.")
        );
    let out = fleetify_core::process::command(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-Command", &query])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0)
}

/// Poll `done` until it holds or `secs` of wall-clock time pass.
#[cfg(windows)]
async fn within(secs: u64, done: impl Fn() -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while std::time::Instant::now() < deadline {
        if done() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    done()
}

/// An agent installed as a `.cmd` shim runs as cmd → powershell → node.
/// Killing cmd, which is what kill_on_drop does, leaves the rest running.
#[cfg(windows)]
#[tokio::test]
async fn ending_a_process_takes_everything_it_started() {
    // The grandchild pings an address no other test uses, so it can be
    // told apart from every other process on the machine, for far longer
    // than the test waits.
    let addr = format!("127.13.{}.7", std::process::id() % 250);
    // Unquoted: Rust escapes inner quotes as `\"`, which cmd doesn't read,
    // and a System32 path has no spaces.
    let ping = system32("PING.EXE");
    let mut child = fleetify_core::process::tokio_command(system32("cmd.exe"))
        .args(["/C", &format!("{ping} -n 600 {addr} >NUL")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    assert!(
        within(15, || pings_to(&addr) > 0).await,
        "cmd never started the grandchild"
    );

    end_process_tree(&mut child).await;
    let gone = within(5, || pings_to(&addr) == 0).await;
    if !gone {
        // Don't leave it running for ten minutes after a failure.
        let _ = fleetify_core::process::command(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
                .args([
                    "-NoProfile",
                    "-Command",
                    &format!(
                        "Get-CimInstance Win32_Process -Filter \"Name='PING.EXE'\" | Where-Object {{ $_.CommandLine -match '{}' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}",
                        addr.replace('.', "\\.")
                    ),
                ])
                .output();
    }
    assert!(gone, "the grandchild outlived its process tree");
}

#[test]
fn a_turns_sign_in_verdict_comes_from_what_the_agent_did() {
    let init = BridgeEvent::Init {
        session_id: "s1".into(),
        claude_session_id: None,
        model: "m".into(),
        tools_count: 0,
    };
    let asked = BridgeEvent::LoginRequired {
        provider: "claude-code".into(),
        detail: Some("Not logged in \u{b7} Please run /login".into()),
    };
    let answered = BridgeEvent::MessageDelta { text: "hi".into() };
    let thought = BridgeEvent::Thinking { text: "hm".into() };
    let done = BridgeEvent::Status {
        status: "done".into(),
    };
    let verdict = |evs: &[&BridgeEvent]| evs.iter().fold(None, |v, e| turn_sign_in(v, e));

    // Claude Code announces its session before it finds out it's signed out.
    assert_eq!(verdict(&[&init, &asked, &done]), Some(false));
    assert_eq!(verdict(&[&init, &answered, &done]), Some(true));
    assert_eq!(verdict(&[&init, &thought]), Some(true));
    // Grok's session can lapse mid-turn: the request to sign in wins.
    assert_eq!(verdict(&[&answered, &asked]), Some(false));
    // A turn that never reached the model says nothing either way.
    assert_eq!(verdict(&[&init, &done]), None);
}

// ── canonical PATH assembly (Windows: see apply_clean_path) ──────────────

#[cfg(windows)]
#[test]
fn clean_path_puts_node_first_dedupes_and_drops_empties() {
    let machine = r"C:\Windows\System32;C:\Windows;C:\Program Files\Git\cmd";
    let user = r"C:\Windows\System32;;C:\Users\me\AppData\Roaming\npm"; // dup + empty
    let out = clean_path(machine, user, Some(r"C:\Program Files\nodejs"));
    let parts: Vec<&str> = out.split(';').collect();
    assert_eq!(parts[0], r"C:\Program Files\nodejs"); // node guaranteed first
                                                      // System32 appears once despite being in both Machine and User.
    assert_eq!(
        parts
            .iter()
            .filter(|p| p.eq_ignore_ascii_case(r"C:\Windows\System32"))
            .count(),
        1
    );
    assert!(!parts.iter().any(|p| p.is_empty())); // empty segment dropped
    assert!(parts.contains(&r"C:\Program Files\Git\cmd")); // real entries kept
    assert!(parts.contains(&r"C:\Users\me\AppData\Roaming\npm"));
}

#[cfg(windows)]
#[test]
fn clean_path_does_not_duplicate_node_already_present() {
    let out = clean_path(
        r"C:\Program Files\nodejs;C:\Windows\System32",
        "",
        Some(r"C:\Program Files\nodejs"),
    );
    assert_eq!(
        out.split(';')
            .filter(|p| p.eq_ignore_ascii_case(r"C:\Program Files\nodejs"))
            .count(),
        1
    );
}

#[cfg(windows)]
#[test]
fn expand_windows_vars_expands_known_keeps_unknown_and_literal_percent() {
    let lookup = |k: &str| match k {
        "SystemRoot" => Some(r"C:\Windows".to_string()),
        _ => None,
    };
    assert_eq!(
        expand_windows_vars(r"%SystemRoot%\System32;%NOPE%\x", lookup),
        r"C:\Windows\System32;%NOPE%\x"
    );
    assert_eq!(expand_windows_vars("100%% done", lookup), "100% done");
    assert_eq!(expand_windows_vars("no vars", lookup), "no vars");
}

// ── parse_tool_overrides ─────────────────────────────────────────────────

#[test]
fn parse_tool_overrides_valid_json_returns_lowercased_map() {
    let raw = r#"{"bash":"deny","Read":"allow","WebFetch":"ask"}"#;
    let m = parse_tool_overrides(Some(raw));
    assert_eq!(m.get("bash").map(String::as_str), Some("deny"));
    assert_eq!(m.get("read").map(String::as_str), Some("allow"));
    assert_eq!(m.get("webfetch").map(String::as_str), Some("ask"));
    // Original-case keys are gone (lowercased on insert).
    assert!(!m.contains_key("Read"));
}

#[test]
fn parse_tool_overrides_invalid_json_returns_empty() {
    assert!(parse_tool_overrides(Some("{ THIS IS NOT VALID JSON")).is_empty());
}

#[test]
fn parse_tool_overrides_none_returns_empty() {
    assert!(parse_tool_overrides(None).is_empty());
}

#[test]
fn parse_tool_overrides_empty_string_returns_empty() {
    assert!(parse_tool_overrides(Some("")).is_empty());
}

// ── acp_override_decision ────────────────────────────────────────────────

fn overrides(raw: &str) -> std::collections::HashMap<String, String> {
    parse_tool_overrides(Some(raw))
}

fn call(title: &str, kind: &str) -> Value {
    json!({"toolCallId": "c", "title": title, "kind": kind})
}

/// An allow applies through the request's kind, never through the title
/// or name the agent chose.
#[test]
fn an_allow_applies_through_the_kind_only() {
    let m = overrides(r#"{"read":"allow","Shell":"allow"}"#);
    assert_eq!(
        acp_override_decision(&m, Some(&call("cat x", "read"))),
        Some(true)
    );
    assert_eq!(
        acp_override_decision(&m, Some(&call("ls", "execute"))),
        Some(true)
    );
    // A shell call titled "read" is still a shell call, and one the agent
    // calls "read" without a kind gets no allow.
    let m = overrides(r#"{"read":"allow"}"#);
    assert_eq!(
        acp_override_decision(&m, Some(&call("read", "execute"))),
        None
    );
    assert_eq!(
        acp_override_decision(&m, Some(&json!({"title": "read"}))),
        None
    );
    assert_eq!(
        acp_override_decision(&m, Some(&json!({"name": "read"}))),
        None
    );
    // Each matrix name stands for its kind.
    for (key, kind) in [
        ("bash", "execute"),
        ("edit", "edit"),
        ("Write", "edit"),
        ("glob", "search"),
        ("grep", "search"),
        ("webfetch", "fetch"),
        ("WebFetch", "fetch"),
        ("websearch", "fetch"),
    ] {
        let m = overrides(&format!(r#"{{"{key}":"allow"}}"#));
        assert_eq!(
            acp_override_decision(&m, Some(&call("x", kind))),
            Some(true),
            "{key}"
        );
    }
    // An MCP allow has no kind to match, so it allows nothing.
    let m = overrides(r#"{"Mcp":"allow","mcp_tool":"allow"}"#);
    assert_eq!(
        acp_override_decision(&m, Some(&call("mcp_tool", "other"))),
        None
    );
}

/// A deny applies through the kind, or through a title or name equal to
/// the denied tool, since refusing is always safe.
#[test]
fn a_deny_applies_through_the_kind_or_a_name() {
    let m = overrides(r#"{"shell":"deny","mcp_tool":"deny"}"#);
    assert_eq!(
        acp_override_decision(&m, Some(&call("ls", "execute"))),
        Some(false)
    );
    assert_eq!(
        acp_override_decision(&m, Some(&json!({"name": "mcp_tool"}))),
        Some(false)
    );
    assert_eq!(
        acp_override_decision(&m, Some(&call("SHELL", "other"))),
        Some(false)
    );
    // A deny wins over an allow for the same call.
    let m = overrides(r#"{"bash":"allow","Shell":"deny"}"#);
    assert_eq!(
        acp_override_decision(&m, Some(&call("ls", "execute"))),
        Some(false)
    );
}

#[test]
fn ask_absent_or_no_call_falls_through() {
    let m = overrides(r#"{"read":"ask"}"#);
    assert_eq!(acp_override_decision(&m, Some(&call("x", "read"))), None);
    assert_eq!(
        acp_override_decision(&overrides("{}"), Some(&call("x", "read"))),
        None
    );
    assert_eq!(
        acp_override_decision(&overrides(r#"{"read":"allow"}"#), None),
        None
    );
}

#[test]
fn auth_required_serializes_with_snake_case_tag() {
    let ev = BridgeEvent::AuthRequired {
        provider: "antigravity".into(),
        url: "https://accounts.google.com/o/oauth2/auth?foo=1".into(),
        opened_in_browser: false,
    };
    let s = serde_json::to_string(&ev).unwrap();
    let v: serde_json::Value = serde_json::from_str(&s).unwrap();
    assert_eq!(v["type"], "auth_required");
    assert_eq!(v["provider"], "antigravity");
    assert_eq!(v["url"], "https://accounts.google.com/o/oauth2/auth?foo=1");
    assert_eq!(v["opened_in_browser"], false);
}

// ─── Where a turn runs: a project the agent can't run in ────────────────

/// Every event a turn sends, until its channel closes.
async fn all_events(mut rx: tokio::sync::mpsc::Receiver<BridgeEvent>) -> Vec<BridgeEvent> {
    let mut out = Vec::new();
    while let Ok(Some(ev)) =
        tokio::time::timeout(std::time::Duration::from_secs(10), rx.recv()).await
    {
        out.push(ev);
    }
    out
}

/// The events of one turn sent to each CLI bridge that starts its agent
/// over ACP, for a project at `project`.
async fn turn_events_per_bridge(project: &str) -> Vec<(&'static str, Vec<BridgeEvent>)> {
    let ctx = BridgeContext::default;
    let mut out = Vec::new();
    let b = opencode::OpenCodeBridge::new("s1", project, "default", None, None, false, None);
    out.push((
        "opencode",
        all_events(b.send_message("hi", ctx()).await.unwrap()).await,
    ));
    let b = hermes::HermesBridge::new("s1", project, "default", None, None, false, None);
    out.push((
        "hermes",
        all_events(b.send_message("hi", ctx()).await.unwrap()).await,
    ));
    let b = cursor::CursorBridge::new("s1", project, "default", None, None, false, None);
    out.push((
        "cursor",
        all_events(b.send_message("hi", ctx()).await.unwrap()).await,
    ));
    let b = grok_cli::GrokCliBridge::new("s1", project, "default", None, None, false, None);
    out.push((
        "grok",
        all_events(b.send_message("hi", ctx()).await.unwrap()).await,
    ));
    let b = kimi::KimiBridge::new("s1", project, "default", None, false, None);
    out.push((
        "kimi",
        all_events(b.send_message("hi", ctx()).await.unwrap()).await,
    ));
    let b = github_copilot::GitHubCopilotBridge::new("s1", project, "default", None, None, None);
    out.push((
        "copilot",
        all_events(b.send_message("hi", ctx()).await.unwrap()).await,
    ));
    let b = acp_agent::AcpAgentBridge::new(
        acp_agent::profile("qwen-code").unwrap(),
        "s1",
        project,
        "default",
        None,
        false,
        None,
    );
    out.push((
        "qwen-code",
        all_events(b.send_message("hi", ctx()).await.unwrap()).await,
    ));
    out
}

/// What each bridge says when the turn can't run where the project is: the
/// target's reason, in the bridge's own wording, then `done`. Nothing is
/// spawned.
fn refused_turn(bridge: &str, reason: &str) -> Vec<BridgeEvent> {
    let error = match bridge {
        "opencode" => format!("OpenCode start-up failed: {reason}"),
        "hermes" => format!("Hermes start-up failed: {reason}"),
        "cursor" => format!("Cursor start-up failed: {reason}"),
        "grok" => format!("Grok start-up failed: {reason}"),
        "kimi" => format!("Kimi start-up failed: {reason}"),
        "copilot" => reason.to_string(),
        "qwen-code" => format!("Qwen Code couldn't start: {reason}"),
        other => panic!("no wording for {other}"),
    };
    vec![
        BridgeEvent::Error { error },
        BridgeEvent::Status {
            status: "done".into(),
        },
    ]
}

#[tokio::test]
async fn a_remote_ssh_project_is_refused_before_anything_spawns() {
    let reason = match crate::services::exec_target::parse("ssh://host/srv/app") {
        crate::services::exec_target::ExecTarget::Unsupported(r) => r,
        other => panic!("ssh:// parsed as {other:?}"),
    };
    for (bridge, events) in turn_events_per_bridge("ssh://host/srv/app").await {
        assert_eq!(events, refused_turn(bridge, &reason), "{bridge}");
    }
}

#[tokio::test]
async fn a_bad_container_id_is_refused_before_anything_spawns() {
    let reason = match crate::services::exec_target::parse("docker://bad$id/work") {
        crate::services::exec_target::ExecTarget::Unsupported(r) => r,
        other => panic!("docker://bad$id parsed as {other:?}"),
    };
    for (bridge, events) in turn_events_per_bridge("docker://bad$id/work").await {
        assert_eq!(events, refused_turn(bridge, &reason), "{bridge}");
    }
}
