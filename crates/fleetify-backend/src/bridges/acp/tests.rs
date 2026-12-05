use super::*;
use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader};

/// Smoke-test: client sends request, the "agent" responds, client
/// resolves the future with the parsed result.
#[tokio::test]
async fn call_resolves_with_agent_response() {
    // Build two duplex pipes — one for client→agent, one for agent→client.
    let (client_to_agent_r, client_to_agent_w) = duplex(4096);
    let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);

    let client = Arc::new(AcpClient::new());
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    // Fake agent: read one line, parse, write a matching response.
    let agent = tokio::spawn(async move {
        let mut reader = BufReader::new(client_to_agent_r);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let msg: Value = serde_json::from_str(line.trim()).unwrap();
        let id = msg["id"].as_i64().unwrap();
        assert_eq!(msg["method"], "initialize");
        let reply = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "protocolVersion": 1, "authMethods": [] }
        });
        let mut bytes = serde_json::to_vec(&reply).unwrap();
        bytes.push(b'\n');
        agent_to_client_w.write_all(&bytes).await.unwrap();
        agent_to_client_w.flush().await.unwrap();
    });

    let r = client.initialize(json!({})).await.unwrap();
    assert_eq!(r["protocolVersion"], 1);
    let _ = agent.await;
    client.shutdown().await;
}

/// A `session/update` that arrives BEFORE `on_session_update` is registered
/// (the cold_start race: an agent pushes `available_commands_update` right
/// after `session/new`, before the per-turn handler is wired) must be
/// buffered and replayed — not dropped — so the agent's slash commands reach
/// the UI.
#[tokio::test]
async fn session_update_before_handler_is_buffered_and_replayed() {
    let (_client_to_agent_r, client_to_agent_w) = duplex(4096);
    let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
    let client = Arc::new(AcpClient::new());
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    // Agent advertises commands while NO session_update handler is set yet.
    let notif = json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": { "update": {
            "sessionUpdate": "available_commands_update",
            "availableCommands": [{ "name": "review" }]
        } }
    });
    let mut bytes = serde_json::to_vec(&notif).unwrap();
    bytes.push(b'\n');
    agent_to_client_w.write_all(&bytes).await.unwrap();
    agent_to_client_w.flush().await.unwrap();
    // Let the read loop receive + buffer it.
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;

    // Registering the handler must replay the buffered notification.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(4);
    client
        .on_session_update(Arc::new(move |params: Value| {
            let tx = tx.clone();
            Box::pin(async move {
                let _ = tx.send(params).await;
            })
        }))
        .await;

    let got = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
        .await
        .expect("handler should be replayed")
        .expect("params present");
    assert_eq!(got["update"]["sessionUpdate"], "available_commands_update");
    client.shutdown().await;
}

/// Dropping the client must release the agent's stdin even while the
/// agent is still running (its stdout stays open). The read loop holds a
/// clone of the writer, so if it outlived the client the agent would
/// never see EOF and would sit idle for the rest of the app's life.
#[tokio::test]
async fn dropping_the_client_closes_the_agents_stdin() {
    use tokio::io::AsyncReadExt;
    let (mut client_to_agent_r, client_to_agent_w) = duplex(4096);
    // Held open for the whole test: the agent has NOT exited.
    let (_agent_to_client_w, agent_to_client_r) = duplex(4096);
    let client = AcpClient::new();
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    drop(client);

    let mut buf = [0u8; 1];
    let n = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        client_to_agent_r.read(&mut buf),
    )
    .await
    .expect("the agent's stdin is still open after the client was dropped")
    .unwrap();
    assert_eq!(n, 0, "expected EOF on the agent's stdin");
}

