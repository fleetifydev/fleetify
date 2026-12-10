use super::*;
use crate::models::message::Message;
use crate::models::session::Session;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

const ROW: &str = "row-1";
const MODEL: &str = "claude-test-1";

fn now() -> DateTime<Utc> {
    "2026-11-27T12:00:00Z".parse().expect("a timestamp")
}

/// One transcript line in the key shape Claude Code writes, ended by its
/// newline. `clock` is its time of day, `HH:MM`.
fn entry(uuid: &str, parent: Option<&str>, kind: &str, clock: &str, content: Value) -> String {
    let mut message = json!({"role": kind, "content": content});
    if kind == "assistant" {
        message["model"] = json!(MODEL);
    }
    let mut line = json!({
        "type": kind,
        "uuid": uuid,
        "parentUuid": parent,
        "isSidechain": false,
        "timestamp": format!("2026-11-27T{clock}:00.000Z"),
        "message": message,
    })
    .to_string();
    line.push('\n');
    line
}

/// A prompt. As in a real transcript, its content is a plain string.
fn user(uuid: &str, parent: Option<&str>, clock: &str) -> String {
    entry(uuid, parent, "user", clock, json!(format!("prompt {uuid}")))
}

/// A reply in words.
fn assistant(uuid: &str, parent: Option<&str>, clock: &str) -> String {
    let text = json!({"type": "text", "text": format!("reply {uuid}")});
    entry(uuid, parent, "assistant", clock, json!([text]))
}

/// An assistant entry that only calls a tool.
fn tool_call(uuid: &str, parent: Option<&str>, clock: &str) -> String {
    let call =
        json!({"type": "tool_use", "id": format!("toolu_{uuid}"), "name": "Bash", "input": {}});
    entry(uuid, parent, "assistant", clock, json!([call]))
}

/// A user entry that only carries the result of the call made in entry
/// `call`. As in a real transcript, that entry is its parent.
fn tool_result(uuid: &str, call: &str, clock: &str) -> String {
    let result =
        json!({"type": "tool_result", "tool_use_id": format!("toolu_{call}"), "content": "done"});
    entry(uuid, Some(call), "user", clock, json!([result]))
}

/// A conversation of `count` entries `u0`, `u1`, …, prompts and replies
/// in turn, all with the same timestamp.
fn chain(count: usize) -> Vec<String> {
    (0..count)
        .map(|n| {
            let uuid = format!("u{n}");
            let parent = n.checked_sub(1).map(|before| format!("u{before}"));
            if n % 2 == 0 {
                user(&uuid, parent.as_deref(), "10:00")
            } else {
                assistant(&uuid, parent.as_deref(), "10:00")
            }
        })
        .collect()
}

/// `line` with another timestamp.
fn stamped(line: &str, timestamp: &str) -> String {
    let mut entry: Value = serde_json::from_str(line).expect("a transcript line");
    entry["timestamp"] = json!(timestamp);
    format!("{entry}\n")
}

fn append(transcript: &Path, lines: &[String]) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(transcript)
        .expect("open the transcript")
        .write_all(lines.concat().as_bytes())
        .expect("append to the transcript");
}

/// The transcript's size, as a stored cursor holds it.
fn len(transcript: &Path) -> i64 {
    std::fs::metadata(transcript).expect("the transcript").len() as i64
}

