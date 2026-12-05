use super::*;
use crate::bridges::acp::forks::{
    cost_from_usage_update, extract_tool_output, translate_acp_tool_call,
};

#[test]
fn plan_maps_to_plan_mode_others_none() {
    assert_eq!(permission_mode_to_session_mode("plan"), Some("plan"));
    assert_eq!(permission_mode_to_session_mode("default"), None);
    assert_eq!(permission_mode_to_session_mode("acceptEdits"), None);
    assert_eq!(permission_mode_to_session_mode("bypassPermissions"), None);
    assert_eq!(permission_mode_to_session_mode("dontAsk"), None);
}

fn models() -> Vec<ModelInfo> {
    vec![
        ModelInfo {
            id: "opencode/big-pickle".into(),
            name: "Big Pickle".into(),
        },
        ModelInfo {
            id: "opencode/deepseek-v4-flash-free".into(),
            name: "DeepSeek".into(),
        },
    ]
}

#[test]
fn select_model_only_when_requested_differs_and_available() {
    let av = models();
    // requested, available, differs from current → apply.
    assert_eq!(
        select_model_to_apply(
            Some("opencode/deepseek-v4-flash-free"),
            "opencode/big-pickle",
            &av
        ),
        Some("opencode/deepseek-v4-flash-free".into())
    );
    // requested == current → no-op.
    assert_eq!(
        select_model_to_apply(Some("opencode/big-pickle"), "opencode/big-pickle", &av),
        None
    );
    // requested not offered → no-op (don't send a value OpenCode rejects).
    assert_eq!(
        select_model_to_apply(Some("anthropic/claude-x"), "opencode/big-pickle", &av),
        None
    );
    // nothing requested → keep OpenCode's default.
    assert_eq!(
        select_model_to_apply(None, "opencode/big-pickle", &av),
        None
    );
    // list unknown (resume via session/load) + differs → apply best-effort.
    assert_eq!(
        select_model_to_apply(Some("opencode/big-pickle"), "", &[]),
        Some("opencode/big-pickle".into())
    );
}

#[test]
fn parse_models_from_models_field() {
    let r = json!({
        "sessionId": "ses_x",
        "models": {
            "currentModelId": "opencode/big-pickle",
            "availableModels": [
                {"modelId": "opencode/big-pickle", "name": "Big Pickle"},
                {"modelId": "opencode/deepseek-v4-flash-free", "name": "DeepSeek"}
            ]
        }
    });
    let (cur, list) = parse_session_models(&r);
    assert_eq!(cur, "opencode/big-pickle");
    assert_eq!(list, models());
}

#[test]
fn parse_models_falls_back_to_config_options() {
    let r = json!({
        "configOptions": [
            {"id": "mode", "category": "mode", "type": "select", "currentValue": "build",
             "options": [{"value": "build", "name": "build"}]},
            {"id": "model", "category": "model", "type": "select",
             "currentValue": "opencode/big-pickle",
             "options": [
                {"value": "opencode/big-pickle", "name": "Big Pickle"},
                {"value": "opencode/deepseek-v4-flash-free", "name": "DeepSeek"}
             ]}
        ]
    });
    let (cur, list) = parse_session_models(&r);
    assert_eq!(cur, "opencode/big-pickle");
    assert_eq!(list, models());
}

#[test]
fn tokens_fold_thought_into_output() {
    let r = json!({
        "stopReason": "end_turn",
        "usage": { "totalTokens": 12713, "inputTokens": 12695, "outputTokens": 3, "thoughtTokens": 15 }
    });
    let (i, o) = tokens_from_prompt_result(&r);
    assert_eq!(i, 12695);
    assert_eq!(o, 18); // 3 output + 15 thinking
}

#[test]
fn cost_extracted_from_usage_update() {
    let u = json!({ "sessionUpdate": "usage_update", "used": 12695, "size": 200000,
                        "cost": { "amount": 0.0123, "currency": "USD" } });
    assert_eq!(cost_from_usage_update(&u), Some(0.0123));
    let none = json!({ "sessionUpdate": "usage_update", "used": 1 });
    assert_eq!(cost_from_usage_update(&none), None);
}

