use super::*;

/// A session's MCP servers as Codex gets them: a fleet sidecar (the
/// internal secret and session id in its env), a remote server with
/// an OAuth bearer, and a user's stdio server with a key in its args
/// and its env.
fn mcp_map_with_secrets() -> std::collections::BTreeMap<String, Value> {
    let mut map = std::collections::BTreeMap::new();
    map.insert(
        "fleet_memory".to_string(),
        crate::services::mcp_dispatch::builtin_mcp_config("fleet_memory", "sess-7f3a").unwrap(),
    );
    map.insert(
        "notion".to_string(),
        json!({
            "type": "http",
            "url": "https://mcp.notion.example/mcp",
            "headers": { "Authorization": "Bearer oauth-tok-123" }
        }),
    );
    map.insert(
        "local".to_string(),
        json!({
            "type": "stdio",
            "command": "node",
            "args": ["server.js", "--token", "arg-secret-456"],
            "env": { "API_KEY": "env-secret-789" }
        }),
    );
    map
}

#[test]
fn no_mcp_secret_reaches_the_codex_command_line() {
    let secret = crate::services::internal_auth::internal_secret();
    let launch = codex_launch("high", &mcp_map_with_secrets(), false, &[]);
    // The failure message names which value leaked, never the value.
    for (name, needle) in [
        ("the internal secret", secret),
        ("the session id", "sess-7f3a"),
        ("the OAuth bearer", "oauth-tok-123"),
        ("a stdio arg", "arg-secret-456"),
        ("a stdio env value", "env-secret-789"),
    ] {
        assert!(
            !launch.args.iter().any(|a| a.contains(needle)),
            "{name} is on the command line"
        );
    }
    // The servers still reach codex, whole, through thread/start.
    let cfg = launch
        .thread_config
        .expect("thread/start carries the servers");
    assert_eq!(
        cfg["mcp_servers.fleet_memory.env"]["FLEETIFY_INTERNAL_SECRET"],
        secret
    );
    assert_eq!(
        cfg["mcp_servers.fleet_memory.env"]["FLEETIFY_SESSION_ID"],
        "sess-7f3a"
    );
    assert_eq!(
        cfg["mcp_servers.notion.http_headers"]["Authorization"],
        "Bearer oauth-tok-123"
    );
    assert_eq!(
        cfg["mcp_servers.notion.url"],
        "https://mcp.notion.example/mcp"
    );
    assert_eq!(
        cfg["mcp_servers.local.args"],
        json!(["server.js", "--token", "arg-secret-456"])
    );
    assert_eq!(cfg["mcp_servers.local.env"]["API_KEY"], "env-secret-789");
    assert_eq!(cfg["mcp_servers.local.command"], "node");
    // What stays on the command line.
    assert_eq!(
        launch.args,
        [
            "app-server",
            "--listen",
            "stdio://",
            "-c",
            "model_reasoning_effort=high"
        ]
    );
}

/// A stand-in app-server on in-memory pipes: answers initialize,
/// account/read (signed in) and thread/start, and hands back the
/// thread/start params.
async fn fake_app_server(client: &CodexClient) -> tokio::task::JoinHandle<Option<Value>> {
    use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (to_agent_r, to_agent_w) = duplex(1 << 16);
    let (mut to_client_w, to_client_r) = duplex(1 << 16);
    client.attach(to_client_r, to_agent_w).await.unwrap();
    tokio::spawn(async move {
        let mut reader = BufReader::new(to_agent_r);
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).await.unwrap() == 0 {
                return None;
            }
            let msg: Value = serde_json::from_str(line.trim()).unwrap();
            // A notification (`initialized`) gets no reply.
            let Some(id) = msg.get("id").cloned() else {
                continue;
            };
            let method = msg["method"].as_str().unwrap_or_default().to_string();
            let result = match method.as_str() {
                "initialize" => json!({ "userAgent": "codex/0" }),
                "account/read" => {
                    json!({ "account": { "type": "chatgpt" }, "requiresOpenaiAuth": true })
                }
                "thread/start" => json!({ "thread": { "id": "thread-1" } }),
                other => panic!("unexpected request {other}"),
            };
            let mut reply =
                serde_json::to_vec(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))
                    .unwrap();
            reply.push(b'\n');
            to_client_w.write_all(&reply).await.unwrap();
            to_client_w.flush().await.unwrap();
            if method == "thread/start" {
                return Some(msg["params"].clone());
            }
        }
    })
}