struct Fixture {
    pool: SqlitePool,
    sm: SessionManager,
    /// What the import loop would hold from tick to tick.
    failures: Failures,
    dir: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        Self {
            pool: crate::db::init_pool("sqlite::memory:")
                .await
                .expect("open in-memory db"),
            sm: SessionManager::for_tests(),
            failures: Failures::default(),
            dir: tempfile::tempdir().expect("a temp dir"),
        }
    }

    /// A row with only the NOT NULL columns of `sessions` that have no
    /// default: it is linked to no transcript.
    async fn unlinked(&self, id: &str) {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at) \
                 VALUES (?,?,'claude-code','claude-code','2026-11-27T08:00:00Z')",
        )
        .bind(id)
        .bind(id)
        .execute(&self.pool)
        .await
        .expect("insert session row");
    }

    /// A row linked to a transcript of its own that holds `lines`, never
    /// imported so far. Returns the transcript.
    async fn linked(&self, id: &str, lines: &[String]) -> PathBuf {
        let transcript = self.dir.path().join(format!("{id}.jsonl"));
        std::fs::write(&transcript, lines.concat()).expect("write the transcript");
        self.unlinked(id).await;
        sqlx::query("UPDATE sessions SET transcript_path = ? WHERE id = ?")
            .bind(transcript.to_str().expect("a UTF-8 path"))
            .bind(id)
            .execute(&self.pool)
            .await
            .expect("link the row");
        transcript
    }

    /// `UPDATE sessions SET <assignment>` on one row.
    async fn set(&self, id: &str, assignment: &str) {
        let done = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE sessions SET {assignment} WHERE id = ?"
        )))
        .bind(id)
        .execute(&self.pool)
        .await
        .expect("update session row");
        assert_eq!(done.rows_affected(), 1, "no row {id}");
    }

    /// A message of `session` that Fleetify wrote itself: it has no
    /// upstream `uuid`. This one is a prompt.
    async fn own_message(&self, id: &str, session: &str, timestamp: &str) {
        self.own_as("user", id, session, timestamp).await;
    }

    /// A reply Fleetify stored itself while it streamed.
    async fn own_reply(&self, id: &str, session: &str, timestamp: &str) {
        self.own_as("assistant", id, session, timestamp).await;
    }

    async fn own_as(&self, role: &str, id: &str, session: &str, timestamp: &str) {
        sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,cost_usd,timestamp) \
                 VALUES (?,?,?,'[]',0.0,?)",
        )
        .bind(id)
        .bind(session)
        .bind(role)
        .bind(timestamp)
        .execute(&self.pool)
        .await
        .expect("insert message");
    }

    async fn import(&self, session: &str) -> usize {
        import_session(&self.pool, &self.sm, session)
            .await
            .expect("the import succeeds")
    }

    /// The transcript entries `session` holds as messages, by their
    /// upstream `uuid`, in the order the chat shows them.
    async fn imported(&self, session: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT upstream_uuid FROM messages \
                 WHERE session_id = ? AND upstream_uuid IS NOT NULL ORDER BY timestamp, rowid",
        )
        .bind(session)
        .fetch_all(&self.pool)
        .await
        .expect("read the messages")
    }

    /// The id of the message `session` holds for one transcript entry.
    async fn message_id(&self, session: &str, upstream_uuid: &str) -> String {
        sqlx::query_scalar("SELECT id FROM messages WHERE session_id = ? AND upstream_uuid = ?")
            .bind(session)
            .bind(upstream_uuid)
            .fetch_one(&self.pool)
            .await
            .expect("the entry is imported")
    }

    /// The ids of the messages of `session` that Fleetify wrote itself.
    async fn own(&self, session: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT id FROM messages \
                 WHERE session_id = ? AND upstream_uuid IS NULL ORDER BY timestamp, rowid",
        )
        .bind(session)
        .fetch_all(&self.pool)
        .await
        .expect("read the messages")
    }

    /// The stored cursor: `transcript_offset` and `transcript_leaf`.
    async fn cursor(&self, session: &str) -> (Option<i64>, Option<String>) {
        sqlx::query_as("SELECT transcript_offset, transcript_leaf FROM sessions WHERE id = ?")
            .bind(session)
            .fetch_one(&self.pool)
            .await
            .expect("the row exists")
    }

    /// Every column of a row, to tell whether something changed it.
    async fn row(&self, session: &str) -> Value {
        let row = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
            .bind(session)
            .fetch_one(&self.pool)
            .await
            .expect("the row exists");
        serde_json::to_value(row).expect("a session serializes")
    }
}

/// The event an import sends: `count` messages stored, `removed` taken
/// away.
fn announcement(session: &str, count: usize, removed: usize) -> Value {
    json!({
        "type": "transcript_imported",
        "session_id": session,
        "count": count,
        "removed": removed,
    })
}

#[tokio::test]
async fn first_import_copies_the_main_chain() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;

    assert_eq!(fx.import(ROW).await, 2);

    assert_eq!(fx.imported(ROW).await, ["A", "B"]);
    assert_eq!(
        fx.cursor(ROW).await,
        (Some(len(&transcript)), Some("B".to_string()))
    );

    // Nothing new in the transcript: nothing is stored twice.
    assert_eq!(fx.import(ROW).await, 0);
    assert_eq!(fx.imported(ROW).await, ["A", "B"]);
}

#[tokio::test]
async fn an_imported_message_is_stored_as_the_chat_reads_it() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    fx.linked(ROW, &lines).await;

    fx.import(ROW).await;

    let stored = sqlx::query_as::<_, Message>(
        "SELECT * FROM messages WHERE session_id = ? ORDER BY timestamp, rowid",
    )
    .bind(ROW)
    .fetch_all(&fx.pool)
    .await
    .expect("read the messages");
    let [prompt, reply] = stored.as_slice() else {
        panic!("two messages, got {stored:?}");
    };

    assert_eq!(prompt.role, "user");
    assert_eq!(
        serde_json::from_str::<Value>(&prompt.content).expect("blocks as JSON"),
        json!([{"type": "text", "text": "prompt A"}])
    );
    assert_eq!(prompt.model, None);
    assert_eq!(prompt.timestamp, "2026-11-27T10:00:00.000Z");
    assert_eq!(prompt.cost_usd, 0.0);

    assert_eq!(reply.role, "assistant");
    assert_eq!(
        serde_json::from_str::<Value>(&reply.content).expect("blocks as JSON"),
        json!([{"type": "text", "text": "reply B"}])
    );
    assert_eq!(reply.model.as_deref(), Some(MODEL));
    assert_eq!(reply.cost_usd, 0.0);

    // A message id is Fleetify's own: the same upstream entry can be a
    // message of more than one row.
    for message in [prompt, reply] {
        assert!(
            uuid::Uuid::parse_str(&message.id).is_ok(),
            "{} is no UUID",
            message.id
        );
    }
    assert_ne!(prompt.id, reply.id);
}

