use super::{bash, delta, done, is_state};
use crate::testing::*;
use crate::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn tool(id: &str) -> serde_json::Value {
    json!({"type":"tool_start","tool_id":id,"name":"Read","input":{}})
}
fn counting() -> (InterruptFn, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    (
        Arc::new(move || {
            let c = Arc::clone(&c);
            Box::pin(async move {
                c.fetch_add(1, Ordering::SeqCst);
            })
        }),
        calls,
    )
}
/// The next process: a second supervisor over the same log.
fn next_process(h: &Harness) -> (Arc<Supervisor>, Arc<ScriptedDriver>) {
    let rt = Supervisor::new(h.store.clone(), RuntimeConfig::default(), h.clock.clone());
    let driver = ScriptedDriver::new();
    rt.install_driver(driver.clone());
    (rt, driver)
}

#[tokio::test]
async fn a_turn_alive_at_a_crash_is_marked_interrupted_in_a_new_epoch() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;

    let (rt, _) = next_process(&h);
    assert_eq!(rt.reconcile(&["s2".to_string()]).await, ["s1", "s2"]);
    assert_eq!(rt.state("s1").await, SessionState::Interrupted);
    assert_eq!(rt.state("s2").await, SessionState::Interrupted);
    let mut sub = rt.subscribe("s1", Some(LogPos { epoch: 1, seq: 3 })).await;
    let init = sub.next().await.unwrap().to_wire("s1");
    assert_eq!(
        (init["resumed"].as_bool(), init["epoch"].as_u64()),
        (Some(false), Some(2))
    );
    assert!(init["turn"].is_null());
    assert!(rt.reconcile(&[]).await.is_empty(), "only once");
}

#[tokio::test]
async fn a_decision_given_before_the_crash_is_applied_once_when_the_agent_asks_again() {
    let h = harness().await;
    h.driver
        .script(vec![Step::Running, Step::Ask(bash("make")), Step::Hold]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "build")).await;
    let got = frames(&mut sub, |f| f["type"] == "tool_permission_request").await;
    let p = got.last().unwrap();
    h.rt.command(
        "s1",
        op(
            "a1",
            Op::Answer {
                prompt_id: p["id"].as_str().unwrap().into(),
                digest: p["digest"].as_str().unwrap().into(),
                answer: json!({"approved": true}),
                always_tool: None,
            },
        ),
    )
    .await;
    settle(&h.rt, "s1", SessionState::Running).await; // the process dies here, mid-turn

    let (rt, driver) = next_process(&h);
    rt.reconcile(&[]).await;
    driver.script(vec![
        Step::Running,
        Step::Ask(bash("make")),
        Step::Ask(bash("make")),
    ]);
    let mut sub = rt.subscribe("s1", None).await;
    rt.command("s1", send("c2", "again")).await;
    let got = frames(&mut sub, |f| f["type"] == "tool_permission_request").await;
    assert_eq!(
        driver.answers(),
        [Some(json!({"approved": true}))],
        "the first ask was answered from memory"
    );
    assert_eq!(
        got.iter()
            .filter(|f| f["type"] == "tool_permission_request")
            .count(),
        1,
        "the second ask reaches a person"
    );
}

#[tokio::test]
async fn an_external_turn_and_a_send_never_overlap() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    let (interrupt, _) = counting();
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    assert_eq!(h.rt.state("s1").await, SessionState::Running);
    let mut sub = h.rt.subscribe("s1", None).await;
    assert!(matches!(
        h.rt.command("s1", send("c1", "hi")).await,
        CommandOutcome::Accepted { queued: true, .. }
    ));
    ext.emitter().emit(tool("t1")).await;
    assert!(
        h.driver.turns_started().is_empty(),
        "the send waits for the external turn"
    );
    ext.finish(TurnEnd::Completed).await;
    let got = frames(&mut sub, |f| f["type"] == "status").await; // c1's own turn got to its end
    let tool_at = got.iter().position(|f| f["tool_id"] == "t1").unwrap();
    let c1_starts = got.iter().rposition(|f| is_state(f, "preparing")).unwrap();
    assert!(tool_at < c1_starts);
    assert_eq!(h.driver.turns_started(), ["c1"]);
}

#[tokio::test]
async fn stop_reaches_an_external_turn() {
    let h = harness().await;
    let (interrupt, calls) = counting();
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    h.rt.stop("s1").await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    ext.finish(TurnEnd::Completed).await;
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
}

#[tokio::test]
async fn a_forgotten_session_stops_and_a_late_frame_does_not_bring_its_log_back() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.rt.forget("s1").await;
    assert_eq!(h.driver.stops(), 1);
    h.rt.publish("s1", done()).await; // a straggler from the dying turn
    assert!(h.store.meta("s1").await.unwrap().is_none());
    assert_eq!(
        h.rt.command("s1", send("c2", "two")).await,
        CommandOutcome::Rejected(RejectReason::NotReady)
    );
}

#[tokio::test]
async fn clearing_the_log_starts_a_new_epoch() {
    let h = harness().await;
    h.rt.publish("s1", tool("t1")).await;
    h.rt.reset_log("s1").await;
    let mut sub =
        h.rt.subscribe("s1", Some(LogPos { epoch: 1, seq: 1 }))
            .await;
    let init = sub.next().await.unwrap().to_wire("s1");
    assert_eq!(
        (init["resumed"].as_bool(), init["epoch"].as_u64()),
        (Some(false), Some(2))
    );
}

#[tokio::test]
async fn clearing_the_log_deletes_the_old_epochs_records_at_once() {
    let h = harness().await;
    h.rt.publish("s1", tool("t1")).await;
    h.rt.publish("s1", tool("t2")).await;
    h.rt.reset_log("s1").await;
    let left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM records WHERE session_id = 's1' AND epoch = 1")
            .fetch_one(h.store.pool())
            .await
            .unwrap();
    assert_eq!(
        left, 0,
        "a cleared transcript leaves nothing behind in the log"
    );
}

