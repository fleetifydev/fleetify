//! `POST /api/sessions/{id}/side-question`: ask about a session beside its chat. The session's
//! own agent answers once, from the session's transcript, without tools and without touching
//! the session (its turn, its queue, its history): see `engine::side_question`.
//!
//! The answer streams back as server-sent events: `delta` {text} as it is written, then
//! `done`, or `error` {error}.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::auth::AuthUser;
use crate::bridges::{AnyBridge, BridgeEvent};
use crate::routers::{ApiError, AppState};

/// How long a side answer may take before it is given up.
const SIDE_TIMEOUT: Duration = Duration::from_secs(180);

pub fn router() -> Router<AppState> {
    Router::new().route("/sessions/{id}/side-question", post(side_question))
}

#[derive(Deserialize)]
struct SideQ {
    question: String,
    /// The side questions asked before in this side chat, and their answers.
    #[serde(default)]
    earlier: Vec<SideTurn>,
}

#[derive(Deserialize)]
struct SideTurn {
    question: String,
    answer: String,
}

fn event(kind: &str, data: serde_json::Value) -> Result<Event, Infallible> {
    Ok(Event::default().event(kind).data(data.to_string()))
}

/// Stops the side answer's agent however the answer ends. The client going
/// away (Stop, or the side chat closed) drops the stream mid-answer, and
/// with it any `abort` the stream would have reached, its timeout's too:
/// the agent went on to the end of its turn, unwatched. Drop can't await,
/// so the abort runs as a task of its own.
struct StopOnDrop(AnyBridge);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let bridge = self.0.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move { bridge.abort().await });
        }
    }
}

async fn side_question(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(q): Json<SideQ>,
) -> Result<impl IntoResponse, ApiError> {
    let question = q.question.trim().to_string();
    if question.is_empty() {
        return Err(ApiError::BadRequest("Ask a question".into()));
    }
    let session = crate::routers::sessions::owned(&st, &id, &user.id).await?;
    let transcript = crate::engine::side_transcript(&st.auth.pool, &session).await;
    let earlier: Vec<(String, String)> = q
        .earlier
        .into_iter()
        .rev()
        .take(6)
        .rev()
        .map(|t| (t.question, t.answer))
        .collect();
    let prompt = crate::engine::side_prompt(&session.title, &transcript, &earlier, &question);
    let side_id = format!("side-{}", uuid::Uuid::new_v4());
    let cwd = crate::engine::side_cwd(&session);
    let ctx = crate::engine::side_context(&st, &session).await;
    let built = crate::engine::side_question_bridge(&session, &cwd, &side_id);

    let stream = async_stream::stream! {
        let bridge = match built {
            Ok(b) => b,
            Err(e) => { yield event("error", json!({ "error": e })); return; }
        };
        // From here on the agent is stopped when the answer ends, whichever way it does.
        let _stop = StopOnDrop(bridge.clone());
        let mut rx = match bridge.send_message(&prompt, ctx).await {
            Ok(rx) => rx,
            Err(e) => { yield event("error", json!({ "error": e.to_string() })); return; }
        };
        let deadline = tokio::time::Instant::now() + SIDE_TIMEOUT;
        let mut said = false;
        loop {
            let next = match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(n) => n,
                Err(_) => {
                    yield event("error", json!({ "error": "The agent took too long to answer." }));
                    return;
                }
            };
            let Some(ev) = next else { break };
            match ev {
                BridgeEvent::MessageDelta { text } => {
                    said = true;
                    yield event("delta", json!({ "text": text }));
                }
                BridgeEvent::Error { error } => {
                    yield event("error", json!({ "error": error }));
                    return;
                }
                BridgeEvent::LoginRequired { detail, .. } => {
                    let error = detail.unwrap_or_else(|| "The agent isn't signed in.".into());
                    yield event("error", json!({ "error": error }));
                    return;
                }
                // Daemons (Codex, the Antigravity SDK) never close the channel: done is the end.
                BridgeEvent::Status { status } if status == "done" => break,
                _ => {}
            }
        }
        if said {
            yield event("done", json!({}));
        } else {
            yield event("error", json!({ "error": "The agent gave no answer." }));
        }
    };
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    ))
}
