use super::{bash, delta, done, is_state};
use crate::testing::*;
use crate::*;
use serde_json::{json, Value};
use std::time::Duration;

#[tokio::test]
async fn a_send_runs_a_turn_through_preparing_running_and_idle() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Emit(delta("hi")),
        Step::Emit(done()),
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    let first = h.rt.command("s1", send("c1", "hello")).await;
    assert_eq!(
        first,
        CommandOutcome::Accepted {
            pos: LogPos { epoch: 1, seq: 1 },
            queued: false
        }
    );

    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    let types: Vec<&str> = got.iter().filter_map(|f| f["type"].as_str()).collect();
    assert_eq!(
        types,
        [
            "init",
            "command_accepted",
            "runtime_state",
            "runtime_state",
            "message_delta",
            "status",
            "runtime_state"
        ]
    );
    let states: Vec<&str> = got
        .iter()
        .filter(|f| f["type"] == "runtime_state")
        .filter_map(|f| f["state"].as_str())
        .collect();
    assert_eq!(states, ["preparing", "running", "idle"]);
    let seqs: Vec<u64> = got.iter().filter_map(|f| f["seq"].as_u64()).collect();
    assert_eq!(seqs, [0, 1, 2, 3, 4, 5, 6]); // the init carries the position 0
    assert!(got.iter().all(|f| f["session_id"] == "s1"));
    assert_eq!(got[1]["text"], "hello");
}

#[tokio::test]
async fn a_send_during_a_turn_queues_and_runs_next() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    assert!(matches!(
        h.rt.command("s1", send("c2", "two")).await,
        CommandOutcome::Accepted { queued: true, .. }
    ));
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Running).await;
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.turns_started(), ["c1", "c2"]);
}

#[tokio::test]
async fn a_retried_send_runs_once() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    let CommandOutcome::Accepted { pos, .. } = h.rt.command("s1", send("c1", "one")).await else {
        panic!()
    };
    assert_eq!(
        h.rt.command("s1", send("c1", "one")).await,
        CommandOutcome::Duplicate { pos }
    );
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.turns_started(), ["c1"]);
}

#[tokio::test]
async fn interrupt_ends_the_turn_and_the_queue_continues() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.rt.command("s1", send("c2", "two")).await;
    assert!(matches!(
        h.rt.command("s1", op("i1", Op::Interrupt)).await,
        CommandOutcome::Accepted { .. }
    ));
    settle(&h.rt, "s1", SessionState::Running).await; // c2 now
    assert_eq!(h.driver.interrupts(), 1);
    assert_eq!(h.driver.turns_started(), ["c1", "c2"]);
}

#[tokio::test]
async fn stop_ends_the_turn_and_cancels_what_was_queued() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.rt.command("s1", send("c2", "two")).await;
    h.rt.command("s1", op("x1", Op::Stop)).await;
    let got = frames(&mut sub, |f| is_state(f, "stopped")).await;
    assert!(got
        .iter()
        .any(|f| f["type"] == "send_cancelled" && f["command_id"] == "c2"));
    assert_eq!(
        (h.driver.stops(), h.driver.turns_started()),
        (1, vec!["c1".to_string()])
    );
}

#[tokio::test]
async fn losing_every_subscriber_changes_nothing_about_a_running_turn() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Hold,
        Step::Emit(delta("late")),
        Step::Emit(done()),
    ]);
    let sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    drop(sub);
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Idle).await;
    let Tail::Records(all) = h
        .store
        .tail("s1", LogPos { epoch: 1, seq: 0 })
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(all.iter().any(|r| r.payload["delta"]["text"] == "late"));
}

#[tokio::test]
async fn a_prompt_waits_for_its_own_answer() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Ask(bash("rm -rf scratch")),
        Step::Emit(done()),
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "clean up")).await;
    let got = frames(&mut sub, |f| f["type"] == "tool_permission_request").await;
    let (id, digest) = (
        got.last().unwrap()["id"].as_str().unwrap().to_string(),
        got.last().unwrap()["digest"].as_str().unwrap().to_string(),
    );
    settle(&h.rt, "s1", SessionState::WaitingApproval).await;

    let answer = |digest: &str| Op::Answer {
        prompt_id: id.clone(),
        digest: digest.into(),
        answer: json!({"approved": true}),
        always_tool: None,
    };
    assert_eq!(
        h.rt.command("s1", op("a1", answer(&"0".repeat(64)))).await,
        CommandOutcome::Rejected(RejectReason::DigestMismatch)
    );
    assert_eq!(h.rt.state("s1").await, SessionState::WaitingApproval);
    assert!(matches!(
        h.rt.command("s1", op("a2", answer(&digest))).await,
        CommandOutcome::Accepted { .. }
    ));
    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    assert!(got
        .iter()
        .any(|f| f["type"] == "prompt_resolved" && f["id"] == id.as_str()));
    assert_eq!(h.driver.answers(), [Some(json!({"approved": true}))]);
    assert_eq!(
        h.rt.command("s1", op("a3", answer(&digest))).await,
        CommandOutcome::Rejected(RejectReason::UnknownPrompt)
    );
}