#[test]
fn tool_call_kinds_map_to_names() {
    let (n, i) = translate_acp_tool_call(&json!({"kind": "read", "rawInput": {"file_path": "/x"}}));
    assert_eq!(n, "Read");
    assert_eq!(i["file_path"], "/x");
    assert_eq!(translate_acp_tool_call(&json!({"kind": "edit"})).0, "Edit");
    assert_eq!(
        translate_acp_tool_call(&json!({"kind": "execute"})).0,
        "Bash"
    );
    assert_eq!(
        translate_acp_tool_call(&json!({"kind": "search"})).0,
        "Grep"
    );
    assert_eq!(
        translate_acp_tool_call(&json!({"kind": "weird-new-kind"})).0,
        "Tool"
    );
    // locations[0].path lifts into file_path when rawInput is empty.
    let (_, i) = translate_acp_tool_call(&json!({"kind": "read", "locations": [{"path": "/y"}]}));
    assert_eq!(i["file_path"], "/y");
}

#[test]
fn picks_permission_option_by_kind() {
    let opts = json!([
        {"optionId": "always", "name": "Allow always", "kind": "allow_always"},
        {"optionId": "once", "name": "Allow once", "kind": "allow_once"},
        {"optionId": "no", "name": "Reject", "kind": "reject_once"}
    ]);
    assert_eq!(pick_permission_option(&opts, true), Some("once".into()));
    assert_eq!(pick_permission_option(&opts, false), Some("no".into()));

    // No allow_once → fall back to any allow_*.
    let only_always = json!([
        {"optionId": "a", "kind": "allow_always"},
        {"optionId": "r", "kind": "reject_always"}
    ]);
    assert_eq!(pick_permission_option(&only_always, true), Some("a".into()));
    assert_eq!(
        pick_permission_option(&only_always, false),
        Some("r".into())
    );

    // Empty / missing → None.
    assert_eq!(pick_permission_option(&json!([]), true), None);
    assert_eq!(pick_permission_option(&Value::Null, false), None);
}

#[test]
fn ensure_stdio_env_adds_env_only_to_stdio_without_it() {
    let input = json!([
        { "name": "a", "command": "node", "args": ["x"] },          // stdio, no env → add
        { "name": "b", "command": "py", "env": [{"name":"K","value":"V"}] }, // keep
        { "name": "c", "type": "http", "url": "http://x", "headers": [] },   // http → untouched
    ]);
    let out = ensure_stdio_env(input);
    let arr = out.as_array().unwrap();
    assert_eq!(arr[0]["env"], json!([])); // injected
    assert_eq!(arr[1]["env"], json!([{"name":"K","value":"V"}])); // preserved
    assert!(arr[2].get("env").is_none()); // http untouched
                                          // Non-array passes through.
    assert_eq!(ensure_stdio_env(json!({})), json!({}));
}

#[test]
fn models_to_json_emits_id_label_array() {
    let v = models_to_json(&models());
    assert_eq!(
        v,
        json!([
            {"id": "opencode/big-pickle", "label": "Big Pickle"},
            {"id": "opencode/deepseek-v4-flash-free", "label": "DeepSeek"}
        ])
    );
    assert_eq!(models_to_json(&[]), json!([]));
}

#[test]
fn tool_output_concatenates_blocks() {
    let v = json!([
        {"type": "text", "text": "first"},
        {"type": "content", "content": {"text": "second"}},
        {"type": "diff", "path": "src/x.rs"}
    ]);
    let s = extract_tool_output(&v);
    assert!(s.contains("first"));
    assert!(s.contains("second"));
    assert!(s.contains("[diff: src/x.rs]"));
}

