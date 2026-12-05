use super::*;
use crate::agentic::events::{AdapterHistory, TurnOutcome};
use crate::agentic::executor::{ToolCall as ToolCallStruct, ToolResult as ToolResultStruct};
use parking_lot::Mutex;
use serde_json::json;
use std::sync::Arc as StdArc;
use tempfile::tempdir;

/// Mock adapter that emits scripted TurnEvents through the sink and
/// returns scripted TurnOutcomes from execute_turn.
struct ScriptedAdapter {
    turns: Mutex<Vec<TurnOutcome>>,
}

#[async_trait::async_trait]
impl ToolAdapter for ScriptedAdapter {
    fn init_history(&self, _sys: &str, _user: &str) -> AdapterHistory {
        AdapterHistory::default()
    }

    async fn execute_turn(
        &self,
        _history: &AdapterHistory,
        _catalog: &[Tool],
        sink: &mpsc::Sender<TurnEvent>,
    ) -> Result<TurnOutcome> {
        let next = self
            .turns
            .lock()
            .pop()
            .ok_or_else(|| anyhow::anyhow!("no more scripted turns"))?;
        if !next.text.is_empty() {
            let _ = sink
                .send(TurnEvent::TextDelta {
                    text: next.text.clone(),
                })
                .await;
        }
        Ok(next)
    }

    fn append_assistant(&self, _h: &mut AdapterHistory, _o: &TurnOutcome) {}
    fn append_tool_results(&self, _h: &mut AdapterHistory, _r: &[ToolResultStruct]) {}
}

#[tokio::test]
async fn runner_emits_init_running_done_envelope() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let adapter = StdArc::new(ScriptedAdapter {
        turns: Mutex::new(vec![TurnOutcome {
            text: "ok".into(),
            tool_calls: vec![],
            usage: Some((3, 1)),
        }]),
    });

    let runner =
        AgenticBridgeRunner::new("sess-1", "test-model", adapter, ws, Mode::Autonomous, "sys");
    let mut rx = runner
        .send_message("hi", super::super::BridgeContext::default())
        .await
        .unwrap();

    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }

    // Envelope: Init, Status:running, ... MessageDelta/Cost ..., Status:done
    assert!(matches!(events.first(), Some(BridgeEvent::Init { .. })));
    assert!(matches!(
        events.get(1),
        Some(BridgeEvent::Status { status }) if status == "running"
    ));
    assert!(events
        .iter()
        .any(|e| matches!(e, BridgeEvent::MessageDelta { text } if text == "ok")));
    assert!(events.iter().any(|e| matches!(e, BridgeEvent::Cost { .. })));
    assert!(matches!(
        events.last(),
        Some(BridgeEvent::Status { status }) if status == "done"
    ));
}

#[tokio::test]
async fn runner_maps_tool_start_end_to_bridge_events() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let adapter = StdArc::new(ScriptedAdapter {
        turns: Mutex::new(vec![
            // Turn 2: done, no more tools.
            TurnOutcome {
                text: "done".into(),
                tool_calls: vec![],
                usage: None,
            },
            // Turn 1: ask for read_file.
            TurnOutcome {
                text: String::new(),
                tool_calls: vec![ToolCallStruct {
                    id: "tc-1".into(),
                    name: "read_file".into(),
                    input: json!({"path": "a.txt"}),
                }],
                usage: None,
            },
        ]),
    });

    let runner =
        AgenticBridgeRunner::new("sess-1", "test-model", adapter, ws, Mode::Autonomous, "sys");
    let mut rx = runner
        .send_message("read it", super::super::BridgeContext::default())
        .await
        .unwrap();

    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }

    let mut saw_start = false;
    let mut saw_end = false;
    for e in &events {
        if let BridgeEvent::ToolStart {
            tool_id,
            name,
            input,
        } = e
        {
            assert_eq!(tool_id, "tc-1");
            assert_eq!(name, "read_file");
            assert_eq!(input["path"], "a.txt");
            saw_start = true;
        }
        if let BridgeEvent::ToolEnd {
            tool_id,
            output,
            is_error,
        } = e
        {
            assert_eq!(tool_id, "tc-1");
            assert!(output.contains("x"), "got: {output}");
            assert!(!is_error);
            saw_end = true;
        }
    }
    assert!(saw_start, "expected BridgeEvent::ToolStart");
    assert!(saw_end, "expected BridgeEvent::ToolEnd");
}

#[tokio::test]
async fn abort_propagates_to_loop_at_next_turn_boundary() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    // Adapter that loops on a tool call forever — only abort can
    // stop it (without abort it would burn MAX_TURNS and error).
    let adapter = StdArc::new(ScriptedAdapter {
        turns: Mutex::new(
            (0..100)
                .map(|_| TurnOutcome {
                    text: String::new(),
                    tool_calls: vec![ToolCallStruct {
                        id: "tc-loop".into(),
                        name: "list_dir".into(),
                        input: json!({}),
                    }],
                    usage: None,
                })
                .collect(),
        ),
    });

    let runner = StdArc::new(AgenticBridgeRunner::new(
        "sess-1",
        "test-model",
        adapter,
        ws,
        Mode::Autonomous,
        "sys",
    ));
    let mut rx = runner
        .send_message("loop", super::super::BridgeContext::default())
        .await
        .unwrap();

    // Let one turn complete, then abort.
    let _first = rx.recv().await.unwrap(); // Init
    let _second = rx.recv().await.unwrap(); // Status:running
    runner.abort().await;

    let mut saw_abort_error = false;
    let mut saw_done = false;
    while let Some(e) = rx.recv().await {
        if let BridgeEvent::Error { error } = &e {
            if error.contains("aborted") {
                saw_abort_error = true;
            }
        }
        if let BridgeEvent::Status { status } = &e {
            if status == "done" {
                saw_done = true;
            }
        }
    }
    assert!(saw_abort_error, "expected aborted error event");
    assert!(saw_done, "expected done status after abort");
}