#[tokio::test]
async fn new_lines_are_appended_and_announced() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    let mut events = fx.sm.subscribe_session(ROW);

    fx.import(ROW).await;
    assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 2, 0)));

    // Nothing new is not announced.
    assert_eq!(fx.import(ROW).await, 0);
    assert!(events.try_recv().is_err());

    append(&transcript, &[user("C", Some("B"), "10:02")]);
    assert_eq!(fx.import(ROW).await, 1);

    assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);
    assert_eq!(
        fx.cursor(ROW).await,
        (Some(len(&transcript)), Some("C".to_string()))
    );
    assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 1, 0)));
    assert!(events.try_recv().is_err(), "one event per import");
}

#[tokio::test]
async fn an_entry_written_twice_is_stored_and_counted_once() {
    let fx = Fixture::new().await;
    let result = tool_result("R", "T", "10:02");
    let lines = [
        user("A", None, "10:00"),
        tool_call("T", Some("A"), "10:01"),
        result.clone(),
        result,
    ];
    let transcript = fx.linked(ROW, &lines).await;
    let mut events = fx.sm.subscribe_session(ROW);

    assert_eq!(fx.import(ROW).await, 3);
    assert_eq!(fx.imported(ROW).await, ["A", "T", "R"]);
    assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 3, 0)));

    // The same among lines read after the cursor.
    let again = tool_result("R2", "T2", "10:04");
    append(
        &transcript,
        &[tool_call("T2", Some("R"), "10:03"), again.clone(), again],
    );
    assert_eq!(fx.import(ROW).await, 2);
    assert_eq!(fx.imported(ROW).await, ["A", "T", "R", "T2", "R2"]);
    assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 2, 0)));
}

#[tokio::test]
async fn rebuild_after_rewind_replaces_imported_rows_without_duplicates() {
    let fx = Fixture::new().await;
    let lines = [
        user("A", None, "10:00"),
        assistant("B", Some("A"), "10:01"),
        user("C", Some("B"), "10:02"),
    ];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;
    assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);
    let kept = fx.message_id(ROW, "A").await;
    let mut events = fx.sm.subscribe_session(ROW);

    // The user goes back to A and asks something else.
    append(&transcript, &[user("D", Some("A"), "10:03")]);
    assert_eq!(fx.import(ROW).await, 1);

    assert_eq!(fx.imported(ROW).await, ["A", "D"]);
    // A is the message it was, not one written again.
    assert_eq!(fx.message_id(ROW, "A").await, kept);
    assert_eq!(
        fx.cursor(ROW).await,
        (Some(len(&transcript)), Some("D".to_string()))
    );
    assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 1, 2)));

    assert_eq!(fx.import(ROW).await, 0);
    assert_eq!(fx.imported(ROW).await, ["A", "D"]);
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn rebuild_keeps_terminal_history_from_before_fleetify_messages() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;

    // Fleetify runs a turn. It stores the prompt and the reply itself,
    // and its CLI writes them to the transcript as E and F.
    fx.own_message("prompt", ROW, "2026-11-27T10:05:00+00:00")
        .await;
    fx.own_message("reply", ROW, "2026-11-27T10:06:30+00:00")
        .await;
    append(
        &transcript,
        &[
            user("E", Some("B"), "10:05"),
            assistant("F", Some("E"), "10:06"),
        ],
    );
    advance_to_end(&fx.pool, ROW)
        .await
        .expect("the cursor moves");

    // Back in the terminal: a turn, and then the user goes back on it.
    append(
        &transcript,
        &[
            user("G", Some("F"), "10:10"),
            assistant("H", Some("G"), "10:11"),
        ],
    );
    fx.import(ROW).await;
    assert_eq!(fx.imported(ROW).await, ["A", "B", "G", "H"]);
    let mut events = fx.sm.subscribe_session(ROW);

    append(&transcript, &[user("I", Some("F"), "10:12")]);
    assert_eq!(fx.import(ROW).await, 1);

    // G and H are gone. A and B, from before Fleetify's turn, stay, and
    // that turn does not come in from the transcript.
    assert_eq!(fx.imported(ROW).await, ["A", "B", "I"]);
    assert_eq!(fx.own(ROW).await, ["prompt", "reply"]);
    assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 1, 2)));
}

#[tokio::test]
async fn a_rebuild_that_only_removes_is_announced() {
    let fx = Fixture::new().await;
    let lines = [
        user("A", None, "10:00"),
        assistant("B", Some("A"), "10:01"),
        user("C", Some("B"), "10:02"),
    ];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;
    let mut events = fx.sm.subscribe_session(ROW);

    // The user goes back to A with a local command. Its output is part
    // of the conversation, but no message the chat shows.
    let output = json!("<local-command-stdout>done</local-command-stdout>");
    append(
        &transcript,
        &[entry("X", Some("A"), "user", "10:03", output)],
    );
    assert_eq!(fx.import(ROW).await, 0);

    assert_eq!(fx.imported(ROW).await, ["A"]);
    assert_eq!(
        fx.cursor(ROW).await,
        (Some(len(&transcript)), Some("X".to_string()))
    );
    assert_eq!(events.try_recv().ok(), Some(announcement(ROW, 0, 2)));
}

