use super::{delta, done, is_state};
use crate::testing::*;
use crate::*;
use serde_json::json;

fn tool(n: usize) -> serde_json::Value {
    json!({"type":"tool_start","tool_id":format!("t{n}"),"name":"Read","input":{}})
}

#[tokio::test]
async fn a_resume_position_replays_only_what_was_missed() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Emit(delta("a")),
        Step::Hold,
        Step::Emit(delta("b")),
        Step::Emit(done()),
    ]);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    let got = frames(&mut sub, |f| f["delta"]["text"] == "a").await;
    let last = got.last().unwrap()["seq"].as_u64().unwrap();
    drop(sub);
    h.driver.release();
    settle(&h.rt, "s1", SessionState::Idle).await;

    let mut sub =
        h.rt.subscribe(
            "s1",
            Some(LogPos {
                epoch: 1,
                seq: last,
            }),
        )
        .await;
    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    assert_eq!(
        (got[0]["type"].as_str(), got[0]["resumed"].as_bool()),
        (Some("init"), Some(true))
    );
    assert_eq!(got[0]["seq"], last);
    let seqs: Vec<u64> = got
        .iter()
        .skip(1)
        .filter_map(|f| f["seq"].as_u64())
        .collect();
    assert_eq!(seqs, [last + 1, last + 2, last + 3]); // delta b, status, idle
    assert!(!got.iter().any(|f| f["delta"]["text"] == "a"));
}

#[tokio::test]
async fn a_fresh_subscriber_gets_the_inflight_turn_from_its_first_record() {
    let h = harness().await;
    h.driver.script(vec![
        Step::Running,
        Step::Meta(json!({"assistant_message_id":"m1"})),
        Step::Emit(tool(1)),
        Step::Hold,
    ]);
    let mut first = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    frames(&mut first, |f| f["type"] == "tool_start").await; // the turn has set its meta and emitted

    let mut sub = h.rt.subscribe("s1", None).await;
    let got = frames(&mut sub, |f| f["type"] == "tool_start").await;
    assert_eq!(
        (got[0]["type"].as_str(), got[0]["resumed"].as_bool()),
        (Some("init"), Some(false))
    );
    assert_eq!(got[0]["state"], "running");
    assert_eq!(
        got[0]["turn"],
        json!({"command_id":"c1","meta":{"assistant_message_id":"m1"}})
    );
    assert_eq!(got[1]["type"], "command_accepted");
    assert_eq!(
        got[1]["seq"].as_u64().unwrap(),
        got[0]["seq"].as_u64().unwrap() + 1
    );
}

#[tokio::test]
async fn a_fresh_subscriber_of_an_idle_session_gets_no_replay() {
    let h = harness().await;
    h.driver.script(vec![Step::Running, Step::Emit(done())]);
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Idle).await;
    let mut sub = h.rt.subscribe("s1", None).await;
    let init = sub.next().await.unwrap().to_wire("s1");
    assert!(init["turn"].is_null());
    assert_eq!(init["state"], "idle");
    h.rt.publish("s1", json!({"type":"dispatch_ack"})).await;
    let next = sub.next().await.unwrap().to_wire("s1");
    assert_eq!(
        next["seq"].as_u64().unwrap(),
        init["seq"].as_u64().unwrap() + 1
    );
}

#[tokio::test]
async fn a_position_the_log_no_longer_holds_gets_a_fresh_attach() {
    let h = harness().await;
    let mut sub =
        h.rt.subscribe("s1", Some(LogPos { epoch: 9, seq: 4 }))
            .await;
    let init = sub.next().await.unwrap().to_wire("s1");
    assert_eq!(
        (init["resumed"].as_bool(), init["epoch"].as_u64()),
        (Some(false), Some(1))
    );
}

#[tokio::test]
async fn a_subscriber_that_stops_reading_never_blocks_the_turn_and_misses_nothing() {
    let h = harness_with(RuntimeConfig {
        subscriber_buffer: 4,
        ..Default::default()
    })
    .await;
    let mut steps = vec![Step::Running];
    steps.extend((0..50).map(|n| Step::Emit(tool(n))));
    steps.push(Step::Emit(done()));
    h.driver.script(steps);
    let mut sub = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    settle(&h.rt, "s1", SessionState::Idle).await; // the turn finished while nobody read

    let got = frames(&mut sub, |f| is_state(f, "idle")).await;
    let seqs: Vec<u64> = got.iter().filter_map(|f| f["seq"].as_u64()).collect();
    assert!(
        seqs.windows(2).all(|w| w[1] == w[0] + 1),
        "no gap and no repeat: {seqs:?}"
    );
    assert_eq!(got.iter().filter(|f| f["type"] == "tool_start").count(), 50);
}