#[test]
fn tool_overrides_field_stored_and_queryable() {
    let mut b = OpenCodeBridge::new("s", "/tmp", "default", None, None, false, None);
    // Default: empty map — no override for any tool.
    assert!(b.tool_overrides.is_empty());
    // Set an override map and confirm lookup works.
    b.tool_overrides =
        super::super::parse_tool_overrides(Some(r#"{"bash":"deny","read":"allow"}"#));
    let call = |kind: &str| json!({"title": "x", "kind": kind});
    assert_eq!(
        super::super::acp_override_decision(&b.tool_overrides, Some(&call("execute"))),
        Some(false)
    );
    assert_eq!(
        super::super::acp_override_decision(&b.tool_overrides, Some(&call("read"))),
        Some(true)
    );
    assert_eq!(
        super::super::acp_override_decision(&b.tool_overrides, Some(&call("fetch"))),
        None
    );
}

/// A fixed `session/update` sequence and the events it becomes, pinned
/// before the forked ACP bridges share one translator (their copies were
/// byte for byte the same as this one).
#[tokio::test]
async fn a_session_update_sequence_becomes_these_events() {
    let updates = vec![
        json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Hello" } } }),
        json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "musing", "annotations": { "thought": true } } } }),
        json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "" } } }),
        json!({ "update": { "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "hmm" } } }),
        json!({ "update": { "sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "execute", "rawInput": { "command": "ls" }, "locations": [{ "path": "/p/a.rs" }] } }),
        json!({ "update": { "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress", "rawInput": { "command": "ls -la" } } }),
        json!({ "update": { "sessionUpdate": "tool_call_update", "toolCallId": "t2", "status": "completed", "content": [
            { "type": "diff", "path": "/p/b.rs", "oldText": "a", "newText": "b" },
            { "type": "content", "content": { "type": "text", "text": "ok" } },
        ] } }),
        json!({ "update": { "sessionUpdate": "tool_call_update", "toolCallId": "t3", "status": "failed", "content": [{ "type": "text", "text": "boom" }] } }),
        json!({ "update": { "sessionUpdate": "usage_update", "used": 10, "size": 100, "cost": { "amount": 0.25, "currency": "USD" } } }),
        json!({ "update": { "sessionUpdate": "available_commands_update", "availableCommands": [{ "name": "init" }] } }),
        json!({ "update": { "sessionUpdate": "plan", "entries": [] } }),
    ];
    let (tx, mut rx) = mpsc::channel(64);
    let cost = Arc::new(Mutex::new(None::<f64>));
    let aborted = Arc::new(AtomicBool::new(false));
    for u in updates {
        translate_session_update(u, &tx, &cost, &aborted).await;
    }
    drop(tx);
    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }
    assert_eq!(
        events,
        vec![
            BridgeEvent::MessageDelta {
                text: "Hello".into()
            },
            BridgeEvent::Thinking {
                text: "musing".into()
            },
            BridgeEvent::Thinking { text: "hmm".into() },
            BridgeEvent::ToolStart {
                tool_id: "t1".into(),
                name: "Bash".into(),
                input: json!({ "command": "ls", "file_path": "/p/a.rs" }),
            },
            BridgeEvent::ToolUpdate {
                tool_id: "t1".into(),
                input: json!({ "command": "ls -la" }),
            },
            BridgeEvent::ToolUpdate {
                tool_id: "t2".into(),
                input: json!({ "old_string": "a", "new_string": "b", "file_path": "/p/b.rs" }),
            },
            BridgeEvent::ToolEnd {
                tool_id: "t2".into(),
                output: "[diff: /p/b.rs]\nok".into(),
                is_error: false,
            },
            BridgeEvent::ToolEnd {
                tool_id: "t3".into(),
                output: "boom".into(),
                is_error: true,
            },
            BridgeEvent::SlashCommands {
                commands: json!([{ "name": "init" }]),
            },
        ]
    );
    assert_eq!(*cost.lock().await, Some(0.25));

    // Once the turn is aborted, nothing more comes through.
    let (tx, mut rx) = mpsc::channel(4);
    aborted.store(true, Ordering::SeqCst);
    translate_session_update(
        json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "late" } } }),
        &tx,
        &cost,
        &aborted,
    )
    .await;
    drop(tx);
    assert!(rx.recv().await.is_none());
}
