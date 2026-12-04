//! Performance metrics over HTTP (`services::metrics` computes them). Mounted under `/api`:
//! - `GET /api/metrics?since=7d`: the fleet's figures over a window (`1h`, `24h`, `7d`, `30d`,
//!   any `<n>h` or `<n>d`, or `all`; 7 days when not given), by agent and by model, and each of
//!   the user's open sessions' figures over its whole life, with its turn running now.
//! - `GET /api/metrics/sessions/{id}?turns=50`: one session's figures and its latest turns.

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routers::{ApiError, AppState};
use crate::services::metrics::{self, derive, live, record, Report};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/metrics", get(fleet))
        .route("/metrics/sessions/{id}", get(session))
}

#[derive(Debug, Deserialize)]
struct FleetQuery {
    since: Option<String>,
}

/// A window as `<n>h`, `<n>d` or `all` (`None`).
fn window(since: Option<&str>) -> Result<Option<Duration>, ApiError> {
    let s = since.unwrap_or("7d").trim();
    if s == "all" {
        return Ok(None);
    }
    let bad = || ApiError::BadRequest(format!("since: {s:?} is not like 24h, 7d or all"));
    let (n, unit) = s.split_at(s.len().saturating_sub(1));
    let n: i64 = n.parse().map_err(|_| bad())?;
    if n <= 0 {
        return Err(bad());
    }
    match unit {
        "h" => Ok(Some(Duration::hours(n.min(24 * 3650)))),
        "d" => Ok(Some(Duration::days(n.min(3650)))),
        _ => Err(bad()),
    }
}

async fn fleet(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Query(q): Query<FleetQuery>,
) -> Result<Json<Report>, ApiError> {
    let since = window(q.since.as_deref())?.map(|w| Utc::now() - w);
    let pool = &st.auth.pool;
    derive::sync(pool).await;
    let sessions: Vec<(String, String)> = sqlx::query_as(
        "SELECT id, tool FROM sessions WHERE (user_id = ? OR user_id IS NULL) \
         AND archived_at IS NULL",
    )
    .bind(&user.id)
    .fetch_all(pool)
    .await?;
    let turns = record::of_user(pool, &user.id).await;
    Ok(Json(metrics::report(
        &turns,
        &sessions,
        &live::snapshots(),
        since,
    )))
}

#[derive(Debug, Deserialize)]
struct SessionQuery {
    turns: Option<usize>,
}

async fn session(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Query(q): Query<SessionQuery>,
) -> Result<Json<Value>, ApiError> {
    let pool = &st.auth.pool;
    let row: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT tool, user_id FROM sessions WHERE id = ?")
            .bind(&id)
            .fetch_optional(pool)
            .await?;
    let tool = match row {
        Some((tool, owner)) if owner.as_deref().is_none_or(|o| o == user.id) => tool,
        _ => return Err(ApiError::NotFound(format!("no session {id}"))),
    };
    derive::sync(pool).await;
    let own = record::of_session(pool, &id).await;
    let running = live::snapshot(&id);
    // the fleet's turns are the usual time's fallback, wanted only while a turn runs
    let fleet = if running.is_some() {
        record::of_user(pool, &user.id).await
    } else {
        Vec::new()
    };
    let mine: Vec<&record::TurnRecord> = own.iter().collect();
    let all: Vec<&record::TurnRecord> = fleet.iter().collect();
    let figures = metrics::session_metrics(&tool, &mine, running, &all);
    let latest: Vec<&record::TurnRecord> = own
        .iter()
        .rev()
        .take(q.turns.unwrap_or(50).min(500))
        .collect();
    Ok(Json(json!({
        "session_id": id,
        "metrics": figures,
        "turns": latest,
    })))
}