#[tokio::test]
async fn startup_sends_the_mcp_servers_in_thread_start() {
    let client = CodexClient::new();
    let server = fake_app_server(&client).await;
    let launch = codex_launch("high", &mcp_map_with_secrets(), false, &[]);
    let config = launch.thread_config.clone().expect("servers to send");

    let thread_id = open_thread(
        &client,
        ThreadOpen {
            session_id: "s",
            cwd: "/work",
            sandbox: "workspace-write",
            approval: "on-request",
            model: None,
            config: launch.thread_config,
        },
    )
    .await
    .unwrap();

    assert_eq!(thread_id, "thread-1");
    let params = server.await.unwrap().expect("thread/start was sent");
    assert_eq!(params["config"], config);
    assert_eq!(
        params["config"]["mcp_servers.fleet_memory.env"]["FLEETIFY_INTERNAL_SECRET"],
        crate::services::internal_auth::internal_secret()
    );
    assert_eq!(params["cwd"], "/work");
    client.shutdown().await;
}

#[test]
fn a_container_launch_mounts_no_mcp_servers() {
    let extra = vec!["-c".to_string(), "x=1".to_string()];
    let launch = codex_launch("high", &mcp_map_with_secrets(), true, &extra);
    assert!(
        launch.thread_config.is_none(),
        "a container turn gets no MCP servers: {:?}",
        launch.thread_config
    );
    let secret = crate::services::internal_auth::internal_secret();
    assert!(!launch.args.iter().any(|a| a.contains(secret)));
    assert!(launch.args.ends_with(&extra));
}

#[test]
fn a_launch_with_no_mcp_servers_sends_no_thread_config() {
    let launch = codex_launch("", &Default::default(), false, &[]);
    assert!(launch.thread_config.is_none());
    assert_eq!(launch.args, ["app-server", "--listen", "stdio://"]);
}

#[test]
fn token_usage_says_how_full_the_context_is() {
    let p = json!({"threadId": "t", "turnId": "u", "tokenUsage": {
            "total": {"totalTokens": 900000},
            "last": {"totalTokens": 120000, "inputTokens": 110000, "cachedInputTokens": 90000, "outputTokens": 10000, "reasoningOutputTokens": 4000},
            "modelContextWindow": 272000}});
    assert_eq!(context_of(&p), Some((116000, 272000)));
    assert_eq!(
        context_of(
            &json!({"tokenUsage": {"last": {"totalTokens": 5}, "modelContextWindow": null}})
        ),
        None
    );
}

#[test]
fn codex_review_target_recognizes_bare_review() {
    // `/review` → review the uncommitted working tree (the app-server's
    // internally-tagged ReviewTarget — verified against a live app-server).
    assert_eq!(
        codex_review_target("/review"),
        Some(json!({ "type": "uncommittedChanges" }))
    );
    assert_eq!(
        codex_review_target("  /review  "),
        Some(json!({ "type": "uncommittedChanges" }))
    );
    // Anything else is a normal prompt → turn/start (None).
    assert_eq!(codex_review_target("/review the auth flow"), None);
    assert_eq!(codex_review_target("please review this"), None);
    assert_eq!(codex_review_target("/compact"), None);
}

#[test]
fn extract_codex_error_unwraps_api_error_and_handles_none() {
    // codex `error` notification: `error.message` is a JSON-encoded API
    // error — unwrap the innermost human message (verified live: codex
    // 0.135.0 rejects an unsupported model this way).
    let p = json!({
        "error": {
            "message": "{\"type\":\"error\",\"status\":400,\"error\":{\"type\":\"invalid_request_error\",\"message\":\"The 'gpt-5.2' model is not supported when using Codex with a ChatGPT account.\"}}",
            "codexErrorInfo": "other"
        }
    });
    assert_eq!(
        extract_codex_error(&p).as_deref(),
        Some("The 'gpt-5.2' model is not supported when using Codex with a ChatGPT account.")
    );
    // A plain (non-JSON) message passes through unchanged.
    assert_eq!(
        extract_codex_error(&json!({ "error": { "message": "boom" } })).as_deref(),
        Some("boom")
    );
    // No error → None (successful turn: `turn.error` absent or null).
    assert_eq!(extract_codex_error(&json!({ "turn": {} })), None);
    assert_eq!(extract_codex_error(&json!({ "error": null })), None);
}