#[tokio::test]
async fn a_rebuild_keeps_what_fleetify_wrote() {
    let fx = Fixture::new().await;
    let lines = [
        user("A", None, "10:00"),
        assistant("B", Some("A"), "10:01"),
        user("C", Some("B"), "10:02"),
    ];
    let transcript = fx.linked(ROW, &lines).await;
    fx.own_message("mine", ROW, "2026-11-27T09:00:00+00:00")
        .await;
    fx.import(ROW).await;
    assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);

    append(&transcript, &[user("D", Some("A"), "10:03")]);
    fx.import(ROW).await;

    assert_eq!(fx.imported(ROW).await, ["A", "D"]);
    assert_eq!(fx.own(ROW).await, ["mine"]);
}

#[tokio::test]
async fn a_transcript_replaced_under_the_cursor_is_mirrored_afresh() {
    let fx = Fixture::new().await;
    let lines = [
        user("A", None, "10:00"),
        assistant("B", Some("A"), "10:01"),
        user("C", Some("B"), "10:02"),
    ];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;

    // Shorter than what was read: not the file the cursor was taken from.
    std::fs::write(&transcript, user("X", None, "11:00")).expect("replace the transcript");
    fx.import(ROW).await;

    assert_eq!(fx.imported(ROW).await, ["X"]);
    assert_eq!(
        fx.cursor(ROW).await,
        (Some(len(&transcript)), Some("X".to_string()))
    );
}

#[tokio::test]
async fn fleetify_turn_is_not_imported_after_advance_to_end() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;

    // Fleetify runs a turn. It stores the prompt and the reply itself,
    // and its CLI writes them to the transcript as E and F.
    fx.own_message("prompt", ROW, "2026-11-27T10:05:00+00:00")
        .await;
    fx.own_message("reply", ROW, "2026-11-27T10:06:30+00:00")
        .await;
    append(
        &transcript,
        &[
            user("E", Some("B"), "10:05"),
            assistant("F", Some("E"), "10:06"),
        ],
    );
    advance_to_end(&fx.pool, ROW)
        .await
        .expect("the cursor moves");
    assert_eq!(
        fx.cursor(ROW).await,
        (Some(len(&transcript)), Some("F".to_string()))
    );

    // Then the terminal has the session again.
    append(&transcript, &[user("G", Some("F"), "10:10")]);
    assert_eq!(fx.import(ROW).await, 1);

    assert_eq!(fx.imported(ROW).await, ["A", "B", "G"]);
    assert_eq!(fx.own(ROW).await, ["prompt", "reply"]);
}

/// Fleetify runs a turn on the row, so what its transcript gains
/// meanwhile is that turn, which Fleetify stores itself. Whoever asks
/// for the import, the tick or the guard before another turn, it takes
/// none of it, and the cursor stays for `advance_to_end` to move.
#[tokio::test]
async fn a_row_fleetify_runs_a_turn_on_is_not_imported() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;
    let cursor = fx.cursor(ROW).await;
    fx.set(ROW, "status = 'running'").await;
    append(
        &transcript,
        &[
            user("E", Some("B"), "10:05"),
            assistant("F", Some("E"), "10:06"),
        ],
    );
    let mut events = fx.sm.subscribe_session(ROW);

    assert_eq!(fx.import(ROW).await, 0);

    assert_eq!(fx.imported(ROW).await, ["A", "B"]);
    assert_eq!(fx.cursor(ROW).await, cursor);
    assert!(events.try_recv().is_err());

    // The same for a row that was never imported.
    fx.linked("row-2", &lines).await;
    fx.set("row-2", "status = 'running'").await;
    assert_eq!(fx.import("row-2").await, 0);
    assert!(fx.imported("row-2").await.is_empty());
    assert_eq!(fx.cursor("row-2").await, (None, None));
}

/// A turn of Fleetify's can start and end while an import of the row is
/// under way, and the turn's end moves the cursor past the turn
/// (`advance_to_end`). The import doesn't move it back to where its own
/// read ended: the next import would take the turn for the terminal's.
#[tokio::test]
async fn an_import_leaves_a_cursor_that_moved_while_it_ran() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;
    // The terminal writes C. While the import stores it, a turn of
    // Fleetify's writes E and F and ends, which moves the cursor past F.
    append(&transcript, &[user("C", Some("B"), "10:02")]);
    let turn = [
        user("E", Some("C"), "10:05"),
        assistant("F", Some("E"), "10:06"),
    ];
    let end = len(&transcript) + turn.concat().len() as i64;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER turn_ends AFTER INSERT ON messages WHEN NEW.upstream_uuid = 'C' \
             BEGIN UPDATE sessions SET transcript_offset = {end}, transcript_leaf = 'F' \
             WHERE id = NEW.session_id; END"
    )))
    .execute(&fx.pool)
    .await
    .expect("create the trigger");

    assert_eq!(fx.import(ROW).await, 1);
    append(&transcript, &turn);

    assert_eq!(fx.cursor(ROW).await, (Some(end), Some("F".to_string())));
    assert_eq!(fx.import(ROW).await, 0);
    assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);
}