/// An agent started through `spawn_agent` dies with its handle. Its
/// stdout pipe reaches EOF only once the process is gone, which is what
/// the read below waits for.
#[cfg(unix)]
#[tokio::test]
async fn spawned_agent_is_stopped_when_its_handle_is_dropped() {
    use tokio::io::AsyncReadExt;
    let mut cmd = fleetify_core::process::tokio_command("sleep");
    cmd.arg("30").stdout(std::process::Stdio::piped());
    let mut child = spawn_agent(&mut cmd).unwrap();
    let mut stdout = child.stdout.take().unwrap();

    drop(child);

    let mut buf = [0u8; 1];
    let n = tokio::time::timeout(std::time::Duration::from_secs(5), stdout.read(&mut buf))
        .await
        .expect("the agent is still running after its handle was dropped")
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn a_file_request_outside_the_project_is_refused_by_path_not_by_prefix() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("app");
    let sibling = root.path().join("app-secrets");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::write(sibling.join(".env"), "KEY=1").unwrap();
    let p = project.to_string_lossy();

    assert!(resolve_in_project(&p, &project.join("src/main.rs").to_string_lossy()).is_ok());
    assert!(resolve_in_project(&p, "src/new_file.rs").is_ok());
    for outside in [
        sibling.join(".env").to_string_lossy().into_owned(),
        format!("{p}/../app-secrets/.env"),
        "/etc/hostname".to_string(),
    ] {
        assert!(resolve_in_project(&p, &outside).is_err(), "{outside}");
    }
}

/// A session without a project folder has no root to hold an agent's
/// file requests to: they are refused, and the client doesn't offer the
/// file system to the agent at all.
#[test]
fn without_a_project_the_file_system_is_off() {
    for path in ["/etc/hostname", "notes.txt", "~/.ssh/id_ed25519"] {
        assert!(resolve_in_project("", path).is_err(), "{path}");
    }
    assert_eq!(
        fs_capabilities(""),
        json!({ "fs": { "readTextFile": false, "writeTextFile": false } })
    );
    assert_eq!(
        fs_capabilities("/work/app"),
        json!({ "fs": { "readTextFile": true, "writeTextFile": true } })
    );
}

/// Regression: each `session/update` ran in its own task, so a burst of
/// text chunks could reach the handler out of order.
#[tokio::test]
async fn session_updates_reach_the_handler_in_the_order_sent() {
    let (_client_to_agent_r, client_to_agent_w) = duplex(1 << 16);
    let (mut agent_to_client_w, agent_to_client_r) = duplex(1 << 16);
    let client = AcpClient::new();
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();
    let seen = Arc::new(Mutex::new(Vec::<i64>::new()));
    let seen_h = seen.clone();
    client
        .on_session_update(Arc::new(move |params: Value| {
            let seen = seen_h.clone();
            Box::pin(async move {
                // Uneven work per update: a spawned task per update
                // would finish these out of order.
                let n = params["n"].as_i64().unwrap();
                if n % 3 == 0 {
                    tokio::task::yield_now().await;
                }
                seen.lock().await.push(n);
            })
        }))
        .await;

    let mut burst = Vec::new();
    for n in 0..50 {
        let msg = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"n": n}});
        burst.extend(serde_json::to_vec(&msg).unwrap());
        burst.push(b'\n');
    }
    agent_to_client_w.write_all(&burst).await.unwrap();
    agent_to_client_w.flush().await.unwrap();

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while seen.lock().await.len() < 50 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("all 50 updates handled");
    assert_eq!(*seen.lock().await, (0..50).collect::<Vec<_>>());
}

/// What `session/load` replays (Kilo streams every past message, thought
/// and tool call, captured 2026-11-30) is history Fleet already holds:
/// none of it may reach the next turn's handler. The state updates around
/// it still do.
#[tokio::test]
async fn a_replayed_transcript_is_not_handed_to_the_next_turn() {
    let (_client_to_agent_r, client_to_agent_w) = duplex(64 * 1024);
    let (mut agent_to_client_w, agent_to_client_r) = duplex(64 * 1024);
    let client = Arc::new(AcpClient::new());
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    // More history than the buffer holds, then the commands advertisement.
    let mut kinds: Vec<&str> = Vec::new();
    for _ in 0..40 {
        kinds.extend([
            "user_message_chunk",
            "agent_thought_chunk",
            "tool_call",
            "tool_call_update",
            "agent_message_chunk",
        ]);
    }
    kinds.push("available_commands_update");
    for kind in kinds {
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "update": { "sessionUpdate": kind } }
        });
        let mut bytes = serde_json::to_vec(&notif).unwrap();
        bytes.push(b'\n');
        agent_to_client_w.write_all(&bytes).await.unwrap();
    }
    agent_to_client_w.flush().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(512);
    client
        .on_session_update(Arc::new(move |params: Value| {
            let tx = tx.clone();
            Box::pin(async move {
                let _ = tx.send(params).await;
            })
        }))
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;

    let mut delivered = Vec::new();
    while let Ok(params) = rx.try_recv() {
        delivered.push(
            params["update"]["sessionUpdate"]
                .as_str()
                .unwrap_or("")
                .to_string(),
        );
    }
    assert_eq!(delivered, vec!["available_commands_update".to_string()]);
    client.shutdown().await;
}

