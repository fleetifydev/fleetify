use super::*;

#[test]
fn every_profile_is_found_by_its_id_and_is_a_catalog_cli_agent() {
    for p in PROFILES {
        assert!(std::ptr::eq(profile(p.id).unwrap(), p));
        let spec = crate::providers::find_agent(p.id)
            .unwrap_or_else(|| panic!("{} is missing from the catalog", p.id));
        assert_eq!(spec.bin, p.bin, "{}: catalog bin differs", p.id);
        assert!(!p.args.is_empty());
    }
    assert!(profile("claude-code").is_none());
}

#[test]
fn fleet_modes_decide_tool_calls_by_kind() {
    assert_eq!(verdict("bypassPermissions", "execute"), Verdict::Allow);
    assert_eq!(verdict("dontAsk", "delete"), Verdict::Allow);
    assert_eq!(verdict("acceptEdits", "edit"), Verdict::Allow);
    assert_eq!(verdict("acceptEdits", "read"), Verdict::Allow);
    assert_eq!(verdict("acceptEdits", "execute"), Verdict::Ask);
    assert_eq!(verdict("plan", "search"), Verdict::Allow);
    assert_eq!(verdict("plan", "edit"), Verdict::Deny);
    assert_eq!(verdict("plan", "execute"), Verdict::Deny);
    assert_eq!(verdict("default", "read"), Verdict::Ask);
    assert_eq!(verdict("default", "execute"), Verdict::Ask);
}

