//! Sessions that run in the user's terminals, surfaced as rows in Fleetify.
//!
//! Design: `docs/superpowers/specs/2026-11-27-terminal-sessions-design.md`.
//! This module holds the vocabulary the provider adapters, the poller and the
//! routers share: what "terminal-linked" means, and the shape of one live
//! session as an adapter reports it.

pub mod claude;
pub mod guard;
pub mod importer;
pub mod poller;
pub mod reconcile;
pub mod transcript;

use std::path::PathBuf;

use crate::models::session::Session;

/// SQL predicate over `sessions`: the row is tied to a CLI session outside
/// Fleetify. Either the poller surfaced it (`origin`), or it is a row
/// Fleetify already had that was seen open elsewhere at least once.
/// [`is_terminal_linked`] is the same rule over a loaded row; keep them equal.
pub const TERMINAL_LINKED_SQL: &str =
    "(origin IN ('cli','claude-bg') OR external_seen_at IS NOT NULL)";

/// SQL predicate over `sessions`: the user never sent to, opened or pinned
/// the row.
pub const UNTOUCHED_SQL: &str = "(adopted_at IS NULL AND viewed_at IS NULL AND pinned = 0)";

/// [`TERMINAL_LINKED_SQL`] over a loaded row.
pub fn is_terminal_linked(s: &Session) -> bool {
    matches!(s.origin.as_deref(), Some("cli" | "claude-bg")) || s.external_seen_at.is_some()
}

/// A row the poller surfaced that the user has not sent to from Fleetify.
///
/// Fleetify shows such a row, but it has not taken the session on: it never
/// ran a turn on it and never told telemetry that it exists. Nothing about
/// it is reported until the user brings it into Fleetify.
pub fn is_unadopted(s: &Session) -> bool {
    matches!(s.origin.as_deref(), Some("cli" | "claude-bg")) && s.adopted_at.is_none()
}

/// Who holds a session that is open outside Fleetify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalWhere {
    /// A CLI running in one of the user's terminals.
    Terminal,
    /// The CLI's background supervisor.
    Background,
}

impl ExternalWhere {
    /// The value stored in `sessions.external_where`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Background => "background",
        }
    }
}

/// What a session is doing while it is open outside Fleetify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalState {
    Working,
    /// Waiting at its prompt.
    Idle,
    /// Waiting for an approval or an answer in the terminal.
    NeedsYou,
}

impl ExternalState {
    /// The value stored in `sessions.external_state`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Idle => "idle",
            Self::NeedsYou => "needs_you",
        }
    }
}

/// One session open outside Fleetify, as a provider adapter reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveSession {
    /// The provider, as in `sessions.tool`.
    pub tool: &'static str,
    /// The provider's own id for the conversation.
    pub upstream_id: String,
    pub cwd: String,
    pub where_: ExternalWhere,
    pub state: ExternalState,
    pub pid: Option<i64>,
    pub short_id: Option<String>,
    pub name: Option<String>,
    /// The account the session runs under, as in `sessions.account_id`. The
    /// Claude adapter names every account, System too (`"system"`): a row
    /// without an account follows the user's main account instead.
    pub account_id: Option<String>,
    /// The transcript file on disk. An adapter's live listing fills it; a
    /// parser of the provider's listing output alone leaves it `None`.
    pub transcript: Option<PathBuf>,
}