#[tokio::test]
async fn an_interrupt_while_preparing_reaches_the_turn_before_the_agent_starts() {
    let h = harness().await;
    h.driver.script(vec![Step::Hold, Step::SeeInterrupted]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Preparing).await;
    h.rt.command("s1", op("i1", Op::Interrupt)).await;
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.seen_interrupted(), [true]);
}

#[tokio::test]
async fn a_turn_that_ignores_the_interrupt_is_cut_off_after_the_grace() {
    let h = harness_with(RuntimeConfig {
        turn_grace: Duration::from_millis(50),
        ..Default::default()
    })
    .await;
    h.driver
        .script(vec![Step::Running, Step::Ask(bash("ls")), Step::Park]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    frames(&mut sub, |f| f["type"] == "tool_permission_request").await;
    h.rt.interrupt("s1").await;
    assert_eq!(h.rt.state("s1").await, SessionState::Idle);
    assert_eq!(h.driver.answers(), [None], "its prompt was cancelled");
}

#[tokio::test]
async fn a_turn_that_panics_fails_and_the_queue_continues() {
    let h = harness().await;
    h.driver
        .script(vec![Step::Running, Step::Hold, Step::Panic]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    h.rt.command("s1", send("c2", "two")).await;
    h.driver.release();
    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    let failed = got
        .iter()
        .find(|f| is_state(f, "failed"))
        .expect("the crash is a state change");
    assert_eq!(
        (failed["stage"].as_str(), failed["reason"].as_str()),
        (Some("agent"), Some("turn task panicked"))
    );
    assert_eq!(h.driver.turns_started(), ["c1", "c2"]);
}

#[tokio::test]
async fn a_send_before_a_driver_is_installed_is_not_ready() {
    let store = LogStore::open_in_memory().await.unwrap();
    let rt = Supervisor::new(store, RuntimeConfig::default(), ManualClock::at(1_000_000));
    assert_eq!(
        rt.command("s1", send("c1", "one")).await,
        CommandOutcome::Rejected(RejectReason::NotReady)
    );
}

#[tokio::test]
async fn an_ended_turn_can_no_longer_write() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Idle).await;
    let stale = h.driver.last_context().expect("the turn's context");

    stale
        .emitter
        .emit(json!({"type":"tool_start","tool_id":"late","name":"Read","input":{}}))
        .await;
    let asked = tokio::time::timeout(Duration::from_secs(2), stale.prompts.ask(bash("ls"))).await;
    assert_eq!(
        asked.expect("a dead prompt book answers at once"),
        None,
        "it can't open a prompt"
    );
    assert_eq!(h.rt.state("s1").await, SessionState::Idle); // also: every message above has been handled
    let Tail::Records(all) = h
        .store
        .tail("s1", LogPos { epoch: 1, seq: 0 })
        .await
        .unwrap()
    else {
        panic!()
    };
    assert!(
        !all.iter().any(|r| r.payload["tool_id"] == "late"),
        "nor add a record"
    );
    assert!(
        !all.iter().any(|r| r.kind.as_str() == "prompt"),
        "nor record a prompt"
    );
}

// ---- Beyond the brief: the rules the actor keeps that the tests above don't reach ----

fn tool(id: &str) -> Value {
    json!({"type":"tool_start","tool_id":id,"name":"Read","input":{}})
}

/// Every record the session's log keeps.
async fn records(h: &Harness) -> Vec<Record> {
    let Tail::Records(all) = h
        .store
        .tail("s1", LogPos { epoch: 1, seq: 0 })
        .await
        .unwrap()
    else {
        panic!()
    };
    all
}

fn answer_to(prompt: &Value, always_tool: Option<&str>) -> Op {
    Op::Answer {
        prompt_id: prompt["id"].as_str().unwrap().into(),
        digest: prompt["digest"].as_str().unwrap().into(),
        answer: json!({"approved": true}),
        always_tool: always_tool.map(Into::into),
    }
}

#[tokio::test]
async fn a_command_whose_record_cannot_be_made_durable_is_refused_and_leaves_nothing_behind() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.store.fail_writes(true);
    assert_eq!(
        h.rt.command("s1", send("c1", "one")).await,
        CommandOutcome::Rejected(RejectReason::NotReady)
    );
    h.store.fail_writes(false);
    assert_eq!(
        h.rt.command("s1", send("c2", "two")).await,
        CommandOutcome::Accepted {
            pos: LogPos { epoch: 1, seq: 1 },
            queued: false
        },
        "the refused command's seq is used again"
    );
    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    assert!(
        !got.iter().any(|f| f["command_id"] == "c1"),
        "a refused command is never published"
    );
    assert!(h.store.command_pos("s1", "c1").await.unwrap().is_none());
    assert!(!records(&h)
        .await
        .iter()
        .any(|r| r.payload["command_id"] == "c1"));
    assert_eq!(h.driver.turns_started(), ["c2"]);

    assert!(
        matches!(
            h.rt.command("s1", send("c1", "one")).await,
            CommandOutcome::Accepted { .. }
        ),
        "its retry is judged afresh"
    );
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.turns_started(), ["c2", "c1"]);
}

