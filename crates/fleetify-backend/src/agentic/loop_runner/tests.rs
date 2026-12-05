use super::*;
use crate::agentic::catalog::catalog_v1;
use crate::agentic::events::{AdapterHistory, TurnOutcome};
use crate::agentic::executor::{ToolCall, ToolResult};
use crate::agentic::permissions::StaticGate;
use anyhow::Result;
use parking_lot::Mutex;
use serde_json::json;
use std::sync::Arc;
use tempfile::tempdir;

/// Scripted adapter for unit-testing the driver. Each "turn" produces a
/// pre-baked `TurnOutcome`; tool results are appended to a shared log
/// so tests can assert ordering and that the executor actually ran.
struct MockAdapter {
    scripted_turns: Mutex<Vec<TurnOutcome>>,
    recorded_results: Arc<Mutex<Vec<Vec<ToolResult>>>>,
    recorded_assistants: Arc<Mutex<Vec<TurnOutcome>>>,
}

#[async_trait::async_trait]
impl ToolAdapter for MockAdapter {
    fn init_history(&self, _system: &str, _user: &str) -> AdapterHistory {
        AdapterHistory::default()
    }

    async fn execute_turn(
        &self,
        _history: &AdapterHistory,
        _catalog: &[Tool],
        sink: &mpsc::Sender<TurnEvent>,
    ) -> Result<TurnOutcome> {
        let next = self
            .scripted_turns
            .lock()
            .pop()
            .ok_or_else(|| anyhow!("mock adapter ran out of scripted turns"))?;
        // Mimic real adapters streaming text before returning the
        // consolidated outcome.
        if !next.text.is_empty() {
            let _ = sink
                .send(TurnEvent::TextDelta {
                    text: next.text.clone(),
                })
                .await;
        }
        Ok(next)
    }

    fn append_assistant(&self, _history: &mut AdapterHistory, outcome: &TurnOutcome) {
        self.recorded_assistants.lock().push(outcome.clone());
    }

    fn append_tool_results(&self, _history: &mut AdapterHistory, results: &[ToolResult]) {
        self.recorded_results.lock().push(results.to_vec());
    }
}

fn mk_call(name: &str, input: serde_json::Value) -> ToolCall {
    ToolCall {
        id: format!("tc-{name}"),
        name: name.into(),
        input,
    }
}

#[tokio::test]
async fn loop_terminates_when_model_emits_no_tool_calls() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let adapter = MockAdapter {
        // .pop() reads last-first, so push in REVERSE turn order.
        scripted_turns: Mutex::new(vec![TurnOutcome {
            text: "Hello world".into(),
            tool_calls: vec![],
            usage: Some((10, 5)),
        }]),
        recorded_results: Arc::new(Mutex::new(Vec::new())),
        recorded_assistants: Arc::new(Mutex::new(Vec::new())),
    };
    let (tx, mut rx) = mpsc::channel(32);

    drive_agentic_loop(
        &adapter,
        &ws,
        Mode::Autonomous,
        &StaticGate(true),
        "sys",
        "user msg".into(),
        &catalog_v1(),
        tx,
        Arc::new(AtomicBool::new(false)),
        None,
    )
    .await
    .unwrap();

    // Sink received: TextDelta, Usage. No tool events because the
    // model emitted no tool_calls.
    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }
    assert!(matches!(events[0], TurnEvent::TextDelta { .. }));
    assert!(matches!(events[1], TurnEvent::Usage { .. }));
    assert_eq!(events.len(), 2);
}

