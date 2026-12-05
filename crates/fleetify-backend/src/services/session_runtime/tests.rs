//! Pins what the backend's side of the session runtime does today, before
//! session_runtime.rs is split: the log file's name and what happens to one
//! that can't be opened, start-up's reconciliation, and the prompts a
//! bridge's permission requests and questions become.

use super::log_store::with_suffix;
use super::*;
use crate::bridges::permission::PromptSource;
use crate::bridges::questions::QuestionOption;
use crate::bridges::questions::{Answer, Question};
use crate::db::init_pool;
use fleetify_session_runtime::PromptSpec;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::path::Path;

/// Compare `actual` with the snapshot `name` beside this file. With
/// `UPDATE_SNAPSHOTS=1`, write it instead.
fn assert_snapshot(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/services/session_runtime/snapshots")
        .join(format!("{name}.txt"));
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("snapshot {}: {e}", path.display()))
        .replace("\r\n", "\n");
    assert_eq!(actual, expected, "snapshot {name} differs");
}

fn spec_text(spec: &PromptSpec) -> String {
    format!(
        "wire_type: {}\nid: {:?}\ntool_name: {}\nauto_key: {:?}\nfields: {}\nsubject: {}\n",
        spec.wire_type,
        spec.id,
        spec.tool_name,
        spec.auto_key,
        serde_json::to_string_pretty(&Value::Object(spec.fields.clone())).unwrap(),
        serde_json::to_string_pretty(&spec.subject).unwrap(),
    )
}

#[test]
fn the_notices_are_what_they_were() {
    assert_eq!(
        INTERRUPTED_NOTICE,
        "Fleetify closed while this turn was running, so the turn stopped. Send a message to \
         continue."
    );
    assert_eq!(
        CRASHED_NOTICE,
        "This turn stopped because of an internal error. Send a message to try again."
    );
}

#[test]
fn the_log_file_sits_beside_the_database() {
    let p = |s: &str| runtime_db_path(Path::new(s));
    assert_eq!(p("/x/fleet.db"), Path::new("/x/fleet-runtime.db"));
    assert_eq!(
        p("/x/fleet-noauth.db"),
        Path::new("/x/fleet-noauth-runtime.db")
    );
    assert_eq!(p("/x/a.b.db"), Path::new("/x/a.b-runtime.db"));
    assert_eq!(p("/x/data"), Path::new("/x/data-runtime"));
    assert_eq!(
        with_suffix(Path::new("/x/fleet.db"), "-wal"),
        Path::new("/x/fleet.db-wal")
    );
}

#[tokio::test]
async fn an_unreadable_log_is_set_aside_and_a_fresh_one_opened() {
    assert!(open_log_store(None).await.is_ok());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fleet-runtime.db");
    std::fs::write(&path, b"not a database at all, not even close").unwrap();
    let store = open_log_store(Some(&path)).await.unwrap();
    drop(store);

    let mut names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert!(path.exists(), "a fresh log at the same path: {names:?}");
    let aside: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with("fleet-runtime.db.corrupt-"))
        .collect();
    assert_eq!(aside.len(), 1, "{names:?}");
    assert_eq!(
        std::fs::read(dir.path().join(aside[0])).unwrap(),
        b"not a database at all, not even close"
    );
    let suffix = aside[0].trim_start_matches("fleet-runtime.db");
    assert!(suffix[".corrupt-".len()..].parse::<u64>().is_ok());
}

async fn insert_session(pool: &SqlitePool, id: &str, status: &str, origin: Option<&str>) {
    sqlx::query(
        "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,\
              use_worktree,permission_mode,session_mode,pinned,order_idx,budget_used,\
              created_at,origin) \
             VALUES (?,'t','/p','','claude-code','',?,0,'default','new',0,0,0.0,\
              '2026-01-01T00:00:00Z',?)",
    )
    .bind(id)
    .bind(status)
    .bind(origin)
    .execute(pool)
    .await
    .unwrap();
}