#[tokio::test]
async fn a_send_recovers_the_log_first_and_one_that_cannot_is_refused() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Hold,
        Step::Emit(tool("t1")),
        Step::Hold,
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await; // seq 1, then preparing and running
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_writes(true);
    h.driver.release();
    frames(&mut sub, |f| f["tool_id"] == "t1").await; // seq 4: published live, though not written
    assert_eq!(
        h.rt.command("s1", send("c2", "two")).await,
        CommandOutcome::Rejected(RejectReason::NotReady)
    );
    assert_eq!(h.rt.state("s1").await, SessionState::Running);
    h.store.fail_writes(false);
    assert_eq!(
        h.rt.command("s1", send("c3", "three")).await,
        CommandOutcome::Accepted {
            pos: LogPos { epoch: 2, seq: 5 },
            queued: true
        },
        "a new epoch, after the turn's new first record"
    );
    // The recovery dropped the unwritten t1; the new epoch goes on from seq 4.
    let kept = h.store.range("s1", 1).await.unwrap();
    let kinds: Vec<&str> = kept.iter().map(|r| r.kind.as_str()).collect();
    assert_eq!(kinds, ["state", "command"], "{kept:?}");
    assert!(!kept.iter().any(|r| r.payload["tool_id"] == "t1"));
    assert!(h.store.command_pos("s1", "c2").await.unwrap().is_none());

    // The subscriber saw t1 at seq 4, which the new epoch uses again, so it is told to resync.
    let got = frames(&mut sub, |f| f["command_id"] == "c3").await;
    assert_eq!(
        (
            got[0]["type"].as_str(),
            got[0]["epoch"].as_u64(),
            got[0]["seq"].as_u64(),
            got[0]["turn"]["command_id"].as_str()
        ),
        (Some("resync"), Some(2), Some(3), Some("c1"))
    );
    assert!(
        is_state(&got[1], "running") && got[1]["seq"] == 4,
        "{got:?}"
    );
}

#[tokio::test]
async fn a_dedup_row_is_kept_until_an_hour_past_its_expiry() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    let later = |id: &str| Command {
        id: id.into(),
        owner_epoch: None,
        expires_at_ms: i64::MAX,
        op: Op::Send {
            text: "later".into(),
        },
    };
    let CommandOutcome::Accepted { pos, .. } = h.rt.command("s1", send("c1", "one")).await else {
        panic!()
    };
    settle(&h.rt, "s1", SessionState::Idle).await;

    h.clock.advance(1_600_000 + 3_600_000 - 1_000_000); // c1 expired an hour ago
    h.rt.command("s1", later("c2")).await; // its end purges
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(
        h.rt.command("s1", send("c1", "one")).await,
        CommandOutcome::Duplicate { pos },
        "a late retry still learns where it landed"
    );

    h.clock.advance(1);
    h.rt.command("s1", later("c3")).await;
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert!(h.store.command_pos("s1", "c1").await.unwrap().is_none());
    assert_eq!(h.driver.turns_started(), ["c1", "c2", "c3"]);
}

#[tokio::test]
async fn a_remembered_decision_answers_without_asking_and_is_logged_with_the_requests_id() {
    let h = harness().await;
    let spec = PromptSpec {
        id: Some("call-1".into()),
        ..bash("make")
    };
    let digest = request_digest(&spec.wire_type, &spec.tool_name, &spec.subject);
    let mut w = LogWriter::load(h.store.clone(), "s1").await.unwrap(); // as a restart leaves it
    w.meta_mut().remembered = vec![Remembered {
        digest: digest.clone(),
        answer: json!({"approved": true}),
    }];
    w.flush().await.unwrap();
    h.driver
        .script(vec![Step::Running, Step::Ask(spec), Step::Emit(done())]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "build")).await;
    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    assert_eq!(h.driver.answers(), [Some(json!({"approved": true}))]);
    assert!(!got.iter().any(|f| f["type"] == "tool_permission_request"
        || f["type"] == "prompt_resolved"
        || is_state(f, "waiting_approval")));
    let all = records(&h).await;
    let decision = all
        .iter()
        .find(|r| r.kind == RecordKind::Decision)
        .expect("the answer is logged");
    assert_eq!(
        decision.payload,
        json!({"prompt_id":"call-1","digest":digest,"answer":{"approved":true},"auto":true})
    );
}

