use super::*;

#[test]
fn map_for_copilot_bypass_permissions_returns_allow_all() {
    assert_eq!(
        map_for_copilot("bypassPermissions"),
        CopilotPermArgs::AllowAll
    );
}
#[test]
fn map_for_copilot_dont_ask_returns_allow_all() {
    assert_eq!(map_for_copilot("dontAsk"), CopilotPermArgs::AllowAll);
}
#[test]
fn map_for_copilot_accept_edits_returns_accept_edits() {
    assert_eq!(map_for_copilot("acceptEdits"), CopilotPermArgs::AcceptEdits);
}
#[test]
fn map_for_copilot_default_returns_ask() {
    assert_eq!(map_for_copilot("default"), CopilotPermArgs::Ask);
}
#[test]
fn map_for_copilot_unknown_returns_ask() {
    assert_eq!(map_for_copilot("nonsense"), CopilotPermArgs::Ask);
}

#[test]
fn map_for_copilot_native_autopilot_equals_bypass_permissions() {
    // Copilot's native "autopilot" mode is the autonomous tier —
    // same result as bypassPermissions.
    assert_eq!(map_for_copilot("autopilot"), CopilotPermArgs::AllowAll);
    assert_eq!(
        map_for_copilot("autopilot"),
        map_for_copilot("bypassPermissions")
    );
}

#[test]
fn map_for_copilot_native_ask_equals_default() {
    // Copilot's native "ask" mode is the interactive tier — same result
    // as the wildcard default.
    assert_eq!(map_for_copilot("ask"), CopilotPermArgs::Ask);
    assert_eq!(map_for_copilot("ask"), map_for_copilot("default"));
}

#[test]
fn copilot_models_to_json_emits_id_label_array() {
    let models = vec![
        ("auto".to_string(), "Auto".to_string()),
        ("gpt-5-mini".to_string(), "GPT-5 mini".to_string()),
    ];
    assert_eq!(
        copilot_models_to_json(&models),
        serde_json::json!([
            { "id": "auto", "label": "Auto" },
            { "id": "gpt-5-mini", "label": "GPT-5 mini" }
        ])
    );
    assert_eq!(copilot_models_to_json(&[]), serde_json::json!([]));
}

#[test]
fn translate_mcp_config_emits_env_as_array_for_copilot_acp() {
    // Copilot's ACP `McpServerStdio` schema requires `env` to be an
    // array of {name,value}; an object yields `-32602 Invalid params`
    // (verified live against copilot 1.0.57: zod "env: expected array,
    // received object"). This is the dispatch-to-Copilot regression —
    // #76 began feeding real fleet MCPs (env is an object) into the old
    // bespoke translator. The shared `to_acp_servers` emits the right
    // shape (env object → [{name,value}] array, `builtin` stripped).
    let cfg = serde_json::json!({
        "mcpServers": {
            "fleet_memory": {
                "type": "stdio",
                "command": "/path/fleet-memory-mcp",
                "args": [],
                "env": { "FLEETIFY_SESSION_ID": "sess-1" },
                "builtin": true
            }
        }
    });
    let b = GitHubCopilotBridge::new("s", "/tmp", "default", None, None, Some(cfg));
    let out = b.translate_mcp_config();
    let arr = out.as_array().expect("mcpServers must be an array");
    assert_eq!(arr.len(), 1);
    let e = &arr[0];
    assert_eq!(e["name"], "fleet_memory");
    assert_eq!(e["command"], "/path/fleet-memory-mcp");
    let env = e["env"]
        .as_array()
        .expect("env MUST be an array of {name,value} — copilot -32602s on an object");
    assert_eq!(env[0]["name"], "FLEETIFY_SESSION_ID");
    assert_eq!(env[0]["value"], "sess-1");
    // Internal `builtin` marker must never reach the ACP wire.
    assert!(e.get("builtin").is_none());
}

#[test]
fn a_container_turn_sends_no_mcp_servers() {
    let cfg = serde_json::json!({
        "mcpServers": {
            "fleet_memory": crate::services::mcp_dispatch::builtin_mcp_config("fleet_memory", "s").unwrap(),
            "notion": { "type": "http", "url": "https://x/mcp", "headers": { "Authorization": "Bearer t" } }
        }
    });
    let b = GitHubCopilotBridge::new("s", "/tmp", "default", None, None, Some(cfg));
    assert_eq!(b.session_mcp_servers(true), serde_json::json!([]));
    assert_eq!(
        b.session_mcp_servers(false).as_array().map(Vec::len),
        Some(2),
        "on the host the servers stay"
    );
}

#[test]
fn translate_mcp_config_none_is_empty_array() {
    let b = GitHubCopilotBridge::new("s", "/tmp", "default", None, None, None);
    assert_eq!(b.translate_mcp_config(), serde_json::json!([]));
}