/// R53: the 24 h rule archives a surfaced row nobody touched, and takes
/// its copy of the transcript with it: the imported messages and the
/// cursor. A tick that listed the row before must not bring the copy
/// back. A turn's catch-up still reads such a row: the turn's end moves
/// the cursor past everything the transcript holds by then.
#[tokio::test]
async fn a_row_the_24h_rule_archived_after_the_tick_listed_it_stays_empty() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    fx.linked(ROW, &lines).await;
    fx.set(
        ROW,
        "origin = 'cli', external_closed_at = '2026-11-26T09:00:00+00:00'",
    )
    .await;
    assert_eq!(import_listed(&fx.pool, &fx.sm, ROW).await.unwrap(), 2);
    let report = crate::services::cli_sessions::reconcile::close_all_and_archive(&fx.pool, now())
        .await
        .expect("the 24 h rule runs");
    assert_eq!(report.archived, 1);

    let imported = import_listed(&fx.pool, &fx.sm, ROW)
        .await
        .expect("the tick reaches the row");

    assert_eq!(imported, 0);
    assert_eq!(fx.imported(ROW).await, Vec::<String>::new());
    assert_eq!(fx.cursor(ROW).await, (None, None));
    // A send to the row all the same: its catch-up reads it whole.
    assert_eq!(fx.import(ROW).await, 2);
    assert_eq!(fx.imported(ROW).await, ["A", "B"]);
}

/// The archive can also come while the tick reads the row: here, as if
/// the user's Delete committed right after the first batch of a long
/// first import. The batches after it write nothing, and the cursor
/// stays as the Delete left it.
#[tokio::test]
async fn a_row_archived_while_the_tick_imports_it_stays_as_the_archive_left_it() {
    let fx = Fixture::new().await;
    fx.linked(ROW, &chain(BATCH + 200)).await;
    let last_of_the_first_batch = format!("u{}", BATCH - 1);
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER deleted_meanwhile AFTER INSERT ON messages \
             WHEN NEW.upstream_uuid = '{last_of_the_first_batch}' BEGIN \
             UPDATE sessions SET archived_at = '2026-11-27T12:00:00+00:00', archived_by = 'user', \
             transcript_offset = NULL, transcript_leaf = NULL WHERE id = NEW.session_id; \
             DELETE FROM messages WHERE session_id = NEW.session_id; END"
    )))
    .execute(&fx.pool)
    .await
    .expect("create the trigger");

    let imported = import_listed(&fx.pool, &fx.sm, ROW)
        .await
        .expect("the tick reads the row");

    assert_eq!(imported, 0);
    assert_eq!(fx.imported(ROW).await, Vec::<String>::new());
    assert_eq!(fx.cursor(ROW).await, (None, None));
}

/// T-1: a turn of Fleetify's can start while the tick imports the row,
/// whose status was read before. A long first import reads for seconds,
/// and what the turn's CLI writes meanwhile is the turn's, which
/// Fleetify stores itself. Here the turn starts right after the first
/// batch: the batches after it write nothing, and the cursor stays for
/// the turn's end to move (`advance_to_end`).
#[tokio::test]
async fn a_turn_that_starts_while_the_tick_imports_the_row_stops_the_import() {
    let fx = Fixture::new().await;
    fx.linked(ROW, &chain(BATCH + 200)).await;
    let last_of_the_first_batch = format!("u{}", BATCH - 1);
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER turn_starts AFTER INSERT ON messages \
             WHEN NEW.upstream_uuid = '{last_of_the_first_batch}' BEGIN \
             UPDATE sessions SET status = 'running' WHERE id = NEW.session_id; END"
    )))
    .execute(&fx.pool)
    .await
    .expect("create the trigger");

    import_listed(&fx.pool, &fx.sm, ROW)
        .await
        .expect("the tick reads the row");

    assert_eq!(fx.imported(ROW).await.len(), BATCH);
    assert_eq!(fx.cursor(ROW).await, (None, None));
}

/// The archive can come after the tick's last write, before it moves the
/// cursor. A first import starts from no cursor, which is also what the
/// archive leaves, so only the archive itself can keep the cursor away.
#[tokio::test]
async fn a_row_archived_after_the_ticks_last_write_gets_no_cursor() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    fx.linked(ROW, &lines).await;
    sqlx::query(
        "CREATE TRIGGER deleted_meanwhile AFTER INSERT ON messages \
             WHEN NEW.upstream_uuid = 'B' BEGIN \
             UPDATE sessions SET archived_at = '2026-11-27T12:00:00+00:00', archived_by = 'user', \
             transcript_offset = NULL, transcript_leaf = NULL WHERE id = NEW.session_id; \
             DELETE FROM messages WHERE session_id = NEW.session_id; END",
    )
    .execute(&fx.pool)
    .await
    .expect("create the trigger");

    import_listed(&fx.pool, &fx.sm, ROW)
        .await
        .expect("the tick reads the row");

    assert_eq!(fx.imported(ROW).await, Vec::<String>::new());
    assert_eq!(fx.cursor(ROW).await, (None, None));
}

#[tokio::test]
async fn row_without_cursor_imports_only_entries_newer_than_its_newest_message() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "09:00"), assistant("B", Some("A"), "10:30")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.own_message("earlier", ROW, "2026-11-27T08:00:00.250+00:00")
        .await;
    fx.own_message("newest", ROW, "2026-11-27T10:00:00.250+00:00")
        .await;

    assert_eq!(fx.import(ROW).await, 1);

    assert_eq!(fx.imported(ROW).await, ["B"]);
    assert_eq!(
        fx.cursor(ROW).await,
        (Some(len(&transcript)), Some("B".to_string()))
    );
}