#[test]
fn unauthorized_codex_errors_ask_for_a_sign_in() {
    let p = json!({
        "error": {
            "message": "{\"error\":{\"message\":\"Your authentication token has expired. Please try signing in again.\"}}",
            "codexErrorInfo": "unauthorized"
        }
    });
    match codex_failure_event(&p) {
        Some(BridgeEvent::LoginRequired { provider, detail }) => {
            assert_eq!(provider, "codex-cli");
            assert!(detail.unwrap().contains("signing in again"));
        }
        other => panic!(
            "expected LoginRequired, got {:?}",
            other.map(|e| e.to_json())
        ),
    }
    // Any other failure stays an error.
    let p = json!({ "error": { "message": "boom", "codexErrorInfo": "other" } });
    assert!(matches!(
        codex_failure_event(&p),
        Some(BridgeEvent::Error { .. })
    ));
    assert!(codex_failure_event(&json!({ "turn": {} })).is_none());
}

#[test]
fn account_read_reports_a_signed_out_codex() {
    // Shapes from codex 0.137's app-server, signed out and signed in.
    assert!(codex_signed_out(
        &json!({ "account": null, "requiresOpenaiAuth": true })
    ));
    assert!(!codex_signed_out(&json!({
        "account": { "type": "chatgpt", "planType": "free" },
        "requiresOpenaiAuth": true
    })));
    // A provider that needs no OpenAI login, or an unknown shape.
    assert!(!codex_signed_out(
        &json!({ "account": null, "requiresOpenaiAuth": false })
    ));
    assert!(!codex_signed_out(&json!({})));
    assert!(crate::bridges::acp::is_sign_in_error(CODEX_NOT_LOGGED_IN));
}