#[test]
fn ensure_stdio_env_backfills_only_envless_stdio() {
    let input = json!([
        { "name": "a", "command": "node", "args": ["x"] }, // stdio, no env → add []
        { "name": "b", "command": "node", "args": [], "env": [{"name":"K","value":"v"}] }, // keep
        { "name": "c", "type": "http", "url": "http://x", "headers": [] }, // http → untouched
    ]);
    let out = ensure_stdio_env(input);
    let arr = out.as_array().unwrap();
    assert_eq!(arr[0]["env"], json!([])); // injected
    assert_eq!(arr[1]["env"], json!([{"name":"K","value":"v"}])); // preserved
    assert!(arr[2].get("env").is_none()); // http untouched
    assert_eq!(ensure_stdio_env(json!({})), json!({})); // non-array passthrough
}

fn dummy_bridge(mode: &str, model: Option<&str>, effort: Option<&str>) -> GitHubCopilotBridge {
    GitHubCopilotBridge::new(
        "s1",
        "/tmp/proj",
        mode,
        model.map(String::from),
        effort.map(String::from),
        None,
    )
}

fn cmd_args(b: &GitHubCopilotBridge) -> Vec<String> {
    b.build_args("/tmp/proj")
}

#[test]
fn build_args_default_mode_emits_core_flags() {
    let b = dummy_bridge("default", None, None);
    let args = cmd_args(&b);
    assert!(args.iter().any(|a| a == "--acp"));
    assert!(args.iter().any(|a| a == "--stdio"));
    assert!(args.iter().any(|a| a == "--no-ask-user"));
    // `--no-banner` is NOT a valid flag in the current Copilot CLI — it
    // must not be passed (it closes the ACP stream).
    assert!(!args.iter().any(|a| a == "--no-banner"));
    assert!(args.iter().any(|a| a.starts_with("--add-dir=")));
    // Ask mode: no allow-all-tools.
    assert!(!args.iter().any(|a| a == "--allow-all-tools"));
}

#[test]
fn build_args_bypass_permissions_adds_allow_all_tools() {
    let b = dummy_bridge("bypassPermissions", None, None);
    let args = cmd_args(&b);
    assert!(args.iter().any(|a| a == "--allow-all-tools"));
}

#[test]
fn build_args_accept_edits_adds_write_and_edit() {
    let b = dummy_bridge("acceptEdits", None, None);
    let args = cmd_args(&b);
    assert!(args.iter().any(|a| a == "--allow-tool=write"));
    assert!(args.iter().any(|a| a == "--allow-tool=edit"));
    assert!(!args.iter().any(|a| a == "--allow-all-tools"));
}

#[test]
fn build_args_model_override_appends_model_flag() {
    let b = dummy_bridge("default", Some("gpt-5.3-codex"), None);
    let args = cmd_args(&b);
    assert!(args.iter().any(|a| a == "--model=gpt-5.3-codex"));
}

#[test]
fn build_args_no_model_omits_model_flag() {
    let b = dummy_bridge("default", None, None);
    let args = cmd_args(&b);
    assert!(!args.iter().any(|a| a.starts_with("--model=")));
}

#[test]
fn build_args_effort_level_appends_effort_flag() {
    let b = dummy_bridge("default", None, Some("high"));
    let args = cmd_args(&b);
    assert!(args.iter().any(|a| a == "--effort=high"));
}

