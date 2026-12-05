use super::*;
use crate::state::SessionState;
use serde_json::json;

async fn writer(store: &LogStore, sid: &str) -> LogWriter {
    LogWriter::load(store.clone(), sid).await.unwrap()
}
fn at(epoch: u64, seq: u64) -> LogPos {
    LogPos { epoch, seq }
}

#[tokio::test]
async fn positions_start_at_epoch_one_seq_one_and_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join("fleet-runtime.db");
    let store = LogStore::open(&path).await.unwrap();
    let mut w = writer(&store, "s1").await;
    let a = w.push(
        RecordKind::Frame,
        json!({"type":"status","status":"running"}),
        10,
    );
    let b = w.push(
        RecordKind::Chunk,
        json!({"type":"thinking","text":"hm"}),
        11,
    );
    assert_eq!((a.pos, b.pos), (at(1, 1), at(1, 2)));
    w.flush().await.unwrap();
    drop((w, store));

    let store = LogStore::open(&path).await.unwrap();
    let Tail::Records(tail) = store.tail("s1", at(1, 1)).await.unwrap() else {
        panic!("gone")
    };
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].payload["text"], "hm");
    assert_eq!(writer(&store, "s1").await.meta().next_seq, 3);
}

#[tokio::test]
async fn records_never_flushed_are_lost_and_the_next_epoch_reuses_their_seqs() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    w.push(RecordKind::Frame, json!({"n":1}), 1);
    w.flush().await.unwrap();
    w.push(RecordKind::Chunk, json!({"n":2}), 2); // the process dies before the flush
    drop(w);

    let mut w = writer(&store, "s1").await;
    w.bump_epoch().await.unwrap();
    assert_eq!(w.push(RecordKind::Frame, json!({"n":3}), 3).pos, at(2, 2));
    w.flush().await.unwrap();
    assert!(matches!(
        store.tail("s1", at(1, 2)).await.unwrap(),
        Tail::Gone
    ));
    assert!(matches!(
        store.tail("s1", at(1, 1)).await.unwrap(),
        Tail::Gone
    ));
}

#[tokio::test]
async fn a_position_the_log_cannot_continue_from_is_gone() {
    let store = LogStore::open_in_memory().await.unwrap();
    assert!(matches!(
        store.tail("never-seen", at(1, 0)).await.unwrap(),
        Tail::Gone
    ));
    let mut w = writer(&store, "s1").await;
    for n in 0..5 {
        w.push(RecordKind::Frame, json!({"n":n}), n);
    }
    w.flush().await.unwrap();
    assert!(
        matches!(store.tail("s1", at(1, 9)).await.unwrap(), Tail::Gone),
        "a seq from the future"
    );
    assert_eq!(store.compact("s1", 4).await.unwrap(), 3);
    assert!(
        matches!(store.tail("s1", at(1, 1)).await.unwrap(), Tail::Gone),
        "below the floor"
    );
    let Tail::Records(kept) = store.tail("s1", at(1, 3)).await.unwrap() else {
        panic!("gone")
    };
    assert_eq!(kept.iter().map(|r| r.pos.seq).collect::<Vec<_>>(), [4, 5]);
}

#[tokio::test]
async fn the_chain_verifies_across_compaction_and_breaks_on_a_changed_payload() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    for n in 0..5 {
        w.push(RecordKind::Frame, json!({"n":n}), n);
    }
    w.flush().await.unwrap();
    assert!(matches!(
        store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { records: 5 }
    ));
    store.compact("s1", 3).await.unwrap();
    assert!(matches!(
        store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { records: 3 }
    ));
    sqlx::query("UPDATE records SET payload = '{\"n\":99}' WHERE session_id = 's1' AND seq = 4")
        .execute(store.pool())
        .await
        .unwrap();
    assert!(
        matches!(store.verify_chain("s1").await.unwrap(), ChainStatus::BrokenAt(p) if p == at(1, 4))
    );
}

#[tokio::test]
async fn a_failed_flush_keeps_the_records_for_the_next_one() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    w.push(RecordKind::Frame, json!({"n":1}), 1);
    store.fail_writes(true);
    assert!(matches!(w.flush().await, Err(StoreError::Unavailable)));
    assert!(w.has_pending());
    assert_eq!(w.pending().map(|r| r.pos).collect::<Vec<_>>(), [at(1, 1)]);
    store.fail_writes(false);
    w.flush().await.unwrap();
    assert_eq!(w.pending().len(), 0);
    assert!(matches!(store.tail("s1", at(1, 0)).await.unwrap(), Tail::Records(r) if r.len() == 1));
}

#[tokio::test]
async fn deleting_a_session_removes_its_records_and_its_state() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    w.meta_mut().state = SessionState::Running;
    w.push(RecordKind::Frame, json!({"n":1}), 1);
    w.flush().await.unwrap();
    assert_eq!(store.live_sessions().await.unwrap(), ["s1"]);
    store.delete_session("s1").await.unwrap();
    assert!(store.meta("s1").await.unwrap().is_none());
    assert!(store.live_sessions().await.unwrap().is_empty());
}

