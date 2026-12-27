//! Faithful port of `app/routers/messages.py` — paginated history with
//! cursor `before` (timestamp strictly older), DESC+reverse → chronological,
//! ownership enforced (legacy user_id NULL accessible). Messages with one
//! timestamp come in the order they were stored, and `before_id` (the oldest
//! message the caller has) pages back through them. A session of another
//! backend gets that backend's page instead ([`crate::session_backends`]).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

use crate::auth::AuthUser;
use crate::models::message::Message;
use crate::models::session::Session;
use crate::routers::{ApiError, AppState};
use crate::session_backends::{is_backend_session_id, BackendError, MessagesPage};

pub fn router() -> Router<AppState> {
    Router::new().route("/sessions/{id}/messages", get(get_messages))
}

#[derive(Deserialize)]
struct MsgQ {
    #[serde(default = "default_limit")]
    limit: i64,
    before: Option<String>,
    /// The id of the oldest message the caller has. When it names one of the
    /// session's, the page is the messages stored before it, those of its
    /// timestamp included, and `before` is not read.
    before_id: Option<String>,
}
fn default_limit() -> i64 {
    50
}

async fn get_messages(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(session_id): Path<String>,
    Query(q): Query<MsgQ>,
) -> Result<Response, ApiError> {
    if is_backend_session_id(&session_id) {
        return Ok(backend_messages(&st, &session_id, q).await);
    }
    let session = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(&session_id)
        .fetch_optional(&st.auth.pool)
        .await?
        .ok_or_else(|| ApiError::NotFound("Session not found".into()))?;
    if let Some(uid) = &session.user_id {
        if uid != &user.id {
            return Err(ApiError::Forbidden("Forbidden".into()));
        }
    }
    let limit = q.limit.clamp(1, 200);
    let rows = page(
        &st.auth.pool,
        &session_id,
        limit,
        q.before.as_deref(),
        q.before_id.as_deref(),
    )
    .await?;
    Ok(Json(rows).into_response())
}

/// The page of a backend session's history: its backend's answer, which
/// never touches the database. Not found when no installed backend has the
/// session. Its cursor is the timestamp alone ([`MessagesPage`]): `before_id`
/// names a row of this database, and a backend keeps its own order.
async fn backend_messages(st: &AppState, id: &str, q: MsgQ) -> Response {
    let page = MessagesPage {
        limit: u32::try_from(q.limit.clamp(1, 200)).unwrap_or(50),
        before: q.before,
    };
    match st.session_backends.messages(id, page).await {
        Ok(rows) => Json(rows).into_response(),
        Err(BackendError::NotFound) => {
            ApiError::NotFound("Session not found".into()).into_response()
        }
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "The session's backend can't be reached",
        )
            .into_response(),
    }
}