#[tokio::test]
async fn when_the_log_cannot_be_written_the_turn_still_streams_and_resumes_start_fresh() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Emit(tool("a")),
        Step::Hold,
        Step::Emit(tool("b")),
        Step::Emit(done()),
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    let got = frames(&mut sub, |f| f["tool_id"] == "a").await;
    let last = got.last().unwrap()["seq"].as_u64().unwrap();

    h.store.fail_writes(true);
    h.driver.release();
    let got = frames(&mut sub, |f| f["type"] == "status").await;
    assert!(
        got.iter().any(|f| f["tool_id"] == "b"),
        "live delivery goes on"
    );
    h.store.fail_writes(false);
    let mut again =
        h.rt.subscribe(
            "s1",
            Some(LogPos {
                epoch: 1,
                seq: last,
            }),
        )
        .await;
    assert_eq!(again.next().await.unwrap().to_wire("s1")["resumed"], false);
}

#[tokio::test]
async fn the_log_keeps_the_last_finished_turn_and_drops_older_ones() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    let mut starts = Vec::new();
    for id in ["c1", "c2", "c3"] {
        let CommandOutcome::Accepted { pos, .. } = h.rt.command("s1", send(id, "go")).await else {
            panic!()
        };
        starts.push(pos);
        settle(&h.rt, "s1", SessionState::Idle).await;
    }
    assert!(matches!(
        h.store.tail("s1", starts[1]).await.unwrap(),
        Tail::Gone
    ));
    assert!(
        matches!(h.store.tail("s1", starts[2]).await.unwrap(), Tail::Records(r) if !r.is_empty())
    );
    assert!(matches!(
        h.store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { .. }
    ));
}

#[tokio::test]
async fn frames_outside_a_turn_do_not_pile_up_forever() {
    let h = harness_with(RuntimeConfig {
        max_retained: 20,
        retain_after_cut: 5,
        ..Default::default()
    })
    .await;
    for n in 0..30 {
        h.rt.publish("s1", tool(&format!("t{n}"))).await;
    }
    h.rt.shutdown().await;
    let meta = h.store.meta("s1").await.unwrap().unwrap();
    assert!(
        meta.next_seq - meta.floor_seq <= 20,
        "floor {} next {}",
        meta.floor_seq,
        meta.next_seq
    );
}

#[tokio::test]
async fn an_idle_actor_is_evicted_and_returns_with_its_state() {
    let h = harness_with(RuntimeConfig {
        idle_evict: Duration::from_millis(50),
        ..Default::default()
    })
    .await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Idle).await;
    // A bounded wait: load can make the eviction come later, never wrong.
    eventually("the idle actor is evicted", || h.rt.live_actors() == 0).await;
    assert!(matches!(
        h.rt.command("s1", send("c1", "one")).await,
        CommandOutcome::Duplicate { .. }
    ));
}

// ---- Beyond the brief: the decisions the tests above don't reach ----

const HOUR: Duration = Duration::from_secs(3_600);

fn thinking(text: &str) -> serde_json::Value {
    json!({"type":"thinking","text":text})
}

/// How many rows of `table` the session `s1` has.
async fn rows(h: &Harness, table: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM {table} WHERE session_id = 's1'"
    )))
    .fetch_one(h.store.pool())
    .await
    .unwrap()
}

/// Every event the subscription has left, up to its end. Panics when it
/// doesn't end within 2 s.
async fn until_the_end(sub: &mut Subscription) -> Vec<serde_json::Value> {
    let mut got = Vec::new();
    loop {
        let next = tokio::time::timeout(Duration::from_secs(2), sub.next())
            .await
            .unwrap_or_else(|_| panic!("the subscription never ended; got {got:?}"));
        match next {
            Some(event) => got.push(event.to_wire("s1")),
            None => return got,
        }
    }
}