/// A dispatched task, or a prompt from the composer, is stored before
/// its turn starts. Nothing in the transcript is its yet, so it says
/// nothing about which entries are Fleetify's.
#[tokio::test]
async fn a_prompt_stored_ahead_of_its_turn_does_not_hide_the_terminals_entries() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.own_message("task", ROW, "2026-11-27T10:05:00+00:00")
        .await;

    assert_eq!(fx.import(ROW).await, 2);

    assert_eq!(fx.imported(ROW).await, ["A", "B"]);
    assert_eq!(fx.own(ROW).await, ["task"]);
    assert_eq!(
        fx.cursor(ROW).await,
        (Some(len(&transcript)), Some("B".to_string()))
    );
}

#[tokio::test]
async fn a_prompt_stored_ahead_of_its_turn_does_not_hide_what_a_rewind_added() {
    let fx = Fixture::new().await;
    let lines = [
        user("A", None, "10:00"),
        assistant("B", Some("A"), "10:01"),
        user("C", Some("B"), "10:02"),
    ];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;

    // The user goes back to A in the terminal. Before the mirror reads
    // that, a task for the row is stored.
    append(&transcript, &[user("D", Some("A"), "10:03")]);
    fx.own_message("task", ROW, "2026-11-27T10:05:00+00:00")
        .await;
    assert_eq!(fx.import(ROW).await, 1);

    assert_eq!(fx.imported(ROW).await, ["A", "D"]);
    assert_eq!(fx.own(ROW).await, ["task"]);
}

/// Fleetify stamps a reply when its stream ends, which is after the CLI
/// wrote it down. So a reply that is newer than everything in the
/// transcript is still the mark of a turn the transcript holds: here the
/// last one, E and F.
#[tokio::test]
async fn a_reply_stored_after_the_transcripts_last_entry_still_marks_fleetifys_turn() {
    let fx = Fixture::new().await;
    let lines = [
        user("A", None, "10:00"),
        assistant("B", Some("A"), "10:01"),
        user("E", Some("B"), "10:05"),
        assistant("F", Some("E"), "10:06"),
    ];
    fx.linked(ROW, &lines).await;
    fx.own_message("prompt", ROW, "2026-11-27T10:04:59.900+00:00")
        .await;
    fx.own_reply("reply", ROW, "2026-11-27T10:06:30+00:00")
        .await;

    assert_eq!(fx.import(ROW).await, 0);

    assert!(fx.imported(ROW).await.is_empty());
    assert_eq!(fx.own(ROW).await, ["prompt", "reply"]);
}

#[tokio::test]
async fn newer_is_a_matter_of_the_instant_not_of_its_spelling() {
    let fx = Fixture::new().await;
    // The CLI writes `Z` and milliseconds, Fleetify `+00:00`. As text,
    // A's timestamp sorts after the stored one. It is the same instant.
    let lines = [
        stamped(&user("A", None, "10:00"), "2026-11-27T10:00:00.000Z"),
        stamped(
            &assistant("B", Some("A"), "10:00"),
            "2026-11-27T10:00:00.001Z",
        ),
    ];
    fx.linked(ROW, &lines).await;
    fx.own_message("mine", ROW, "2026-11-27T10:00:00+00:00")
        .await;

    assert_eq!(fx.import(ROW).await, 1);

    assert_eq!(fx.imported(ROW).await, ["B"]);
}

#[tokio::test]
async fn an_import_cut_short_keeps_its_full_batches_and_resumes() {
    let fx = Fixture::new().await;
    // One entry more than a batch, and the database refuses that one.
    fx.linked(ROW, &chain(BATCH + 1)).await;
    let last = format!("u{BATCH}");
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.upstream_uuid = '{last}' \
             BEGIN SELECT RAISE(ABORT, 'refused'); END"
    )))
    .execute(&fx.pool)
    .await
    .expect("create the trigger");

    assert!(import_session(&fx.pool, &fx.sm, ROW).await.is_err());

    // The full batch before it was committed on its own, and the row
    // still has no cursor.
    assert_eq!(fx.imported(ROW).await.len(), BATCH);
    assert_eq!(fx.cursor(ROW).await, (None, None));

    // The next import adds what is missing, though every entry is of the
    // same millisecond as the newest one stored.
    sqlx::query("DROP TRIGGER refuse")
        .execute(&fx.pool)
        .await
        .expect("drop the trigger");
    assert_eq!(fx.import(ROW).await, 1);
    let imported = fx.imported(ROW).await;
    assert_eq!(imported.len(), BATCH + 1);
    assert_eq!(imported.last(), Some(&last));
}

