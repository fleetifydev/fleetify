use super::*;

fn frame(ev: BridgeEvent) -> Option<Value> {
    dispatch_stream_frame("staff", "target", &ev)
}

fn stream(kind: &str, rest: Value) -> Value {
    let mut v = json!({
        "type": "dispatch_stream",
        "session_id": "staff",
        "target_id": "target",
        "kind": kind,
    });
    for (k, x) in rest.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

#[test]
fn the_callers_card_previews_text_thinking_tools_and_errors() {
    assert_eq!(
        frame(BridgeEvent::MessageDelta { text: "hi".into() }),
        Some(stream("message_delta", json!({"text": "hi"})))
    );
    assert_eq!(
        frame(BridgeEvent::Thinking { text: "hm".into() }),
        Some(stream("thinking", json!({"text": "hm"})))
    );
    assert_eq!(
        frame(BridgeEvent::ToolStart {
            tool_id: "t1".into(),
            name: "Bash".into(),
            input: json!({"command": "ls"}),
        }),
        Some(stream(
            "tool_start",
            json!({"tool_id": "t1", "tool_name": "Bash"})
        ))
    );
    assert_eq!(
        frame(BridgeEvent::ToolEnd {
            tool_id: "t1".into(),
            output: "a\nb".into(),
            is_error: true,
        }),
        Some(stream(
            "tool_end",
            json!({"tool_id": "t1", "is_error": true, "output": "a\nb"})
        ))
    );
    assert_eq!(
        frame(BridgeEvent::Error {
            error: "boom".into()
        }),
        Some(stream("error", json!({"text": "boom"})))
    );
}

#[test]
fn the_callers_card_counts_every_kind_of_token_and_skips_a_zero_count() {
    let cost = |usage: Value| BridgeEvent::Cost {
        usage,
        cost_usd: 0.1,
        model: "m".into(),
    };
    assert_eq!(
        frame(cost(json!({
            "input_tokens": 1, "output_tokens": 2,
            "cache_read_tokens": 3, "cache_write_tokens": 4
        }))),
        Some(stream("cost", json!({"total_tokens": 10})))
    );
    assert_eq!(frame(cost(json!({}))), None);
}

#[test]
fn other_events_are_not_previewed() {
    assert_eq!(
        frame(BridgeEvent::Status {
            status: "done".into()
        }),
        None
    );
    assert_eq!(
        frame(BridgeEvent::ToolUpdate {
            tool_id: "t1".into(),
            input: json!({}),
        }),
        None
    );
}

#[test]
fn a_finished_task_reports_its_answer_trimmed_to_600_characters() {
    assert_eq!(
        dispatch_outcome(false, false, None, "done"),
        (true, "done".to_string())
    );
    let long = "é".repeat(601);
    let (ok, preview) = dispatch_outcome(false, false, None, &long);
    assert!(ok);
    assert_eq!(preview, format!("{}…", "é".repeat(600)));
    let exact = "x".repeat(600);
    assert_eq!(dispatch_outcome(false, false, None, &exact).1, exact);
}

#[test]
fn a_stop_a_timeout_or_an_error_is_a_failure_with_its_reason() {
    assert_eq!(
        dispatch_outcome(true, true, Some("e"), "answer"),
        (
            false,
            "The task was stopped before it finished.".to_string()
        )
    );
    assert_eq!(
        dispatch_outcome(false, true, Some("e"), "answer"),
        (
            false,
            "Task timed out after 12 minutes — bridge aborted.".to_string()
        )
    );
    assert_eq!(
        dispatch_outcome(false, false, Some("start-up failed"), "answer"),
        (false, "start-up failed".to_string())
    );
    let (_, preview) = dispatch_outcome(false, false, Some(&"e".repeat(700)), "");
    assert_eq!(preview, format!("{}…", "e".repeat(600)));
}