/// EOF before a response arrives must fail the future, not hang.
#[tokio::test]
async fn call_fails_on_eof_before_response() {
    let (client_to_agent_r, client_to_agent_w) = duplex(4096);
    let (agent_to_client_w, agent_to_client_r) = duplex(4096);
    let client = Arc::new(AcpClient::new());
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    // Move BOTH agent-side halves into the spawned task so they
    // drop together → the client's reader sees EOF on the
    // agent_to_client pipe, which fails the pending future.
    let agent = tokio::spawn(async move {
        let mut reader = BufReader::new(client_to_agent_r);
        let mut line = String::new();
        let _ = reader.read_line(&mut line).await;
        drop(reader);
        drop(agent_to_client_w);
    });

    let err = client.initialize(json!({})).await.unwrap_err();
    assert!(format!("{err}").contains("ACP stream closed"));
    let _ = agent.await;
}

/// Inbound request from the agent gets dispatched to the registered
/// handler and the handler's result is written back as a response.
#[tokio::test]
async fn inbound_request_invokes_handler_and_writes_result() {
    let (client_to_agent_r, client_to_agent_w) = duplex(4096);
    let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
    let client = Arc::new(AcpClient::new());
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    client
        .on_permission_request(Arc::new(|_params: Value| {
            Box::pin(async move {
                Ok(json!({ "outcome": { "outcome": "selected", "optionId": "allow_once" } }))
            })
        }))
        .await;

    // Agent sends a session/request_permission request.
    let request = json!({
        "jsonrpc": "2.0",
        "id": 42,
        "method": "session/request_permission",
        "params": { "options": [], "sessionId": "s1", "toolCall": {} }
    });
    let mut req_bytes = serde_json::to_vec(&request).unwrap();
    req_bytes.push(b'\n');
    agent_to_client_w.write_all(&req_bytes).await.unwrap();
    agent_to_client_w.flush().await.unwrap();

    // Read the response written back by the client.
    let mut reader = BufReader::new(client_to_agent_r);
    let mut line = String::new();
    // Bounded wait so a regression hangs the test, not the suite.
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        reader.read_line(&mut line),
    )
    .await
    .expect("timed out waiting for response")
    .unwrap();
    let resp: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(resp["id"], 42);
    assert_eq!(resp["result"]["outcome"]["outcome"], "selected");
    client.shutdown().await;
}

/// A generic inbound request (an agent extension method like
/// `cursor/create_plan`) registered via `on_request` is dispatched to
/// that handler and its result is written back as the JSON-RPC response.
#[tokio::test]
async fn generic_inbound_request_invokes_registered_handler() {
    let (client_to_agent_r, client_to_agent_w) = duplex(4096);
    let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
    let client = Arc::new(AcpClient::new());
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    client
        .on_request(
            "cursor/create_plan",
            Arc::new(|_params: Value| {
                Box::pin(async move { Ok(json!({ "outcome": { "outcome": "accepted" } })) })
            }),
        )
        .await;

    let request = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "cursor/create_plan",
        "params": { "plan": "1. do the thing" }
    });
    let mut req_bytes = serde_json::to_vec(&request).unwrap();
    req_bytes.push(b'\n');
    agent_to_client_w.write_all(&req_bytes).await.unwrap();
    agent_to_client_w.flush().await.unwrap();

    let mut reader = BufReader::new(client_to_agent_r);
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        reader.read_line(&mut line),
    )
    .await
    .expect("timed out waiting for response")
    .unwrap();
    let resp: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(resp["id"], 7);
    assert_eq!(resp["result"]["outcome"]["outcome"], "accepted");
    client.shutdown().await;
}