/// Waits until `check` holds. Panics when it doesn't within 2 s.
async fn eventually(what: &str, check: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while !check() {
        assert!(tokio::time::Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn answer_to(prompt: &serde_json::Value) -> Op {
    Op::Answer {
        prompt_id: prompt["id"].as_str().unwrap().into(),
        digest: prompt["digest"].as_str().unwrap().into(),
        answer: json!({"approved": true}),
        always_tool: None,
    }
}

#[tokio::test]
async fn forgetting_a_session_never_writes_what_it_still_held_and_nothing_starts_it_again() {
    // No tick and no chunk flush: only what the test does writes.
    let h = harness_with(RuntimeConfig {
        coalesce_tick: HOUR,
        chunk_flush: HOUR,
        ..Default::default()
    })
    .await;
    h.rt.publish("s1", tool("t1")).await; // written at once
    h.rt.publish("s1", delta("a")).await; // held
    h.rt.publish("s1", thinking("b")).await; // a goes to the writer's buffer, b is held
    h.rt.state("s1").await; // every publish was handled
    assert_eq!(rows(&h, "records").await, 1, "a is still unwritten");

    h.rt.forget("s1").await;
    assert!(h.store.meta("s1").await.unwrap().is_none());
    assert_eq!(rows(&h, "records").await, 0);

    h.rt.publish("s1", tool("late")).await;
    h.rt.stop("s1").await; // on a session the log never saw, this would start a log
    h.rt.interrupt("s1").await;
    assert_eq!(h.rt.state("s1").await, SessionState::Idle);
    let mut sub = h.rt.subscribe("s1", None).await;
    assert!(
        sub.next().await.is_none(),
        "a subscription to it ends at once"
    );
    let (interrupt, _) = counting();
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    assert!(ext.is_ended());
    ext.emitter().emit(tool("x")).await;
    ext.finish(TurnEnd::Completed).await;
    assert_eq!(h.rt.live_actors(), 0, "no actor started again");
    assert!(h.store.meta("s1").await.unwrap().is_none());
    assert_eq!(rows(&h, "records").await, 0);
}

#[tokio::test]
async fn a_full_subscription_does_not_bring_a_forgotten_session_back() {
    let h = harness_with(RuntimeConfig {
        subscriber_buffer: 2,
        ..Default::default()
    })
    .await;
    let mut sub = h.rt.subscribe("s1", None).await;
    for n in 0..5 {
        h.rt.publish("s1", tool(&format!("t{n}"))).await;
    }
    h.rt.state("s1").await; // the third didn't fit, so it was detached
    h.rt.forget("s1").await;

    let got = until_the_end(&mut sub).await;
    let tools: Vec<&str> = got.iter().filter_map(|f| f["tool_id"].as_str()).collect();
    assert_eq!(tools, ["t0", "t1"], "what it buffered, then the end");
    assert_eq!(h.rt.live_actors(), 0, "its re-attach started no actor");
    assert!(h.store.meta("s1").await.unwrap().is_none());
}

#[tokio::test]
async fn after_shutdown_nothing_starts_an_actor_again_and_the_driver_is_let_go() {
    let h = harness_with(RuntimeConfig {
        subscriber_buffer: 2,
        ..Default::default()
    })
    .await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await; // three frames: more than it buffers
    settle(&h.rt, "s1", SessionState::Running).await;
    h.rt.shutdown().await;

    until_the_end(&mut sub).await;
    assert_eq!(h.rt.live_actors(), 0, "its re-attach started no actor");
    assert_eq!(
        h.rt.command("s1", send("c2", "two")).await,
        CommandOutcome::Rejected(RejectReason::NotReady)
    );
    h.rt.stop("s2").await;
    assert!(h.rt.subscribe("s1", None).await.next().await.is_none());
    assert_eq!(h.rt.live_actors(), 0);
    assert!(h.store.meta("s2").await.unwrap().is_none());
    assert!(h
        .rt
        .begin_external_turn("s1", counting().0)
        .await
        .is_ended());
    let meta = h.store.meta("s1").await.unwrap().unwrap();
    assert_eq!(
        meta.state,
        SessionState::Running,
        "the next process reconciles the turn"
    );
    eventually("the runtime lets go of the driver", || {
        Arc::strong_count(&h.driver) == 1
    })
    .await;
}

/// A driver whose stop returns only once the test lets it.
struct SlowStop {
    gate: tokio::sync::Semaphore,
}

#[async_trait::async_trait]
impl TurnDriver for SlowStop {
    async fn run_turn(&self, _ctx: TurnContext, _input: TurnInput) -> TurnEnd {
        TurnEnd::Completed
    }
    async fn interrupt(&self, _session_id: &str) {}
    async fn stop(&self, _session_id: &str) {
        if let Ok(permit) = self.gate.acquire().await {
            permit.forget();
        }
    }
    async fn control(
        &self,
        _session_id: &str,
        _op: ControlOp,
    ) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }
}

#[tokio::test]
async fn an_actor_is_not_evicted_while_a_call_to_the_driver_is_still_out() {
    let store = LogStore::open_in_memory().await.unwrap();
    let cfg = RuntimeConfig {
        idle_evict: Duration::from_millis(50),
        // The call stops holding turns back long before the test lets it return.
        turn_grace: Duration::from_millis(50),
        ..Default::default()
    };
    let rt = Supervisor::new(store, cfg, ManualClock::at(1_000_000));
    let driver = Arc::new(SlowStop {
        gate: tokio::sync::Semaphore::new(0),
    });
    rt.install_driver(driver.clone());
    rt.stop("s1").await; // no turn: the driver is told to stop, and that call hangs
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(rt.live_actors(), 1, "the call hasn't returned");
    driver.gate.add_permits(1);
    eventually("the actor is evicted once the call returns", || {
        rt.live_actors() == 0
    })
    .await;
}

#[tokio::test]
async fn an_actor_is_not_evicted_while_it_holds_records_not_yet_written() {
    let h = harness_with(RuntimeConfig {
        idle_evict: Duration::from_millis(50),
        coalesce_tick: HOUR,
        chunk_flush: HOUR,
        ..Default::default()
    })
    .await;
    h.rt.publish("s1", delta("a")).await;
    h.rt.publish("s1", thinking("b")).await; // a is in the writer's buffer, b is held
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.rt.live_actors(), 1);
    assert_eq!(rows(&h, "records").await, 0);

    h.rt.publish("s1", tool("t1")).await; // releases b and writes everything
    eventually("the actor is evicted once its records are written", || {
        h.rt.live_actors() == 0
    })
    .await;
    assert_eq!(rows(&h, "records").await, 3);
}

#[tokio::test]
async fn an_actor_whose_log_cannot_be_written_is_not_evicted_until_it_recovers() {
    let h = harness_with(RuntimeConfig {
        idle_evict: Duration::from_millis(50),
        ..Default::default()
    })
    .await;
    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t1")).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(h.rt.live_actors(), 1);
    h.store.fail_writes(false);
    eventually("the actor is evicted once its log recovers", || {
        h.rt.live_actors() == 0
    })
    .await;
    assert_eq!(h.store.meta("s1").await.unwrap().unwrap().epoch, 2);
}

#[tokio::test]
async fn the_turn_that_had_the_remembered_decisions_clears_them_when_it_ends() {
    let h = harness().await;
    h.driver
        .script(vec![Step::Running, Step::Ask(bash("make")), Step::Hold]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "build")).await;
    let got = frames(&mut sub, |f| f["type"] == "tool_permission_request").await;
    h.rt.command("s1", op("a1", answer_to(got.last().unwrap())))
        .await;
    settle(&h.rt, "s1", SessionState::Running).await; // the process dies here

    let (rt, driver) = next_process(&h);
    rt.reconcile(&[]).await;
    let remembered = h.store.meta("s1").await.unwrap().unwrap().remembered;
    assert_eq!(remembered.len(), 1);
    driver.script(vec![Step::Running, Step::Ask(bash("make"))]);
    rt.command("s1", send("c2", "again")).await;
    settle(&rt, "s1", SessionState::Idle).await;
    assert_eq!(driver.answers(), [Some(json!({"approved": true}))]);
    let meta = h.store.meta("s1").await.unwrap().unwrap();
    assert!(meta.remembered.is_empty(), "{:?}", meta.remembered);

    let mut sub = rt.subscribe("s1", None).await;
    rt.command("s1", send("c3", "once more")).await;
    frames(&mut sub, |f| f["type"] == "tool_permission_request").await; // asked again
}