#[tokio::test]
async fn always_allow_answers_the_tools_next_prompt_and_an_automatic_answer_has_no_prompt_id() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Ask(bash("ls")),
        Step::Ask(bash("pwd")),
        Step::Emit(done()),
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "look")).await;
    let asked = frames(&mut sub, |f| f["type"] == "tool_permission_request")
        .await
        .pop()
        .unwrap();
    settle(&h.rt, "s1", SessionState::WaitingApproval).await;
    assert!(matches!(
        h.rt.command("s1", op("a1", answer_to(&asked, Some("Bash"))))
            .await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    let types: Vec<&str> = got.iter().filter_map(|f| f["type"].as_str()).collect();
    assert_eq!(
        types,
        [
            "runtime_state",
            "command_accepted",
            "prompt_resolved",
            "runtime_state",
            "status",
            "runtime_state"
        ]
    );
    assert!(is_state(&got[0], "waiting_approval"));
    assert!(
        is_state(&got[3], "running"),
        "the last answer moves the turn back to running"
    );
    assert_eq!(
        h.driver.answers(),
        [
            Some(json!({"approved": true})),
            Some(json!({"approved": true, "auto": true}))
        ]
    );
    let decisions: Vec<Value> = records(&h)
        .await
        .into_iter()
        .filter(|r| r.kind == RecordKind::Decision)
        .map(|r| r.payload)
        .collect();
    assert_eq!(
        (
            decisions[0]["prompt_id"].clone(),
            decisions[0]["auto"].clone()
        ),
        (asked["id"].clone(), json!(false))
    );
    assert_eq!(
        (
            decisions[1]["prompt_id"].clone(),
            decisions[1]["auto"].clone()
        ),
        (Value::Null, json!(true))
    );
}

#[tokio::test]
async fn chunks_merge_until_another_frame_releases_them() {
    // A tick no test outlasts, so only the status can release the chunks.
    let h = harness_with(RuntimeConfig {
        coalesce_tick: Duration::from_secs(3_600),
        ..Default::default()
    })
    .await;
    h.driver.script(vec![
        Step::Running,
        Step::Emit(delta("a")),
        Step::Emit(delta("b")),
        Step::Emit(done()),
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    let types: Vec<&str> = got.iter().filter_map(|f| f["type"].as_str()).collect();
    assert_eq!(
        &types[types.len() - 3..],
        ["message_delta", "status", "runtime_state"]
    );
    let deltas: Vec<&Value> = got
        .iter()
        .filter(|f| f["type"] == "message_delta")
        .collect();
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0]["delta"]["text"], "ab");
}

#[tokio::test]
async fn a_held_chunk_goes_out_at_the_tick_and_the_chunk_flush_writes_it() {
    let h = harness().await;
    // The turn holds after the chunk: only the tick can release it, and only
    // the chunk flush can write it.
    h.driver
        .script(vec![Step::Running, Step::Emit(delta("a")), Step::Hold]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    let got = frames(&mut sub, |f| f["type"] == "message_delta").await;
    assert_eq!(got.last().unwrap()["delta"]["text"], "a");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !records(&h)
        .await
        .iter()
        .any(|r| r.kind == RecordKind::Chunk && r.payload["delta"]["text"] == "a")
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the chunk flush never wrote the chunk"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn control_publishes_the_drivers_frame_or_an_error() {
    let h = harness().await;
    let mut sub = h.rt.subscribe("s1", None).await;
    let set_model = op("m1", Op::Control(ControlOp::SetModel("m2".into())));
    assert!(matches!(
        h.rt.command("s1", set_model).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    let got = frames(&mut sub, |f| f["type"] == "model_set").await;
    assert_eq!(
        (got[1]["kind"].as_str(), got[2]["model"].as_str()),
        (Some("control"), Some("m2"))
    );
    assert!(got[2]["seq"].is_u64());
    h.rt.command(
        "s1",
        op("k1", Op::Control(ControlOp::AuthCode("123456".into()))),
    )
    .await;
    let got = frames(&mut sub, |f| f["type"] == "error").await;
    assert_eq!(got.last().unwrap()["error"], "no sign-in is waiting");
    assert!(
        !records(&h)
            .await
            .iter()
            .any(|r| r.payload.to_string().contains("123456")),
        "the code stays out of the log"
    );
}

#[tokio::test]
async fn an_ended_turns_handles_change_nothing_and_an_adopted_prompt_is_cancelled_at_once() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Idle).await;
    let stale = h.driver.last_context().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    stale
        .prompts
        .adopt(
            bash("ls"),
            Box::new(move |a| {
                let _ = tx.send(a);
            }),
        )
        .await;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), rx)
            .await
            .unwrap()
            .unwrap(),
        None
    );
    stale.mark_running().await;
    stale.set_meta(json!({"late": true})).await;
    let mut sub = h.rt.subscribe("s1", None).await;
    let init = frames(&mut sub, |f| f["type"] == "init")
        .await
        .pop()
        .unwrap();
    assert_eq!(
        (init["state"].as_str(), init["turn"].is_null()),
        (Some("idle"), true)
    );
}

#[tokio::test]
async fn an_interrupt_ends_idle_with_its_reason() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.rt.interrupt("s1").await;
    let idle = frames(&mut sub, |f| is_state(f, "idle"))
        .await
        .pop()
        .unwrap();
    assert_eq!(
        (idle["reason"].as_str(), idle["stage"].is_null()),
        (Some("interrupted_by_user"), true)
    );
}