/// Bf2: the transaction of a batch can be given up on while it begins,
/// its future dropped, and leaves none open behind it. One left open
/// would hold the database's write lock on a connection the pool hands
/// out again, and every write after it would wait for it in vain. Given
/// up on after each of its first polls in turn, on a pool of one
/// connection.
#[tokio::test]
async fn a_batch_given_up_on_while_it_begins_leaves_no_transaction_open() {
    use std::future::Future;
    let pool = crate::db::init_pool("sqlite::memory:")
        .await
        .expect("open in-memory db");
    for polls in 1..=8 {
        let mut begin = Box::pin(begin_immediate(&pool));
        for _ in 0..polls {
            let polled =
                std::future::poll_fn(|cx| std::task::Poll::Ready(begin.as_mut().poll(cx))).await;
            if polled.is_ready() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        drop(begin);

        let again = pool.begin_with("BEGIN IMMEDIATE").await;

        assert!(again.is_ok(), "given up on after {polls} polls: {again:?}");
    }
}

#[tokio::test]
async fn missing_transcript_imports_nothing_and_keeps_row() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;
    assert_eq!(fx.imported(ROW).await, ["A", "B"]);
    let before = fx.row(ROW).await;
    let mut events = fx.sm.subscribe_session(ROW);

    std::fs::remove_file(&transcript).expect("delete the transcript");

    assert_eq!(fx.import(ROW).await, 0);
    assert_eq!(fx.imported(ROW).await, ["A", "B"]);
    assert_eq!(fx.row(ROW).await, before);
    assert!(events.try_recv().is_err());

    // The same for a row that was never imported.
    let never = fx.linked("row-2", &lines).await;
    std::fs::remove_file(&never).expect("delete the transcript");
    assert_eq!(fx.import("row-2").await, 0);
    assert_eq!(fx.cursor("row-2").await, (None, None));
}

#[tokio::test]
async fn advance_to_end_skips_a_row_whose_transcript_is_missing() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;
    let before = fx.row(ROW).await;

    std::fs::remove_file(&transcript).expect("delete the transcript");
    advance_to_end(&fx.pool, ROW)
        .await
        .expect("nothing to do is no error");

    assert_eq!(fx.row(ROW).await, before);
}

/// A folder where the transcript should be: it is there, and can't be
/// read.
fn unreadable(transcript: &Path) {
    std::fs::remove_file(transcript).expect("delete the transcript");
    std::fs::create_dir(transcript).expect("make a folder in its place");
}

/// A transcript that is there and can't be read is not a missing one.
/// Reading it fails, so whoever asked logs why, and the row is left as
/// it is.
#[tokio::test]
async fn a_transcript_that_cant_be_read_is_an_error() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    fx.import(ROW).await;
    let before = fx.row(ROW).await;
    unreadable(&transcript);

    assert!(import_session(&fx.pool, &fx.sm, ROW).await.is_err());
    assert!(advance_to_end(&fx.pool, ROW).await.is_err());

    assert_eq!(fx.imported(ROW).await, ["A", "B"]);
    assert_eq!(fx.row(ROW).await, before);

    // The same for a row that was never imported.
    let never = fx.linked("row-2", &lines).await;
    unreadable(&never);
    assert!(import_session(&fx.pool, &fx.sm, "row-2").await.is_err());
    assert_eq!(fx.cursor("row-2").await, (None, None));
}

#[tokio::test]
async fn a_row_linked_to_no_transcript_is_left_alone() {
    let fx = Fixture::new().await;
    fx.unlinked(ROW).await;
    let before = fx.row(ROW).await;

    assert_eq!(fx.import(ROW).await, 0);
    advance_to_end(&fx.pool, ROW)
        .await
        .expect("nothing to do is no error");

    assert_eq!(fx.row(ROW).await, before);

    // Nor is a row that doesn't exist an error.
    assert_eq!(fx.import("no-such-row").await, 0);
    advance_to_end(&fx.pool, "no-such-row")
        .await
        .expect("nothing to do is no error");
}

#[tokio::test]
async fn first_import_of_large_transcript_completes_in_batches() {
    const LINES: usize = 20_000;
    let fx = Fixture::new().await;
    fx.linked(ROW, &chain(LINES)).await;

    let started = std::time::Instant::now();
    let imported = fx.import(ROW).await;
    let took = started.elapsed();

    assert_eq!(imported, LINES);
    let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE session_id = ?")
        .bind(ROW)
        .fetch_one(&fx.pool)
        .await
        .expect("count the messages");
    assert_eq!(stored, LINES as i64);
    assert!(took < std::time::Duration::from_secs(60), "took {took:?}");
}

#[tokio::test]
async fn closed_session_gets_a_final_import() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    let transcript = fx.linked(ROW, &lines).await;
    let closed = now() - Duration::seconds(10);
    fx.set(
        ROW,
        &format!("external_closed_at = '{}'", closed.to_rfc3339()),
    )
    .await;

    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 2);
    assert_eq!(fx.imported(ROW).await, ["A", "B"]);

    // Half a minute after it closed is still within the final pass.
    append(&transcript, &[user("C", Some("B"), "10:02")]);
    let last = closed + Duration::seconds(30);
    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, last).await, 1);
    assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);

    // After that nothing reads it any more.
    append(&transcript, &[assistant("D", Some("C"), "10:03")]);
    let late = closed + Duration::seconds(60);
    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, late).await, 0);
    assert_eq!(fx.imported(ROW).await, ["A", "B", "C"]);
}

#[tokio::test]
async fn a_tick_reads_the_rows_open_elsewhere_and_no_others() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    for id in ["terminal", "background", "archived", "closed", "never-open"] {
        fx.linked(id, &lines).await;
    }
    fx.unlinked("unlinked").await;
    fx.set("terminal", "external_where = 'terminal'").await;
    fx.set("background", "external_where = 'background'").await;
    fx.set(
        "archived",
        "external_where = 'terminal', archived_at = '2026-11-27T11:00:00+00:00'",
    )
    .await;
    fx.set("closed", "external_closed_at = '2026-11-27T11:00:00+00:00'")
        .await;
    fx.set("unlinked", "external_where = 'terminal'").await;

    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 4);

    assert_eq!(fx.imported("terminal").await, ["A", "B"]);
    assert_eq!(fx.imported("background").await, ["A", "B"]);
    for id in ["archived", "closed", "never-open", "unlinked"] {
        assert!(fx.imported(id).await.is_empty(), "{id} was read");
    }
}

