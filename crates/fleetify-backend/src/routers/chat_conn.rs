//! The chat's connection (`/ws/sessions`): one per window, multiplexing every
//! session the window follows.
//!
//! A connection only subscribes to sessions and sends them commands. Turns,
//! queued sends and prompts belong to the session runtime
//! (`services::session_runtime`), so a connection that drops changes nothing
//! about a running turn: another window, or the same one reconnected, picks
//! the session up where it is.
//!
//! A session of another backend ([`crate::session_backends`]) is followed
//! from that backend's frames, and refuses every command: it is shown
//! read-only.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::Response;
use fleetify_session_runtime::{
    Command, CommandOutcome, ControlOp, LogPos, Op, RejectReason, Subscription,
};
use futures_util::stream::{SplitSink, StreamExt};
use futures_util::SinkExt;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{Mutex, Notify};
use tokio::task::JoinHandle;

use crate::models::session::Session;
use crate::routers::AppState;
use crate::session_backends::{is_backend_session_id, BackendError, SessionBackends};

/// How long one frame may take to write before the connection gives up on it.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a command is good for when its frame names no expiry.
const DEFAULT_EXPIRY_MS: i64 = 600_000;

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
    let writer = Writer {
        sink: Arc::new(Mutex::new(sink)),
        dead: Arc::new(AtomicBool::new(false)),
        closed: Arc::new(Notify::new()),
    };
    let mut conn = Conn {
        st,
        user_id,
        writer: writer.clone(),
        followed: HashMap::new(),
    };
    loop {
        let msg = tokio::select! {
            msg = stream.next() => msg,
            // A write failed: the socket is closed, and so is this.
            () = writer.closed.notified() => break,
        };
        let Some(Ok(msg)) = msg else {
            break;
        };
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
    /// Set once a write failed: nothing more is written.
    dead: Arc<AtomicBool>,
    /// Tells the read loop a write failed.
    closed: Arc<Notify>,
}

impl Writer {
    /// Writes `frame`, and returns whether it was written.
    ///
    /// Bounded: a wedged socket (a paused window, a dead network service)
    /// must not park the writer, and every session multiplexed over it,
    /// indefinitely. A write that times out or fails closes the socket,
    /// which ends the connection and every forwarder of it, rather than
    /// skip a frame: the window reconnects and resumes from the last frame
    /// it has.
    async fn send(&self, frame: Value) -> bool {
        if self.dead.load(Ordering::SeqCst) {
            return false;
        }
        let mut sink = self.sink.lock().await;
        if self.dead.load(Ordering::SeqCst) {
            return false;
        }
        let written = tokio::time::timeout(
            WRITE_TIMEOUT,
            sink.send(Message::Text(frame.to_string().into())),
        )
        .await;
        if matches!(written, Ok(Ok(()))) {
            return true;
        }
        self.dead.store(true, Ordering::SeqCst);
        // The read loop is told first: this write's task can be aborted
        // during the close (an unsubscribe stops its forwarder), and the
        // connection must end all the same. Dropping it closes the socket.
        self.closed.notify_one();
        let _ = tokio::time::timeout(Duration::from_secs(1), sink.close()).await;
        false
    }
}

/// Writes each of `sub`'s events with `write`, as its frame for
/// `session_id`, until `write` reports a frame it couldn't write: it returns
/// there, so no frame after one that failed is ever written.
pub(crate) async fn forward<W, Fut>(mut sub: Subscription, session_id: String, mut write: W)
where
    W: FnMut(Value) -> Fut,
    Fut: Future<Output = bool>,
{
    while let Some(event) = sub.next().await {
        if !write(event.to_wire(&session_id)).await {
            return;
        }
    }
}

/// How long a backend subscription that failed waits before it is asked
/// again, the first time. Each later wait is twice the one before, up to
/// [`BACKEND_RETRY_MAX`].
const BACKEND_RETRY_FIRST: Duration = Duration::from_secs(1);

/// The longest wait between two asks of a backend subscription that fails.
const BACKEND_RETRY_MAX: Duration = Duration::from_secs(30);

