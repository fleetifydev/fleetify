//! The sessions the last run left in a transient or broken state, set right
//! at start-up.

use crate::services;

/// Lifespan parity with `_reset_stale_session_state`: error sessions →
/// idle + cleared resume id ([`reset_errored_sessions`]). The sessions left in
/// a transient state are the session runtime's to settle, right after this
/// ([`services::session_runtime::reconcile_at_boot`]).
///
/// A row that is still `running` had a turn of Fleetify's cut off when the
/// app last stopped. Where the row mirrors a CLI transcript, that turn is
/// in the transcript, after the mirror's cursor, and Fleetify stored its
/// messages itself while it streamed. So the cursor moves to the end of the
/// transcript first, as it does at every other end of a turn
/// (`cli_sessions::guard::end_turn`): otherwise the mirror would take the
/// turn for the terminal's and store it a second time. This has to come
/// before the reset, because `running` (or `waiting`) is all that tells
/// which rows those are.
pub(super) async fn reset_stale_session_state(pool: &sqlx::SqlitePool) {
    let cut_off: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM sessions WHERE status IN {} AND transcript_path IS NOT NULL",
        crate::models::session::TURN_STATUSES_SQL
    )))
    .fetch_all(pool)
    .await
    .unwrap_or_else(|e| {
        tracing::warn!("could not look for the turns the last stop cut off: {e}");
        Vec::new()
    });
    for id in cut_off {
        if let Err(e) = services::cli_sessions::importer::advance_to_end(pool, &id).await {
            tracing::warn!(session = %id, "could not move the mirror past a cut-off turn: {e:#}");
        }
    }
    if let Err(e) = reset_errored_sessions(pool).await {
        tracing::warn!("could not reset the sessions that ended in an error: {e}");
    }
}

/// Put every session that ended in an error back to `idle`, at startup.
///
/// The error may have come from the CLI conversation the session was on, so
/// the session gives that conversation up and its next turn starts a new
/// one. A terminal-linked session can't: it mirrors a conversation of the
/// user's CLI and has to stay on it, so it keeps its upstream id.
pub async fn reset_errored_sessions(pool: &sqlx::SqlitePool) -> Result<(), sqlx::Error> {
    // Safe: only a constant is formatted in.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE sessions SET claude_session_id = \
         CASE WHEN {linked} THEN claude_session_id ELSE NULL END, status = 'idle' \
         WHERE status = 'error'",
        linked = services::cli_sessions::TERMINAL_LINKED_SQL
    )))
    .execute(pool)
    .await?;
    Ok(())
}