#[tokio::test]
async fn a_tick_leaves_a_row_alone_while_fleetify_runs_a_turn_on_it() {
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    // One row whose session closed ten seconds ago, one still open.
    let closed = (now() - Duration::seconds(10)).to_rfc3339();
    let rows = [
        ("closed", format!("external_closed_at = '{closed}'")),
        ("open", "external_where = 'terminal'".to_string()),
    ];
    let mut transcripts = Vec::new();
    for (id, held) in &rows {
        transcripts.push(fx.linked(id, &lines).await);
        fx.set(id, held).await;
    }
    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 4);

    // Fleetify runs a turn on both. Its own CLI writes the new lines,
    // and Fleetify stores that turn itself.
    for ((id, _), transcript) in rows.iter().zip(&transcripts) {
        fx.set(id, "status = 'running'").await;
        append(transcript, &[user("C", Some("B"), "10:02")]);
    }
    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 0);
    for (id, _) in &rows {
        assert_eq!(fx.imported(id).await, ["A", "B"], "{id} was read");
    }

    // The same rows once no turn runs on them.
    for (id, _) in &rows {
        fx.set(id, "status = 'idle'").await;
    }
    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 2);
    for (id, _) in &rows {
        assert_eq!(fx.imported(id).await, ["A", "B", "C"], "{id} was not read");
    }
}

#[tokio::test]
async fn a_row_that_fails_does_not_stop_the_tick() {
    // Another test reads what the tick logs about a failing row.
    let _logs = crate::test_support::LogCapture::start();
    let fx = Fixture::new().await;
    let lines = [user("A", None, "10:00"), assistant("B", Some("A"), "10:01")];
    for id in ["refused", "fine"] {
        fx.linked(id, &lines).await;
        fx.set(id, "external_where = 'terminal'").await;
    }
    sqlx::query(
        "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.session_id = 'refused' \
             BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(&fx.pool)
    .await
    .expect("create the trigger");
    assert!(import_session(&fx.pool, &fx.sm, "refused").await.is_err());

    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 2);

    assert_eq!(fx.imported("fine").await, ["A", "B"]);
    assert!(fx.imported("refused").await.is_empty());
}

/// A row that fails the same way on every pass is warned about once,
/// and at debug level on the passes after that. It is warned about
/// again when it fails another way, and when it fails after it
/// imported: in a pass of the tick, or in the catch-up before a turn
/// (A-r3).
#[tokio::test]
async fn a_row_that_keeps_failing_the_same_way_is_warned_about_once() {
    let logs = crate::test_support::LogCapture::start();
    let fx = Fixture::new().await;
    let transcript = fx.linked(ROW, &[user("A", None, "10:00")]).await;
    fx.set(ROW, "external_where = 'terminal'").await;
    // How many lines the tick logged about the row's failures so far:
    // warnings, and the lines at debug level.
    let logged = || {
        let text = logs.text();
        let count = |level: &str| {
            text.lines()
                .filter(|line| line.contains(level) && line.contains(ROW))
                .filter(|line| line.contains("could not mirror a transcript"))
                .count()
        };
        (count(" WARN "), count("DEBUG "))
    };
    let refuse_its_messages = || async {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.session_id = '{ROW}' \
                 BEGIN SELECT RAISE(ABORT, 'refused'); END"
        )))
        .execute(&fx.pool)
        .await
        .expect("create the trigger");
    };
    let accept_its_messages = || async {
        sqlx::query("DROP TRIGGER refuse")
            .execute(&fx.pool)
            .await
            .expect("drop the trigger");
    };

    unreadable(&transcript);
    for _ in 0..3 {
        import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await;
    }
    assert_eq!(logged(), (1, 2), "the same failure three times");

    // The file is back, and the database refuses its messages.
    std::fs::remove_dir(&transcript).expect("remove the folder");
    std::fs::write(&transcript, user("A", None, "10:00")).expect("write the transcript");
    refuse_its_messages().await;
    for _ in 0..2 {
        import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await;
    }
    assert_eq!(logged(), (2, 3), "another failure, twice");

    // It imports, and then fails the same way again.
    accept_its_messages().await;
    assert_eq!(import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await, 1);
    append(&transcript, &[assistant("B", Some("A"), "10:01")]);
    refuse_its_messages().await;
    import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await;
    assert_eq!(logged(), (3, 3), "the same failure after an import");

    // The catch-up before a turn imports it, and then it fails the same
    // way again.
    accept_its_messages().await;
    assert_eq!(fx.import(ROW).await, 1);
    append(&transcript, &[user("C", Some("B"), "10:02")]);
    refuse_its_messages().await;
    import_tick(&fx.pool, &fx.sm, &fx.failures, now()).await;
    assert_eq!(logged(), (4, 3), "the same failure after a catch-up");
}
