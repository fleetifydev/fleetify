use super::*;

#[test]
fn a_tool_call_with_blank_arguments_has_empty_input() {
    let call = PartialToolCall {
        id: Some("c1".into()),
        name: Some("list_dir".into()),
        arguments: String::new(),
    }
    .finalize()
    .unwrap();
    assert_eq!(call.input, serde_json::json!({}));
}
use crate::agentic::catalog::catalog_v1;
use crate::agentic::events::AdapterHistory;
use crate::agentic::executor::ToolResult;
use serde_json::json;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn adapter_for(server: &MockServer) -> OpenAICompatToolAdapter {
    OpenAICompatToolAdapter::new_raw(
        "test-provider",
        "test-model".into(),
        server.uri(),
        "test-key".into(),
    )
}

// ─── Pure schema / mapping tests ──────────────────────────────────

#[test]
fn render_tools_wraps_each_in_function_envelope() {
    let cat = catalog_v1();
    let v = render_tools(&cat);
    let arr = v.as_array().unwrap();
    assert_eq!(arr.len(), 7);
    for entry in arr {
        assert_eq!(entry["type"], "function");
        assert!(entry["function"]["name"].is_string());
        assert!(entry["function"]["description"].is_string());
        assert_eq!(entry["function"]["parameters"]["type"], "object");
    }
}

