//! Faithful port of `app/routers/messages.py` — paginated history with
//! cursor `before` (timestamp strictly older), DESC+reverse → chronological,
//! ownership enforced (legacy user_id NULL accessible). Messages with one
//! timestamp come in the order they were stored.

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

use crate::auth::AuthUser;
use crate::models::message::Message;
use crate::models::session::Session;
use crate::routers::{ApiError, AppState};

pub fn router() -> Router<AppState> {
    Router::new().route("/sessions/{id}/messages", get(get_messages))
}

#[derive(Deserialize)]
struct MsgQ {
    #[serde(default = "default_limit")]
    limit: i64,
    before: Option<String>,
}
fn default_limit() -> i64 {
    50
}

async fn get_messages(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(session_id): Path<String>,
    Query(q): Query<MsgQ>,
) -> Result<Json<Vec<Message>>, ApiError> {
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
    let rows = page(&st.auth.pool, &session_id, limit, q.before.as_deref()).await?;
    Ok(Json(rows))
}

/// One page of a session's messages, oldest first: the newest `limit` of
/// them, or with `before` the newest `limit` that are older than that
/// timestamp.
///
/// Messages that share a timestamp keep the order they were stored in.
/// Entries imported from a CLI transcript often share one, and without the
/// `rowid` in the order SQLite is free to return them either way round.
async fn page(
    pool: &sqlx::SqlitePool,
    session_id: &str,
    limit: i64,
    before: Option<&str>,
) -> Result<Vec<Message>, sqlx::Error> {
    let mut rows = if let Some(before) = before {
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
        page(pool, "s1", limit, before)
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
}