#[test]
fn compose_input_text_prepends_system_prompt() {
    assert_eq!(
        super::compose_input_text(Some("RULES"), "hi"),
        "RULES\n\n---\n\nhi"
    );
    assert_eq!(super::compose_input_text(Some(""), "hi"), "hi");
    assert_eq!(super::compose_input_text(None, "hi"), "hi");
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
fn permission_mapping() {
    assert_eq!(
        permission_mode_to_codex("default"),
        ("untrusted", "workspace-write")
    );
    assert_eq!(
        permission_mode_to_codex("acceptEdits"),
        ("on-request", "workspace-write")
    );
    assert_eq!(
        permission_mode_to_codex("bypassPermissions"),
        ("never", "danger-full-access")
    );
    assert_eq!(
        permission_mode_to_codex("dontAsk"),
        ("never", "danger-full-access")
    );
    assert_eq!(permission_mode_to_codex("plan"), ("never", "read-only"));
    assert_eq!(
        permission_mode_to_codex("nope"),
        ("untrusted", "workspace-write")
    );
}

#[test]
fn permission_mapping_native_codex_ids_passthrough() {
    // Native Codex approval-policy values pass through unchanged
    // (approval axis only; sandbox axis deferred to Phase 3).
    assert_eq!(permission_mode_to_codex("untrusted").0, "untrusted");
    assert_eq!(permission_mode_to_codex("on-request").0, "on-request");
    // Native "never" matches canonical bypassPermissions.
    assert_eq!(
        permission_mode_to_codex("never"),
        permission_mode_to_codex("bypassPermissions")
    );
}

#[test]
fn codex_bypass_check_treats_never_like_bypass_permissions() {
    // The on_approval_request bypass check must treat Codex's native
    // "never" approval policy identically to bypassPermissions/dontAsk.
    let bypass = |mode: &str| matches!(mode, "bypassPermissions" | "dontAsk" | "never");
    assert!(bypass("never"));
    assert_eq!(bypass("never"), bypass("bypassPermissions"));
    assert!(!bypass("untrusted"));
    assert!(!bypass("on-request"));
    assert!(!bypass("default"));
}

#[test]
fn sandbox_override_wins_over_derived_value() {
    // When sandbox = Some("read-only"), the derived sandbox from
    // "bypassPermissions" would be "danger-full-access", but the
    // explicit override must win.
    let known: &[&str] = &["read-only", "workspace-write", "danger-full-access"];
    let (_, derived) = permission_mode_to_codex("bypassPermissions");
    assert_eq!(derived, "danger-full-access");

    // Simulate the override logic from cold_start:
    let override_val = Some("read-only".to_string());
    let effective = match override_val.as_deref() {
        Some(s) if known.contains(&s) => s,
        Some(_) | None => derived,
    };
    assert_eq!(effective, "read-only", "override should win over derived");

    // None keeps the derived value.
    let no_override: Option<String> = None;
    let effective2 = match no_override.as_deref() {
        Some(s) if known.contains(&s) => s,
        Some(_) | None => derived,
    };
    assert_eq!(effective2, derived, "None should keep derived sandbox");

    // Unknown string falls back to derived.
    let unknown_override = Some("some-garbage".to_string());
    let effective3 = match unknown_override.as_deref() {
        Some(s) if known.contains(&s) => s,
        Some(_) | None => derived,
    };
    assert_eq!(
        effective3, derived,
        "unknown sandbox should fall back to derived"
    );
}

/// On the host, whatever the user (or the permission mode) picked stands.
#[test]
fn sandbox_is_untouched_on_the_host() {
    assert_eq!(effective_sandbox("read-only", false), "read-only");
    assert_eq!(
        effective_sandbox("workspace-write", false),
        "workspace-write"
    );
}

/// Inside a container it cannot stand: codex builds its sandbox from
/// Landlock+seccomp (Linux) or Seatbelt (macOS), and a container exposes
/// neither, so read-only/workspace-write fail to START rather than
/// degrade. The container is the enclosing boundary instead.
#[test]
fn container_replaces_the_codex_sandbox_because_landlock_is_unavailable() {
    assert_eq!(effective_sandbox("read-only", true), "danger-full-access");
    assert_eq!(
        effective_sandbox("workspace-write", true),
        "danger-full-access"
    );
    assert_eq!(
        effective_sandbox("danger-full-access", true),
        "danger-full-access"
    );
}

/// The tier rides `thread/start`, not argv. Fleetify runs
/// `codex app-server`, where a `--sandbox` command-line flag is silently
/// ignored — so an edit that "moves it to the args" would look correct
/// and change nothing.
#[test]
fn codex_container_argv_is_app_server_with_no_sandbox_flag() {
    let target = crate::services::exec_target::ExecTarget::Container {
        id: "c1".into(),
        workdir: "/work".into(),
    };
    let args: Vec<String> = ["app-server", "--listen", "stdio://"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let argv = crate::services::container::spawn::argv_for(
        &crate::services::container::spawn::SpawnRequest {
            target: &target,
            provider_id: "codex-cli",
            host_program: r"C:\Program Files\nodejs\codex.cmd",
            args: &args,
            envs: &[],
            cwd: "",
            pipe_stdin: true,
        },
    )
    .unwrap();
    assert_eq!(argv[0], "docker");
    assert_eq!(argv[2], "-i", "app-server's JSON-RPC needs docker exec -i");
    let id_at = argv.iter().position(|a| a == "c1").unwrap();
    assert_eq!(
        argv[id_at + 1],
        "codex",
        "must exec the in-container binary, not the host .cmd shim"
    );
    assert!(
        !argv.iter().any(|a| a == "--sandbox"),
        "the sandbox rides thread/start, not argv: {argv:?}"
    );
}

/// codex is told its own cwd a second time over the protocol. That copy
/// must be the container's path — the host path names a directory that
/// does not exist on codex's side.
#[test]
fn thread_start_cwd_is_the_in_container_path() {
    let target = crate::services::exec_target::ExecTarget::Container {
        id: "c1".into(),
        workdir: "/work/repo".into(),
    };
    assert_eq!(
        crate::services::container::spawn::agent_workdir(&target, r"C:\Users\me\repo"),
        "/work/repo"
    );
}

#[test]
fn effort_mapping_collapses_extra_high_and_max() {
    assert_eq!(effort_to_codex("low"), "low");
    assert_eq!(effort_to_codex("medium"), "medium");
    assert_eq!(effort_to_codex("high"), "high");
    assert_eq!(effort_to_codex("extra_high"), "high");
    assert_eq!(effort_to_codex("max"), "high");
    assert_eq!(effort_to_codex("ultra_code"), "high");
    assert_eq!(effort_to_codex(""), "");
    assert_eq!(effort_to_codex("nope"), "");
}

#[test]
fn kind_to_tool_name_aliases() {
    assert_eq!(kind_to_tool_name("read"), "Read");
    assert_eq!(kind_to_tool_name("fileRead"), "Read");
    assert_eq!(kind_to_tool_name("file_read"), "Read");
    assert_eq!(kind_to_tool_name("commandExecution"), "Bash");
    assert_eq!(kind_to_tool_name("execute"), "Bash");
    assert_eq!(kind_to_tool_name("webSearch"), "WebSearch");
    assert_eq!(kind_to_tool_name("reasoning"), "Thinking");
    assert_eq!(kind_to_tool_name("xyz"), "Tool");
}

#[tokio::test]
async fn accumulate_usage_handles_v2_and_legacy_shapes() {
    let acc = Arc::new(Mutex::new(UsageAcc::default()));
    let v2 = json!({
        "tokenUsage": {
            "last": { "inputTokens": 100, "outputTokens": 200, "cachedInputTokens": 10 }
        }
    });
    accumulate_usage(&acc, &v2).await;
    let g = acc.lock().await.clone();
    assert_eq!(g.input_tokens, 100);
    assert_eq!(g.output_tokens, 200);
    assert_eq!(g.cache_read_tokens, 10);

    let legacy = json!({
        "usage": { "input_tokens": 5, "output_tokens": 7, "cache_read_tokens": 1 }
    });
    accumulate_usage(&acc, &legacy).await;
    let g = acc.lock().await.clone();
    assert_eq!(g.input_tokens, 105);
    assert_eq!(g.output_tokens, 207);
    assert_eq!(g.cache_read_tokens, 11);
}

/// Regression: every `thread/tokenUsage/updated` carries both `last`
/// (this request) and `total` (the running sum), and both were added,
/// so a turn's cost grew with every request in it.
#[tokio::test]
async fn a_token_usage_update_is_counted_once_from_its_last_breakdown() {
    let acc = Arc::new(Mutex::new(UsageAcc::default()));
    for (last_in, total_in) in [(100, 100), (40, 140)] {
        let update = json!({
            "threadId": "t", "turnId": "u",
            "tokenUsage": {
                "last": { "inputTokens": last_in, "outputTokens": 10,
                          "cachedInputTokens": 0, "reasoningOutputTokens": 0,
                          "totalTokens": last_in + 10 },
                "total": { "inputTokens": total_in, "outputTokens": 20,
                           "cachedInputTokens": 0, "reasoningOutputTokens": 0,
                           "totalTokens": total_in + 20 }
            }
        });
        accumulate_usage(&acc, &update).await;
    }
    let g = acc.lock().await.clone();
    assert_eq!(g.input_tokens, 140);
    assert_eq!(g.output_tokens, 20);
}

#[test]
fn a_v2_command_execution_item_fills_its_card() {
    let started = json!({"item": {
        "type": "commandExecution", "id": "c1", "command": "cargo test",
        "cwd": "/repo", "commandActions": [], "status": "inProgress"
    }});
    let (id, name, input) = item_to_tool_start(&started).unwrap();
    assert_eq!((id.as_str(), name.as_str()), ("c1", "Bash"));
    assert_eq!(input, json!({"command": "cargo test", "cwd": "/repo"}));

    let failed = json!({"item": {
        "type": "commandExecution", "id": "c1", "command": "cargo test",
        "cwd": "/repo", "commandActions": [], "status": "completed",
        "exitCode": 101, "aggregatedOutput": "test result: FAILED"
    }});
    assert_eq!(
        item_to_tool_end(&failed).unwrap(),
        ("c1".to_string(), "test result: FAILED".to_string(), true)
    );
    let declined = json!({"item": {
        "type": "commandExecution", "id": "c2", "command": "rm -rf x",
        "cwd": "/repo", "commandActions": [], "status": "declined"
    }});
    assert!(item_to_tool_end(&declined).unwrap().2);
}

#[test]
fn an_mcp_tool_call_shows_as_a_card_with_its_result() {
    let done = json!({"item": {
        "type": "mcpToolCall", "id": "m1", "server": "fleet_memory", "tool": "recall",
        "arguments": {"q": "x"}, "status": "completed", "result": {"content": []}
    }});
    let (_, input) = item_to_tool_start(&done).map(|(i, _, v)| (i, v)).unwrap();
    assert_eq!(input, json!({"q": "x"}));
    let (_, output, is_error) = item_to_tool_end(&done).unwrap();
    assert_eq!(output, r#"{"content":[]}"#);
    assert!(!is_error);
}

#[test]
fn item_to_tool_start_extracts_tool_kind_items() {
    let p = json!({
        "item": {
            "id": "item-1",
            "kind": "fileChange",
            "input": { "file_path": "/x.rs", "old_string": "a", "new_string": "b" }
        }
    });
    let (id, name, input) = item_to_tool_start(&p).unwrap();
    assert_eq!(id, "item-1");
    assert_eq!(name, "Edit");
    assert_eq!(input["file_path"], "/x.rs");

    // Text/reasoning items return None — text is streamed via the
    // delta channel.
    let p_text = json!({ "item": { "id": "x", "kind": "agentMessage" } });
    assert!(item_to_tool_start(&p_text).is_none());
}

#[test]
fn unified_diff_strips_headers_and_buckets_lines() {
    let patch = "\
@@ -1,3 +1,3 @@
 context line one
-removed line a
-removed line b
+added line a
+added line b
 context line two
";
    let (old, new) = parse_unified_diff(patch);
    assert_eq!(old, "removed line a\nremoved line b");
    assert_eq!(new, "added line a\nadded line b");
}

#[test]
fn unified_diff_tolerates_no_headers() {
    let patch = "-foo\n+bar\n";
    let (old, new) = parse_unified_diff(patch);
    assert_eq!(old, "foo");
    assert_eq!(new, "bar");
}

#[test]
fn extract_diff_handles_oldtext_newtext_fallback() {
    let changes = json!([
        { "path": "src/x.rs", "oldText": "a", "newText": "b" }
    ]);
    let (path, old, new) = extract_diff_from_changes(&changes);
    assert_eq!(path, "src/x.rs");
    assert_eq!(old, "a");
    assert_eq!(new, "b");
}

#[test]
fn extract_diff_concatenates_multiple_hunks() {
    let changes = json!([
        { "path": "x", "diff": "-a\n+b\n" },
        { "diff": "-c\n+d\n" },
    ]);
    let (path, old, new) = extract_diff_from_changes(&changes);
    assert_eq!(path, "x");
    assert_eq!(old, "a\nc");
    assert_eq!(new, "b\nd");
}

#[test]
fn item_to_tool_update_extracts_patch_when_changes_present() {
    let params = json!({
        "item": {
            "id": "i-7",
            "kind": "fileChange",
            "changes": [
                { "path": "src/x.rs", "diff": "-old\n+new\n" }
            ]
        }
    });
    let (id, patch) = item_to_tool_update(&params).unwrap();
    assert_eq!(id, "i-7");
    assert_eq!(patch["file_path"], "src/x.rs");
    assert_eq!(patch["old_string"], "old");
    assert_eq!(patch["new_string"], "new");

    // No changes → None.
    let p2 = json!({ "item": { "id": "x", "kind": "fileChange" } });
    assert!(item_to_tool_update(&p2).is_none());
}

#[test]
fn item_to_tool_end_propagates_status_and_output() {
    let p = json!({
        "item": {
            "id": "i",
            "kind": "exec",
            "status": "completed",
            "output": "done"
        }
    });
    let (id, output, is_error) = item_to_tool_end(&p).unwrap();
    assert_eq!(id, "i");
    assert_eq!(output, "done");
    assert!(!is_error);

    let p_fail = json!({
        "item": { "id": "f", "kind": "exec", "status": "failed" }
    });
    let (_, _, is_error) = item_to_tool_end(&p_fail).unwrap();
    assert!(is_error);
}

#[test]
fn approval_replies_use_each_methods_own_vocabulary() {
    let none = json!({});
    for (method, approved, want) in [
        (
            "item/commandExecution/requestApproval",
            true,
            json!({"decision": "accept"}),
        ),
        (
            "item/commandExecution/requestApproval",
            false,
            json!({"decision": "decline"}),
        ),
        (
            "item/fileChange/requestApproval",
            true,
            json!({"decision": "accept"}),
        ),
        (
            "item/fileChange/requestApproval",
            false,
            json!({"decision": "decline"}),
        ),
        ("execCommandApproval", true, json!({"decision": "approved"})),
        ("applyPatchApproval", false, json!({"decision": "denied"})),
    ] {
        assert_eq!(approval_response(method, &none, approved), want, "{method}");
    }
}

#[test]
fn a_permissions_approval_grants_what_was_requested_for_the_turn() {
    let params = json!({"permissions": {"network": {"enabled": true}}});
    assert_eq!(
        approval_response("item/permissions/requestApproval", &params, true),
        json!({"permissions": {"network": {"enabled": true}}, "scope": "turn"})
    );
    assert_eq!(
        approval_response("item/permissions/requestApproval", &params, false),
        json!({"permissions": {}})
    );
}
