//! The chat's connection (`/ws/sessions`): one per window, multiplexing every
//! session the window follows.
//!
//! A connection only subscribes to sessions and sends them commands. Turns,
//! queued sends and prompts belong to the session runtime
//! (`services::session_runtime`), so a connection that drops changes nothing
//! about a running turn: another window, or the same one reconnected, picks
//! the session up where it is.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::Response;
use fleetify_session_runtime::{Command, ControlOp, Op};
use futures_util::stream::{SplitSink, StreamExt};
use futures_util::SinkExt;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::models::session::Session;
use crate::routers::AppState;

/// How long one frame may take to write before the connection gives up on it.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a command is good for when its frame names no expiry.
const DEFAULT_EXPIRY_MS: i64 = 600_000;

/// The most prompt digests a connection remembers for answers that carry
/// none.
const MAX_DIGESTS: usize = 1_024;

#[derive(Deserialize)]
pub(crate) struct TokenQ {
    #[serde(default)]
    token: String,
}

/// Authenticates the connection (parity: `resolve_user_id_from_token_cached`;
/// an `Unauthorized` frame and a close on failure), then runs it.
pub(crate) async fn ws_entry(
    ws: WebSocketUpgrade,
    State(st): State<AppState>,
    Query(q): Query<TokenQ>,
) -> Response {
    ws.on_upgrade(move |mut socket| async move {
        match crate::auth::resolve_user_id_from_token_cached(
            &q.token,
            &st.auth.cfg,
            &st.auth.jwks,
            &st.auth.pool,
        )
        .await
        {
            Ok(user_id) => run_connection(socket, st, user_id).await,
            Err(_) => {
                let frame =
                    json!({"type":"error","error":"Unauthorized — missing or invalid token"});
                let _ = tokio::time::timeout(
                    WRITE_TIMEOUT,
                    socket.send(Message::Text(frame.to_string().into())),
                )
                .await;
                let _ = SinkExt::close(&mut socket).await;
            }
        }
    })
}

/// The connection of `user_id`, once it is authenticated: reads its frames
/// until it closes. On disconnect its forwarders stop, and nothing else: no
/// turn is interrupted and no prompt is failed.
pub(crate) async fn run_connection(socket: WebSocket, st: AppState, user_id: String) {
    let (sink, mut stream) = socket.split();
    let mut conn = Conn {
        st,
        user_id,
        writer: Writer {
            sink: Arc::new(Mutex::new(sink)),
        },
        followed: HashMap::new(),
        digests: Arc::default(),
    };
    while let Some(Ok(msg)) = stream.next().await {
        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            _ => continue,
        };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        conn.handle(frame).await;
    }
    // Dropping `conn` stops its forwarders.
}

/// The connection's write half, shared by its forwarders and its commands.
#[derive(Clone)]
struct Writer {
    sink: Arc<Mutex<SplitSink<WebSocket, Message>>>,
}

impl Writer {
    /// Writes `frame`. Bounded: a wedged socket (a paused window, a dead
    /// network service) must not park the writer, and every session
    /// multiplexed over it, indefinitely. Returns whether it was written.
    async fn send(&self, frame: Value) -> bool {
        let mut sink = self.sink.lock().await;
        matches!(
            tokio::time::timeout(
                WRITE_TIMEOUT,
                sink.send(Message::Text(frame.to_string().into()))
            )
            .await,
            Ok(Ok(()))
        )
    }
}

/// The digest of each prompt a connection forwarded, by session and prompt
/// ID, for an answer frame that carries none.
type Digests = Arc<std::sync::Mutex<HashMap<(String, String), String>>>;

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Remembers the digest of a prompt `frame` of `session_id`, and forgets it
/// once the prompt is resolved.
fn note_digest(digests: &Digests, session_id: &str, frame: &Value) {
    let Some(id) = frame.get("id").and_then(Value::as_str) else {
        return;
    };
    let key = (session_id.to_owned(), id.to_owned());
    if frame.get("type").and_then(Value::as_str) == Some("prompt_resolved") {
        lock(digests).remove(&key);
    } else if let Some(digest) = frame.get("digest").and_then(Value::as_str) {
        let mut digests = lock(digests);
        if digests.len() >= MAX_DIGESTS {
            digests.clear();
        }
        digests.insert(key, digest.to_owned());
    }
}

/// What a connection runs for one session it follows. Dropping it stops
/// both.
struct Followed {
    /// The session's events from the runtime.
    events: JoinHandle<()>,
    /// The notices of code outside the runtime (`SessionManager`).
    notices: JoinHandle<()>,
}