#[test]
fn append_assistant_emits_null_content_when_only_tools() {
    let adapter = OpenAICompatToolAdapter::new_raw("x", "m".into(), "http://x".into(), "k".into());
    let mut h = AdapterHistory::default();
    adapter.append_assistant(
        &mut h,
        &TurnOutcome {
            text: String::new(),
            tool_calls: vec![ToolCall {
                id: "tc-1".into(),
                name: "read_file".into(),
                input: json!({"path": "a.txt"}),
            }],
            usage: None,
        },
    );
    let msg = h.messages.last().unwrap();
    assert_eq!(msg["role"], "assistant");
    assert_eq!(msg["content"], Value::Null);
    let calls = msg["tool_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["id"], "tc-1");
    // arguments is the STRING-encoded JSON, not nested JSON.
    let args_str = calls[0]["function"]["arguments"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(args_str).unwrap();
    assert_eq!(parsed["path"], "a.txt");
}

#[test]
fn append_tool_results_emits_one_role_tool_per_result() {
    let adapter = OpenAICompatToolAdapter::new_raw("x", "m".into(), "http://x".into(), "k".into());
    let mut h = AdapterHistory::default();
    adapter.append_tool_results(
        &mut h,
        &[
            ToolResult {
                tool_call_id: "tc-1".into(),
                content: "first".into(),
                is_error: false,
            },
            ToolResult {
                tool_call_id: "tc-2".into(),
                content: "second".into(),
                is_error: true,
            },
        ],
    );
    assert_eq!(h.messages.len(), 2);
    assert_eq!(h.messages[0]["role"], "tool");
    assert_eq!(h.messages[0]["tool_call_id"], "tc-1");
    assert_eq!(h.messages[0]["content"], "first");
    assert_eq!(h.messages[1]["tool_call_id"], "tc-2");
}

#[test]
fn endpoint_logic_matches_legacy_bridge() {
    let a = OpenAICompatToolAdapter::new_raw(
        "x",
        "m".into(),
        "https://api.openai.com/v1".into(),
        "k".into(),
    );
    assert_eq!(
        a.chat_endpoint(),
        "https://api.openai.com/v1/chat/completions"
    );

    let b = OpenAICompatToolAdapter::new_raw(
        "x",
        "m".into(),
        "https://api.deepseek.com".into(),
        "k".into(),
    );
    assert_eq!(
        b.chat_endpoint(),
        "https://api.deepseek.com/v1/chat/completions"
    );

    let c = OpenAICompatToolAdapter::new_raw(
        "x",
        "m".into(),
        "https://generativelanguage.googleapis.com/v1beta/openai".into(),
        "k".into(),
    );
    assert_eq!(
        c.chat_endpoint(),
        "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
    );
}

#[test]
fn partial_tool_call_finalises_with_complete_id_name_args() {
    let p = PartialToolCall {
        id: Some("tc-1".into()),
        name: Some("read_file".into()),
        arguments: r#"{"path":"a.txt"}"#.into(),
    };
    let call = p.finalize().unwrap();
    assert_eq!(call.id, "tc-1");
    assert_eq!(call.name, "read_file");
    assert_eq!(call.input["path"], "a.txt");
}

#[test]
fn partial_tool_call_finalise_errors_on_invalid_json_args() {
    let p = PartialToolCall {
        id: Some("tc-1".into()),
        name: Some("x".into()),
        arguments: "not-json".into(),
    };
    let err = p.finalize().unwrap_err();
    assert!(err.to_string().contains("invalid JSON"));
}

// ─── wiremock integration: full agentic loop end-to-end ───────────

fn sse_chunk(json: serde_json::Value) -> String {
    format!("data: {}\n\n", serde_json::to_string(&json).unwrap())
}

#[tokio::test]
async fn execute_turn_streams_text_delta_and_reports_usage() {
    let server = MockServer::start().await;
    let body = [
        sse_chunk(json!({"choices":[{"index":0,"delta":{"content":"Hello "}}]})),
        sse_chunk(json!({"choices":[{"index":0,"delta":{"content":"world"}}]})),
        sse_chunk(json!({"choices":[{"index":0,"finish_reason":"stop"}]})),
        sse_chunk(json!({"choices":[],"usage":{"prompt_tokens":7,"completion_tokens":2}})),
        "data: [DONE]\n\n".into(),
    ]
    .concat();

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer test-key"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(body),
        )
        .mount(&server)
        .await;

    let adapter = adapter_for(&server);
    let history = adapter.init_history("sys", "hi");
    let (tx, mut rx) = mpsc::channel(32);

    let outcome = adapter
        .execute_turn(&history, &catalog_v1(), &tx)
        .await
        .unwrap();

    // Streaming side: two TextDelta events arrived.
    drop(tx);
    let mut text_events = Vec::new();
    while let Some(e) = rx.recv().await {
        if let TurnEvent::TextDelta { text } = e {
            text_events.push(text);
        }
    }
    assert_eq!(text_events.join(""), "Hello world");

    // Consolidated outcome.
    assert_eq!(outcome.text, "Hello world");
    assert!(outcome.tool_calls.is_empty());
    assert_eq!(outcome.usage, Some((7, 2)));
}

/// A minimal successful streamed reply, for tests that only care about
/// what the request carried.
fn ok_stream() -> ResponseTemplate {
    let body = [
        sse_chunk(json!({"choices":[{"index":0,"delta":{"content":"ok"}}]})),
        sse_chunk(json!({"choices":[{"index":0,"finish_reason":"stop"}]})),
        "data: [DONE]\n\n".into(),
    ]
    .concat();
    ResponseTemplate::new(200)
        .insert_header("content-type", "text/event-stream")
        .set_body_string(body)
}

// OpenRouter credits a request to an app only when it carries the
// app-attribution headers; without them Fleetify has no app page there.
// Chat turns run through this adapter, so it must send them itself.
#[tokio::test]
async fn openrouter_turn_carries_app_attribution_headers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("http-referer", "https://fleetify.dev"))
        .and(header("x-openrouter-title", "Fleetify"))
        .and(header("x-openrouter-categories", "programming-app"))
        .respond_with(ok_stream())
        .expect(1)
        .mount(&server)
        .await;

    let adapter = OpenAICompatToolAdapter::new_raw(
        "openrouter",
        "test-model".into(),
        server.uri(),
        "test-key".into(),
    );
    let history = adapter.init_history("sys", "hi");
    let (tx, _rx) = mpsc::channel(32);
    let outcome = adapter
        .execute_turn(&history, &catalog_v1(), &tx)
        .await
        .expect("the attributed request matches the mock");
    assert_eq!(outcome.text, "ok");
}

// The attribution names Fleetify to OpenRouter only: no other provider
// is told which app the request came from.
#[tokio::test]
async fn other_providers_get_no_attribution_headers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ok_stream())
        .mount(&server)
        .await;

    let adapter = adapter_for(&server);
    let history = adapter.init_history("sys", "hi");
    let (tx, _rx) = mpsc::channel(32);
    adapter
        .execute_turn(&history, &catalog_v1(), &tx)
        .await
        .unwrap();

    let reqs = server.received_requests().await.unwrap();
    assert_eq!(reqs.len(), 1);
    for name in [
        "http-referer",
        "x-title",
        "x-openrouter-title",
        "x-openrouter-categories",
    ] {
        assert!(
            !reqs[0].headers.contains_key(name),
            "{name} must not reach a non-OpenRouter provider"
        );
    }
}

