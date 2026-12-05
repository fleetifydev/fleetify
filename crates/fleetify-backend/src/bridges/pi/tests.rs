#[test]
fn tool_calls_are_gated_by_the_permission_mode() {
    // Reads pass in every mode.
    for mode in ["default", "acceptEdits", "plan"] {
        assert_eq!(gate(mode, "read"), Gate::Allow, "{mode}");
        assert_eq!(gate(mode, "grep"), Gate::Allow, "{mode}");
    }
    assert_eq!(gate("default", "bash"), Gate::Ask);
    assert_eq!(gate("default", "write"), Gate::Ask);
    assert_eq!(gate("acceptEdits", "edit"), Gate::Allow);
    assert_eq!(gate("acceptEdits", "bash"), Gate::Ask);
    assert_eq!(gate("plan", "write"), Gate::Deny);
    assert_eq!(gate("plan", "bash"), Gate::Deny);
    assert_eq!(gate("bypassPermissions", "bash"), Gate::Allow);
    // An extension's or MCP server's tool asks too.
    assert_eq!(gate("default", "mcp__x__y"), Gate::Ask);
}

#[test]
fn extension_dialogs_are_told_apart() {
    // What Pi 1.7 sent for the permission extension (2026-12-01).
    let ours = json!({
        "type": "extension_ui_request", "id": "e1", "method": "confirm",
        "title": "fleetify-permission",
        "message": "{\"tool\":\"bash\",\"input\":{\"command\":\"ls\"}}"
    });
    assert_eq!(
        classify_ui_request(&ours),
        UiRequest::Permission(json!({"tool": "bash", "input": {"command": "ls"}}))
    );
    let other = json!({"type": "extension_ui_request", "id": "e2", "method": "select",
                           "title": "Pick one", "options": ["a"]});
    assert_eq!(classify_ui_request(&other), UiRequest::Cancel);
    let notice = json!({"type": "extension_ui_request", "id": "e3", "method": "notify",
                            "message": "hi"});
    assert_eq!(classify_ui_request(&notice), UiRequest::Ignore);
}

use super::*;

#[test]
fn models_are_named_provider_slash_model() {
    let data = json!({"models": [
        {"id": "claude-opus-5-5", "name": "Claude Opus 5.5", "provider": "anthropic"},
        {"id": "anthropic/claude-x", "provider": "openrouter"},
    ]});
    let models = parse_models(&data);
    assert_eq!(models[0].id, "anthropic/claude-opus-5-5");
    assert_eq!(models[0].name, "Claude Opus 5.5");
    assert_eq!(models[1].id, "openrouter/anthropic/claude-x");
    assert_eq!(models[1].name, "openrouter/anthropic/claude-x");
    assert_eq!(
        split_model_ref("openrouter/anthropic/claude-x"),
        Some(("openrouter", "anthropic/claude-x"))
    );
    assert_eq!(split_model_ref("no-slash"), None);
    // Signed out, Pi's state names an "unknown" model (seen on 1.7.0).
    assert_eq!(
        model_ref(&json!({"id": "unknown", "name": "unknown", "provider": "unknown"})),
        None
    );
}

#[test]
fn spawn_resumes_and_picks_the_model() {
    assert_eq!(
        spawn_args(None, None, "bypassPermissions", None),
        ["--mode", "rpc"]
    );
    assert_eq!(
        spawn_args(
            Some("abc"),
            Some("anthropic/claude-opus-5-5"),
            "default",
            None
        ),
        [
            "--mode",
            "rpc",
            "--session",
            "abc",
            "--model",
            "anthropic/claude-opus-5-5"
        ]
    );
    // A placeholder model name isn't a Pi model reference.
    assert_eq!(
        spawn_args(Some(""), Some("default"), "default", None),
        ["--mode", "rpc"]
    );
    // The permission extension, and read-only tools for plan mode.
    assert_eq!(
        spawn_args(None, None, "plan", Some("/h/fleet-permissions.js")),
        [
            "--mode",
            "rpc",
            "--extension",
            "/h/fleet-permissions.js",
            "--tools",
            "read,grep,find,ls"
        ]
    );
}

#[test]
fn events_become_bridge_events() {
    assert_eq!(
        translate_event(&json!({"type": "message_update",
                "assistantMessageEvent": {"type": "text_delta", "contentIndex": 0, "delta": "Hi"}})),
        Step::Emit(BridgeEvent::MessageDelta { text: "Hi".into() })
    );
    assert_eq!(
        translate_event(&json!({"type": "message_update",
                "assistantMessageEvent": {"type": "thinking_delta", "contentIndex": 1, "delta": "hmm"}})),
        Step::Emit(BridgeEvent::Thinking { text: "hmm".into() })
    );
    match translate_event(&json!({"type": "tool_execution_start", "toolCallId": "c1",
            "toolName": "edit", "args": {"path": "/p/a.rs", "edits": [{"oldText": "a", "newText": "b"}]}}))
    {
        Step::Emit(BridgeEvent::ToolStart {
            tool_id,
            name,
            input,
        }) => {
            assert_eq!((tool_id.as_str(), name.as_str()), ("c1", "Edit"));
            assert_eq!(input["file_path"], "/p/a.rs");
            assert_eq!(
                (input["old_string"].as_str(), input["new_string"].as_str()),
                (Some("a"), Some("b"))
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        translate_event(
            &json!({"type": "tool_execution_end", "toolCallId": "c1", "toolName": "bash",
                "result": {"content": [{"type": "text", "text": "done"}]}, "isError": false})
        ),
        Step::Emit(BridgeEvent::ToolEnd {
            tool_id: "c1".into(),
            output: "done".into(),
            is_error: false
        })
    );
    assert_eq!(
        translate_event(&json!({"type": "agent_settled", "aborted": false})),
        Step::Settled
    );
    assert_eq!(
        translate_event(&json!({"type": "agent_end", "messages": []})),
        Step::Ignore
    );
}

#[test]
fn a_failed_model_call_and_its_usage_are_reported() {
    match translate_event(
        &json!({"type": "message_end", "message": {"role": "assistant",
            "stopReason": "error", "errorMessage": "No API key found for Anthropic.",
            "usage": {"input": 0, "output": 0, "cost": {"total": 0}}}}),
    ) {
        Step::MessageDone { error, .. } => {
            let e = error.unwrap();
            assert!(matches!(
                failure_event(&e, "x".into()),
                BridgeEvent::LoginRequired { .. }
            ));
        }
        other => panic!("{other:?}"),
    }
    let mut usage = TurnUsage::default();
    usage.add(
        &json!({"input": 100, "output": 20, "cacheRead": 5, "cacheWrite": 0,
            "cost": {"total": 0.0123}}),
    );
    usage.add(&json!({"input": 10, "output": 2, "cost": {"total": 0.001}}));
    assert_eq!((usage.input, usage.output, usage.cache_read), (110, 22, 5));
    assert!((usage.cost - 0.0133).abs() < 1e-9);
    // A user message's end isn't an assistant result.
    assert_eq!(
        translate_event(&json!({"type": "message_end", "message": {"role": "user"}})),
        Step::Ignore
    );
}

#[test]
fn no_usable_model_asks_for_a_sign_in() {
    assert!(needs_sign_in("No model selected.\n\nUse /login …"));
    assert!(needs_sign_in(
        "No models available. Check your installation or add models"
    ));
    assert!(!needs_sign_in("ENOENT: no such file"));
    assert_eq!(
        prompt_text(Some("You are staff."), "hi"),
        "You are staff.\n\nhi"
    );
    assert_eq!(prompt_text(None, "hi"), "hi");
}