/// One-shot back-fix for Windows `\\?\`-prefixed `project_path` rows
/// stored before fleet-core's `strip_verbatim_prefix` landed at the
/// `canonicalize` sites. Without this, some ACP agents reject the
/// session/new with `-32603 EISDIR` because lstat treats `\\?\C:\…`
/// as a path with `C:` as its leaf component. No-op on non-Windows
/// targets and on pools that don't have any verbatim-prefixed rows.
pub(super) async fn normalize_legacy_verbatim_project_paths(pool: &sqlx::SqlitePool) {
    #[cfg(windows)]
    {
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, project_path FROM sessions WHERE project_path LIKE '\\\\?\\%'",
        )
        .fetch_all(pool)
        .await
        .unwrap_or_default();
        for (id, raw) in rows {
            let stripped = fleetify_core::strip_verbatim_prefix(std::path::Path::new(&raw))
                .to_string_lossy()
                .into_owned();
            if stripped != raw {
                tracing::info!(
                    target: "fleet-backend",
                    session_id = %id,
                    from = %raw,
                    to = %stripped,
                    "normalizing legacy verbatim project_path"
                );
                let _ = sqlx::query("UPDATE sessions SET project_path = ? WHERE id = ?")
                    .bind(&stripped)
                    .bind(&id)
                    .execute(pool)
                    .await;
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pool;
    }
}

#[cfg(test)]
mod stale_state_tests {
    use super::reset_stale_session_state;
    use crate::services::cli_sessions::importer;
    use crate::session_manager::SessionManager;
    use serde_json::json;
    use std::path::Path;

    /// One transcript line in the key shape Claude Code writes, ended by
    /// its newline: a prompt (`user`) or a reply in words (`assistant`).
    fn line(uuid: &str, parent: Option<&str>, kind: &str) -> String {
        let content = match kind {
            "user" => json!(format!("prompt {uuid}")),
            _ => json!([{"type": "text", "text": format!("reply {uuid}")}]),
        };
        let mut line = json!({
            "type": kind,
            "uuid": uuid,
            "parentUuid": parent,
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:00.000Z",
            "message": {"role": kind, "content": content},
        })
        .to_string();
        line.push('\n');
        line
    }

    /// A Claude Code row in `status`, linked to a transcript of its own
    /// that holds one exchange of the terminal's, A and B.
    async fn linked(pool: &sqlx::SqlitePool, dir: &Path, id: &str, status: &str) {
        let transcript = dir.join(format!("{id}.jsonl"));
        let lines = [line("A", None, "user"), line("B", Some("A"), "assistant")];
        std::fs::write(&transcript, lines.concat()).expect("write the transcript");
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,status,transcript_path) \
             VALUES (?,?,'claude-code','claude-code','2026-11-27T08:00:00Z',?,?)",
        )
        .bind(id)
        .bind(id)
        .bind(status)
        .bind(transcript.to_str().expect("a UTF-8 path"))
        .execute(pool)
        .await
        .expect("insert session row");
    }

    async fn status_and_cursor(pool: &sqlx::SqlitePool, id: &str) -> (String, Option<i64>) {
        sqlx::query_as("SELECT status, transcript_offset FROM sessions WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .expect("the row exists")
    }

    /// The transcript entries a row holds as messages, by upstream `uuid`.
    async fn imported(pool: &sqlx::SqlitePool, id: &str) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT upstream_uuid FROM messages \
             WHERE session_id = ? AND upstream_uuid IS NOT NULL ORDER BY rowid",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .expect("read the messages")
    }

    /// The app stopped in the middle of a turn it ran on a mirrored row.
    /// Fleetify stored that turn's messages itself, and the transcript holds
    /// them too, after the mirror's cursor.
    #[tokio::test]
    async fn a_turn_cut_off_by_the_last_stop_is_not_mirrored_as_the_terminals() {
        let pool = crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db");
        let sm = SessionManager::for_tests();
        let dir = tempfile::tempdir().expect("a temp dir");
        linked(&pool, dir.path(), "cut-off", "idle").await;
        importer::import_session(&pool, &sm, "cut-off")
            .await
            .expect("the terminal's exchange is imported");
        // The turn: the status it left behind, and what its CLI wrote.
        sqlx::query("UPDATE sessions SET status = 'running' WHERE id = 'cut-off'")
            .execute(&pool)
            .await
            .expect("start the turn");
        let transcript = dir.path().join("cut-off.jsonl");
        let turn = [
            line("C", Some("B"), "user"),
            line("D", Some("C"), "assistant"),
        ];
        let mut all = std::fs::read(&transcript).expect("the transcript");
        all.extend_from_slice(turn.concat().as_bytes());
        std::fs::write(&transcript, &all).expect("append to the transcript");
        // No turn of Fleetify's ran on this one: what its transcript holds
        // and isn't imported yet is the terminal's.
        linked(&pool, dir.path(), "terminals", "idle").await;
        // And one that Fleetify ran a turn on without any transcript.
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,status) \
             VALUES ('plain','plain','claude-code','claude-code','2026-11-27T08:00:00Z','running')",
        )
        .execute(&pool)
        .await
        .expect("insert session row");

        reset_stale_session_state(&pool).await;
        let rt = crate::test_support::session_rt().await;
        crate::services::session_runtime::reconcile_at_boot(&pool, &rt).await;

        assert_eq!(
            status_and_cursor(&pool, "cut-off").await,
            ("idle".to_string(), Some(all.len() as i64))
        );
        assert_eq!(
            status_and_cursor(&pool, "terminals").await,
            ("idle".to_string(), None)
        );
        assert_eq!(
            status_and_cursor(&pool, "plain").await,
            ("idle".to_string(), None)
        );
        // The mirror takes nothing of the turn, and all of the other row's.
        for (id, stored, holds) in [("cut-off", 0, ["A", "B"]), ("terminals", 2, ["A", "B"])] {
            let count = importer::import_session(&pool, &sm, id)
                .await
                .expect("the import succeeds");
            assert_eq!(count, stored, "{id}");
            assert_eq!(imported(&pool, id).await, holds, "{id}");
        }
    }
}