#[tokio::test]
async fn a_recovery_mid_turn_moves_the_turns_start_into_the_new_epoch() {
    let h = harness().await;
    h.driver
        .script(vec![Step::Running, Step::Hold, Step::Emit(done())]);
    h.rt.command("s1", send("c1", "one")).await; // seq 1, then preparing and running
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t1")).await; // seq 4, out live but never written
    h.rt.state("s1").await;
    h.store.fail_writes(false);

    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    let CommandOutcome::Accepted { pos, queued: true } =
        h.rt.command("s1", send("c2", "two")).await
    else {
        panic!("a send recovers the log first")
    };
    assert_eq!(pos, LogPos { epoch: 2, seq: 5 });
    let meta = h.store.meta("s1").await.unwrap().unwrap();
    assert_eq!((meta.epoch, meta.turn_start_seq), (2, Some(4)));

    let mut sub = h.rt.subscribe("s1", None).await;
    let got = frames(&mut sub, |f| f["type"] == "command_accepted").await;
    assert_eq!(
        (
            got[0]["epoch"].as_u64(),
            got[0]["seq"].as_u64(),
            got[0]["turn"]["command_id"].as_str()
        ),
        (Some(2), Some(3), Some("c1")),
        "a fresh attach starts at the turn's new first record"
    );
    assert!(
        is_state(&got[1], "running") && got[1]["seq"] == 4,
        "{got:?}"
    );
    assert_eq!(got.len(), 3, "the anchor and c2: {got:?}");

    h.driver.release();
    let got = frames(&mut sub, |f| {
        f["type"] == "status" && f["seq"].as_u64() > Some(6)
    })
    .await;
    assert!(!got.iter().any(|f| f["tool_id"] == "t1"));
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.turns_started(), ["c1", "c2"]);
    assert!(matches!(
        h.store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { .. }
    ));
}

#[tokio::test]
async fn while_the_log_cannot_be_written_records_past_the_cap_go_out_live_but_are_not_kept() {
    let h = harness_with(RuntimeConfig {
        max_retained: 3,
        ..Default::default()
    })
    .await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    let mut live = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await; // seqs 1 to 3, written
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_writes(true);
    for n in 0..5 {
        h.rt.publish("s1", tool(&format!("t{n}"))).await; // seqs 4 to 8: the last two aren't kept
    }
    let got = frames(&mut live, |f| f["tool_id"] == "t4").await;
    assert_eq!(
        got.iter().filter(|f| f["type"] == "tool_start").count(),
        5,
        "all of them went out live"
    );

    // The turn's records can't be replayed whole, so a fresh attach starts
    // at the newest position with none of them.
    let mut late = h.rt.subscribe("s1", None).await;
    h.rt.publish("s1", tool("t5")).await;
    let got = frames(&mut late, |f| f["tool_id"] == "t5").await;
    assert_eq!(
        (
            got[0]["seq"].as_u64(),
            got[0]["turn"]["command_id"].as_str()
        ),
        (Some(8), Some("c1"))
    );
    assert_eq!(got.len(), 2, "{got:?}");
}

#[tokio::test]
async fn an_external_turns_late_emit_after_finish_changes_nothing() {
    let h = harness().await;
    let mut sub = h.rt.subscribe("s1", None).await;
    let (interrupt, _) = counting();
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    let emitter = ext.emitter();
    ext.finish(TurnEnd::Completed).await;
    emitter.emit(tool("late")).await;
    h.rt.publish("s1", tool("marker")).await;
    let got = frames(&mut sub, |f| f["tool_id"] == "marker").await;
    assert!(!got.iter().any(|f| f["tool_id"] == "late"), "{got:?}");
    assert_eq!(h.rt.state("s1").await, SessionState::Idle);
    let kept = h.store.range("s1", 1).await.unwrap();
    assert!(!kept.iter().any(|r| r.payload["tool_id"] == "late"));
}

#[tokio::test]
async fn an_external_turn_dropped_without_finish_fails() {
    let h = harness().await;
    let mut sub = h.rt.subscribe("s1", None).await;
    let (interrupt, _) = counting();
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    drop(ext);
    let got = frames(&mut sub, |f| is_state(f, "failed")).await;
    let failed = got.last().unwrap();
    assert_eq!(
        (failed["stage"].as_str(), failed["reason"].as_str()),
        (Some("agent"), Some("turn dropped"))
    );
}