/// Model discovery spawns the agent just for this probe. When the agent
/// refuses the session (signed out), the probe must still hang up, or
/// every discovery of a signed-out agent leaves one running.
#[tokio::test]
async fn a_refused_probe_still_closes_the_agents_stdin() {
    let (client_to_agent_r, client_to_agent_w) = duplex(4096);
    let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
    let client = Arc::new(AcpClient::new());
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    let agent = tokio::spawn(async move {
        let mut reader = BufReader::new(client_to_agent_r);
        let reply = |line: &str, body: Value| {
            let id = serde_json::from_str::<Value>(line).unwrap()["id"].clone();
            let mut msg = json!({ "jsonrpc": "2.0", "id": id });
            msg.as_object_mut()
                .unwrap()
                .extend(body.as_object().unwrap().clone());
            format!("{msg}\n")
        };
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap(); // initialize
        let out = reply(&line, json!({ "result": { "protocolVersion": 1 } }));
        agent_to_client_w.write_all(out.as_bytes()).await.unwrap();
        line.clear();
        reader.read_line(&mut line).await.unwrap(); // session/new
        let out = reply(
            &line,
            json!({ "error": { "code": -32000, "message": "Authentication required" } }),
        );
        agent_to_client_w.write_all(out.as_bytes()).await.unwrap();
        // Now the client must hang up: end of file on the agent's stdin.
        line.clear();
        let read = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            reader.read_line(&mut line),
        )
        .await;
        (read, agent_to_client_w)
    });

    let res = client
        .probe_session(json!({}), "/work", std::time::Duration::from_secs(5))
        .await;
    assert!(res.is_err(), "the agent refused the session");
    let (read, _still_open) = agent.await.unwrap();
    let n = read
        .expect("the probe left the agent's stdin open")
        .unwrap();
    assert_eq!(n, 0, "expected end of file, got more input");
}

/// A `session/new` that never gets an answer is bounded like
/// `initialize`: the probe gives up and hangs up instead of holding the
/// discovery request, and the agent, open for good.
#[tokio::test(start_paused = true)]
async fn a_probe_whose_session_never_opens_gives_up_and_hangs_up() {
    let (client_to_agent_r, client_to_agent_w) = duplex(4096);
    let (mut agent_to_client_w, agent_to_client_r) = duplex(4096);
    let client = Arc::new(AcpClient::new());
    client
        .attach(agent_to_client_r, client_to_agent_w)
        .await
        .unwrap();

    let agent = tokio::spawn(async move {
        let mut reader = BufReader::new(client_to_agent_r);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap(); // initialize
        let id = serde_json::from_str::<Value>(&line).unwrap()["id"].clone();
        let out = json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": 1 } });
        agent_to_client_w
            .write_all(format!("{out}\n").as_bytes())
            .await
            .unwrap();
        line.clear();
        reader.read_line(&mut line).await.unwrap(); // session/new, never answered
        line.clear();
        let n = reader.read_line(&mut line).await.unwrap();
        (n, agent_to_client_w)
    });

    let res = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        client.probe_session(json!({}), "/work", std::time::Duration::from_secs(5)),
    )
    .await
    .expect("the probe waited on session/new for good");
    let err = res.expect_err("session/new never answered");
    assert!(err.to_string().contains("session/new"), "{err}");
    let (n, _still_open) = agent.await.unwrap();
    assert_eq!(n, 0, "expected end of file on the agent's stdin");
}