#[test]
fn build_args_tool_overrides_allow_emits_allow_tool_flag() {
    // An `allow` override for "shell" should emit `--allow-tool=shell`.
    let mut b = dummy_bridge("default", None, None);
    b.tool_overrides = super::super::parse_tool_overrides(Some(r#"{"shell":"allow"}"#));
    let args = cmd_args(&b);
    assert!(
        args.iter().any(|a| a == "--allow-tool=shell"),
        "expected --allow-tool=shell in {:?}",
        args
    );
}

#[test]
fn build_args_tool_overrides_deny_does_not_emit_allow_tool() {
    // A `deny` override must NOT emit --allow-tool (Copilot has no --deny-tool).
    let mut b = dummy_bridge("default", None, None);
    b.tool_overrides = super::super::parse_tool_overrides(Some(r#"{"shell":"deny"}"#));
    let args = cmd_args(&b);
    assert!(
        !args.iter().any(|a| a == "--allow-tool=shell"),
        "deny override must not emit --allow-tool=shell in {:?}",
        args
    );
}

#[test]
fn build_args_tool_overrides_allow_multiple_tools() {
    let mut b = dummy_bridge("default", None, None);
    b.tool_overrides = super::super::parse_tool_overrides(Some(
        r#"{"shell":"allow","write":"allow","read":"deny"}"#,
    ));
    let args = cmd_args(&b);
    // allow entries get a flag each.
    assert!(args.iter().any(|a| a == "--allow-tool=shell"));
    assert!(args.iter().any(|a| a == "--allow-tool=write"));
    // deny entry does NOT get a flag.
    assert!(!args.iter().any(|a| a == "--allow-tool=read"));
}

use serde_json::json;

#[test]
fn translate_agent_message_chunk_emits_message_delta() {
    let notif = json!({
        "sessionId": "s1",
        "update": {
            "sessionUpdate": "agent_message_chunk",
            "content": { "type": "text", "text": "Hello world" }
        }
    });
    let ev = translate_session_update(&notif).expect("should emit event");
    assert!(matches!(ev, BridgeEvent::MessageDelta { ref text } if text == "Hello world"));
}

#[test]
fn translate_available_commands_emits_slash_commands() {
    // Copilot advertises its native slash commands over ACP — surface them.
    let notif = json!({
        "sessionId": "s1",
        "update": {
            "sessionUpdate": "available_commands_update",
            "availableCommands": [
                { "name": "compact", "description": "Summarize history" },
                { "name": "review", "description": "Review changes" }
            ]
        }
    });
    let ev = translate_session_update(&notif).expect("should emit event");
    match ev {
        BridgeEvent::SlashCommands { commands } => {
            let names: Vec<&str> = commands
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|c| c.get("name").and_then(|n| n.as_str()))
                .collect();
            assert_eq!(names, vec!["compact", "review"]);
        }
        _ => panic!("expected SlashCommands"),
    }
}

#[test]
fn translate_agent_thought_chunk_emits_thinking() {
    let notif = json!({
        "sessionId": "s1",
        "update": {
            "sessionUpdate": "agent_thought_chunk",
            "content": { "type": "text", "text": "thinking..." }
        }
    });
    let ev = translate_session_update(&notif).expect("should emit event");
    assert!(matches!(ev, BridgeEvent::Thinking { ref text } if text == "thinking..."));
}

#[test]
fn translate_tool_call_emits_tool_start() {
    let notif = json!({
        "sessionId": "s1",
        "update": {
            "sessionUpdate": "tool_call",
            "toolCallId": "tc1",
            "title": "view",
            "rawInput": { "path": "README.md" }
        }
    });
    let ev = translate_session_update(&notif).expect("should emit event");
    match ev {
        BridgeEvent::ToolStart {
            tool_id,
            name,
            input,
        } => {
            assert_eq!(tool_id, "tc1");
            assert_eq!(name, "view");
            assert_eq!(input["path"], "README.md");
        }
        other => panic!("expected ToolStart, got {:?}", other),
    }
}

#[test]
fn translate_tool_call_update_emits_tool_update() {
    let notif = json!({
        "sessionId": "s1",
        "update": {
            "sessionUpdate": "tool_call_update",
            "toolCallId": "tc1",
            "rawInput": { "path": "src/main.rs" }
        }
    });
    let ev = translate_session_update(&notif).expect("should emit event");
    assert!(matches!(ev, BridgeEvent::ToolUpdate { ref tool_id, .. } if tool_id == "tc1"));
}

#[test]
fn translate_tool_call_finished_success_emits_tool_end_ok() {
    let notif = json!({
        "sessionId": "s1",
        "update": {
            "sessionUpdate": "tool_call",
            "toolCallId": "tc1",
            "status": "completed",
            "content": [{ "type": "content", "content": { "type": "text", "text": "file body" } }]
        }
    });
    let ev = translate_session_update(&notif).expect("should emit event");
    match ev {
        BridgeEvent::ToolEnd {
            tool_id,
            output,
            is_error,
        } => {
            assert_eq!(tool_id, "tc1");
            assert!(output.contains("file body"));
            assert!(!is_error);
        }
        _ => panic!("expected ToolEnd success"),
    }
}

#[test]
fn translate_tool_call_failed_emits_tool_end_is_error() {
    let notif = json!({
        "sessionId": "s1",
        "update": {
            "sessionUpdate": "tool_call",
            "toolCallId": "tc1",
            "status": "failed",
            "content": [{ "type": "content", "content": { "type": "text", "text": "boom" } }]
        }
    });
    let ev = translate_session_update(&notif).expect("should emit event");
    assert!(matches!(ev, BridgeEvent::ToolEnd { is_error: true, .. }));
}

#[test]
fn translate_unknown_kind_returns_none() {
    let notif = json!({
        "sessionId": "s1",
        "update": { "sessionUpdate": "completely_unknown_kind" }
    });
    assert!(translate_session_update(&notif).is_none());
}

#[test]
fn translate_mcp_config_none_returns_empty_array() {
    let b = dummy_bridge("default", None, None);
    let result = b.translate_mcp_config();
    assert!(result.as_array().unwrap().is_empty());
}

#[test]
fn translate_mcp_config_single_server_translates_command_args_env() {
    let mut b = dummy_bridge("default", None, None);
    b.mcp_config = Some(json!({
        "mcpServers": {
            "github": {
                "command": "github-mcp",
                "args": ["--token", "x"],
                "env": { "GITHUB_TOKEN": "secret" }
            }
        }
    }));
    let result = b.translate_mcp_config();
    let arr = result.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["name"], "github");
    assert_eq!(arr[0]["command"], "github-mcp");
    assert_eq!(arr[0]["args"][0], "--token");
    // env: source object → ACP `[{name,value}]` array (Copilot rejects an
    // object with -32602). See `translate_mcp_config_emits_env_as_array_*`.
    assert_eq!(arr[0]["env"][0]["name"], "GITHUB_TOKEN");
    assert_eq!(arr[0]["env"][0]["value"], "secret");
}

#[test]
fn translate_mcp_config_missing_optional_fields_uses_defaults() {
    let mut b = dummy_bridge("default", None, None);
    b.mcp_config = Some(json!({
        "mcpServers": {
            "barebones": { "command": "barebones-mcp" }
        }
    }));
    let result = b.translate_mcp_config();
    let arr = result.as_array().unwrap();
    assert_eq!(arr[0]["command"], "barebones-mcp");
    // env is backfilled to an empty ARRAY (not object) so the stdio entry
    // satisfies Copilot's `McpServerStdio` schema even when the source
    // registry entry omitted `env`.
    assert_eq!(arr[0]["env"], json!([]));
}

#[tokio::test]
async fn send_message_returns_err_when_copilot_binary_missing() {
    // Skip when copilot is installed on this host (manual E2E covers
    // the happy path separately).
    if which::which("copilot").is_ok() {
        eprintln!("skipping: copilot binary present on this host");
        return;
    }
    let b = dummy_bridge("default", None, None);
    let ctx = super::super::BridgeContext::default();
    // send_message returns Ok(Receiver) eagerly even when the spawn will
    // fail; the failure surfaces as a BridgeEvent::Error on the channel.
    let mut rx = b
        .send_message("hello", ctx)
        .await
        .expect("rx should be returned eagerly");
    let mut saw_error = false;
    while let Some(ev) = rx.recv().await {
        if let BridgeEvent::Error { error } = &ev {
            assert!(
                error.to_lowercase().contains("copilot")
                    || error.to_lowercase().contains("not found"),
                "expected friendly copilot error, got: {error}"
            );
            saw_error = true;
        }
    }
    assert!(
        saw_error,
        "expected an Error BridgeEvent when copilot is missing"
    );
}

// Live probe (manual): exercises the real `list_models` against an
// installed + logged-in Copilot CLI. Run with:
//   cargo test -p fleetify-backend --lib list_models_live_probe -- --ignored --nocapture
#[tokio::test]
#[ignore = "live: needs `copilot login`"]
async fn list_models_live_probe() {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    let result = super::list_models(&home).await;
    eprintln!("=== list_models result: {result:?} ===");
}

// Live root-cause regression for the picker showing the *static* catalog:
// before the AvailableModels-emit fix, cold_start surfaced no live model
// list to the composer picker. Drives a real turn and asserts the bridge
// emits an AvailableModels event carrying Copilot's per-plan models.
//   cargo test -p fleetify-backend --lib cold_start_emits_available_models_live -- --ignored --nocapture
#[tokio::test]
#[ignore = "live: needs `copilot login`"]
async fn cold_start_emits_available_models_live() {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_else(|_| ".".to_string());
    let bridge = GitHubCopilotBridge::new("probe-session", home, "default", None, None, None);
    let ctx = super::super::BridgeContext::default();
    let mut rx = bridge
        .send_message("hi", ctx)
        .await
        .expect("rx should be returned");
    let mut available: Option<Value> = None;
    while let Some(ev) = rx.recv().await {
        match &ev {
            BridgeEvent::AvailableModels { models, current } => {
                eprintln!("=== AvailableModels: current={current:?} models={models} ===");
                available = Some(models.clone());
                bridge.abort().await;
                break;
            }
            BridgeEvent::Status { status } if status == "done" => break,
            _ => {}
        }
    }
    let models = available.expect("cold_start must emit an AvailableModels event");
    let arr = models.as_array().expect("models must be a JSON array");
    assert!(!arr.is_empty(), "model list must be non-empty");
    assert!(
        arr.iter()
            .all(|m| m.get("id").and_then(|v| v.as_str()).is_some()
                && m.get("label").and_then(|v| v.as_str()).is_some()),
        "every model must carry string id + label"
    );
}