#[tokio::test]
async fn execute_turn_accumulates_tool_call_across_argument_deltas() {
    let server = MockServer::start().await;
    // Realistic OpenAI flow: first delta has id+name+empty args,
    // subsequent deltas stream the args JSON in pieces.
    let body = [
            sse_chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"id":"call_abc","type":"function","function":{"name":"read_file","arguments":""}}
            ]}}]})),
            sse_chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"function":{"arguments":"{\"path\":\""}}
            ]}}]})),
            sse_chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"function":{"arguments":"foo.txt\"}"}}
            ]}}]})),
            sse_chunk(json!({"choices":[{"index":0,"finish_reason":"tool_calls"}]})),
            "data: [DONE]\n\n".into(),
        ]
        .concat();

    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(body),
        )
        .mount(&server)
        .await;

    let adapter = adapter_for(&server);
    let history = adapter.init_history("sys", "find foo");
    let (tx, _rx) = mpsc::channel(32);

    let outcome = adapter
        .execute_turn(&history, &catalog_v1(), &tx)
        .await
        .unwrap();

    assert_eq!(outcome.text, "");
    assert_eq!(outcome.tool_calls.len(), 1);
    let call = &outcome.tool_calls[0];
    assert_eq!(call.id, "call_abc");
    assert_eq!(call.name, "read_file");
    assert_eq!(call.input["path"], "foo.txt");
}

#[tokio::test]
async fn execute_turn_surfaces_provider_error_status() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(401).set_body_string(
                r#"{"error":{"message":"invalid api key","type":"invalid_request"}}"#,
            ),
        )
        .mount(&server)
        .await;

    let adapter = adapter_for(&server);
    let history = adapter.init_history("sys", "hi");
    let (tx, _rx) = mpsc::channel(8);

    let err = adapter
        .execute_turn(&history, &catalog_v1(), &tx)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("401"));
    assert!(msg.contains("invalid api key"));
}

/// Regression: error bodies are not always ASCII (a localized API
/// message, a Turkish proxy page). Cutting one at byte 400 inside a
/// letter panicked instead of reporting the error.
#[tokio::test]
async fn execute_turn_cuts_a_non_ascii_error_body_on_a_character_boundary() {
    let server = MockServer::start().await;
    let body = format!("E{}", "ş".repeat(300)); // 601 bytes
    assert!(
        !body.is_char_boundary(400),
        "fixture must put byte 400 inside a letter"
    );
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(502).set_body_string(body.clone()))
        .mount(&server)
        .await;

    let adapter = adapter_for(&server);
    let history = adapter.init_history("sys", "hi");
    let (tx, _rx) = mpsc::channel(8);

    let err = adapter
        .execute_turn(&history, &catalog_v1(), &tx)
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("502"));
    // The body is cut back to the 399 bytes before that letter.
    assert!(msg.ends_with(&format!(": {}", &body[..399])), "{msg}");
}