#[test]
fn sign_in_errors_are_recognised_across_agents() {
    for msg in [
            // Grok / Kimi session/new, as cold_start formats it.
            "session/new failed: ACP error -32000: Authentication required — no auth method id provided",
            "Kimi authentication failed (ACP error -32000: Authentication required). Run `kimi` in a terminal and `/login` first.",
            // Cursor's documented wording, Copilot's, and Hermes' equivalent.
            "session/new failed: ACP error -32603: Not authenticated",
            "session/new failed: ACP error -32603: Internal error — Error: No authentication information found",
            "session/new failed: ACP error -32603: Internal error — No LLM provider configured. Run `hermes model` to select a provider.",
            // Grok's prompt-time expiry.
            "Grok prompt failed: ACP error -32000: Authentication required — your session has expired",
            // Cursor's own words when signed out (model discovery's probe).
            "ACP error -32000: Authentication required — Authentication required. Please run 'agent login' first, then call authenticate() with methodId 'cursor_login'.",
        ] {
            assert!(is_sign_in_error(msg), "{msg}");
        }
    // A different -32000 (Fleetify's own handler error) and plain failures
    // must NOT turn into a sign-in card, nor count as the agent saying
    // it's signed out.
    for msg in [
            "session/new failed: ACP error -32000: Invalid params",
            "Grok CLI not found. Install: …",
            "Cursor prompt failed: ACP error -32603: Internal error",
            // Kimi's own wrapper around a crash during `authenticate`.
            "Kimi authentication failed (ACP stream closed). Run `kimi` in a terminal and `/login` first.",
            // Look-alikes that signing in to the agent doesn't fix.
            "MCP server `linear` failed: OAuth required",
            "request failed: 407 Proxy Authentication Required",
        ] {
            assert!(!is_sign_in_error(msg), "{msg}");
        }
}

#[test]
fn format_acp_error_surfaces_data_details() {
    // Hermes' real shape: generic message, actionable text in data.details.
    let err = json!({
        "code": -32603,
        "message": "Internal error",
        "data": { "details": "No LLM provider configured. Run `hermes model` to select a provider." }
    });
    let s = format_acp_error(&err);
    assert!(s.contains("-32603"), "keeps the code: {s}");
    assert!(s.contains("Internal error"), "keeps the message: {s}");
    assert!(
        s.contains("No LLM provider configured. Run `hermes model` to select a provider."),
        "surfaces the actionable detail: {s}"
    );
}

#[test]
fn format_acp_error_falls_back_to_string_data() {
    // Some agents put a bare string in `data` instead of `data.details`.
    let s =
        format_acp_error(&json!({ "code": -32000, "message": "boom", "data": "extra context" }));
    assert_eq!(s, "ACP error -32000: boom — extra context");
}

#[test]
fn format_acp_error_without_detail_is_code_and_message() {
    let s = format_acp_error(&json!({ "code": -32601, "message": "Method not found" }));
    assert_eq!(s, "ACP error -32601: Method not found");
}

#[test]
fn format_acp_error_skips_detail_that_duplicates_message() {
    // No double-printing when details just echoes the message.
    let s = format_acp_error(&json!({ "code": 1, "message": "dup", "data": { "details": "dup" } }));
    assert_eq!(s, "ACP error 1: dup");
}

#[test]
fn format_acp_error_handles_empty_message_with_detail() {
    let s = format_acp_error(&json!({ "code": -32603, "data": { "details": "why it broke" } }));
    assert_eq!(s, "ACP error -32603 — why it broke");
}

#[test]
fn format_acp_error_surfaces_alternative_data_keys() {
    // Some agents put the cause under `data.error` / `data.reason`, not
    // `data.details`. Surface those too instead of dropping them.
    let s = format_acp_error(&json!({
        "code": -32603, "message": "Internal error",
        "data": { "error": "model not enabled for this account" }
    }));
    assert!(s.contains("-32603"), "keeps the code: {s}");
    assert!(
        s.contains("model not enabled for this account"),
        "surfaces data.error: {s}"
    );
    let r = format_acp_error(&json!({
        "code": -32000, "message": "bad", "data": { "reason": "rate limited" }
    }));
    assert_eq!(r, "ACP error -32000: bad — rate limited");
}

#[test]
fn format_acp_error_drops_unrecognised_object_data() {
    // An object with no known string key isn't dumped into chat (the full
    // raw error is logged for diagnosis instead).
    let s = format_acp_error(&json!({
        "code": -32603, "message": "Internal error", "data": { "trace_id": "abc123" }
    }));
    assert_eq!(s, "ACP error -32603: Internal error");
}