#[tokio::test]
async fn stop_on_an_external_turn_returns_once_its_interrupt_has_returned() {
    let h = harness().await;
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let held = Arc::clone(&gate);
    let interrupt: InterruptFn = Arc::new(move || {
        let held = Arc::clone(&held);
        Box::pin(async move {
            if let Ok(permit) = held.acquire().await {
                permit.forget();
            }
        })
    });
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    let rt = Arc::clone(&h.rt);
    let stopping = tokio::spawn(async move { rt.stop("s1").await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !stopping.is_finished(),
        "it waits for the interrupt to return"
    );
    gate.add_permits(1);
    tokio::time::timeout(Duration::from_secs(2), stopping)
        .await
        .expect("it returns once the interrupt has")
        .unwrap();
    assert_eq!(
        h.rt.state("s1").await,
        SessionState::Running,
        "without waiting for the turn to finish"
    );
    ext.finish(TurnEnd::Completed).await;
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
}

#[tokio::test]
async fn a_stop_cancels_an_external_turn_queued_behind_a_sends_turn() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    let (interrupt, calls) = counting();
    let begin = h.rt.begin_external_turn("s1", interrupt);
    tokio::pin!(begin);
    // One poll puts the wait in the session's queue, behind c1's turn.
    tokio::select! {
        biased;
        _ = &mut begin => panic!("it waits for the send's turn"),
        () = std::future::ready(()) => {}
    }
    h.rt.stop("s1").await;
    let ext = tokio::time::timeout(Duration::from_secs(2), begin)
        .await
        .expect("the stop hands its runner a turn at once");
    assert!(ext.is_ended(), "so its runner runs nothing");
    ext.emitter().emit(tool("never")).await;
    ext.finish(TurnEnd::Completed).await;

    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "it never started");
    let kept = h.store.range("s1", 1).await.unwrap();
    assert!(!kept.iter().any(|r| r.payload["tool_id"] == "never"));
    assert_eq!(
        kept.last().unwrap().payload["state"],
        "stopped",
        "nothing started after the stop: {kept:?}"
    );
}

#[tokio::test]
async fn a_stop_on_a_running_external_turn_also_stops_the_container() {
    let h = harness().await;
    let (interrupt, calls) = counting();
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    h.rt.stop("s1").await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    eventually("the driver is told to stop", || h.driver.stops() == 1).await;
    ext.finish(TurnEnd::Completed).await;
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);

    // An Interrupt reaches the runner alone.
    let (interrupt, calls) = counting();
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    h.rt.interrupt("s1").await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    ext.finish(TurnEnd::Completed).await;
    assert_eq!((h.driver.stops(), h.driver.interrupts()), (1, 0));
}

#[tokio::test]
async fn interrupt_reaches_an_external_turn_and_it_ends_idle_when_it_finishes() {
    let h = harness().await;
    let mut sub = h.rt.subscribe("s1", None).await;
    let (interrupt, calls) = counting();
    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    h.rt.interrupt("s1").await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        h.rt.state("s1").await,
        SessionState::Running,
        "the turn is its runner's until it finishes"
    );
    ext.finish(TurnEnd::Completed).await;
    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    assert_eq!(got.last().unwrap()["reason"], "interrupted_by_user");
}

#[tokio::test]
async fn an_external_turn_waits_behind_a_sends_turn() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    let (interrupt, _) = counting();
    let waited = tokio::time::timeout(
        Duration::from_millis(300),
        h.rt.begin_external_turn("s1", interrupt.clone()),
    )
    .await;
    assert!(waited.is_err(), "it waits for the send's turn");
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Idle).await; // the abandoned wait starts no turn

    let ext = h.rt.begin_external_turn("s1", interrupt).await;
    assert!(!ext.is_ended(), "a turn it holds");
    assert_eq!(h.rt.state("s1").await, SessionState::Running);
    ext.finish(TurnEnd::Completed).await;
    assert_eq!(h.rt.state("s1").await, SessionState::Idle);
    assert_eq!(h.driver.turns_started(), ["c1"]);
}

#[tokio::test]
async fn reconcile_starts_an_unseen_session_interrupted_and_leaves_a_known_idle_one_alone() {
    let h = harness().await;
    h.rt.publish("s2", tool("t1")).await;
    h.rt.state("s2").await; // s2 is known, and idle

    let (rt, _) = next_process(&h);
    assert_eq!(
        rt.reconcile(&["s9".to_string(), "s2".to_string()]).await,
        ["s9"]
    );
    assert_eq!(rt.state("s2").await, SessionState::Idle);
    let first = h.store.range("s9", 0).await.unwrap();
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(
        (
            first[0].kind,
            first[0].payload["state"].as_str(),
            first[0].payload["reason"].as_str()
        ),
        (
            RecordKind::State,
            Some("interrupted"),
            Some("process_restarted")
        )
    );
    assert_eq!(
        h.store.meta("s9").await.unwrap().unwrap().state,
        SessionState::Interrupted
    );
}

#[tokio::test]
async fn an_archived_session_takes_no_send_and_a_stop_leaves_it_archived() {
    let h = harness().await;
    let mut writer = LogWriter::load(h.store.clone(), "s1").await.unwrap();
    writer.meta_mut().state = SessionState::Archived;
    writer.flush().await.unwrap();

    assert_eq!(
        h.rt.command("s1", send("c1", "hi")).await,
        CommandOutcome::Rejected(RejectReason::NotReady)
    );
    h.rt.stop("s1").await;
    assert_eq!(h.rt.state("s1").await, SessionState::Archived);
    assert!(h.driver.turns_started().is_empty());
    assert!(
        h.rt.begin_external_turn("s1", counting().0)
            .await
            .is_ended(),
        "nor an external turn"
    );
}