#[tokio::test]
async fn two_subscribers_see_the_same_positions() {
    let h = harness().await;
    h.driver
        .script(vec![Step::Running, Step::Emit(tool(1)), Step::Emit(done())]);
    let (mut a, mut b) = (
        h.rt.subscribe("s1", None).await,
        h.rt.subscribe("s1", None).await,
    );
    h.rt.command("s1", send("c1", "one")).await;
    let (ga, gb) = (
        frames(&mut a, |f| is_state(f, "idle")).await,
        frames(&mut b, |f| is_state(f, "idle")).await,
    );
    assert_eq!(ga, gb);
}

#[tokio::test]
async fn a_subscriber_the_log_left_behind_is_told_to_resync() {
    let h = harness_with(RuntimeConfig {
        subscriber_buffer: 4,
        ..Default::default()
    })
    .await;
    let mut steps = vec![Step::Running];
    steps.extend((0..10).map(|n| Step::Emit(tool(n))));
    steps.push(Step::Emit(done()));
    h.driver.script(steps);
    let mut sub = h.rt.subscribe("s1", None).await;
    for id in ["c1", "c2"] {
        // nobody reads; c2's end compacts c1's records away
        h.rt.command("s1", send(id, "go")).await;
        settle(&h.rt, "s1", SessionState::Idle).await;
    }

    let got = frames(&mut sub, |f| f["type"] == "resync").await;
    let before: Vec<u64> = got[1..got.len() - 1]
        .iter()
        .filter_map(|f| f["seq"].as_u64())
        .collect();
    assert!(
        !before.is_empty() && before.iter().copied().eq(1..=before.len() as u64),
        "what was buffered arrives first, in order: {before:?}"
    );
    let newest = h.store.meta("s1").await.unwrap().unwrap().next_seq - 1;
    let resync = got.last().unwrap();
    assert_eq!(
        (
            resync["resumed"].as_bool(),
            resync["epoch"].as_u64(),
            resync["seq"].as_u64()
        ),
        (Some(false), Some(1), Some(newest)),
        "a fresh attach at the newest position"
    );
    assert!(resync["turn"].is_null());

    h.rt.publish("s1", json!({"type":"dispatch_ack"})).await;
    assert_eq!(
        sub.next().await.unwrap().to_wire("s1")["seq"].as_u64(),
        Some(newest + 1)
    );
}

// ---- Beyond the brief ----

/// The `seq` of every frame that carries one, the attach's included.
fn seqs(got: &[serde_json::Value]) -> Vec<u64> {
    got.iter().filter_map(|f| f["seq"].as_u64()).collect()
}

#[tokio::test]
async fn a_subscribe_first_writes_everything_published_so_far() {
    let never = std::time::Duration::from_secs(3_600);
    let h = harness_with(RuntimeConfig {
        coalesce_tick: never,
        chunk_flush: never,
        ..Default::default()
    })
    .await;
    h.rt.publish("s1", tool(1)).await;
    h.rt.publish("s1", delta("x")).await; // held: no tick and no chunk flush come
    let mut sub = h.rt.subscribe("s1", None).await;
    let init = sub.next().await.unwrap().to_wire("s1");
    assert_eq!(
        init["seq"], 2,
        "the held chunk was released before the attach"
    );
    let kept = h.store.range("s1", 1).await.unwrap();
    assert_eq!(kept.len(), 2, "and written: {kept:?}");
    assert_eq!(kept[1].payload["delta"]["text"], "x");
}