impl Drop for Followed {
    fn drop(&mut self) {
        self.events.abort();
        self.notices.abort();
    }
}

struct Conn {
    st: AppState,
    user_id: String,
    writer: Writer,
    /// The sessions this connection follows, and so may command.
    followed: HashMap<String, Followed>,
    digests: Digests,
}

fn str_field<'a>(frame: &'a Value, key: &str) -> &'a str {
    frame.get(key).and_then(Value::as_str).unwrap_or("")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl Conn {
    async fn handle(&mut self, frame: Value) {
        match str_field(&frame, "type") {
            "ping" => {
                self.writer.send(json!({"type":"pong"})).await;
            }
            "subscribe" => {
                for sid in sid_list(&frame) {
                    if self.owns(&sid).await {
                        self.follow(&sid).await;
                    } else {
                        self.refuse(&sid).await;
                    }
                }
            }
            "unsubscribe" => {
                for sid in sid_list(&frame) {
                    self.followed.remove(&sid);
                }
            }
            "send" => {
                let sid = str_field(&frame, "session_id").to_owned();
                if sid.is_empty() {
                    return;
                }
                if !self.followed.contains_key(&sid) {
                    if !self.owns(&sid).await {
                        self.refuse(&sid).await;
                        return;
                    }
                    self.follow(&sid).await;
                }
                let text = str_field(&frame, "message").trim().to_owned();
                if text.is_empty() {
                    return;
                }
                self.command(&sid, Op::Send { text }).await;
            }
            kind @ ("abort"
            | "permission_response"
            | "cursor_question_response"
            | "cursor_plan_response"
            | "ask_user_question_response"
            | "model_switch"
            | "config_switch"
            | "auth_code") => {
                let kind = kind.to_owned();
                let sid = str_field(&frame, "session_id").to_owned();
                if sid.is_empty() {
                    return;
                }
                if !self.followed.contains_key(&sid) {
                    self.refuse(&sid).await;
                    return;
                }
                self.steer(&kind, &sid, &frame).await;
            }
            _ => {}
        }
    }

    /// A command frame other than `send`, for a session this connection
    /// follows.
    async fn steer(&mut self, kind: &str, sid: &str, frame: &Value) {
        match kind {
            "abort" => self.interrupt(sid),
            "permission_response" => {
                let approved = frame
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let always = frame
                    .get("always")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let tool = str_field(frame, "tool_name");
                let always_tool = (always && approved && !tool.is_empty()).then(|| tool.to_owned());
                self.answer(sid, frame, json!({ "approved": approved }), always_tool)
                    .await;
            }
            // `outcome` is the ACP outcome object, e.g. {outcome:"answered",
            // answers:[...]} | {outcome:"skipped"} | {outcome:"accepted"} |
            // {outcome:"rejected", reason} | {outcome:"cancelled"}.
            "cursor_question_response" | "cursor_plan_response" => {
                let outcome = frame
                    .get("outcome")
                    .cloned()
                    .unwrap_or_else(|| json!({ "outcome": "cancelled" }));
                self.answer(sid, frame, json!({ "outcome": outcome }), None)
                    .await;
            }
            // The raw `{answered, answers}`, which `internal.rs` formats into
            // the AskUserQuestion tool result.
            "ask_user_question_response" => {
                let answered = frame
                    .get("answered")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let answers = frame.get("answers").cloned().unwrap_or_else(|| json!([]));
                self.answer(
                    sid,
                    frame,
                    json!({ "answered": answered, "answers": answers }),
                    None,
                )
                .await;
            }
            // Live model switch for agents that source models at runtime
            // (OpenCode). The renderer ALSO PATCHes session.model_name so a
            // future cold start picks the same model.
            "model_switch" => {
                let model = str_field(frame, "model");
                if !model.is_empty() {
                    let op = Op::Control(ControlOp::SetModel(model.to_owned()));
                    self.command(sid, op).await;
                }
            }
            // Live session config option (effort, mode, …) for runtime-config
            // agents (OpenCode). The renderer also PATCHes the session field.
            "config_switch" => {
                let id = str_field(frame, "config_id");
                if !id.is_empty() {
                    let op = Op::Control(ControlOp::SetConfig {
                        id: id.to_owned(),
                        value: str_field(frame, "value").to_owned(),
                    });
                    self.command(sid, op).await;
                }
            }
            // The OOB OAuth code the user pasted from the provider's sign-in
            // page, for the agent process waiting for it.
            "auth_code" => {
                let code = str_field(frame, "code");
                if !code.is_empty() {
                    let op = Op::Control(ControlOp::AuthCode(code.to_owned()));
                    self.command(sid, op).await;
                }
            }
            _ => {}
        }
    }

    /// Whether `sid` is a session of this connection's user.
    async fn owns(&self, sid: &str) -> bool {
        owned_session(&self.st, sid, &self.user_id).await.is_some()
    }

    async fn refuse(&self, sid: &str) {
        self.writer
            .send(json!({"type":"error","session_id":sid,
                         "error":format!("Forbidden or not found ({sid})")}))
            .await;
    }

    /// Follows `sid`: its events from the runtime and its notices are
    /// written to this connection. Following it again starts over.
    async fn follow(&mut self, sid: &str) {
        // Attached here, before the next frame is read, so a command that
        // follows is seen by it.
        let mut sub = self.st.session_rt.subscribe(sid, None).await;
        let writer = self.writer.clone();
        let digests = Arc::clone(&self.digests);
        let id = sid.to_owned();
        let events = tokio::spawn(async move {
            while let Some(event) = sub.next().await {
                let frame = event.to_wire(&id);
                note_digest(&digests, &id, &frame);
                writer.send(frame).await;
            }
        });
        let mut notices_rx = self.st.sm.subscribe_session(sid);
        let writer = self.writer.clone();
        let id = sid.to_owned();
        let notices = tokio::spawn(async move {
            loop {
                match notices_rx.recv().await {
                    Ok(mut notice) => {
                        if let Value::Object(fields) = &mut notice {
                            fields
                                .entry("session_id".to_string())
                                .or_insert_with(|| json!(id));
                        }
                        writer.send(notice).await;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        // Replacing an earlier one stops it.
        self.followed
            .insert(sid.to_owned(), Followed { events, notices });
    }

    /// The command `op` to `sid`, with an ID of its own.
    fn new_command(op: Op) -> Command {
        Command {
            id: uuid::Uuid::new_v4().to_string(),
            owner_epoch: None,
            expires_at_ms: now_ms() + DEFAULT_EXPIRY_MS,
            op,
        }
    }

    /// Carries out `op` on `sid`, awaited, so the commands of a connection
    /// apply in the order they came.
    async fn command(&self, sid: &str, op: Op) {
        let cmd = Self::new_command(op);
        let outcome = self.st.session_rt.command(sid, cmd).await;
        tracing::debug!(target: "chat", session = %sid, ?outcome, "command");
    }

    /// Answers the prompt the frame names, with the digest it carries, else
    /// the one this connection forwarded with the prompt.
    async fn answer(&self, sid: &str, frame: &Value, answer: Value, always_tool: Option<String>) {
        let prompt_id = str_field(frame, "id");
        if prompt_id.is_empty() {
            tracing::warn!(target: "perm", session = %sid, "an answer with no prompt id — ignored");
            return;
        }
        let digest = match frame.get("digest").and_then(Value::as_str) {
            Some(digest) => digest.to_owned(),
            None => lock(&self.digests)
                .get(&(sid.to_owned(), prompt_id.to_owned()))
                .cloned()
                .unwrap_or_default(),
        };
        let op = Op::Answer {
            prompt_id: prompt_id.to_owned(),
            digest,
            answer,
            always_tool,
        };
        self.command(sid, op).await;
    }

    /// Ends `sid`'s turn, in a task of its own: an Interrupt can take the
    /// whole grace, and the read loop never waits on a turn. The status goes
    /// back to idle once it is carried out, as before.
    fn interrupt(&self, sid: &str) {
        let st = self.st.clone();
        let sid = sid.to_owned();
        let cmd = Self::new_command(Op::Interrupt);
        tokio::spawn(async move {
            let outcome = st.session_rt.command(&sid, cmd).await;
            tracing::debug!(target: "chat", session = %sid, ?outcome, "interrupt");
            let _ = st.sm.update_status(&st.auth.pool, &sid, "idle").await;
        });
    }
}

async fn owned_session(st: &AppState, sid: &str, user_id: &str) -> Option<Session> {
    let s = sqlx::query_as::<_, Session>("SELECT * FROM sessions WHERE id = ?")
        .bind(sid)
        .fetch_optional(&st.auth.pool)
        .await
        .ok()??;
    match &s.user_id {
        Some(u) if u != user_id => None,
        _ => Some(s),
    }
}

fn sid_list(v: &Value) -> Vec<String> {
    match v.get("session_ids") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}