#[test]
fn permission_answers_pick_options_by_kind_not_id() {
    // Kilo/OpenCode ids, OpenHands-style ids, Cline's: the kinds decide.
    let options = json!([
        {"optionId": "once", "name": "Allow once", "kind": "allow_once"},
        {"optionId": "always", "name": "Always", "kind": "allow_always"},
        {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
    ]);
    assert_eq!(
        pick_permission_option(&options, true).as_deref(),
        Some("once")
    );
    assert_eq!(
        pick_permission_option(&options, false).as_deref(),
        Some("reject")
    );
    // Only an "always" allow on offer: a one-call approval mustn't
    // become a remembered grant, so the answer is `cancelled`.
    let only_always = json!([{"optionId": "a", "kind": "allow_always"}]);
    assert_eq!(pick_permission_option(&only_always, true), None);
    assert_eq!(
        permission_outcome(&only_always, true),
        json!({"outcome": {"outcome": "cancelled"}})
    );
    // Nothing to reject with: cancel.
    assert_eq!(
        permission_outcome(&only_always, false),
        json!({"outcome": {"outcome": "cancelled"}})
    );
}

#[test]
fn tool_calls_become_claude_style_names_with_readable_input() {
    let (name, input) = translate_acp_tool_call(&json!({
        "kind": "execute",
        "rawInput": {"command": ["npm", "test"]},
    }));
    assert_eq!(name, "Bash");
    assert_eq!(input["command"], "npm test");
    let (name, input) = translate_acp_tool_call(&json!({
        "kind": "edit",
        "locations": [{"path": "/p/src/main.rs"}],
    }));
    assert_eq!(name, "Edit");
    assert_eq!(input["file_path"], "/p/src/main.rs");
    // An unmapped kind shows the agent's title in the dialog.
    let (name, _) = permission_tool_name(&json!({"kind": "other", "title": "mcp__memory__recall"}));
    assert_eq!(name, "mcp__memory__recall");
}

#[test]
fn modes_switch_by_set_mode_or_by_the_mode_option() {
    let listed = json!({"modes": {"availableModes": [{"id": "approve"}, {"id": "auto"}]}});
    assert_eq!(
        mode_request(&listed, "s1", "approve"),
        Some((
            "session/set_mode",
            json!({"sessionId": "s1", "modeId": "approve"})
        ))
    );
    // Kilo files its mode under configOptions only.
    let option = json!({"configOptions": [
        {"id": "mode", "options": [{"value": "build"}, {"value": "plan"}]}
    ]});
    assert_eq!(
        mode_request(&option, "s1", "plan"),
        Some((
            "session/set_config_option",
            json!({"sessionId": "s1", "configId": "mode", "value": "plan"})
        ))
    );
    // A mode the agent doesn't offer isn't requested.
    assert_eq!(mode_request(&option, "s1", "approve"), None);
    assert_eq!(mode_request(&json!({}), "s1", "plan"), None);
}

#[test]
fn models_switch_through_the_config_option_when_there_is_one() {
    let kilo = json!({"configOptions": [{"id": "model", "currentValue": "kilo/free",
            "options": [{"value": "kilo/free", "name": "Free"}, {"value": "anthropic/x", "name": "X"}]}]});
    assert_eq!(
        model_request(&kilo, "s", "anthropic/x").0,
        "session/set_config_option"
    );
    let (current, list) = parse_session_models(&kilo);
    assert_eq!(current, "kilo/free");
    assert_eq!(list.len(), 2);
    let legacy = json!({"models": {"currentModelId": "m1",
            "availableModels": [{"modelId": "m1", "name": "One"}]}});
    assert_eq!(
        model_request(&legacy, "s", "m1"),
        (
            "session/set_model",
            json!({"sessionId": "s", "modelId": "m1"})
        )
    );
    assert_eq!(parse_session_models(&legacy).1[0].name, "One");
}

#[test]
fn mcp_servers_follow_the_transports_each_agent_advertises() {
    let servers = json!([
        {"name": "fleet", "command": "/x/fleet-memory-mcp", "args": []},
        {"name": "remote", "type": "http", "url": "http://127.0.0.1:1/mcp"},
        {"name": "old", "type": "sse", "url": "http://127.0.0.1:2/sse"},
    ]);
    // Kilo, Qwen, omp: everything.
    let all = mcp_servers_for(true, &json!({"http": true, "sse": true}), servers.clone());
    assert_eq!(all.as_array().unwrap().len(), 3);
    assert_eq!(all[0]["env"], json!([]));
    // Goose (captured 2026-11-30): {"http": true, "sse": false}.
    let goose = mcp_servers_for(true, &json!({"http": true, "sse": false}), servers.clone());
    assert_eq!(goose.as_array().unwrap().len(), 2);
    assert!(goose.as_array().unwrap().iter().all(|e| e["type"] != "sse"));
    // Nothing advertised: the stdio baseline only.
    let stdio = mcp_servers_for(true, &Value::Null, servers.clone());
    assert_eq!(stdio.as_array().unwrap().len(), 1);
    // Cline, OpenClaw: none at all.
    assert_eq!(
        mcp_servers_for(false, &json!({"http": true}), servers),
        json!([])
    );
}

#[test]
fn a_system_prompt_rides_ahead_of_the_message() {
    assert_eq!(
        prompt_content(None, "hi"),
        json!([{"type": "text", "text": "hi"}])
    );
    assert_eq!(
        prompt_content(Some("You are staff."), "hi")[0]["text"],
        "You are staff."
    );
    assert_eq!(
        prompt_content(Some("  "), "hi").as_array().unwrap().len(),
        1
    );
}

#[test]
fn turn_cost_is_the_growth_of_the_running_total() {
    assert_eq!(turn_cost(None, 0.25), 0.25);
    assert!((turn_cost(Some(0.25), 0.40) - 0.15).abs() < 1e-9);
    // A reloaded session restarts its total.
    assert_eq!(turn_cost(Some(0.40), 0.05), 0.05);
    let t = TurnTokens::from_prompt_result(&json!({"usage": {
        "inputTokens": 10, "outputTokens": 5, "thoughtTokens": 2, "cachedReadTokens": 3
    }}));
    assert_eq!((t.input, t.output, t.cache_read), (10, 7, 3));
}

#[test]
fn grouped_select_options_are_read_like_flat_ones() {
    let result = json!({"configOptions": [
        {"id": "model", "category": "model", "currentValue": "m1", "options": [
            {"group": "fast", "name": "Fast", "options": [
                {"value": "m1", "name": "Model 1"},
            ]},
            {"value": "m2", "name": "Model 2"},
        ]},
        {"id": "mode", "category": "mode", "options": [
            {"group": "g", "name": "G", "options": [{"value": "plan", "name": "Plan"}]},
        ]},
    ]});
    let (current, models) = parse_session_models(&result);
    assert_eq!(current, "m1");
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["m1", "m2"]
    );
    assert!(mode_request(&result, "s", "plan").is_some());
}

#[test]
fn reads_honor_a_requested_line_range() {
    let body = "one\ntwo\nthree\n";
    assert_eq!(line_range(body, None, None), body);
    assert_eq!(line_range(body, Some(2), Some(1)), "two\n");
    assert_eq!(line_range(body, Some(2), None), "two\nthree\n");
    assert_eq!(line_range(body, None, Some(1)), "one\n");
    assert_eq!(line_range(body, Some(9), Some(1)), "");
}

#[tokio::test]
async fn a_plan_session_refuses_file_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_string_lossy().into_owned();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "before").unwrap();
    let params = json!({"path": file.to_string_lossy(), "content": "after"});
    assert!(fs_write(&root, "plan", &params).await.is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "before");
    // Other modes write (the agent's own request already went through
    // `verdict`).
    fs_write(&root, "default", &params).await.unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "after");
    // And never outside the project.
    let outside = json!({"path": format!("{root}/../x.txt"), "content": "no"});
    assert!(fs_write(&root, "default", &outside).await.is_err());
}