#[tokio::test]
async fn a_prompt_open_across_a_recovery_is_replayed_after_the_anchor_and_can_be_answered() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Ask(bash("ls")),
        Step::Emit(done()),
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    frames(&mut sub, |f| f["type"] == "tool_permission_request").await;
    settle(&h.rt, "s1", SessionState::WaitingApproval).await;
    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t1")).await; // the log is degraded now
    h.rt.state("s1").await;
    h.store.fail_writes(false);
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    assert!(matches!(
        h.rt.command("s1", send("c2", "two")).await,
        CommandOutcome::Accepted { queued: true, .. }
    )); // it recovers the log first: a new epoch, mid-turn

    let got = frames(&mut sub, |f| f["command_id"] == "c2").await;
    let resync = got
        .iter()
        .position(|f| f["type"] == "resync")
        .unwrap_or_else(|| panic!("no resync: {got:?}"));
    let replay = &got[resync + 1..];
    assert!(is_state(&replay[0], "waiting_approval"), "{replay:?}");
    let prompt = replay
        .iter()
        .find(|f| f["type"] == "tool_permission_request")
        .expect("the open prompt is replayed after the anchor")
        .clone();
    assert!(matches!(
        h.rt.command("s1", op("a1", answer_to(&prompt))).await,
        CommandOutcome::Accepted { .. }
    ));
    frames(&mut sub, |f| is_state(f, "idle")).await;
    assert_eq!(h.driver.answers()[0], Some(json!({"approved": true})));
}

#[tokio::test]
async fn a_prompt_open_when_the_log_is_cleared_is_replayed_in_the_new_epoch() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Ask(bash("ls")),
        Step::Emit(done()),
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    frames(&mut sub, |f| f["type"] == "tool_permission_request").await;
    settle(&h.rt, "s1", SessionState::WaitingApproval).await;
    h.rt.reset_log("s1").await;

    let mut fresh = h.rt.subscribe("s1", None).await;
    let got = frames(&mut fresh, |f| f["type"] == "tool_permission_request").await;
    assert_eq!(
        (
            got[0]["epoch"].as_u64(),
            got[0]["turn"]["command_id"].as_str()
        ),
        (Some(2), Some("c1"))
    );
    assert!(is_state(&got[1], "waiting_approval"), "{got:?}");
    assert!(matches!(
        h.rt.command("s1", op("a1", answer_to(got.last().unwrap())))
            .await,
        CommandOutcome::Accepted { .. }
    ));
    frames(&mut fresh, |f| is_state(f, "idle")).await;
    assert_eq!(h.driver.answers(), [Some(json!({"approved": true}))]);
}

#[tokio::test]
async fn a_clear_that_cannot_be_written_resumes_nothing_from_before_it_and_ends_once_the_log_recovers(
) {
    let h = harness().await;
    h.rt.publish("s1", tool("t1")).await;
    h.rt.publish("s1", tool("t2")).await;
    h.rt.state("s1").await; // both written
    h.store.fail_writes(true);
    h.rt.reset_log("s1").await;
    let mut sub =
        h.rt.subscribe("s1", Some(LogPos { epoch: 1, seq: 1 }))
            .await;
    let init = sub.next().await.unwrap().to_wire("s1");
    assert_eq!(
        init["resumed"], false,
        "a position from before the clear isn't resumed: {init}"
    );

    h.store.fail_writes(false);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let epoch = h.store.meta("s1").await.unwrap().unwrap().epoch;
        let old: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM records WHERE session_id = 's1' AND epoch = 1",
        )
        .fetch_one(h.store.pool())
        .await
        .unwrap();
        if (epoch, old) == (2, 0) {
            break; // the recovery's new epoch finished the clear
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "epoch {epoch}, {old} old records left"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_send_still_queued_at_shutdown_is_recorded_as_cancelled() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    let CommandOutcome::Accepted { pos, queued: true } =
        h.rt.command("s1", send("c2", "two")).await
    else {
        panic!("c2 waits behind c1's turn")
    };
    h.rt.shutdown().await;

    // The next process, resuming from c2's record, learns it never ran.
    let (rt, _) = next_process(&h);
    let mut sub = rt.subscribe("s1", Some(pos)).await;
    let got = frames(&mut sub, |f| f["type"] == "send_cancelled").await;
    assert_eq!(got[0]["resumed"], true, "{got:?}");
    assert_eq!(got.last().unwrap()["command_id"], "c2");
}

// ---- A log left mid-turn ----

/// Leaves `s1`'s log as a process that died mid-turn leaves it: `running`,
/// its turn starting at seq 1, with one frame of that turn kept.
async fn left_running(store: &LogStore) {
    let mut w = LogWriter::load(store.clone(), "s1").await.unwrap();
    w.meta_mut().state = SessionState::Running;
    w.meta_mut().turn_start_seq = Some(1);
    w.push(RecordKind::Frame, tool("t0"), 1);
    w.flush().await.unwrap();
}

#[tokio::test]
async fn a_state_row_the_log_cannot_read_does_not_stop_reconcile_marking_the_others() {
    let h = harness().await;
    left_running(&h.store).await;
    sqlx::query(
        "INSERT INTO session_meta (session_id, epoch, next_seq, floor_seq, floor_hash, \
         head_hash, owner_epoch, state) VALUES ('s0', 1, 1, 1, '', '', 0, 'from_a_newer_version')",
    )
    .execute(h.store.pool())
    .await
    .unwrap();

    assert_eq!(h.store.live_sessions().await.unwrap(), ["s1"]);
    let (rt, _) = next_process(&h);
    assert_eq!(rt.reconcile(&[]).await, ["s1"]);
    assert_eq!(rt.state("s1").await, SessionState::Interrupted);
}

/// The state records of the session's current epoch, each with its reason.
async fn states(h: &Harness) -> Vec<(String, Option<String>)> {
    h.store
        .range("s1", 1)
        .await
        .unwrap()
        .iter()
        .filter(|r| r.kind == RecordKind::State)
        .map(|r| {
            let reason = r.payload["reason"].as_str().map(str::to_owned);
            (r.payload["state"].as_str().unwrap().to_owned(), reason)
        })
        .collect()
}

