//! The session backends' own routes ([`crate::session_backends`]), behind the
//! app's auth like every other API route:
//!
//! - `GET /api/session-backends`: each installed backend with its status and
//!   its sessions, which the renderer lists beside the local ones. An empty
//!   list in this repository's build.
//! - `GET /api/session-backends/{backend}/choices`: what a new session on
//!   that backend can be started with (repositories, agents with their
//!   modes and models, capacity).
//! - `POST /api/session-backends/{backend}/sessions`: starts one, from
//!   `{session_id, repository, agent, mode, model?, title?}`, and answers
//!   its entry as the listing carries it.
//!
//! [`stop`] serves `POST /api/sessions/{id}/stop` for a backend's session.
//! What the person sends here (a title) goes to the backend and nowhere else,
//! and none of it is logged.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routers::AppState;
use crate::session_backends::{
    is_choice_id, is_start_session_id, BackendCommand, BackendError, CommandAck, CommandKind,
    StartRequest, MAX_TITLE_CHARS,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/session-backends", get(list))
        .route("/session-backends/{backend}/choices", get(choices))
        .route("/session-backends/{backend}/sessions", post(start))
}

async fn list(State(st): State<AppState>, AuthUser(_user): AuthUser) -> Json<Value> {
    Json(st.session_backends.listing().await)
}

async fn choices(
    State(st): State<AppState>,
    AuthUser(_user): AuthUser,
    Path(backend): Path<String>,
) -> Response {
    match st.session_backends.choices(&backend).await {
        Ok(choices) => Json(choices).into_response(),
        Err(e) => failure(e),
    }
}

/// The body of a start, as the renderer sends it.
#[derive(Deserialize)]
struct StartBody {
    session_id: String,
    repository: String,
    agent: String,
    mode: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

async fn start(
    State(st): State<AppState>,
    AuthUser(_user): AuthUser,
    Path(backend): Path<String>,
    body: Result<Json<StartBody>, JsonRejection>,
) -> Response {
    // Not the extractor's own answer: its text can quote the body back.
    let Ok(Json(body)) = body else {
        return (
            StatusCode::BAD_REQUEST,
            "The request isn't a session to start",
        )
            .into_response();
    };
    let request = match start_request(body) {
        Ok(request) => request,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    match st.session_backends.start(&backend, request).await {
        Ok(entry) => Json(entry).into_response(),
        Err(e) => failure(e),
    }
}

/// `body` as a [`StartRequest`], once its fields hold: the session ID is a
/// UUID v4, lowercase and hyphenated; each choice's ID can be one
/// ([`is_choice_id`]), the model's only when the body names one; the title,
/// trimmed, is at most [`MAX_TITLE_CHARS`] characters, and an empty one is
/// none.
fn start_request(body: StartBody) -> Result<StartRequest, &'static str> {
    if !is_start_session_id(&body.session_id) {
        return Err("The session ID must be a UUID v4");
    }
    if ![&body.repository, &body.agent, &body.mode]
        .into_iter()
        .all(|id| is_choice_id(id))
    {
        return Err("Pick a repository, an agent and a mode");
    }
    if body
        .model
        .as_deref()
        .is_some_and(|model| !is_choice_id(model))
    {
        return Err("Pick one of the agent's models");
    }
    let title = body
        .title
        .map(|title| title.trim().to_owned())
        .filter(|title| !title.is_empty());
    if title
        .as_ref()
        .is_some_and(|title| title.chars().count() > MAX_TITLE_CHARS)
    {
        return Err("The title is too long");
    }
    Ok(StartRequest {
        session_id: body.session_id,
        repository: body.repository,
        agent: body.agent,
        mode: body.mode,
        model: body.model,
        title,
    })
}

/// `POST /api/sessions/{id}/stop` for the backend session `id`: a
/// [`CommandKind::Stop`] under `command_id`, the ID the renderer gave the
/// stop and sends again on a retry (a fresh one when it gave none, or one
/// that isn't an ID). Answers as the route does for a local session; a
/// session no backend has, or whose capabilities don't allow it, is not
/// found, as before.
pub(crate) async fn stop(st: &AppState, id: &str, command_id: Option<&str>) -> Response {
    let command = BackendCommand {
        command_id: command_id_or_new(command_id),
        kind: CommandKind::Stop,
    };
    match st.session_backends.command(id, command).await {
        Ok(ack) => Json(json!({
            "ok": true,
            "status": "stopped",
            "duplicate": ack == CommandAck::Duplicate,
        }))
        .into_response(),
        Err(BackendError::NotFound | BackendError::Unsupported) => {
            (StatusCode::NOT_FOUND, "Session not found").into_response()
        }
        Err(e) => failure(e),
    }
}

/// `id` when it can be a command's ID (1 to 100 ASCII letters, digits, `-`,
/// `_` and `.`), else a fresh one.
pub(crate) fn command_id_or_new(id: Option<&str>) -> String {
    match id {
        Some(id)
            if !id.is_empty()
                && id.len() <= 100
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) =>
        {
            id.to_owned()
        }
        _ => uuid::Uuid::new_v4().to_string(),
    }
}

/// A backend's failure as an answer, with plain text that holds nothing of
/// a session.
fn failure(e: BackendError) -> Response {
    let status = match &e {
        BackendError::NotFound | BackendError::Unsupported => StatusCode::NOT_FOUND,
        BackendError::Unreachable => StatusCode::SERVICE_UNAVAILABLE,
        BackendError::Refused(_) => StatusCode::UNPROCESSABLE_ENTITY,
        BackendError::Conflict => StatusCode::CONFLICT,
        _ => StatusCode::BAD_GATEWAY,
    };
    let text = match e {
        BackendError::NotFound | BackendError::Unsupported => "Not found".to_owned(),
        e => failure_text(e),
    };
    (status, text).into_response()
}

/// What the person is told about a backend's failure: plain text, without
/// anything of a session, and never the text the renderer reads as a session
/// that is gone or a sign-in that lapsed (`plain_reason`).
pub(crate) fn failure_text(e: BackendError) -> String {
    match e {
        BackendError::Unreachable => {
            "The session's backend can't be reached right now. Try again.".to_owned()
        }
        BackendError::Refused(reason) => plain_reason(&reason)
            .unwrap_or_else(|| "The session's backend turned that down.".to_owned()),
        BackendError::Conflict => "The session's backend can't do that right now.".to_owned(),
        _ => "The session's backend couldn't do that. Try again.".to_owned(),
    }
}

/// A backend's reason for turning a request down, as the person may read it:
/// trimmed, on one line, at most 200 characters. None when nothing is left,
/// or when it reads as what the renderer takes for a session that is gone
/// ("forbidden or not found") or a sign-in that lapsed ("Unauthorized…").
fn plain_reason(reason: &str) -> Option<String> {
    let line: String = reason
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(200)
        .collect();
    let line = line.trim();
    let misread =
        line.to_lowercase().contains("forbidden or not found") || line.starts_with("Unauthorized");
    (!line.is_empty() && !misread).then(|| line.to_owned())
}