#[test]
fn agents_are_made_to_ask_in_every_mode_but_bypass() {
    let kilo = profile("kilo-cli").unwrap();
    let goose = profile("goose").unwrap();
    // Kilo gets its overlay, Goose its asking mode — with or without a
    // dialog: an unanswered request is refused, never skipped.
    assert_eq!(
        ask_setup(kilo, "default"),
        (None, Some(("KILO_PERMISSION", KILO_ASK)))
    );
    assert_eq!(ask_setup(goose, "acceptEdits"), (Some("approve"), None));
    // The bypass modes run the agent as it is.
    assert_eq!(ask_setup(kilo, "bypassPermissions"), (None, None));
    assert_eq!(ask_setup(goose, "dontAsk"), (None, None));
    // Plan mode: the planning mode, or the asking one for an agent with
    // none, so `verdict` sees (and denies) its writes.
    assert_eq!(
        ask_setup(kilo, "plan"),
        (Some("plan"), Some(("KILO_PERMISSION", KILO_ASK)))
    );
    assert_eq!(ask_setup(goose, "plan"), (Some("approve"), None));
    // The overlay is the JSON Kilo merges over its permission config.
    let overlay: Value = serde_json::from_str(KILO_ASK).unwrap();
    assert_eq!(overlay["bash"], "ask");
    assert_eq!(overlay["edit"], "ask");
}

#[test]
fn each_agents_own_setup_errors_ask_for_a_sign_in() {
    let omp = profile("oh-my-pi").unwrap();
    assert!(needs_sign_in(
        omp,
        "No model selected. Use /login to sign in."
    ));
    let goose = profile("goose").unwrap();
    assert!(needs_sign_in(
        goose,
        "ACP error -32603: Failed to resolve provider and model"
    ));
    // The ACP-wide wording counts for every agent.
    let cline = profile("cline-cli").unwrap();
    assert!(needs_sign_in(
        cline,
        "ACP error -32000: Authentication required: Call authenticate before starting a session"
    ));
    assert!(!needs_sign_in(cline, "ACP error -32603: tool crashed"));
    // What each signed-out agent really answers `session/new` with, as the
    // client formats it (captured 2026-11-30 against the released CLIs).
    let captured = [
        (
            "goose",
            "ACP error -32603: Internal error — Failed to resolve provider and model: \
                 Configuration value not found: GOOSE_PROVIDER",
        ),
        (
            "qwen-code",
            "ACP error -32000: Authentication required: Use /auth to sign in or configure \
                 a model first.",
        ),
        (
            "kiro-cli",
            "ACP error -32000: Authentication required. Not logged in. Set the KIRO_API_KEY \
                 environment variable or run `kiro-cli login` first. Then reconnect to start \
                 the Kiro agent.",
        ),
    ];
    let captured = captured.into_iter().chain([
        (
            "openclaw",
            "ACP bridge failed: connect ECONNREFUSED 127.0.0.1:18789",
        ),
        (
            "kilo-cli",
            "ACP error -32603: Internal error: You need to sign in to use this model.",
        ),
    ]);
    for (id, error) in captured {
        assert!(needs_sign_in(profile(id).unwrap(), error), "{id}: {error}");
    }
    assert!(matches!(
        failure_event(goose, "Failed to resolve provider and model", "x".into()),
        BridgeEvent::LoginRequired { ref provider, .. } if provider == "goose"
    ));
}

#[tokio::test]
async fn session_updates_become_bridge_events() {
    let (tx, mut rx) = mpsc::channel(16);
    let cost = Arc::new(Mutex::new(None));
    let aborted = Arc::new(AtomicBool::new(false));
    for update in [
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hi"}}),
        json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "hmm"}}),
        json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "read", "status": "pending",
                   "locations": [{"path": "/p/a"}]}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                   "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}]}),
        json!({"sessionUpdate": "usage_update", "used": 10, "size": 100, "cost": {"amount": 0.5, "currency": "USD"}}),
    ] {
        translate_session_update(
            json!({"sessionId": "s", "update": update}),
            &tx,
            &cost,
            &aborted,
            &Arc::new(Mutex::new(None)),
            true,
        )
        .await;
    }
    drop(tx);
    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }
    assert!(matches!(&events[0], BridgeEvent::MessageDelta { text } if text == "Hi"));
    assert!(matches!(&events[1], BridgeEvent::Thinking { text } if text == "hmm"));
    assert!(
        matches!(&events[2], BridgeEvent::ToolStart { name, input, .. }
            if name == "Read" && input["file_path"] == "/p/a")
    );
    assert!(
        matches!(&events[3], BridgeEvent::ToolEnd { output, is_error: false, .. } if output == "ok")
    );
    assert_eq!(events.len(), 4);
    assert_eq!(*cost.lock().await, Some(0.5));
}