fn reconciled_then(started: &[&str]) -> Vec<(String, Option<String>)> {
    let mut want = vec![(
        "interrupted".to_owned(),
        Some("process_restarted".to_owned()),
    )];
    want.extend(started.iter().map(|s| ((*s).to_owned(), None)));
    want
}

#[tokio::test]
async fn a_send_to_a_log_left_mid_turn_reconciles_it_and_then_starts_its_turn() {
    let h = harness().await;
    let make = bash("make");
    let digest = request_digest(&make.wire_type, &make.tool_name, &make.subject);
    let mut w = LogWriter::load(h.store.clone(), "s1").await.unwrap();
    w.meta_mut().state = SessionState::Running;
    w.meta_mut().turn_start_seq = Some(1);
    w.push(RecordKind::Frame, tool("t0"), 1);
    let given =
        json!({"prompt_id": "p0", "digest": digest, "answer": {"approved": true}, "auto": false});
    w.push(RecordKind::Decision, given, 2);
    w.flush().await.unwrap();
    drop(w);

    // No reconcile first.
    h.driver
        .script(vec![Step::Running, Step::Ask(make), Step::Hold]);
    assert!(matches!(
        h.rt.command("s1", send("c1", "go on")).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    eventually("c1's turn asks", || h.driver.answers().len() == 1).await;
    assert_eq!(h.driver.turns_started(), ["c1"]);
    assert_eq!(
        h.driver.answers(),
        [Some(json!({"approved": true}))],
        "the decision given in the turn left behind is applied again"
    );
    assert_eq!(states(&h).await, reconciled_then(&["preparing", "running"]));
    assert_eq!(h.store.meta("s1").await.unwrap().unwrap().epoch, 2);

    assert!(matches!(
        h.rt.command("s1", send("c2", "more")).await,
        CommandOutcome::Accepted { queued: true, .. }
    ));
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Idle).await;
    assert_eq!(h.driver.turns_started(), ["c1", "c2"]);
}

#[tokio::test]
async fn an_external_turn_on_a_log_left_mid_turn_reconciles_it_and_then_holds_the_turn() {
    let h = harness().await;
    left_running(&h.store).await;
    let ext = h.rt.begin_external_turn("s1", counting().0).await;
    assert!(!ext.is_ended(), "the turn left behind isn't this one");
    assert_eq!(states(&h).await, reconciled_then(&["preparing", "running"]));
    ext.finish(TurnEnd::Completed).await;
    assert_eq!(h.rt.state("s1").await, SessionState::Idle);
}

// ---- A log file another connection holds ----

/// A harness whose log is the file at `path`.
async fn on_disk(path: &std::path::Path, cfg: RuntimeConfig) -> Harness {
    let store = LogStore::open(path).await.unwrap();
    let clock = ManualClock::at(1_000_000);
    let rt = Supervisor::new(store.clone(), cfg, clock.clone());
    let driver = ScriptedDriver::new();
    rt.install_driver(driver.clone());
    Harness {
        rt,
        driver,
        clock,
        store,
    }
}

/// Another connection to the log file, holding its write lock, as another
/// writer would: every write of the runtime's finds the file busy.
async fn hold_write_lock(path: &std::path::Path) -> sqlx::SqliteConnection {
    use sqlx::{Connection, Executor};
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(path);
    let mut conn = sqlx::SqliteConnection::connect_with(&options)
        .await
        .unwrap();
    conn.execute("BEGIN IMMEDIATE").await.unwrap();
    conn
}

async fn release_write_lock(mut conn: sqlx::SqliteConnection) {
    use sqlx::{Connection, Executor};
    conn.execute("ROLLBACK").await.unwrap();
    conn.close().await.unwrap();
}

#[tokio::test]
async fn a_stop_while_the_log_cannot_be_written_never_tries_to_recover_it_first() {
    // No chunk flush, so no recovery is tried on a timer.
    let h = harness_with(RuntimeConfig {
        chunk_flush: HOUR,
        ..Default::default()
    })
    .await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t1")).await; // the log is degraded now
    h.rt.state("s1").await;

    let before = h.store.write_attempts();
    assert!(matches!(
        h.rt.command("s1", op("x1", Op::Stop)).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
    assert_eq!(
        h.store.write_attempts(),
        before,
        "the Stop was carried out without a try at the log"
    );
}

#[tokio::test]
async fn a_stop_reaches_the_turn_before_it_writes_anything() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fleet-runtime.db");
    let h = on_disk(&path, RuntimeConfig::default()).await;
    h.driver.script(vec![Step::Hold, Step::SeeInterrupted]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Preparing).await;
    h.rt.command("s1", send("c2", "two")).await; // queued: the Stop records it as cancelled

    let lock = hold_write_lock(&path).await;
    let before = h.store.write_attempts();
    let rt = Arc::clone(&h.rt);
    let stopping = tokio::spawn(async move { rt.stop("s1").await });
    // The Stop's first write waits for the lock...
    eventually("the Stop writes", || h.store.write_attempts() > before).await;
    // ...and the turn, let go now, has already heard of it.
    h.driver.release();
    eventually("the turn looks", || !h.driver.seen_interrupted().is_empty()).await;
    release_write_lock(lock).await;
    tokio::time::timeout(Duration::from_secs(10), stopping)
        .await
        .expect("the Stop is carried out once the file is free")
        .unwrap();
    assert_eq!(h.driver.seen_interrupted(), [true]);
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_command_reaches_the_turn_before_its_record_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fleet-runtime.db");
    let h = on_disk(&path, RuntimeConfig::default()).await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.rt.command("s1", send("c2", "two")).await; // queued: the Stop records it as cancelled

    // Another writer holds the file; the log isn't degraded, so the Stop's
    // first write waits out the busy timeout (5 s).
    let lock = hold_write_lock(&path).await;
    let rt = Arc::clone(&h.rt);
    let asked = std::time::Instant::now();
    let stopping = tokio::spawn(async move { rt.command("s1", op("x1", Op::Stop)).await });
    let ctx = h.driver.last_context().unwrap();
    while !(ctx.is_interrupted() && h.driver.stops() == 1) {
        let took = asked.elapsed();
        assert!(
            took < Duration::from_secs(4),
            "the turn hadn't heard of the Stop after {took:?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    release_write_lock(lock).await;
    let outcome = tokio::time::timeout(Duration::from_secs(10), stopping)
        .await
        .expect("the Stop is carried out once the file is free")
        .unwrap();
    let CommandOutcome::Accepted { pos, queued: false } = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(h.rt.state("s1").await, SessionState::Stopped);

    // The command's record comes first, then what the Stop did.
    assert_eq!(h.store.command_pos("s1", "x1").await.unwrap(), Some(pos));
    let kept = h.store.range("s1", pos.seq).await.unwrap();
    let what: Vec<String> = kept
        .iter()
        .map(|r| match r.kind {
            RecordKind::Command => format!("command {}", r.payload["command_id"]),
            RecordKind::Frame => {
                let kind = r.payload["type"].as_str().unwrap_or_default();
                format!("{kind} {}", r.payload["command_id"])
            }
            RecordKind::State => format!("state {}", r.payload["state"]),
            kind => kind.as_str().to_owned(),
        })
        .collect();
    assert_eq!(
        what,
        [
            r#"command "x1""#,
            r#"send_cancelled "c2""#,
            r#"state "stopped""#
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_log_file_never_holds_up_a_stop_and_the_log_recovers_once_it_is_free() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fleet-runtime.db");
    let h = on_disk(&path, RuntimeConfig::default()).await;
    h.driver.script(vec![Step::Running, Step::Hold]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Running).await;
    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t1")).await; // the log is degraded now
    h.rt.state("s1").await;
    let lock = hold_write_lock(&path).await;
    h.store.fail_writes(false);

    // A try at recovering the log has begun against the busy file...
    let before = h.store.write_attempts();
    eventually("a recovery is tried", || h.store.write_attempts() > before).await;
    // ...and a Stop doesn't wait for the busy timeout (5 s) to run out.
    let asked = std::time::Instant::now();
    assert!(matches!(
        h.rt.command("s1", op("x1", Op::Stop)).await,
        CommandOutcome::Accepted { queued: false, .. }
    ));
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(4), "the Stop took {took:?}");
    assert_eq!(h.driver.stops(), 1);
    for _ in 0..5 {
        let asked = std::time::Instant::now();
        assert_eq!(h.rt.state("s1").await, SessionState::Stopped);
        let took = asked.elapsed();
        assert!(took < Duration::from_secs(2), "state() took {took:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    release_write_lock(lock).await;
    // The tries back off to at most 2 s by now.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let meta = h.store.meta("s1").await.unwrap().unwrap();
        if (meta.epoch, meta.state) == (2, SessionState::Stopped) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the log never recovered: {meta:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// How many writes the store tries within `ms` of the runtime's time.
async fn tries_within(h: &Harness, ms: u64) -> u64 {
    let before = h.store.write_attempts();
    tokio::time::sleep(Duration::from_millis(ms)).await;
    h.store.write_attempts() - before
}

#[tokio::test]
async fn recovery_tries_back_off_doubling_up_to_30_s_and_a_recovery_starts_them_over() {
    let h = harness().await; // a chunk flush of 250 ms
    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t1")).await;
    h.rt.state("s1").await; // degraded: the first try comes a chunk flush later
                            // A refused write does no I/O, so the runtime's time can run on its own.
    tokio::time::pause();
    // 250 ms after, then 0.5, 1, 2 and 4 s apart.
    assert_eq!(tries_within(&h, 10_000).await, 5);
    // At 15.75 s and 31.75 s, then 30 s apart: up to 181.75 s.
    assert_eq!(tries_within(&h, 195_000).await, 7);

    // A send recovers the log at once, and the tries start over.
    tokio::time::resume();
    h.store.fail_writes(false);
    assert!(matches!(
        h.rt.command("s1", send("c1", "one")).await,
        CommandOutcome::Accepted { .. }
    ));
    settle(&h.rt, "s1", SessionState::Idle).await;
    h.store.fail_writes(true);
    h.rt.publish("s1", tool("t2")).await;
    h.rt.state("s1").await;
    tokio::time::pause();
    assert_eq!(
        tries_within(&h, 300).await,
        1,
        "the first try comes a chunk flush later again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_ends_every_actor_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fleet-runtime.db");
    // No tick and no chunk flush: each session holds a chunk until shutdown.
    let h = on_disk(
        &path,
        RuntimeConfig {
            coalesce_tick: HOUR,
            chunk_flush: HOUR,
            ..Default::default()
        },
    )
    .await;
    for id in ["s1", "s2"] {
        h.rt.publish(id, delta("held")).await;
        h.rt.state(id).await;
    }
    let lock = hold_write_lock(&path).await;
    let before = h.store.write_attempts();
    let rt = Arc::clone(&h.rt);
    let shutting = tokio::spawn(async move { rt.shutdown().await });
    // Each actor's last write waits for the busy file, side by side.
    eventually("both actors write", || {
        h.store.write_attempts() - before == 2
    })
    .await;
    release_write_lock(lock).await;
    tokio::time::timeout(Duration::from_secs(10), shutting)
        .await
        .expect("shutdown returns once the file is free")
        .unwrap();
    let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM records WHERE kind = 'chunk'")
        .fetch_one(h.store.pool())
        .await
        .unwrap();
    assert_eq!(kept, 2);
}