#[tokio::test]
async fn full_loop_executes_tool_and_completes_with_text() {
    // Two-turn flow: provider asks read_file; bridge executes against
    // a real tempdir; provider receives the result and answers with
    // text. Validates the entire agentic pipeline end-to-end.
    use tempfile::tempdir;

    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("hello.txt"), "hi from disk\n").unwrap();

    let server = MockServer::start().await;

    // Turn 1: model emits read_file tool call.
    let turn1 = [
        sse_chunk(json!({"choices":[{"index":0,"delta":{"tool_calls":[
            {"index":0,"id":"call_1","type":"function","function":{
                "name":"read_file","arguments":"{\"path\":\"hello.txt\"}"
            }}
        ]}}]})),
        sse_chunk(json!({"choices":[{"index":0,"finish_reason":"tool_calls"}]})),
        "data: [DONE]\n\n".into(),
    ]
    .concat();

    // Turn 2: model emits final text, no more tools.
    let turn2 = [
        sse_chunk(
            json!({"choices":[{"index":0,"delta":{"content":"The file says: hi from disk"}}]}),
        ),
        sse_chunk(json!({"choices":[{"index":0,"finish_reason":"stop"}]})),
        "data: [DONE]\n\n".into(),
    ]
    .concat();

    // wiremock matches mounts in FIFO registration order; once a
    // mock hits its `up_to_n_times` cap it stops matching and the
    // next eligible mock takes over. Register turn1 first so the
    // FIRST request gets the tool-call response, then turn2.
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(turn1),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(turn2),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;

    let adapter = adapter_for(&server);
    let ws = crate::agentic::Workspace::new(dir.path()).unwrap();
    let (tx, mut rx) = mpsc::channel(64);

    crate::agentic::drive_agentic_loop(
        &adapter,
        &ws,
        crate::agentic::Mode::Autonomous,
        &crate::agentic::StaticGate(true),
        "you are helpful",
        "read hello.txt".into(),
        &catalog_v1(),
        tx,
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        None,
    )
    .await
    .unwrap();

    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }
    let mut saw_tool_start = false;
    let mut saw_tool_end = false;
    let mut saw_final_text = false;
    for e in &events {
        match e {
            TurnEvent::ToolStart { call } if call.name == "read_file" => saw_tool_start = true,
            TurnEvent::ToolEnd { result } => {
                saw_tool_end = true;
                assert!(result.content.contains("hi from disk"));
                assert!(!result.is_error);
            }
            TurnEvent::TextDelta { text } if text.contains("hi from disk") => saw_final_text = true,
            _ => {}
        }
    }
    assert!(saw_tool_start, "expected ToolStart for read_file");
    assert!(saw_tool_end, "expected ToolEnd with file contents");
    assert!(saw_final_text, "expected final text describing the file");
}

// ─── non-streaming path (Cloudflare tool-call workaround) ─────────────

#[test]
fn cloudflare_does_not_stream_tool_calls() {
    // Cloudflare's Workers AI compat endpoint serialises tool calls into
    // `delta.content` as text when streaming; everyone else streams fine.
    assert!(!streams_tool_calls("cloudflare-workers-ai"));
    assert!(streams_tool_calls("openai"));
    assert!(streams_tool_calls("deepseek"));
    assert!(streams_tool_calls("grok"));
}

#[tokio::test]
async fn non_streaming_turn_parses_tool_calls_from_json_body() {
    let server = MockServer::start().await;
    let resp = json!({
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "run_command", "arguments": "{\"command\":\"ls\"}"}
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5}
    });
    Mock::given(method("POST"))
        // The whole point: a non-streaming adapter must send stream:false,
        // because Cloudflare's *streaming* tool calls are broken.
        .and(body_partial_json(json!({"stream": false})))
        .respond_with(ResponseTemplate::new(200).set_body_json(resp))
        .mount(&server)
        .await;

    let mut adapter = adapter_for(&server);
    adapter.streaming = false;
    let history = adapter.init_history("sys", "list files");
    let (tx, _rx) = mpsc::channel(8);
    let outcome = adapter
        .execute_turn(&history, &catalog_v1(), &tx)
        .await
        .unwrap();
    assert_eq!(outcome.text, "");
    assert_eq!(outcome.tool_calls.len(), 1);
    assert_eq!(outcome.tool_calls[0].id, "call_1");
    assert_eq!(outcome.tool_calls[0].name, "run_command");
    assert_eq!(outcome.tool_calls[0].input["command"], "ls");
    assert_eq!(outcome.usage, Some((10, 5)));
}

#[tokio::test]
async fn non_streaming_turn_emits_content_as_text_delta() {
    let server = MockServer::start().await;
    let resp = json!({
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "Hello world"},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 3, "completion_tokens": 2}
    });
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(resp))
        .mount(&server)
        .await;

    let mut adapter = adapter_for(&server);
    adapter.streaming = false;
    let history = adapter.init_history("sys", "hi");
    let (tx, mut rx) = mpsc::channel(8);
    let outcome = adapter
        .execute_turn(&history, &catalog_v1(), &tx)
        .await
        .unwrap();
    drop(tx);
    let mut texts = Vec::new();
    while let Some(e) = rx.recv().await {
        if let TurnEvent::TextDelta { text } = e {
            texts.push(text);
        }
    }
    assert_eq!(texts.join(""), "Hello world");
    assert_eq!(outcome.text, "Hello world");
    assert!(outcome.tool_calls.is_empty());
    assert_eq!(outcome.usage, Some((3, 2)));
}