#[test]
fn the_hash_covers_prev_epoch_seq_kind_and_payload_joined_by_newlines() {
    // printf 'abc\n2\n7\ndecision\n{"n":1}' | sha256sum
    assert_eq!(
        chain_hash("abc", at(2, 7), RecordKind::Decision, r#"{"n":1}"#),
        "2164be6b5b302eed753dd38b64c368948c6a59dce0e7b1e3cac9a6a4a3aa5267"
    );
}

#[tokio::test]
async fn a_flush_after_a_compaction_keeps_its_floor_and_the_floor_never_drops() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    let recs: Vec<Record> = (0..5)
        .map(|n| w.push(RecordKind::Frame, json!({"n":n}), n))
        .collect();
    w.flush().await.unwrap();
    store.compact("s1", 4).await.unwrap();
    w.push(RecordKind::Frame, json!({"n":5}), 5);
    w.flush().await.unwrap();
    assert_eq!(store.compact("s1", 2).await.unwrap(), 0);
    let meta = store.meta("s1").await.unwrap().unwrap();
    assert_eq!(
        (meta.floor_seq, meta.floor_hash.as_str()),
        (4, recs[2].hash.as_str())
    );
    assert_eq!(w.meta().floor_seq, 4);
    assert!(matches!(
        store.tail("s1", at(1, 2)).await.unwrap(),
        Tail::Gone
    ));
    assert!(matches!(
        store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { records: 3 }
    ));
}

#[tokio::test]
async fn a_new_epoch_is_stored_at_once_and_its_chain_goes_on_from_the_last_durable_record() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    for n in 0..3 {
        w.push(RecordKind::Frame, json!({"n":n}), n);
    }
    w.flush().await.unwrap();
    w.push(RecordKind::Chunk, json!({"n":3}), 3); // dropped by the bump
    w.bump_epoch().await.unwrap();
    assert!(!w.has_pending());
    let meta = store.meta("s1").await.unwrap().unwrap();
    assert_eq!((meta.epoch, meta.next_seq), (2, 4));
    assert_eq!(w.push(RecordKind::Frame, json!({"n":4}), 4).pos, at(2, 4));
    w.flush().await.unwrap();
    assert!(matches!(
        store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { records: 4 }
    ));
    assert_eq!(
        store.compact("s1", 4).await.unwrap(),
        3,
        "every record of the old epoch"
    );
    assert!(matches!(
        store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { records: 1 }
    ));
}

#[tokio::test]
async fn a_missing_newest_record_breaks_the_chain() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    for n in 0..3 {
        w.push(RecordKind::Frame, json!({"n":n}), n);
    }
    w.flush().await.unwrap();
    sqlx::query("DELETE FROM records WHERE session_id = 's1' AND seq = 3")
        .execute(store.pool())
        .await
        .unwrap();
    assert!(
        matches!(store.verify_chain("s1").await.unwrap(), ChainStatus::BrokenAt(p) if p == at(1, 3))
    );
}

#[tokio::test]
async fn discarding_drops_the_buffer_and_the_log_goes_on_from_the_last_durable_record() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    w.push(RecordKind::Frame, json!({"n":1}), 1);
    w.flush().await.unwrap();
    store.fail_writes(true);
    w.push_command("c1", 5_000, json!({"command_id":"c1"}), 2);
    assert!(w.flush().await.is_err());
    w.discard_pending();
    assert!(!w.has_pending(), "nothing is left for a later flush");
    assert_eq!(
        w.meta().next_seq,
        2,
        "the dropped record's seq is used again"
    );
    store.fail_writes(false);
    w.flush().await.unwrap();
    assert!(store.command_pos("s1", "c1").await.unwrap().is_none());
    let next = w.push(RecordKind::Frame, json!({"n":2}), 3);
    w.flush().await.unwrap();
    assert_eq!(next.pos, at(1, 2));
    assert!(matches!(
        store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { records: 2 }
    ));
}

#[tokio::test]
async fn a_buffer_with_a_gap_is_never_written_and_a_new_epoch_drops_it() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    w.push(RecordKind::Frame, json!({"n":1}), 1);
    w.flush().await.unwrap();
    w.push(RecordKind::Frame, json!({"n":2}), 2);
    let live_only = w.push_unbuffered(RecordKind::Frame, json!({"n":3}), 3);
    w.push(RecordKind::Frame, json!({"n":4}), 4);
    assert_eq!(live_only.pos, at(1, 3), "it takes its place in the run");
    assert_eq!(w.pending().map(|r| r.pos.seq).collect::<Vec<_>>(), [2, 4]);
    assert!(matches!(w.flush().await, Err(StoreError::Unavailable)));
    assert_eq!(store.meta("s1").await.unwrap().unwrap().next_seq, 2);
    w.bump_epoch().await.unwrap();
    assert_eq!(w.push(RecordKind::Frame, json!({"n":5}), 5).pos, at(2, 2));
    w.flush().await.unwrap();
    assert!(matches!(
        store.verify_chain("s1").await.unwrap(),
        ChainStatus::Intact { records: 2 }
    ));
}

#[tokio::test]
async fn discarding_keeps_a_meta_change_for_the_next_flush() {
    let store = LogStore::open_in_memory().await.unwrap();
    let mut w = writer(&store, "s1").await;
    w.meta_mut().owner_epoch = 3;
    w.push(RecordKind::Frame, json!({"n":1}), 1);
    w.discard_pending();
    assert!(w.has_pending());
    w.flush().await.unwrap();
    let meta = store.meta("s1").await.unwrap().unwrap();
    assert_eq!((meta.owner_epoch, meta.next_seq), (3, 1));
}