#[tokio::test]
async fn loop_executes_tool_calls_and_feeds_results_back() {
    let dir = tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
    let ws = Workspace::new(dir.path()).unwrap();

    let recorded_results = Arc::new(Mutex::new(Vec::new()));
    let recorded_assistants = Arc::new(Mutex::new(Vec::new()));

    let adapter = MockAdapter {
        scripted_turns: Mutex::new(vec![
            // Turn 2 (popped second): no tools, done.
            TurnOutcome {
                text: "Found it!".into(),
                tool_calls: vec![],
                usage: None,
            },
            // Turn 1 (popped first): ask to read_file.
            TurnOutcome {
                text: String::new(),
                tool_calls: vec![mk_call("read_file", json!({"path": "a.txt"}))],
                usage: None,
            },
        ]),
        recorded_results: recorded_results.clone(),
        recorded_assistants: recorded_assistants.clone(),
    };
    let (tx, mut rx) = mpsc::channel(32);

    drive_agentic_loop(
        &adapter,
        &ws,
        Mode::Autonomous,
        &StaticGate(true),
        "sys",
        "user msg".into(),
        &catalog_v1(),
        tx,
        Arc::new(AtomicBool::new(false)),
        None,
    )
    .await
    .unwrap();

    // Drive emitted: ToolStart, ToolEnd, then on turn 2 TextDelta.
    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }
    let mut saw_start = false;
    let mut saw_end = false;
    let mut saw_text = false;
    for e in &events {
        match e {
            TurnEvent::ToolStart { call } if call.name == "read_file" => saw_start = true,
            TurnEvent::ToolEnd { result } => {
                saw_end = true;
                // a.txt only has "hello\n" so 1 line + line-number prefix.
                assert!(result.content.contains("hello"));
                assert!(!result.is_error);
            }
            TurnEvent::TextDelta { text } if text == "Found it!" => {
                saw_text = true;
            }
            _ => {}
        }
    }
    assert!(saw_start, "expected ToolStart");
    assert!(saw_end, "expected ToolEnd");
    assert!(saw_text, "expected final TextDelta");

    // Adapter was asked to append assistant turn (twice — once per turn).
    assert_eq!(recorded_assistants.lock().len(), 2);
    // And tool results once (after the tool turn).
    assert_eq!(recorded_results.lock().len(), 1);
    assert_eq!(recorded_results.lock()[0].len(), 1);
}

#[tokio::test]
async fn loop_errors_out_at_max_turns() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();

    // Script enough tool-call turns to exceed MAX_TURNS.
    let mut scripted: Vec<TurnOutcome> = (0..MAX_TURNS + 5)
        .map(|_| TurnOutcome {
            text: String::new(),
            tool_calls: vec![mk_call("list_dir", json!({}))],
            usage: None,
        })
        .collect();
    scripted.reverse(); // pop order

    let adapter = MockAdapter {
        scripted_turns: Mutex::new(scripted),
        recorded_results: Arc::new(Mutex::new(Vec::new())),
        recorded_assistants: Arc::new(Mutex::new(Vec::new())),
    };
    let (tx, mut rx) = mpsc::channel(MAX_TURNS * 4);

    let err = drive_agentic_loop(
        &adapter,
        &ws,
        Mode::Autonomous,
        &StaticGate(true),
        "sys",
        "user".into(),
        &catalog_v1(),
        tx,
        Arc::new(AtomicBool::new(false)),
        None,
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("MAX_TURNS"));

    let mut error_event_seen = false;
    while let Some(e) = rx.recv().await {
        if let TurnEvent::Error { message } = e {
            if message.contains("MAX_TURNS") {
                error_event_seen = true;
            }
        }
    }
    assert!(error_event_seen, "expected MAX_TURNS Error event in sink");
}

#[tokio::test]
async fn loop_surfaces_provider_error_via_sink_and_returns_err() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();

    let adapter = MockAdapter {
        scripted_turns: Mutex::new(vec![]), // No turns scripted → execute_turn errors.
        recorded_results: Arc::new(Mutex::new(Vec::new())),
        recorded_assistants: Arc::new(Mutex::new(Vec::new())),
    };
    let (tx, mut rx) = mpsc::channel(8);

    let err = drive_agentic_loop(
        &adapter,
        &ws,
        Mode::Autonomous,
        &StaticGate(true),
        "sys",
        "user".into(),
        &catalog_v1(),
        tx,
        Arc::new(AtomicBool::new(false)),
        None,
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("ran out of scripted turns"));

    let mut error_event_seen = false;
    while let Some(e) = rx.recv().await {
        if let TurnEvent::Error { message } = e {
            if message.contains("provider error") {
                error_event_seen = true;
            }
        }
    }
    assert!(error_event_seen);
}