/// What one account's listing returned.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountListing {
    pub account_id: Option<String>,
    /// `None` when the listing could not be read, so what is open under this
    /// account is unknown. That is not the same as `Some` of an empty list,
    /// which says nothing is open.
    pub sessions: Option<Vec<LiveSession>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::SqlitePool;

    async fn pool() -> SqlitePool {
        crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db")
    }

    /// A row with only the NOT NULL columns of `sessions` that have no default.
    async fn insert_session(pool: &SqlitePool, id: &str, origin: Option<&str>) {
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,origin) \
             VALUES (?,?,'claude-code','claude-code','2026-01-01T00:00:00Z',?)",
        )
        .bind(id)
        .bind(id)
        .bind(origin)
        .execute(pool)
        .await
        .expect("insert session row");
    }

    async fn insert_message(
        pool: &SqlitePool,
        id: &str,
        session_id: &str,
        upstream_uuid: Option<&str>,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO messages (id,session_id,role,content,timestamp,upstream_uuid) \
             VALUES (?,?,'user','[]','2026-01-01T00:00:00Z',?)",
        )
        .bind(id)
        .bind(session_id)
        .bind(upstream_uuid)
        .execute(pool)
        .await
        .map(|_| ())
    }

    #[tokio::test]
    async fn terminal_linked_rule_matches_sql_and_rust() {
        let pool = pool().await;
        insert_session(&pool, "a", Some("cli")).await;
        insert_session(&pool, "b", Some("claude-bg")).await;
        insert_session(&pool, "c", None).await;
        insert_session(&pool, "d", None).await;
        sqlx::query("UPDATE sessions SET external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'c'")
            .execute(&pool)
            .await
            .expect("mark c as seen open elsewhere");

        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM sessions WHERE {TERMINAL_LINKED_SQL} ORDER BY id"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(ids, vec!["a", "b", "c"]);

        let rows = sqlx::query_as::<_, Session>("SELECT * FROM sessions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        let linked: Vec<bool> = rows.iter().map(is_terminal_linked).collect();
        assert_eq!(linked, vec![true, true, true, false]);
    }

    #[tokio::test]
    async fn only_a_surfaced_row_nobody_sent_to_is_unadopted() {
        let pool = pool().await;
        insert_session(&pool, "a", Some("cli")).await;
        insert_session(&pool, "b", Some("claude-bg")).await;
        insert_session(&pool, "c", Some("cli")).await;
        insert_session(&pool, "d", None).await;
        insert_session(&pool, "e", None).await;
        for set in [
            "adopted_at = '2026-11-27T00:00:00Z' WHERE id = 'c'",
            // One of Fleetify's own that was open in a terminal.
            "external_seen_at = '2026-11-27T00:00:00Z' WHERE id = 'e'",
        ] {
            sqlx::query(&format!("UPDATE sessions SET {set}"))
                .execute(&pool)
                .await
                .expect("update row");
        }

        let rows = sqlx::query_as::<_, Session>("SELECT * FROM sessions ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
        let unadopted: Vec<bool> = rows.iter().map(is_unadopted).collect();
        assert_eq!(unadopted, vec![true, true, false, false, false]);
    }

    #[tokio::test]
    async fn untouched_rule_excludes_adopted_viewed_and_pinned_rows() {
        let pool = pool().await;
        for id in ["a", "b", "c", "d"] {
            insert_session(&pool, id, Some("cli")).await;
        }
        for set in [
            "adopted_at = '2026-11-27T00:00:00Z' WHERE id = 'b'",
            "viewed_at = '2026-11-27T00:00:00Z' WHERE id = 'c'",
            "pinned = 1 WHERE id = 'd'",
        ] {
            sqlx::query(&format!("UPDATE sessions SET {set}"))
                .execute(&pool)
                .await
                .expect("touch row");
        }

        let ids: Vec<String> = sqlx::query_scalar(&format!(
            "SELECT id FROM sessions WHERE {UNTOUCHED_SQL} ORDER BY id"
        ))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(ids, vec!["a"]);
    }

    #[tokio::test]
    async fn upstream_uuid_is_unique_per_session_only() {
        let pool = pool().await;
        insert_session(&pool, "s1", None).await;
        insert_session(&pool, "s2", None).await;

        insert_message(&pool, "m1", "s1", Some("u1"))
            .await
            .expect("first u1 in s1");
        match insert_message(&pool, "m2", "s1", Some("u1")).await {
            Err(sqlx::Error::Database(db)) => assert!(db.is_unique_violation(), "{db}"),
            other => panic!("second u1 in s1 must hit the unique index, got {other:?}"),
        }

        insert_message(&pool, "m3", "s2", Some("u1"))
            .await
            .expect("the same upstream_uuid in another session");
        insert_message(&pool, "m4", "s1", None)
            .await
            .expect("first NULL upstream_uuid in s1");
        insert_message(&pool, "m5", "s1", None)
            .await
            .expect("second NULL upstream_uuid in s1");
    }

    #[test]
    fn external_enums_use_the_stored_strings() {
        assert_eq!(ExternalWhere::Terminal.as_str(), "terminal");
        assert_eq!(ExternalWhere::Background.as_str(), "background");
        assert_eq!(ExternalState::Working.as_str(), "working");
        assert_eq!(ExternalState::Idle.as_str(), "idle");
        assert_eq!(ExternalState::NeedsYou.as_str(), "needs_you");
    }
}