async fn status_and_notices(pool: &SqlitePool, id: &str) -> (String, Vec<(String, String)>) {
    let status: String = sqlx::query_scalar("SELECT status FROM sessions WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    let notices: Vec<(String, String)> =
        sqlx::query_as("SELECT role, content FROM messages WHERE session_id = ?")
            .bind(id)
            .fetch_all(pool)
            .await
            .unwrap();
    (status, notices)
}

#[tokio::test]
async fn start_up_tells_the_cut_off_sessions_and_sets_every_busy_row_idle() {
    let pool = init_pool("sqlite::memory:").await.unwrap();
    insert_session(&pool, "running", "running", None).await;
    insert_session(&pool, "waiting", "waiting", None).await;
    insert_session(&pool, "background", "running", Some("claude-bg")).await;
    insert_session(&pool, "idle", "idle", None).await;
    insert_session(&pool, "stopped", "stopped", None).await;
    let rt = crate::test_support::session_rt().await;

    reconcile_at_boot(&pool, &rt).await;

    let notice = json!([{"type": "text", "text": INTERRUPTED_NOTICE}]).to_string();
    for id in ["running", "waiting"] {
        assert_eq!(
            status_and_notices(&pool, id).await,
            (
                "idle".to_string(),
                vec![("system".to_string(), notice.clone())]
            ),
            "{id}"
        );
    }
    assert_eq!(
        status_and_notices(&pool, "background").await,
        ("idle".to_string(), vec![])
    );
    assert_eq!(
        status_and_notices(&pool, "idle").await,
        ("idle".to_string(), vec![])
    );
    assert_eq!(
        status_and_notices(&pool, "stopped").await,
        ("stopped".to_string(), vec![])
    );
}

#[test]
fn a_session_never_stopped_has_no_stops() {
    assert_eq!(stops_of("session-runtime-never-stopped"), 0);
}

#[test]
fn the_permission_prompts_of_each_bridge() {
    let claude = permission_prompt(
        PromptSource::Claude,
        "Bash",
        json!({"command": "cargo test", "description": "Run the tests"}),
    );
    let codex = permission_prompt(
        PromptSource::Codex,
        "execCommandApproval",
        json!({"command": ["git", "status"], "cwd": "/w"}),
    );
    let acp = permission_prompt(
        PromptSource::Acp,
        "Edit src/main.rs",
        json!({"toolCall": {"kind": "edit", "title": "Edit src/main.rs"}}),
    );
    assert_snapshot(
        "permission_prompts",
        &format!(
            "{}\n{}\n{}",
            spec_text(&claude),
            spec_text(&codex),
            spec_text(&acp)
        ),
    );
}

#[test]
fn the_question_prompt() {
    let questions = vec![
        Question {
            question: "Which agent takes it?".into(),
            header: "Agent".into(),
            multi_select: false,
            options: vec![
                QuestionOption {
                    label: "Codex".into(),
                    description: Some("Fast".into()),
                },
                QuestionOption {
                    label: "Other".into(),
                    description: None,
                },
            ],
            allow_other: true,
            placeholder: None,
            prefill: None,
        },
        Question {
            question: "Anything else?".into(),
            header: String::new(),
            multi_select: true,
            options: vec![],
            allow_other: true,
            placeholder: Some("Write it here".into()),
            prefill: Some("No".into()),
        },
    ];
    assert_snapshot("question_prompt", &spec_text(&question_prompt(&questions)));
}

#[test]
fn the_answers_of_a_card() {
    assert_eq!(answers_of(None), None);
    assert_eq!(answers_of(Some(json!({"answered": false}))), None);
    assert_eq!(answers_of(Some(json!({"answered": true}))), None);
    assert_eq!(
        answers_of(Some(json!({"answered": true, "answers": "nope"}))),
        None
    );
    assert_eq!(
        answers_of(Some(json!({
            "answered": true,
            "answers": [{"selected": ["Codex"]}, {}],
        }))),
        Some(vec![
            Answer {
                selected: vec!["Codex".into()]
            },
            Answer { selected: vec![] },
        ])
    );
}