#[tokio::test]
async fn a_subscriber_attaching_while_the_log_cannot_be_written_still_gets_the_whole_turn() {
    let h = harness().await;
    h.driver
        .script(vec![Step::Running, Step::Emit(tool(1)), Step::Hold]);
    let mut first = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    let t1 = frames(&mut first, |f| f["tool_id"] == "t1")
        .await
        .pop()
        .unwrap()["seq"]
        .as_u64()
        .unwrap();
    h.store.fail_writes(true);
    h.rt.publish("s1", tool(2)).await;
    h.rt.publish("s1", delta("x")).await; // held, or released into the writer's buffer

    let mut late = h.rt.subscribe("s1", None).await;
    let got = frames(&mut late, |f| f["delta"]["text"] == "x").await;
    let durable = h.store.meta("s1").await.unwrap().unwrap().next_seq;
    assert_eq!(durable, t1 + 1, "nothing after t1 was written");
    assert_eq!(
        (
            got[0]["resumed"].as_bool(),
            got[0]["turn"]["command_id"].as_str()
        ),
        (Some(false), Some("c1"))
    );
    assert_eq!(
        seqs(&got),
        (0..=t1 + 2).collect::<Vec<_>>(),
        "the whole turn, no gap"
    );
    assert_eq!(got[t1 as usize + 1]["tool_id"], "t2");

    // While the log is degraded, a resume starts afresh too, even from a
    // written position: a recovery would drop the records after it. It
    // still gets the whole turn, written and unwritten.
    let mut resumed =
        h.rt.subscribe("s1", Some(LogPos { epoch: 1, seq: 2 }))
            .await;
    let got = frames(&mut resumed, |f| f["delta"]["text"] == "x").await;
    assert_eq!(
        (got[0]["resumed"].as_bool(), got[0]["seq"].as_u64()),
        (Some(false), Some(0))
    );
    assert_eq!(seqs(&got), (0..=t1 + 2).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_log_with_a_hole_is_never_replayed_as_if_it_were_whole() {
    let h = harness().await;
    for n in 0..4 {
        h.rt.publish("s1", tool(n)).await;
    }
    h.rt.state("s1").await; // every publish was handled and written
    sqlx::query("DELETE FROM records WHERE session_id = 's1' AND seq = 3")
        .execute(h.store.pool())
        .await
        .unwrap();
    let mut sub =
        h.rt.subscribe("s1", Some(LogPos { epoch: 1, seq: 1 }))
            .await;
    let init = sub.next().await.unwrap().to_wire("s1");
    assert_eq!(
        (init["resumed"].as_bool(), init["seq"].as_u64()),
        (Some(false), Some(4)),
        "a fresh attach, not a resume with seq 3 missing"
    );
}

#[tokio::test]
async fn a_full_subscriber_reattaches_silently_while_the_log_still_holds_its_tail() {
    let h = harness_with(RuntimeConfig {
        subscriber_buffer: 2,
        ..Default::default()
    })
    .await;
    let mut sub = h.rt.subscribe("s1", None).await;
    for n in 0..5 {
        h.rt.publish("s1", tool(n)).await;
    }
    h.rt.state("s1").await; // every publish was handled: the third didn't fit
    let first = frames(&mut sub, |f| f["tool_id"] == "t2").await; // t2 and on come from a re-attach
    for n in 5..10 {
        h.rt.publish("s1", tool(n)).await;
    }
    h.rt.state("s1").await; // it filled up again while t3 and t4 waited to be read
    let rest = frames(&mut sub, |f| f["tool_id"] == "t9").await;

    let got = [first, rest].concat();
    assert_eq!(
        seqs(&got),
        (0..=10).collect::<Vec<_>>(),
        "no gap and no repeat"
    );
    assert_eq!(got.iter().filter(|f| f["type"] == "init").count(), 1);
    assert!(!got.iter().any(|f| f["type"] == "resync"), "{got:?}");
}

#[tokio::test]
async fn a_full_subscriber_reattaches_silently_from_records_not_yet_written() {
    let h = harness_with(RuntimeConfig {
        subscriber_buffer: 2,
        ..Default::default()
    })
    .await;
    let mut sub = h.rt.subscribe("s1", None).await;
    h.store.fail_writes(true);
    for n in 0..5 {
        h.rt.publish("s1", tool(n)).await;
    }
    h.rt.state("s1").await; // every publish was handled: the third didn't fit
    assert!(
        h.store.meta("s1").await.unwrap().is_none(),
        "nothing was written"
    );

    let got = frames(&mut sub, |f| f["tool_id"] == "t4").await;
    assert_eq!(
        seqs(&got),
        (0..=5).collect::<Vec<_>>(),
        "no gap and no repeat"
    );
    assert!(!got.iter().any(|f| f["type"] == "resync"), "{got:?}");
}

#[tokio::test]
async fn a_subscriber_left_behind_mid_turn_resyncs_to_the_turn_in_flight() {
    let h = harness_with(RuntimeConfig {
        subscriber_buffer: 4,
        ..Default::default()
    })
    .await;
    let mut steps = vec![Step::Running];
    steps.extend((0..6).map(|n| Step::Emit(tool(n))));
    steps.push(Step::Emit(done()));
    h.driver.script(steps);
    let mut sub = h.rt.subscribe("s1", None).await;
    for id in ["c1", "c2"] {
        // nobody reads; c2's end compacts c1's records away
        h.rt.command("s1", send(id, "go")).await;
        settle(&h.rt, "s1", SessionState::Idle).await;
    }
    h.driver.script(vec![
        Step::Running,
        Step::Meta(json!({"assistant_message_id":"m3"})),
        Step::Emit(tool(99)),
        Step::Hold,
    ]);
    let mut watcher = h.rt.subscribe("s1", None).await;
    let CommandOutcome::Accepted { pos, .. } = h.rt.command("s1", send("c3", "go")).await else {
        panic!("c3 is accepted")
    };
    frames(&mut watcher, |f| f["tool_id"] == "t99").await;

    let got = frames(&mut sub, |f| f["tool_id"] == "t99").await;
    let at = got.iter().position(|f| f["type"] == "resync").unwrap();
    assert_eq!(got.iter().filter(|f| f["type"] == "resync").count(), 1);
    let resync = &got[at];
    assert_eq!(
        (
            resync["resumed"].as_bool(),
            resync["seq"].as_u64(),
            resync["state"].as_str()
        ),
        (Some(false), Some(pos.seq - 1), Some("running")),
        "a fresh attach just before the turn in flight"
    );
    assert_eq!(
        resync["turn"],
        json!({"command_id":"c3","meta":{"assistant_message_id":"m3"}})
    );
    assert_eq!(got[at + 1]["command_id"], "c3");
    assert_eq!(
        seqs(&got[at..]),
        (pos.seq - 1..pos.seq + 4).collect::<Vec<_>>(),
        "the turn's records follow from its first: command, preparing, running, t99"
    );
}

// ---- Fix round 1 ----

/// A turn that emits `t1`, waits for a release, then streams a tail and ends.
fn first_turn() -> Vec<Step> {
    vec![
        Step::Running,
        Step::Emit(tool(1)),
        Step::Hold,
        Step::Emit(delta("the tail of c1")),
        Step::Emit(done()),
    ]
}

/// The frames from the first `preparing` on.
fn from_preparing(got: &[serde_json::Value]) -> &[serde_json::Value] {
    let at = got.iter().position(|f| is_state(f, "preparing")).unwrap();
    &got[at..]
}

#[tokio::test]
async fn a_fresh_attach_during_a_queued_turn_replays_that_turn_alone() {
    let h = harness().await;
    h.driver.script(first_turn());
    let mut watcher = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    frames(&mut watcher, |f| f["tool_id"] == "t1").await;
    let CommandOutcome::Accepted { queued: true, .. } = h.rt.command("s1", send("c2", "two")).await
    else {
        panic!("c2 waits behind c1")
    };
    h.driver
        .script(vec![Step::Running, Step::Emit(tool(2)), Step::Hold]);
    h.driver.release(); // c1 streams its tail and ends; c2 starts and holds
    let seen = frames(&mut watcher, |f| f["tool_id"] == "t2").await;
    let c2 = from_preparing(&seen);

    let mut fresh = h.rt.subscribe("s1", None).await;
    let got = frames(&mut fresh, |f| f["tool_id"] == "t2").await;
    assert_eq!(
        (got[0]["type"].as_str(), got[0]["resumed"].as_bool()),
        (Some("init"), Some(false))
    );
    assert_eq!(got[0]["turn"], json!({"command_id":"c2","meta":null}));
    assert_eq!(
        got[0]["seq"].as_u64(),
        Some(c2[0]["seq"].as_u64().unwrap() - 1),
        "just before c2's own first record, its preparing"
    );
    assert_eq!(
        got[1..],
        *c2,
        "c2's records from preparing on, as seen live"
    );
    assert!(
        !got.iter()
            .any(|f| f["delta"]["text"] == "the tail of c1" || f["type"] == "status"),
        "nothing of c1's tail: {got:?}"
    );
}

#[tokio::test]
async fn compaction_at_a_turns_end_keeps_the_queued_turn_that_starts_next() {
    let h = harness().await;
    h.driver.script(first_turn());
    let mut watcher = h.rt.subscribe("s1", None).await;
    h.rt.command("s1", send("c1", "one")).await;
    frames(&mut watcher, |f| f["tool_id"] == "t1").await;
    for id in ["c2", "c3"] {
        h.rt.command("s1", send(id, "go")).await; // both wait behind c1
    }
    h.driver
        .script(vec![Step::Running, Step::Emit(tool(2)), Step::Hold]);
    h.driver.release(); // c1 ends; c2 starts and holds
    let c2_start = from_preparing(&frames(&mut watcher, |f| f["tool_id"] == "t2").await)[0]["seq"]
        .as_u64()
        .unwrap();
    h.driver
        .script(vec![Step::Running, Step::Emit(tool(3)), Step::Hold]);
    h.driver.release(); // c2 ends and compacts the log; c3 starts and holds
    let seen = frames(&mut watcher, |f| f["tool_id"] == "t3").await;
    let c3 = from_preparing(&seen);

    assert_eq!(
        h.store.meta("s1").await.unwrap().unwrap().floor_seq,
        c2_start,
        "c2's end compacted the log to c2's own start"
    );
    let mut fresh = h.rt.subscribe("s1", None).await;
    let got = frames(&mut fresh, |f| f["tool_id"] == "t3").await;
    assert_eq!(got[0]["turn"]["command_id"], "c3");
    assert_eq!(
        got[0]["seq"].as_u64(),
        Some(c3[0]["seq"].as_u64().unwrap() - 1)
    );
    assert_eq!(got[1..], *c3, "c3's records are all still in the log");
    assert!(matches!(
        h.store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { .. }
    ));
}