#[tokio::test]
async fn a_stop_the_turn_ignores_is_cut_off_after_the_grace_and_still_cancels_the_queue() {
    let h = harness_with(RuntimeConfig {
        turn_grace: Duration::from_millis(50),
        ..Default::default()
    })
    .await;
    h.driver.script(vec![Step::Running, Step::Park]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.rt.command("s1", send("c2", "two")).await;
    h.rt.stop("s1").await;
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
    let got = frames(&mut sub, |f| is_state(f, "stopped")).await;
    assert!(got
        .iter()
        .any(|f| f["type"] == "send_cancelled" && f["command_id"] == "c2"));
    assert_eq!(
        (h.driver.stops(), h.driver.turns_started()),
        (1, vec!["c1".to_string()])
    );
}

#[tokio::test]
async fn a_subscriber_attaching_mid_turn_gets_the_turn_and_its_records_so_far() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Meta(json!({"assistant_message_id":"m1"})),
        Step::Emit(tool("t1")),
        Step::Hold,
    ]);
    let mut first = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    let seen = frames(&mut first, |f| f["tool_id"] == "t1").await;
    let mut late = h.rt.subscribe("s1", None).await;
    let got = frames(&mut late, |f| f["tool_id"] == "t1").await;
    assert_eq!(
        got[0],
        json!({"type":"init","session_id":"s1","model":"pending","epoch":1,"seq":0,
                            "state":"running","resumed":false,
                            "turn":{"command_id":"c1","meta":{"assistant_message_id":"m1"}}}),
        "just before the turn's first record"
    );
    assert_eq!(
        got[1..],
        seen[1..],
        "then the turn, as the first subscriber saw it live"
    );
}

#[tokio::test]
async fn a_turns_end_compacts_the_log_to_its_start() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Idle).await;
    let CommandOutcome::Accepted { pos, .. } = h.rt.command("s1", send("c2", "two")).await else {
        panic!()
    };
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(
        h.store.meta("s1").await.unwrap().unwrap().floor_seq,
        pos.seq
    );
    let kept = h.store.range("s1", 0).await.unwrap();
    assert_eq!(
        kept[0].payload["command_id"], "c2",
        "the first turn's records are gone"
    );
    assert!(matches!(
        h.store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { .. }
    ));
}

#[tokio::test]
async fn a_detached_turn_shows_its_prompts_and_takes_their_answers() {
    let (ctx, mut frames, turn) = detached_turn("s1");
    ctx.emitter.emit(done()).await;
    assert_eq!(
        frames.recv().await.unwrap(),
        done(),
        "a frame arrives as it was emitted"
    );
    let prompts = ctx.prompts.clone();
    let asked = tokio::spawn(async move { prompts.ask(bash("ls")).await });
    let f = frames.recv().await.unwrap();
    assert_eq!(
        turn.answer(
            f["id"].as_str().unwrap(),
            &"0".repeat(64),
            json!({"approved": true}),
            None
        )
        .await,
        Err(RejectReason::DigestMismatch)
    );
    turn.answer(
        f["id"].as_str().unwrap(),
        f["digest"].as_str().unwrap(),
        json!({"approved": true}),
        None,
    )
    .await
    .unwrap();
    assert_eq!(asked.await.unwrap(), Some(json!({"approved": true})));

    let prompts = ctx.prompts.clone();
    let asked = tokio::spawn(async move { prompts.ask(bash("pwd")).await });
    frames.recv().await.unwrap();
    turn.cancel_all();
    assert_eq!(asked.await.unwrap(), None);
    assert!(!ctx.is_interrupted());
    turn.interrupt();
    assert!(ctx.is_interrupted());
}

// ---- Fix round 1 ----

#[tokio::test]
async fn a_failed_flush_is_retried_once_per_chunk_flush_not_in_a_spin() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t1")).await;
    let before = h.store.write_attempts();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let attempts = h.store.write_attempts() - before;
    h.store.fail_writes(false);
    // One retry every 250 ms; a slow runner makes fewer, never more.
    assert!(attempts <= 6, "{attempts} write attempts in 600 ms");
}