#[tokio::test]
async fn chat_mode_refused_tool_still_completes_loop() {
    // In chat mode, write_file is refused — but the turn doesn't crash.
    // The model gets a tool_result with is_error: true and gets to
    // respond to it. This test simulates a 2-turn flow where the model
    // tries write, gets denied, then gives up.
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();

    let adapter = MockAdapter {
        scripted_turns: Mutex::new(vec![
            // Turn 2: model gives up, no more tools.
            TurnOutcome {
                text: "OK I can't write — here's the code instead".into(),
                tool_calls: vec![],
                usage: None,
            },
            // Turn 1: model tries write_file (will be refused).
            TurnOutcome {
                text: String::new(),
                tool_calls: vec![mk_call(
                    "write_file",
                    json!({"path": "x.txt", "content": "x"}),
                )],
                usage: None,
            },
        ]),
        recorded_results: Arc::new(Mutex::new(Vec::new())),
        recorded_assistants: Arc::new(Mutex::new(Vec::new())),
    };
    let (tx, mut rx) = mpsc::channel(32);

    drive_agentic_loop(
        &adapter,
        &ws,
        Mode::Chat,
        // Gate denies — model gets a `User denied permission` tool
        // error and adapts on the next turn instead of looping.
        &StaticGate(false),
        "sys",
        "user".into(),
        &catalog_v1(),
        tx,
        Arc::new(AtomicBool::new(false)),
        None,
    )
    .await
    .unwrap();

    let mut saw_error_result = false;
    while let Some(e) = rx.recv().await {
        if let TurnEvent::ToolEnd { result } = e {
            if result.is_error && result.content.contains("denied permission") {
                saw_error_result = true;
            }
        }
    }
    assert!(saw_error_result, "expected tool refusal in Chat mode");
    assert!(
        !dir.path().join("x.txt").exists(),
        "Chat-mode refusal must not actually write"
    );
}

/// Adapter whose single turn ends with the given tool calls, and which
/// sets the abort flag while it "streams" — a Stop click landing mid-turn.
struct StopDuringTurn {
    aborted: Arc<AtomicBool>,
    tool_calls: Vec<ToolCall>,
}

#[async_trait::async_trait]
impl ToolAdapter for StopDuringTurn {
    fn init_history(&self, _system: &str, _user: &str) -> AdapterHistory {
        AdapterHistory::default()
    }

    async fn execute_turn(
        &self,
        _history: &AdapterHistory,
        _catalog: &[Tool],
        _sink: &mpsc::Sender<TurnEvent>,
    ) -> Result<TurnOutcome> {
        self.aborted.store(true, Ordering::SeqCst);
        Ok(TurnOutcome {
            text: String::new(),
            tool_calls: self.tool_calls.clone(),
            usage: None,
        })
    }

    fn append_assistant(&self, _history: &mut AdapterHistory, _outcome: &TurnOutcome) {}

    fn append_tool_results(&self, _history: &mut AdapterHistory, _results: &[ToolResult]) {}
}

#[tokio::test]
async fn abort_during_a_turn_skips_that_turns_tool_calls() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let aborted = Arc::new(AtomicBool::new(false));
    let adapter = StopDuringTurn {
        aborted: aborted.clone(),
        tool_calls: vec![mk_call(
            "write_file",
            json!({"path": "after-stop.txt", "content": "x"}),
        )],
    };
    let (tx, mut rx) = mpsc::channel(32);

    let err = drive_agentic_loop(
        &adapter,
        &ws,
        Mode::Autonomous,
        &StaticGate(true),
        "sys",
        "user".into(),
        &catalog_v1(),
        tx,
        aborted,
        None,
    )
    .await
    .unwrap_err();

    assert!(err.to_string().contains("aborted"));
    assert!(
        !dir.path().join("after-stop.txt").exists(),
        "a tool call from the turn the user stopped must not run"
    );
    let mut saw_tool_start = false;
    while let Some(e) = rx.recv().await {
        saw_tool_start |= matches!(e, TurnEvent::ToolStart { .. });
    }
    assert!(!saw_tool_start, "no tool should have started after Stop");
}

#[tokio::test]
async fn abort_stops_a_running_command_promptly() {
    let dir = tempdir().unwrap();
    let ws = Workspace::new(dir.path()).unwrap();
    let aborted = Arc::new(AtomicBool::new(false));
    let command = if cfg!(windows) {
        r"%SystemRoot%\System32\ping.exe -n 30 127.0.0.1 >NUL"
    } else {
        "sleep 30"
    };
    let adapter = MockAdapter {
        scripted_turns: Mutex::new(vec![TurnOutcome {
            text: String::new(),
            tool_calls: vec![mk_call(
                "run_command",
                json!({"command": command, "timeout_secs": 60}),
            )],
            usage: None,
        }]),
        recorded_results: Arc::new(Mutex::new(Vec::new())),
        recorded_assistants: Arc::new(Mutex::new(Vec::new())),
    };
    let (tx, _rx) = mpsc::channel(32);

    let flag = aborted.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        flag.store(true, Ordering::SeqCst);
    });
    let started = std::time::Instant::now();
    let err = drive_agentic_loop(
        &adapter,
        &ws,
        Mode::Autonomous,
        &StaticGate(true),
        "sys",
        "user".into(),
        &catalog_v1(),
        tx,
        aborted,
        None,
    )
    .await
    .unwrap_err();

    assert!(err.to_string().contains("aborted"));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "Stop should end a running command, not wait out its 30 s"
    );
}