// ─── reasoning_effort gating ──────────────────────────────────────

/// Helper: build a minimal AdapterHistory so we can call build_request_body.
fn minimal_history() -> AdapterHistory {
    AdapterHistory {
        messages: vec![json!({"role": "user", "content": "hi"})],
        system: "sys".into(),
    }
}

#[test]
fn reasoning_effort_included_for_levels_capable_model() {
    // openai/gpt-5.5 is Levels → reasoning_effort must appear in the body.
    let adapter = OpenAICompatToolAdapter::new_raw(
        "openai",
        "gpt-5.5".into(),
        "https://api.openai.com/v1".into(),
        "k".into(),
    )
    .with_effort(Some("high".into()));

    let body = adapter.build_request_body(&minimal_history(), &[]);
    assert_eq!(
        body["reasoning_effort"],
        serde_json::json!("high"),
        "reasoning_effort should be present for a Levels-capable model"
    );
}

#[test]
fn reasoning_effort_omitted_when_effort_is_none() {
    // Even a Levels-capable model must NOT send reasoning_effort when
    // the session carries no effort setting.
    let adapter = OpenAICompatToolAdapter::new_raw(
        "openai",
        "gpt-5.5".into(),
        "https://api.openai.com/v1".into(),
        "k".into(),
    );
    // effort field defaults to None.

    let body = adapter.build_request_body(&minimal_history(), &[]);
    assert!(
        body.get("reasoning_effort").is_none(),
        "reasoning_effort must be absent when effort is None"
    );
}

#[test]
fn reasoning_effort_omitted_for_non_reasoning_model() {
    // openai/gpt-4.1 is EffortCapability::None → reasoning_effort must
    // NOT appear even when the session carries an effort value, because
    // the provider would 400 the request.
    let adapter = OpenAICompatToolAdapter::new_raw(
        "openai",
        "gpt-4.1".into(),
        "https://api.openai.com/v1".into(),
        "k".into(),
    )
    .with_effort(Some("high".into()));

    let body = adapter.build_request_body(&minimal_history(), &[]);
    assert!(
        body.get("reasoning_effort").is_none(),
        "reasoning_effort must be absent for a non-reasoning model (avoids 400)"
    );
}

#[test]
fn reasoning_effort_xhigh_clamped_to_high() {
    // "xhigh" is a valid picker value for CLI models but not for the
    // OpenAI HTTP API. The adapter must clamp it to "high".
    let adapter = OpenAICompatToolAdapter::new_raw(
        "openai",
        "gpt-5.5".into(),
        "https://api.openai.com/v1".into(),
        "k".into(),
    )
    .with_effort(Some("xhigh".into()));

    let body = adapter.build_request_body(&minimal_history(), &[]);
    assert_eq!(
        body["reasoning_effort"],
        serde_json::json!("high"),
        "xhigh must be clamped to high"
    );
}

#[test]
fn reasoning_effort_included_for_grok_reasoning_model() {
    // grok/grok-4.3 is Levels in the capability table.
    let adapter = OpenAICompatToolAdapter::new_raw(
        "grok",
        "grok-4.3".into(),
        "https://api.x.ai/v1".into(),
        "k".into(),
    )
    .with_effort(Some("low".into()));

    let body = adapter.build_request_body(&minimal_history(), &[]);
    assert_eq!(
        body["reasoning_effort"],
        serde_json::json!("low"),
        "reasoning_effort should be forwarded for Grok reasoning models"
    );
}

#[test]
fn reasoning_effort_omitted_for_grok_non_reasoning_model() {
    // grok/grok-4 (non-reasoning) is EffortCapability::None.
    let adapter = OpenAICompatToolAdapter::new_raw(
        "grok",
        "grok-4".into(),
        "https://api.x.ai/v1".into(),
        "k".into(),
    )
    .with_effort(Some("high".into()));

    let body = adapter.build_request_body(&minimal_history(), &[]);
    assert!(
        body.get("reasoning_effort").is_none(),
        "reasoning_effort must be absent for non-reasoning Grok model"
    );
}