#[tokio::test]
async fn a_stop_ends_a_running_turn_while_the_log_cannot_be_written() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_writes(true);
    let CommandOutcome::Accepted { queued: false, .. } =
        h.rt.command("s1", op("x1", Op::Stop)).await
    else {
        panic!("a stop applies whether or not the log can be written")
    };
    assert_eq!(
        (h.rt.state("s1").await, h.driver.stops()),
        (SessionState::Stopped, 1)
    );
    frames(&mut sub, |f| is_state(f, "stopped")).await;
    h.store.fail_writes(false);
    // The recovery starts a new epoch, whose meta row has the stop's effect.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let meta = h.store.meta("s1").await.unwrap().unwrap();
        if (meta.epoch, meta.state) == (2, SessionState::Stopped) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the log never recovered: {meta:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Its record went with the unwritten buffer, so a retry applies again:
    // a stop is idempotent.
    assert!(h.store.command_pos("s1", "x1").await.unwrap().is_none());
    assert!(matches!(
        h.rt.command("s1", op("x1", Op::Stop)).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
}

/// Waits until `check` holds. Panics when it doesn't within 2 s.
async fn eventually(what: &str, check: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !check() {
        assert!(tokio::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn a_stop_with_no_turn_stops_the_session_and_an_interrupt_does_nothing() {
    let h = harness().await;
    let mut sub = h.rt.subscribe("s1", None).await;
    assert!(matches!(
        h.rt.command("s1", op("x1", Op::Stop)).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
    frames(&mut sub, |f| is_state(f, "stopped")).await;
    eventually("the driver is told to stop", || h.driver.stops() == 1).await;

    assert!(matches!(
        h.rt.command("s1", op("i1", Op::Interrupt)).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
    assert_eq!(h.driver.interrupts(), 0);

    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.turns_started(), ["c1"]);
}

#[tokio::test]
async fn a_send_made_after_a_stop_waits_and_runs_once_the_turn_has_ended() {
    // The default grace, and a turn that sees the stop but returns only when
    // the test lets it: c3 always arrives while the turn is still ending.
    let (rt, driver) = gated(RuntimeConfig::default()).await;
    driver
        .hold_end
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let mut sub = rt.subscribe("s1", None).await;
    rt.command("s1", send("c1", "one")).await;
    settle(&rt, "s1", SessionState::Running).await;
    rt.command("s1", send("c2", "queued before the stop")).await;
    let stopper = rt.clone();
    let stopping = tokio::spawn(async move { stopper.command("s1", op("x1", Op::Stop)).await });
    let applied = frames(&mut sub, |f| f["type"] == "send_cancelled").await;
    assert_eq!(applied.last().unwrap()["command_id"], "c2");
    assert!(matches!(
        rt.command("s1", send("c3", "sent after the stop")).await,
        CommandOutcome::Accepted { queued: true, .. }
    ));
    driver.end_gate.add_permits(1);
    assert!(matches!(
        stopping.await.unwrap(),
        CommandOutcome::Accepted { .. }
    ));
    let got = frames(&mut sub, |f| is_state(f, "stopped")).await;
    assert!(
        !got.iter().any(|f| f["type"] == "send_cancelled"),
        "the stop cancels only what was queued when it came"
    );
    settle(&rt, "s1", SessionState::Running).await;
    assert_eq!(driver.started(), ["c1", "c3"]);
}

/// A driver whose turns run until they are interrupted, and whose interrupt
/// and control each wait for a permit of their own: a host that takes its time.
/// With `hold_end` set, an interrupted turn also waits for a permit of
/// `end_gate` before it returns.
struct Gated {
    current: std::sync::Mutex<String>,
    started: std::sync::Mutex<Vec<String>>,
    interrupted_on: std::sync::Mutex<Vec<String>>,
    interrupt_gate: tokio::sync::Semaphore,
    control_gate: tokio::sync::Semaphore,
    hold_end: std::sync::atomic::AtomicBool,
    end_gate: tokio::sync::Semaphore,
}

impl Gated {
    fn started(&self) -> Vec<String> {
        self.started.lock().unwrap().clone()
    }
    fn interrupted_on(&self) -> Vec<String> {
        self.interrupted_on.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl TurnDriver for Gated {
    async fn run_turn(&self, ctx: TurnContext, input: TurnInput) -> TurnEnd {
        *self.current.lock().unwrap() = input.command_id.clone();
        self.started.lock().unwrap().push(input.command_id);
        ctx.mark_running().await;
        while !ctx.is_interrupted() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        if self.hold_end.load(std::sync::atomic::Ordering::SeqCst) {
            self.end_gate.acquire().await.unwrap().forget();
        }
        TurnEnd::Completed
    }
    async fn interrupt(&self, _session_id: &str) {
        self.interrupt_gate.acquire().await.unwrap().forget();
        let current = self.current.lock().unwrap().clone();
        self.interrupted_on.lock().unwrap().push(current);
    }
    async fn stop(&self, _session_id: &str) {}
    async fn control(&self, _session_id: &str, op: ControlOp) -> Result<Option<Value>, String> {
        self.control_gate.acquire().await.unwrap().forget();
        match op {
            ControlOp::SetModel(model) => Ok(Some(json!({"type": "model_set", "model": model}))),
            _ => Ok(None),
        }
    }
}

async fn gated(cfg: RuntimeConfig) -> (std::sync::Arc<Supervisor>, std::sync::Arc<Gated>) {
    let store = LogStore::open_in_memory().await.unwrap();
    let rt = Supervisor::new(store, cfg, ManualClock::at(1_000_000));
    let driver = std::sync::Arc::new(Gated {
        current: Default::default(),
        started: Default::default(),
        interrupted_on: Default::default(),
        interrupt_gate: tokio::sync::Semaphore::new(0),
        control_gate: tokio::sync::Semaphore::new(0),
        hold_end: Default::default(),
        end_gate: tokio::sync::Semaphore::new(0),
    });
    rt.install_driver(driver.clone());
    (rt, driver)
}

#[tokio::test]
async fn a_slow_driver_interrupt_holds_the_next_turn_until_it_returns() {
    let (rt, driver) = gated(RuntimeConfig::default()).await;
    rt.command("s1", send("c1", "one")).await;
    settle(&rt, "s1", SessionState::Running).await;
    rt.command("s1", send("c2", "two")).await;
    assert!(matches!(
        rt.command("s1", op("i1", Op::Interrupt)).await,
        CommandOutcome::Accepted { .. }
    ));
    assert_eq!(
        rt.state("s1").await,
        SessionState::Idle,
        "c1 has ended, and c2 waits for the interrupt to return"
    );
    driver.interrupt_gate.add_permits(1);
    settle(&rt, "s1", SessionState::Running).await;
    assert_eq!(driver.started(), ["c1", "c2"]);
    assert_eq!(
        driver.interrupted_on(),
        ["c1"],
        "the interrupt reached only c1"
    );
}

#[tokio::test]
async fn a_driver_interrupt_that_never_returns_holds_the_next_turn_only_for_the_grace() {
    let grace = Duration::from_millis(100);
    let (rt, driver) = gated(RuntimeConfig {
        turn_grace: grace,
        ..Default::default()
    })
    .await;
    rt.command("s1", send("c1", "one")).await;
    settle(&rt, "s1", SessionState::Running).await;
    rt.command("s1", send("c2", "two")).await;
    let interrupted = tokio::time::Instant::now();
    rt.command("s1", op("i1", Op::Interrupt)).await;
    settle(&rt, "s1", SessionState::Running).await;
    assert!(
        interrupted.elapsed() >= grace,
        "c2 started {:?} after the interrupt",
        interrupted.elapsed()
    );
    assert_eq!(driver.started(), ["c1", "c2"]);
    assert!(
        driver.interrupted_on().is_empty(),
        "the interrupt never returned"
    );
}

/// `rt.command`, failing the test when the actor doesn't answer within 2 s.
async fn command_within(rt: &Supervisor, cmd: Command, what: &str) -> CommandOutcome {
    tokio::time::timeout(Duration::from_secs(2), rt.command("s1", cmd))
        .await
        .unwrap_or_else(|_| panic!("{what}: no answer within 2 s"))
}

fn set_model(id: &str, model: &str) -> Command {
    op(id, Op::Control(ControlOp::SetModel(model.into())))
}

#[tokio::test]
async fn a_send_made_after_a_slow_control_runs_only_after_the_controls_result() {
    let (rt, driver) = gated(RuntimeConfig::default()).await;
    let mut sub = rt.subscribe("s1", None).await;
    let controlled = command_within(&rt, set_model("m1", "m2"), "the control").await;
    assert!(matches!(controlled, CommandOutcome::Accepted { .. }));
    let sent = command_within(&rt, send("c1", "one"), "the send").await;
    assert!(matches!(
        sent,
        CommandOutcome::Accepted { queued: true, .. }
    ));
    assert_eq!(
        rt.state("s1").await,
        SessionState::Idle,
        "the send waits for the control"
    );
    driver.control_gate.add_permits(1);
    let got = frames(&mut sub, |f| is_state(f, "preparing")).await;
    let result = got
        .iter()
        .position(|f| f["type"] == "model_set")
        .expect("the control's result comes before the turn starts");
    assert_eq!(got[result]["model"], "m2");
    settle(&rt, "s1", SessionState::Running).await;
    assert_eq!(driver.started(), ["c1"]);
}

#[tokio::test]
async fn a_stop_during_a_hung_control_stops_the_turn_and_lets_the_next_send_run() {
    let (rt, driver) = gated(RuntimeConfig::default()).await;
    let mut sub = rt.subscribe("s1", None).await;
    rt.command("s1", send("c1", "one")).await;
    settle(&rt, "s1", SessionState::Running).await;
    command_within(&rt, set_model("m1", "m2"), "the control").await;
    let stopped = command_within(&rt, op("x1", Op::Stop), "the stop").await;
    assert!(matches!(stopped, CommandOutcome::Accepted { .. }));
    assert_eq!(rt.state("s1").await, SessionState::Stopped);
    let sent = command_within(&rt, send("c2", "two"), "the send after the stop").await;
    assert!(matches!(sent, CommandOutcome::Accepted { .. }));
    settle(&rt, "s1", SessionState::Running).await;
    assert_eq!(driver.started(), ["c1", "c2"]);
    driver.control_gate.add_permits(1);
    let late = frames(&mut sub, |f| f["type"] == "model_set").await;
    assert_eq!(
        late.last().unwrap()["model"],
        "m2",
        "its late result is still published"
    );
}

// ---- Fix round 2 ----

/// A driver whose control panics, and whose turns play a script.
struct PanickingControl(std::sync::Arc<ScriptedDriver>);

#[async_trait::async_trait]
impl TurnDriver for PanickingControl {
    async fn run_turn(&self, ctx: TurnContext, input: TurnInput) -> TurnEnd {
        self.0.run_turn(ctx, input).await
    }
    async fn interrupt(&self, session_id: &str) {
        self.0.interrupt(session_id).await;
    }
    async fn stop(&self, session_id: &str) {
        self.0.stop(session_id).await;
    }
    async fn control(&self, _session_id: &str, _op: ControlOp) -> Result<Option<Value>, String> {
        panic!("the host's control panics")
    }
}

#[tokio::test]
async fn a_control_that_panics_still_lets_the_next_send_run() {
    let store = LogStore::open_in_memory().await.unwrap();
    let rt = Supervisor::new(store, RuntimeConfig::default(), ManualClock::at(1_000_000));
    let scripted = ScriptedDriver::new();
    scripted.script(vec![Step::Running, Step::Emit(done())]);
    rt.install_driver(std::sync::Arc::new(PanickingControl(scripted.clone())));

    assert!(matches!(
        rt.command("s1", set_model("m1", "m2")).await,
        CommandOutcome::Accepted { .. }
    ));
    assert!(matches!(
        rt.command("s1", send("c1", "one")).await,
        CommandOutcome::Accepted { .. }
    ));
    eventually("the send after the panicked control runs", || {
        scripted.turns_started() == ["c1"]
    })
    .await;
    settle(&rt, "s1", SessionState::Idle).await;

    rt.command("s1", set_model("m2", "m3")).await;
    rt.command("s1", send("c2", "two")).await;
    eventually("a later control doesn't wait forever either", || {
        scripted.turns_started() == ["c1", "c2"]
    })
    .await;
}

#[tokio::test]
async fn interrupt_and_stop_apply_when_the_log_cannot_be_read() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_reads(true);
    assert!(matches!(
        h.rt.command("s1", op("i1", Op::Interrupt)).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    assert_eq!(h.rt.state("s1").await, SessionState::Idle);
    assert_eq!(
        h.rt.command("s1", send("c2", "two")).await,
        CommandOutcome::Rejected(RejectReason::NotReady),
        "a send that can't be told from a retry still waits for the log"
    );

    h.store.fail_reads(false);
    h.rt.command("s1", send("c2", "two")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_reads(true);
    assert!(matches!(
        h.rt.command("s1", op("x1", Op::Stop)).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
    h.store.fail_reads(false);
    assert_eq!(h.driver.turns_started(), ["c1", "c2"]);
}

#[tokio::test]
async fn a_late_interrupt_is_refused_when_the_log_cannot_be_read_too() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_reads(true);
    let late = Command {
        expires_at_ms: h.clock.now_ms() - 1,
        ..op("i1", Op::Interrupt)
    };
    assert_eq!(
        h.rt.command("s1", late).await,
        CommandOutcome::Rejected(RejectReason::Expired)
    );
    assert_eq!(h.rt.state("s1").await, SessionState::Running);
    h.store.fail_reads(false);
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.interrupts(), 0, "the turn ran to its end");
}

#[tokio::test]
async fn a_stop_from_another_owner_is_refused_when_the_log_cannot_be_read_too() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_reads(true);
    let stale = Command {
        owner_epoch: Some(7), // the session's is 0
        ..op("x1", Op::Stop)
    };
    assert_eq!(
        h.rt.command("s1", stale).await,
        CommandOutcome::Rejected(RejectReason::StaleOwner)
    );
    assert_eq!(h.rt.state("s1").await, SessionState::Running);
    h.store.fail_reads(false);
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.stops(), 0, "the turn ran to its end");
}

#[tokio::test]
async fn a_current_stop_on_time_still_applies_when_the_log_cannot_be_read() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_reads(true);
    let current = Command {
        owner_epoch: Some(0),
        expires_at_ms: h.clock.now_ms(), // a command arriving at its expiry is on time
        ..op("x1", Op::Stop)
    };
    assert!(matches!(
        h.rt.command("s1", current).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
    h.store.fail_reads(false);
}

#[tokio::test]
async fn waits_too_long_to_count_from_now_never_end_the_actor() {
    let h = harness_with(RuntimeConfig {
        idle_evict: Duration::MAX,
        coalesce_tick: Duration::MAX,
        chunk_flush: Duration::MAX,
        turn_grace: Duration::MAX,
        ..Default::default()
    })
    .await;
    // On this single-threaded runtime, once `state` answers, the actor has
    // also scheduled what comes next; an actor that panicked doing so has
    // closed its mailbox.
    h.rt.publish("s1", tool("t1")).await;
    h.rt.state("s1").await;
    assert_eq!(h.rt.live_actors(), 1, "an idle actor lives on");

    let thinking = json!({"type":"thinking","text":"b"});
    h.driver.script(vec![
        Step::Running,
        Step::Emit(delta("a")),
        Step::Emit(thinking),
        Step::SeeInterrupted,
        Step::Hold,
    ]);
    h.rt.command("s1", send("c1", "one")).await;
    eventually("the turn has emitted", || {
        !h.driver.seen_interrupted().is_empty()
    })
    .await;
    h.rt.state("s1").await; // a chunk held, another waiting for the chunk flush
    assert_eq!(h.rt.live_actors(), 1, "a turn's chunks are scheduled");
    assert!(matches!(
        h.rt.command("s1", op("x1", Op::Stop)).await,
        CommandOutcome::Accepted { .. }
    ));
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
    assert_eq!(h.rt.live_actors(), 1, "a Stop's grace is scheduled");

    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t2")).await;
    h.rt.state("s1").await;
    assert_eq!(h.rt.live_actors(), 1, "a recovery is scheduled");
    h.store.fail_writes(false);
}