/// One page of a session's messages, oldest first: the newest `limit` of
/// them, or the newest `limit` before a cursor. The cursor is the message
/// `before_id` when it names one of the session's, else the `before`
/// timestamp, with only older messages.
///
/// Messages that share a timestamp keep the order they were stored in.
/// Entries imported from a CLI transcript often share one, and without the
/// `rowid` in the order SQLite is free to return them either way round. A
/// page can end among them: the next one by `before` alone would skip the
/// rest of them, the next one by `before_id` starts right before it.
async fn page(
    pool: &sqlx::SqlitePool,
    session_id: &str,
    limit: i64,
    before: Option<&str>,
    before_id: Option<&str>,
) -> Result<Vec<Message>, sqlx::Error> {
    let cursor: Option<(String, i64)> = match before_id {
        Some(id) => {
            sqlx::query_as("SELECT timestamp, rowid FROM messages WHERE session_id = ? AND id = ?")
                .bind(session_id)
                .bind(id)
                .fetch_optional(pool)
                .await?
        }
        None => None,
    };
    let mut rows = if let Some((timestamp, rowid)) = cursor {
        sqlx::query_as::<_, Message>(
            "SELECT * FROM messages WHERE session_id = ? \
             AND (timestamp < ? OR (timestamp = ? AND rowid < ?)) \
             ORDER BY timestamp DESC, rowid DESC LIMIT ?",
        )
        .bind(session_id)
        .bind(&timestamp)
        .bind(&timestamp)
        .bind(rowid)
        .bind(limit)
        .fetch_all(pool)
        .await?
    } else if let Some(before) = before {
        sqlx::query_as::<_, Message>(
            "SELECT * FROM messages WHERE session_id = ? AND timestamp < ? \
             ORDER BY timestamp DESC, rowid DESC LIMIT ?",
        )
        .bind(session_id)
        .bind(before)
        .bind(limit)
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as::<_, Message>(
            "SELECT * FROM messages WHERE session_id = ? \
             ORDER BY timestamp DESC, rowid DESC LIMIT ?",
        )
        .bind(session_id)
        .bind(limit)
        .fetch_all(pool)
        .await?
    };
    rows.reverse(); // chronological (oldest → newest)
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database with one session, `s1`, that holds `messages`: each an id
    /// and its timestamp, stored in the order given.
    async fn session_with(messages: &[(&str, &str)]) -> sqlx::SqlitePool {
        let pool = crate::db::init_pool("sqlite::memory:")
            .await
            .expect("open in-memory db");
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at) \
             VALUES ('s1','s1','claude-code','claude-code','2026-01-01T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .expect("insert session row");
        for (id, timestamp) in messages {
            sqlx::query(
                "INSERT INTO messages (id,session_id,role,content,timestamp) \
                 VALUES (?,'s1','user','[]',?)",
            )
            .bind(id)
            .bind(timestamp)
            .execute(&pool)
            .await
            .expect("insert message");
        }
        pool
    }

    async fn ids(pool: &sqlx::SqlitePool, limit: i64, before: Option<&str>) -> Vec<String> {
        ids_before_id(pool, limit, before, None).await
    }

    async fn ids_before_id(
        pool: &sqlx::SqlitePool,
        limit: i64,
        before: Option<&str>,
        before_id: Option<&str>,
    ) -> Vec<String> {
        page(pool, "s1", limit, before, before_id)
            .await
            .expect("read the page")
            .into_iter()
            .map(|message| message.id)
            .collect()
    }

    const T1: &str = "2026-11-27T10:00:00.000Z";
    const T2: &str = "2026-11-27T10:00:01.000Z";
    const T3: &str = "2026-11-27T10:00:02.000Z";

    /// What a terminal wrote is imported with the timestamps of its
    /// transcript, and several entries can share one: a reply and the tool
    /// calls it made, written in the same millisecond. They are shown in
    /// the order they were stored, which is the transcript's. The ids here
    /// sort differently on purpose.
    const STORED: [(&str, &str); 6] = [
        ("m-first", T1),
        ("m3", T2),
        ("m1", T2),
        ("m5", T2),
        ("m2", T2),
        ("m-last", T3),
    ];

    /// The order must hold however SQLite gets at the rows, so it is asked
    /// for with and without the index it would walk for it.
    async fn with_and_without_the_index() -> [sqlx::SqlitePool; 2] {
        let walked = session_with(&STORED).await;
        let sorted = session_with(&STORED).await;
        sqlx::query("DROP INDEX ix_messages_session_ts")
            .execute(&sorted)
            .await
            .expect("drop the index");
        [walked, sorted]
    }

    #[tokio::test]
    async fn messages_that_share_a_timestamp_come_back_in_the_order_they_were_stored() {
        for pool in with_and_without_the_index().await {
            assert_eq!(
                ids(&pool, 50, None).await,
                ["m-first", "m3", "m1", "m5", "m2", "m-last"]
            );
            // A page that ends among them takes the ones stored last.
            assert_eq!(ids(&pool, 3, None).await, ["m5", "m2", "m-last"]);
            assert_eq!(ids(&pool, 2, None).await, ["m2", "m-last"]);
        }
    }

    #[tokio::test]
    async fn an_older_page_keeps_that_order_too() {
        for pool in with_and_without_the_index().await {
            assert_eq!(
                ids(&pool, 50, Some(T3)).await,
                ["m-first", "m3", "m1", "m5", "m2"]
            );
            assert_eq!(ids(&pool, 2, Some(T3)).await, ["m5", "m2"]);
            // Strictly older: none of the messages at the cursor's time.
            assert_eq!(ids(&pool, 50, Some(T2)).await, ["m-first"]);
        }
    }

    /// An export walks back a page at a time from the oldest message it
    /// has, and a page can end among messages that share a timestamp. Named
    /// by `before_id`, that message is where the next page starts: the ones
    /// stored before it at its timestamp come next, none is left out.
    #[tokio::test]
    async fn a_walk_back_from_the_oldest_message_keeps_the_ones_that_share_its_timestamp() {
        let timestamp = |id: &str| STORED.iter().find(|(m, _)| *m == id).expect("stored").1;
        for pool in with_and_without_the_index().await {
            let mut walked = ids(&pool, 2, None).await;
            loop {
                let oldest = walked[0].clone();
                let older = ids_before_id(&pool, 2, Some(timestamp(&oldest)), Some(&oldest)).await;
                if older.is_empty() {
                    break;
                }
                walked.splice(0..0, older);
            }
            assert_eq!(walked, STORED.map(|(id, _)| id));

            assert_eq!(
                ids_before_id(&pool, 50, Some(T2), Some("m5")).await,
                ["m-first", "m3", "m1"]
            );
            // An id that names none of the session's messages: by the
            // timestamp, as without one.
            assert_eq!(
                ids_before_id(&pool, 50, Some(T2), Some("elsewhere")).await,
                ["m-first"]
            );
        }
    }
}
