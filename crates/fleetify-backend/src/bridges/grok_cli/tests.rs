use super::*;
use crate::bridges::acp::forks::{
    cost_from_usage_update, extract_tool_output, translate_acp_tool_call,
};
use serde_json::json;

#[test]
fn enrich_adds_hint_only_for_opaque_internal_error() {
    // Opaque -32603 (no detail) gets the actionable, non-asserting hint.
    let opaque = enrich_grok_prompt_error("Grok prompt failed: ACP error -32603: Internal error");
    assert!(
        opaque.contains("xAI plan"),
        "opaque error gets a hint: {opaque}"
    );
    assert!(opaque.contains("console.x.ai"));
    // A -32603 that already carries a surfaced detail is left untouched.
    let with_detail = enrich_grok_prompt_error(
        "Grok prompt failed: ACP error -32603: Internal error — model not enabled",
    );
    assert_eq!(
        with_detail,
        "Grok prompt failed: ACP error -32603: Internal error — model not enabled"
    );
    // Other codes are left untouched.
    let other =
        enrich_grok_prompt_error("Grok prompt failed: ACP error -32000: Authentication required");
    assert_eq!(
        other,
        "Grok prompt failed: ACP error -32000: Authentication required"
    );
}

#[test]
fn mcp_filter_drops_stdio_keeps_http_sse() {
    let servers = json!([
        { "name": "mem", "command": "fleet-memory-mcp" },
        { "name": "remote", "type": "http", "url": "https://x/mcp" },
        { "name": "stream", "type": "sse", "url": "https://x/sse" }
    ]);
    let out = grok_acceptable_mcp(&servers);
    let names: Vec<&str> = out
        .iter()
        .filter_map(|s| s.get("name").and_then(|n| n.as_str()))
        .collect();
    assert_eq!(names, vec!["remote", "stream"]);
}

#[test]
fn mcp_filter_non_array_returns_empty() {
    assert!(grok_acceptable_mcp(&json!({})).is_empty());
    assert!(grok_acceptable_mcp(&json!([])).is_empty());
    // All-stdio input → empty (every entry has a `command`).
    let all_stdio = json!([{ "name": "a", "command": "x" }, { "name": "b", "command": "y" }]);
    assert!(grok_acceptable_mcp(&all_stdio).is_empty());
}

#[test]
fn plan_maps_to_plan_mode_others_none() {
    assert_eq!(permission_mode_to_session_mode("plan"), Some("plan"));
    assert_eq!(permission_mode_to_session_mode("default"), None);
    assert_eq!(permission_mode_to_session_mode("acceptEdits"), None);
    assert_eq!(permission_mode_to_session_mode("bypassPermissions"), None);
    assert_eq!(permission_mode_to_session_mode("dontAsk"), None);
}

#[test]
fn grok_is_bypass_agent_mode_auto_allows() {
    assert!(grok_is_bypass("agent"));
    assert_eq!(grok_is_bypass("agent"), grok_is_bypass("bypassPermissions"));
    assert!(grok_is_bypass("bypassPermissions"));
    assert!(grok_is_bypass("dontAsk"));
    assert!(grok_is_bypass("dangerouslySkipPermissions"));
    assert!(!grok_is_bypass("default"));
    assert!(!grok_is_bypass("plan"));
    assert!(!grok_is_bypass("ask"));
    assert!(!grok_is_bypass("acceptEdits"));
}

fn models() -> Vec<ModelInfo> {
    vec![
        ModelInfo {
            id: "grok-code-fast-1".into(),
            name: "Grok Code Fast".into(),
        },
        ModelInfo {
            id: "grok-4".into(),
            name: "Grok 4".into(),
        },
    ]
}

#[test]
fn select_model_only_when_requested_differs_and_available() {
    let av = models();
    assert_eq!(
        select_model_to_apply(Some("grok-4"), "grok-code-fast-1", &av),
        Some("grok-4".into())
    );
    assert_eq!(
        select_model_to_apply(Some("grok-code-fast-1"), "grok-code-fast-1", &av),
        None
    );
    assert_eq!(
        select_model_to_apply(Some("not-offered"), "grok-code-fast-1", &av),
        None
    );
    assert_eq!(select_model_to_apply(None, "grok-code-fast-1", &av), None);
    // list unknown (resume via session/load) + differs → apply best-effort.
    assert_eq!(
        select_model_to_apply(Some("grok-4"), "", &[]),
        Some("grok-4".into())
    );
}

#[test]
fn parse_models_from_models_field() {
    let r = json!({
        "sessionId": "ses_x",
        "models": {
            "currentModelId": "grok-code-fast-1",
            "availableModels": [
                {"modelId": "grok-code-fast-1", "name": "Grok Code Fast"},
                {"modelId": "grok-4", "name": "Grok 4"}
            ]
        }
    });
    let (cur, list) = parse_session_models(&r);
    assert_eq!(cur, "grok-code-fast-1");
    assert_eq!(list, models());
}

#[test]
fn parse_models_empty_pre_auth_is_empty() {
    // grok returns an empty availableModels list before the key is valid.
    let r =
        json!({ "sessionId": "ses_x", "models": { "currentModelId": "", "availableModels": [] } });
    let (cur, list) = parse_session_models(&r);
    assert_eq!(cur, "");
    assert!(list.is_empty());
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
        translate_acp_tool_call(&json!({"kind": "weird-new-kind"})).0,
        "Tool"
    );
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
    assert_eq!(pick_permission_option(&json!([]), true), None);
    assert_eq!(pick_permission_option(&Value::Null, false), None);
}

#[test]
fn models_to_json_emits_id_label_array() {
    let v = models_to_json(&models());
    assert_eq!(
        v,
        json!([
            {"id": "grok-code-fast-1", "label": "Grok Code Fast"},
            {"id": "grok-4", "label": "Grok 4"}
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