/// Writes the backend session `sid`'s frames from after `resume` with
/// `writer`, until they end or one can't be written. When they end, it
/// writes a `subscription_ended` for `sid`: the window subscribes again,
/// from the last frame it has, and keeps what it shows meanwhile.
///
/// Refuses `sid` only when no installed backend has it ([`BackendError::NotFound`]).
/// A backend that can't be reached, doesn't answer in time or fails
/// otherwise is asked again, after a wait that grows up to
/// [`BACKEND_RETRY_MAX`], for as long as the session is followed: an
/// unsubscribe, or the connection closing, aborts this task and the wait
/// with it. Nothing is written meanwhile, so the window keeps the session.
async fn forward_backend(
    backends: SessionBackends,
    sid: String,
    resume: Option<LogPos>,
    writer: Writer,
) {
    let mut wait = BACKEND_RETRY_FIRST;
    let mut frames = loop {
        match backends.subscribe(&sid, resume).await {
            Ok(frames) => break frames,
            Err(BackendError::NotFound) => {
                writer.send(refusal(&sid)).await;
                return;
            }
            Err(_) => {
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(BACKEND_RETRY_MAX);
            }
        }
    };
    while let Some(frame) = frames.next().await {
        if !writer.send(frame).await {
            return;
        }
    }
    writer.send(subscription_ended(&sid)).await;
}

/// The frame that tells the window `sid`'s subscription ended: nothing more
/// of it comes until it subscribes again.
fn subscription_ended(sid: &str) -> Value {
    json!({"type":"subscription_ended","session_id":sid})
}

/// The frame that refuses `sid`: not this user's, or not found.
fn refusal(sid: &str) -> Value {
    json!({"type":"error","session_id":sid,
           "error":format!("Forbidden or not found ({sid})")})
}

/// What a connection runs for one session it follows. Dropping it stops
/// both.
struct Followed {
    /// The session's events from the runtime, or from its backend.
    events: JoinHandle<()>,
    /// The notices of code outside the runtime (`SessionManager`). None for
    /// a backend's session, which has none.
    notices: Option<JoinHandle<()>>,
}

impl Followed {
    /// Stops both forwarders, and returns once they have: `abort` only asks,
    /// and a forwarder still writing could put a frame of its own after the
    /// first frame of the subscription that replaces it.
    async fn stop(mut self) {
        self.events.abort();
        if let Some(notices) = &self.notices {
            notices.abort();
        }
        let _ = (&mut self.events).await;
        if let Some(notices) = &mut self.notices {
            let _ = notices.await;
        }
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        self.events.abort();
        if let Some(notices) = &self.notices {
            notices.abort();
        }
    }
}

struct Conn {
    st: AppState,
    user_id: String,
    writer: Writer,
    /// The sessions this connection follows, and so may command.
    followed: HashMap<String, Followed>,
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
                    if is_backend_session_id(&sid) {
                        let resume = resume_of(&frame, &sid);
                        self.follow_backend(&sid, resume).await;
                    } else if self.owns(&sid).await {
                        let resume = resume_of(&frame, &sid);
                        self.follow(&sid, resume).await;
                    } else {
                        self.refuse(&sid).await;
                    }
                }
            }
            "unsubscribe" => {
                for sid in sid_list(&frame) {
                    self.unfollow(&sid).await;
                }
            }
            "send" => {
                let sid = str_field(&frame, "session_id").to_owned();
                if sid.is_empty() {
                    return;
                }
                // A backend's session takes no command: it is shown read-only.
                if is_backend_session_id(&sid) {
                    self.refuse(&sid).await;
                    return;
                }
                if !self.followed.contains_key(&sid) {
                    if !self.owns(&sid).await {
                        self.refuse(&sid).await;
                        return;
                    }
                    self.follow(&sid, None).await;
                }
                let text =
                    crate::intelligence::send_text(&*crate::intelligence::installed(), &frame)
                        .trim()
                        .to_owned();
                // The marker says another agent wrote the message: the
                // user's own text can't carry it, however many times typed,
                // also behind the prefix of a re-send after a sign-in (which
                // stays: it keeps the prompt from being stored twice). Taken
                // off in place; the text is copied once, at the end.
                let resume = crate::engine::RESUME_MARKER;
                let (resumed, mut rest) = match text.strip_prefix(resume) {
                    Some(after) => (true, after.trim_start_matches('\n')),
                    None => (false, text.as_str()),
                };
                let mut stripped = false;
                while let Some(after) = rest.strip_prefix(crate::intelligence::AGENT_MESSAGE_MARKER)
                {
                    rest = after.trim();
                    stripped = true;
                }
                let text = match (resumed, stripped) {
                    (true, true) if rest.is_empty() => String::new(),
                    (true, true) => format!("{resume}\n{rest}"),
                    (true, false) => text,
                    (false, _) => rest.to_owned(),
                };
                if text.is_empty() {
                    // Nothing an agent takes: a send's images don't reach
                    // it. Refused, so the window isn't left waiting.
                    let frame = json!({
                        "type": "command_rejected",
                        "session_id": sid,
                        "command_id": Self::command_id_of(&frame),
                        "reason": "empty",
                    });
                    self.writer.send(frame).await;
                    return;
                }
                // The user spoke here: once this send's turn starts, the
                // agents' messages to the session count from zero again. A
                // refused send starts no turn; a retry the runtime drops as
                // a duplicate leaves the note to the send it repeats.
                let cmd = Self::command_of(&frame, Op::Send { text });
                let id = cmd.id.clone();
                crate::services::agent_messages::user_send(&id);
                let outcome = self.st.session_rt.command(&sid, cmd).await;
                if matches!(outcome, CommandOutcome::Rejected(_)) {
                    crate::services::agent_messages::user_send_refused(&id);
                }
                report(&self.writer, &sid, &id, outcome).await;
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
                if is_backend_session_id(&sid) || !self.followed.contains_key(&sid) {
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
            "abort" => self.interrupt(sid, frame),
            "permission_response" => {
                let approved = frame
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let always = frame
                    .get("always")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                // "Always allow" names the prompt's own always-allow key,
                // which its `tool_permission_request` frame carries as
                // `always_key`: the runtime records it only when it is that
                // prompt's key, so an answer can't widen what it covers.
                let key = str_field(frame, "always_key");
                let always_tool = (always && approved && !key.is_empty()).then(|| key.to_owned());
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
                    self.command(sid, frame, op).await;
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
                    self.command(sid, frame, op).await;
                }
            }
            // The OOB OAuth code the user pasted from the provider's sign-in
            // page, for the agent process waiting for it.
            "auth_code" => {
                let code = str_field(frame, "code");
                if !code.is_empty() {
                    let op = Op::Control(ControlOp::AuthCode(code.to_owned()));
                    self.command(sid, frame, op).await;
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
        self.writer.send(refusal(sid)).await;
    }

    /// Stops following `sid`, and returns once nothing more of it is written.
    async fn unfollow(&mut self, sid: &str) {
        if let Some(followed) = self.followed.remove(sid) {
            followed.stop().await;
        }
    }

    /// Follows `sid` from `resume`: its events from the runtime and its
    /// notices are written to this connection. Following it again starts
    /// over: the earlier subscription has stopped writing before the new one
    /// starts, so its frames never come after the new one's first.
    async fn follow(&mut self, sid: &str, resume: Option<LogPos>) {
        self.unfollow(sid).await;
        // Attached here, before the next frame is read, so a command that
        // follows is seen by it.
        let sub = self.st.session_rt.subscribe(sid, resume).await;
        let writer = self.writer.clone();
        let events = tokio::spawn(forward(sub, sid.to_owned(), move |frame| {
            let writer = writer.clone();
            async move { writer.send(frame).await }
        }));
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
                        if !writer.send(notice).await {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        self.followed.insert(
            sid.to_owned(),
            Followed {
                events,
                notices: Some(notices),
            },
        );
    }

    /// Follows the backend session `sid` from after `resume`: its backend's
    /// frames are written to this connection. Asked in a task of its own, so
    /// a slow backend never holds the read loop; a session no installed
    /// backend has is refused from there.
    async fn follow_backend(&mut self, sid: &str, resume: Option<LogPos>) {
        self.unfollow(sid).await;
        let events = tokio::spawn(forward_backend(
            self.st.session_backends.clone(),
            sid.to_owned(),
            resume,
            self.writer.clone(),
        ));
        self.followed.insert(
            sid.to_owned(),
            Followed {
                events,
                notices: None,
            },
        );
    }

    /// The command `op` that `frame` carries. Its `command_id` and
    /// `expires_at` (Unix ms) are the frame's when it has them: a retry
    /// sends the same ID, and the runtime carries the command out once. A
    /// frame without them gets an ID of its own, and an expiry 600 s from
    /// now; so only a sender that never retries may leave them out, as the
    /// renderer, which always sends both, never does.
    fn command_of(frame: &Value, op: Op) -> Command {
        let id = Self::command_id_of(frame);
        let expires_at_ms = frame
            .get("expires_at")
            .and_then(|at| at.as_i64().or_else(|| at.as_f64().map(|ms| ms as i64)))
            .unwrap_or_else(|| now_ms() + DEFAULT_EXPIRY_MS);
        Command {
            id,
            owner_epoch: None,
            expires_at_ms,
            op,
        }
    }

    /// The frame's `command_id`, or a fresh one when it has none.
    fn command_id_of(frame: &Value) -> String {
        match str_field(frame, "command_id") {
            "" => uuid::Uuid::new_v4().to_string(),
            id => id.to_owned(),
        }
    }

    /// Carries out the command `op` that `frame` carries on `sid`, awaited,
    /// so the commands of a connection apply in the order they came.
    async fn command(&self, sid: &str, frame: &Value, op: Op) {
        let cmd = Self::command_of(frame, op);
        let id = cmd.id.clone();
        let outcome = self.st.session_rt.command(sid, cmd).await;
        report(&self.writer, sid, &id, outcome).await;
    }

    /// Answers the prompt the frame names, with the digest it carries: the
    /// digest of the request the answer was given for. An answer without
    /// one is refused as a mismatch before the runtime sees it, since it
    /// can't show which request it answers.
    async fn answer(&self, sid: &str, frame: &Value, answer: Value, always_tool: Option<String>) {
        let prompt_id = str_field(frame, "id");
        if prompt_id.is_empty() {
            tracing::warn!(target: "perm", session = %sid, "an answer with no prompt id — ignored");
            return;
        }
        let Some(digest) = frame.get("digest").and_then(Value::as_str) else {
            let id = Self::command_id_of(frame);
            let refused = CommandOutcome::Rejected(RejectReason::DigestMismatch);
            report(&self.writer, sid, &id, refused).await;
            return;
        };
        let op = Op::Answer {
            prompt_id: prompt_id.to_owned(),
            digest: digest.to_owned(),
            answer,
            always_tool,
        };
        self.command(sid, frame, op).await;
    }

    /// Ends `sid`'s turn, in a task of its own: an Interrupt can take the
    /// whole grace, and the read loop never waits on a turn. Its outcome is
    /// written from there, and the status goes back to idle once it is
    /// carried out, as before. Only then: a refused Interrupt ended nothing,
    /// and a retried one was carried out already, maybe before a later turn
    /// started, whose status it must not overwrite.
    fn interrupt(&self, sid: &str, frame: &Value) {
        let st = self.st.clone();
        let writer = self.writer.clone();
        let sid = sid.to_owned();
        let cmd = Self::command_of(frame, Op::Interrupt);
        tokio::spawn(async move {
            let id = cmd.id.clone();
            let outcome = st.session_rt.command(&sid, cmd).await;
            let carried_out = matches!(outcome, CommandOutcome::Accepted { .. });
            report(&writer, &sid, &id, outcome).await;
            if carried_out {
                let _ = st.sm.update_status(&st.auth.pool, &sid, "idle").await;
            }
        });
    }
}

/// Tells the connection what became of a command that the log doesn't show
/// it: a retry already carried out, or a refusal. Written straight to the
/// connection, with no `seq`. An accepted command shows in the session's
/// events as its `command_accepted`.
async fn report(writer: &Writer, sid: &str, command_id: &str, outcome: CommandOutcome) {
    let frame = match outcome {
        CommandOutcome::Accepted { .. } => return,
        CommandOutcome::Duplicate { .. } => json!({
            "type": "command_accepted",
            "session_id": sid,
            "command_id": command_id,
            "duplicate": true,
        }),
        CommandOutcome::Rejected(reason) => json!({
            "type": "command_rejected",
            "session_id": sid,
            "command_id": command_id,
            "reason": reason.as_str(),
        }),
    };
    writer.send(frame).await;
}

/// The position a `subscribe` frame asks `sid` to resume from:
/// `resume[sid]`, as `{"epoch": n, "seq": n}`. A malformed entry counts as
/// none.
fn resume_of(frame: &Value, sid: &str) -> Option<LogPos> {
    let pos = frame.get("resume")?.get(sid)?;
    Some(LogPos {
        epoch: pos.get("epoch")?.as_u64()?,
        seq: pos.get("seq")?.as_u64()?,
    })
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
