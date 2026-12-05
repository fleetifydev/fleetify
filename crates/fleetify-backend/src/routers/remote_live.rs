//! The live side of saved servers. `/ws/remote` streams each of the
//! user's servers' states and probes and ssh's questions to the user, and
//! takes their answers back; the askpass program ssh runs posts those
//! questions to `/api/internal/remote/askpass`. [`super::remote`] passes
//! the routers on.

use std::collections::HashSet;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt as _, StreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast::{self, error::RecvError};

use crate::routers::AppState;
use crate::services::remote::prompts::AskError;
use crate::services::remote::state::RemoteEvent;
use crate::services::remote::store;

/// Mounted under `/api/internal`: the askpass program has no user token,
/// only its ssh run's askpass token.
pub fn internal_router() -> Router<AppState> {
    Router::new().route("/remote/askpass", post(askpass))
}

/// Mounted at the root, beside the other renderer sockets.
pub fn ws_router() -> Router<AppState> {
    Router::new().route("/ws/remote", get(ws_entry))
}

/// No `Debug`: the token must not reach a log.
#[derive(Deserialize)]
struct AskpassBody {
    token: String,
    prompt: String,
}

/// `POST /api/internal/remote/askpass`: ssh's question, from the askpass
/// program, held until the user answers. The askpass token is the only
/// credential. 200 with the answer, 204 when the user cancelled, 403 for a
/// token no ssh run holds. Answers and tokens are never logged.
async fn askpass(State(st): State<AppState>, Json(body): Json<AskpassBody>) -> Response {
    match st.remote.broker().ask(&body.token, &body.prompt).await {
        Ok(Some(answer)) => Json(json!({ "answer": answer })).into_response(),
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(AskError::UnknownToken) => StatusCode::FORBIDDEN.into_response(),
    }
}

#[derive(Deserialize)]
struct TokenQuery {
    #[serde(default)]
    token: String,
}

/// `GET /ws/remote?token=…`: one user's live view of their servers. On
/// open: `{"type":"snapshot","states":[{id,state}],"probes":[{id,probe}],
/// "prompts":[…]}`, then each [`RemoteEvent`] for the user's connections
/// as JSON; a fresh snapshot, to replace everything, if the socket fell
/// behind. The renderer answers a prompt with
/// `{"type":"prompt_answer","id":…,"answer":"…"|null}` (null cancels).
/// Other users' servers and prompts never reach it: prompts name
/// `user@host`.
async fn ws_entry(
    ws: WebSocketUpgrade,
    State(st): State<AppState>,
    Query(q): Query<TokenQuery>,
) -> Response {
    ws.on_upgrade(move |socket| handle_socket(socket, st, q.token))
}

type Sender = SplitSink<WebSocket, Message>;

async fn handle_socket(socket: WebSocket, st: AppState, token: String) {
    let (mut sender, mut receiver) = socket.split();
    let user_id = match crate::auth::resolve_user_id_from_token_cached(
        &token,
        &st.auth.cfg,
        &st.auth.jwks,
        &st.auth.pool,
    )
    .await
    {
        Ok(user_id) => user_id,
        Err(_) => {
            let refusal =
                json!({ "type": "error", "error": "Unauthorized — missing or invalid token" });
            let _ = send(&mut sender, &refusal).await;
            let _ = sender.close().await;
            return;
        }
    };
    // Subscribed before the snapshot is taken: no change falls between.
    let events = st.remote.subscribe();
    let feed = Feed {
        st: st.clone(),
        user_id: user_id.clone(),
        owned: HashSet::new(),
        shown: HashSet::new(),
    };
    let send_task = tokio::spawn(feed.run(events, sender));
    while let Some(Ok(msg)) = receiver.next().await {
        if let Message::Text(text) = msg {
            on_frame(&st, &user_id, text.as_str()).await;
        }
    }
    send_task.abort();
}

async fn send(sender: &mut Sender, frame: &impl Serialize) -> Result<(), axum::Error> {
    let text = serde_json::to_string(frame).map_err(axum::Error::new)?;
    sender.send(Message::Text(text.into())).await
}

/// Whether connection `id` is `user_id`'s: one of their saved servers, or
/// the server a dialog test of theirs is testing.
async fn user_owns(st: &AppState, user_id: &str, id: &str) -> bool {
    if let Some(owner) = st.remote.test_owner(id) {
        return owner.as_deref() == Some(user_id);
    }
    matches!(
        store::get(&st.auth.pool, Some(user_id), id).await,
        Ok(Some(_))
    )
}

/// A frame from the renderer. Only prompt answers, and only to the user's
/// own prompts; anything else is ignored.
async fn on_frame(st: &AppState, user_id: &str, text: &str) {
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum ClientFrame {
        PromptAnswer {
            id: String,
            #[serde(default)]
            answer: Option<String>,
        },
    }
    let Ok(ClientFrame::PromptAnswer { id, answer }) = serde_json::from_str(text) else {
        return;
    };
    let broker = st.remote.broker();
    let Some(prompt) = broker.pending().into_iter().find(|p| p.id == id) else {
        return;
    };
    if user_owns(st, user_id, &prompt.connection_id).await {
        broker.answer(&id, answer);
    }
}

/// What one user's socket is sent.
struct Feed {
    st: AppState,
    user_id: String,
    /// Connections known to be the user's.
    owned: HashSet<String>,
    /// The prompts this socket was sent that are still open.
    shown: HashSet<String>,
}

impl Feed {
    async fn run(mut self, mut events: broadcast::Receiver<RemoteEvent>, mut sender: Sender) {
        let snapshot = self.snapshot().await;
        if send(&mut sender, &snapshot).await.is_err() {
            return;
        }
        loop {
            let sent = match events.recv().await {
                Ok(event) => {
                    if !self.admits(&event).await {
                        continue;
                    }
                    send(&mut sender, &event).await
                }
                // Events were missed: start over.
                Err(RecvError::Lagged(_)) => {
                    let snapshot = self.snapshot().await;
                    send(&mut sender, &snapshot).await
                }
                Err(RecvError::Closed) => break,
            };
            if sent.is_err() {
                break;
            }
        }
    }

    /// The user's servers, their last probes and the prompts waiting for
    /// them.
    async fn snapshot(&mut self) -> Value {
        let remote = Arc::clone(&self.st.remote);
        let connections = match store::list(&self.st.auth.pool, Some(&self.user_id)).await {
            Ok(connections) => connections,
            Err(e) => {
                tracing::warn!(error = %e, "remote: couldn't list the servers for the live view");
                Vec::new()
            }
        };
        let (mut states, mut probes) = (Vec::new(), Vec::new());
        for c in connections {
            states.push(json!({ "id": c.id, "state": remote.state(&c.id).await }));
            if let Some(probe) = remote.last_probe(&c.id).await {
                probes.push(json!({ "id": c.id, "probe": probe }));
            }
            self.owned.insert(c.id);
        }
        self.shown.clear();
        let mut prompts = Vec::new();
        for prompt in remote.broker().pending() {
            if self.owns(&prompt.connection_id).await {
                self.shown.insert(prompt.id.clone());
                prompts.push(prompt);
            }
        }
        json!({ "type": "snapshot", "states": states, "probes": probes, "prompts": prompts })
    }

    /// Whether the user may see `event`. A prompt already sent in the
    /// snapshot isn't sent again; a prompt's closing goes where the prompt
    /// went.
    async fn admits(&mut self, event: &RemoteEvent) -> bool {
        match event {
            RemoteEvent::State { id, .. } | RemoteEvent::Probe { id, .. } => self.owns(id).await,
            RemoteEvent::Prompt { prompt } => {
                !self.shown.contains(&prompt.id)
                    && self.owns(&prompt.connection_id).await
                    && self.shown.insert(prompt.id.clone())
            }
            RemoteEvent::PromptClosed { id } => self.shown.remove(id),
        }
    }

    async fn owns(&mut self, id: &str) -> bool {
        if self.owned.contains(id) {
            return true;
        }
        let mine = user_owns(&self.st, &self.user_id, id).await;
        if mine {
            self.owned.insert(id.to_owned());
        }
        mine
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{AuthConfig, AuthUser, JwksCache, Principal};
    use crate::routers::remote::tests::saved;
    #[cfg(unix)]
    use crate::routers::remote::{
        test_connection,
        tests::{read, use_fake_ssh},
    };
    use crate::services::remote::askpass;
    use crate::services::remote::model::RemoteConnection;
    use crate::services::remote::prompts::PromptRequest;
    use crate::test_support::{app_state, LogCapture};
    use base64::Engine as _;
    use jsonwebtoken::{Algorithm, EncodingKey, Header};
    use ring::signature::{Ed25519KeyPair, KeyPair as _};
    use std::time::Duration;
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::JoinHandle;
    use tokio::time::timeout;
    use tokio_tungstenite::tungstenite::Message as Frame;
    use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

    /// Longest a test waits for one step.
    const WAIT: Duration = Duration::from_secs(10);

    /// Asks `text` under `token`, as the askpass route does.
    fn ask(st: &AppState, token: &str, text: &str) -> JoinHandle<Result<Option<String>, AskError>> {
        let (broker, token, text) = (st.remote.broker_arc(), token.to_owned(), text.to_owned());
        tokio::spawn(async move { broker.ask(&token, &text).await })
    }

    /// The prompt waiting for connection `id`, once there is one.
    async fn waiting_prompt(st: &AppState, id: &str) -> PromptRequest {
        let found = async {
            loop {
                let pending = st.remote.broker().pending();
                if let Some(p) = pending.into_iter().find(|p| p.connection_id == id) {
                    return p;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(WAIT, found).await.expect("a prompt in time")
    }

    async fn serve(app: Router) -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        addr
    }

    type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

    async fn open_socket(st: &AppState, token: &str) -> Socket {
        let addr = serve(ws_router().with_state(st.clone())).await;
        let url = format!("ws://{addr}/ws/remote?token={token}");
        crate::websocket::connect(url)
            .await
            .expect("the socket opens")
            .0
    }

    async fn next_frame(ws: &mut Socket) -> Value {
        loop {
            match timeout(WAIT, ws.next()).await.expect("a frame in time") {
                Some(Ok(Frame::Text(t))) => return serde_json::from_str(t.as_str()).unwrap(),
                Some(Ok(_)) => continue,
                other => panic!("the socket ended: {other:?}"),
            }
        }
    }

    /// The first frame that matches `want`.
    async fn frame_where(ws: &mut Socket, want: impl Fn(&Value) -> bool) -> Value {
        loop {
            let frame = next_frame(ws).await;
            if want(&frame) {
                return frame;
            }
        }
    }

    async fn send_frame(ws: &mut Socket, frame: Value) {
        ws.send(Frame::text(frame.to_string())).await.unwrap();
    }

    /// Starts connecting `conn` in the background; the state changes go
    /// out as events.
    fn start_connect(st: &AppState, conn: &RemoteConnection) {
        let (remote, conn) = (Arc::clone(&st.remote), conn.clone());
        tokio::spawn(async move { remote.connect(&conn, true).await });
    }

    const AUDIENCE: &str = "http://127.0.0.1:8765";

    /// Signs users in through the real token check: the state trusts one
    /// Ed25519 key, published as a JWKS on loopback.
    struct SignIn {
        key: EncodingKey,
        auth_base: String,
    }

    impl SignIn {
        async fn new(st: &mut AppState) -> Self {
            let rng = ring::rand::SystemRandom::new();
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
            let public = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
            let x = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(public.public_key().as_ref());
            let jwks = json!({ "keys": [{
                "kty": "OKP", "kid": "k1", "alg": "EdDSA", "use": "sig", "crv": "Ed25519", "x": x
            }]});
            let app = Router::new().route(
                "/api/auth/jwks",
                get(move || {
                    let jwks = jwks.clone();
                    async move { Json(jwks) }
                }),
            );
            let cfg = AuthConfig::new(format!("http://{}", serve(app).await), AUDIENCE.into());
            st.auth.jwks = Arc::new(JwksCache::new(cfg.jwks_url.clone()));
            let auth_base = cfg.auth_base.clone();
            st.auth.cfg = Arc::new(cfg);
            Self {
                key: EncodingKey::from_ed_der(pkcs8.as_ref()),
                auth_base,
            }
        }

        /// The user `sub` signs in as, and a token for them.
        async fn user(&self, st: &AppState, sub: &str) -> (AuthUser, String) {
            let now = chrono::Utc::now().timestamp();
            let claims = json!({
                "sub": sub, "iss": self.auth_base, "aud": AUDIENCE, "iat": now, "exp": now + 3600
            });
            let mut header = Header::new(Algorithm::EdDSA);
            header.kid = Some("k1".into());
            let token = jsonwebtoken::encode(&header, &claims, &self.key).unwrap();
            let principal = Principal {
                sub: sub.into(),
                email: None,
                name: None,
                raw_claims: claims,
            };
            let user = crate::auth::resolve_user(&principal, &st.auth.pool)
                .await
                .unwrap();
            (AuthUser(user), token)
        }
    }

    #[tokio::test]
    async fn the_askpass_route_answers_through_the_broker() {
        let logs = LogCapture::start();
        let st = app_state().await;
        let app = Router::new().nest("/api/internal", internal_router().with_state(st.clone()));
        let url = format!("http://{}/api/internal/remote/askpass", serve(app).await);
        let request = |token: &str, prompt: &str| {
            let (url, token, prompt) = (url.clone(), token.to_owned(), prompt.to_owned());
            tokio::task::spawn_blocking(move || askpass::request(&url, &token, &prompt))
        };
        let guard = st.remote.broker().issue_token("c1", true);

        let asked = request(&guard.token, "pw: ");
        let prompt = waiting_prompt(&st, "c1").await;
        assert_eq!(prompt.text, "pw: ");
        assert!(st
            .remote
            .broker()
            .answer(&prompt.id, Some("hunter2-secret".into())));
        let answer = asked.await.unwrap().expect("an answer");
        assert_eq!(answer.as_deref(), Some("hunter2-secret"));

        let asked = request(&guard.token, "pw again: ");
        let prompt = waiting_prompt(&st, "c1").await;
        assert!(st.remote.broker().answer(&prompt.id, None));
        assert_eq!(asked.await.unwrap().expect("a reply"), None, "cancelled");

        let refused = request("bogus", "pw: ").await.unwrap();
        assert!(refused.is_err(), "an unknown token got {refused:?}");

        let logs = logs.text();
        assert!(
            !logs.contains("hunter2-secret"),
            "the answer was logged: {logs}"
        );
        assert!(!logs.contains(&guard.token), "the token was logged: {logs}");
    }

    #[tokio::test]
    async fn the_remote_socket_sends_a_snapshot_then_events() {
        let mut st = app_state().await;
        let sign_in = SignIn::new(&mut st).await;
        let (AuthUser(alice), token) = sign_in.user(&st, "alice").await;
        let a = saved(&st, &alice.id, "staging", "staging.test").await;

        let mut ws = open_socket(&st, &token).await;
        let snapshot = next_frame(&mut ws).await;
        assert_eq!(
            snapshot,
            json!({
                "type": "snapshot",
                "states": [{"id": a.id, "state": {"kind": "disconnected"}}],
                "probes": [],
                "prompts": []
            })
        );
        start_connect(&st, &a);
        let event = next_frame(&mut ws).await;
        assert_eq!(
            event,
            json!({"type": "state", "id": a.id, "state": {"kind": "connecting"}})
        );
    }

    #[tokio::test]
    async fn a_socket_without_a_valid_token_is_refused() {
        let mut st = app_state().await;
        SignIn::new(&mut st).await;
        let mut ws = open_socket(&st, "not-a-token").await;
        assert_eq!(next_frame(&mut ws).await["type"], "error");
        let end = timeout(WAIT, ws.next()).await.expect("the socket closes");
        assert!(
            matches!(end, None | Some(Ok(Frame::Close(_))) | Some(Err(_))),
            "{end:?}"
        );
    }

    #[tokio::test]
    async fn another_users_socket_sees_none_of_my_events() {
        let mut st = app_state().await;
        let sign_in = SignIn::new(&mut st).await;
        let (AuthUser(alice), alice_token) = sign_in.user(&st, "alice").await;
        let (AuthUser(bob), bob_token) = sign_in.user(&st, "bob").await;
        let a = saved(&st, &alice.id, "staging", "staging.test").await;
        let b = saved(&st, &bob.id, "box", "box.test").await;
        let first = st.remote.broker().issue_token(&a.id, true);
        let first_ask = ask(&st, &first.token, "ubuntu@staging.test's password: ");
        let p1 = waiting_prompt(&st, &a.id).await;

        // Each snapshot holds only its user's servers and prompts.
        let mut bob_ws = open_socket(&st, &bob_token).await;
        let snapshot = next_frame(&mut bob_ws).await;
        assert_eq!(
            snapshot["states"],
            json!([{"id": b.id, "state": {"kind": "disconnected"}}])
        );
        assert_eq!(snapshot["prompts"], json!([]));
        let mut alice_ws = open_socket(&st, &alice_token).await;
        let snapshot = next_frame(&mut alice_ws).await;
        assert_eq!(
            snapshot["states"],
            json!([{"id": a.id, "state": {"kind": "disconnected"}}])
        );
        assert_eq!(
            snapshot["prompts"],
            json!([serde_json::to_value(&p1).unwrap()])
        );

        // Alice's server changes and asks again; she answers on her socket.
        start_connect(&st, &a);
        frame_where(&mut alice_ws, |f| f["state"]["kind"] == "error").await;
        let second = st.remote.broker().issue_token(&a.id, true);
        let second_ask = ask(&st, &second.token, "Verification code: ");
        let p2 = frame_where(&mut alice_ws, |f| f["type"] == "prompt").await;
        assert_eq!(p2["prompt"]["connection_id"], a.id.as_str());
        let p2_id = p2["prompt"]["id"].as_str().unwrap();
        send_frame(
            &mut alice_ws,
            json!({"type": "prompt_answer", "id": p2_id, "answer": "123456"}),
        )
        .await;
        assert_eq!(
            timeout(WAIT, second_ask).await.unwrap().unwrap(),
            Ok(Some("123456".into()))
        );
        let closed = next_frame(&mut alice_ws).await;
        assert_eq!(closed, json!({"type": "prompt_closed", "id": p2_id}));
        drop(first);
        assert_eq!(timeout(WAIT, first_ask).await.unwrap().unwrap(), Ok(None));
        frame_where(&mut alice_ws, |f| {
            f == &json!({"type": "prompt_closed", "id": p1.id})
        })
        .await;

        // Then Bob's server changes: the first thing his socket was sent.
        start_connect(&st, &b);
        let event = next_frame(&mut bob_ws).await;
        assert_eq!(
            event,
            json!({"type": "state", "id": b.id, "state": {"kind": "connecting"}})
        );
    }

    #[tokio::test]
    async fn answering_someone_elses_prompt_does_nothing() {
        let mut st = app_state().await;
        let sign_in = SignIn::new(&mut st).await;
        let (AuthUser(alice), _) = sign_in.user(&st, "alice").await;
        let (AuthUser(bob), bob_token) = sign_in.user(&st, "bob").await;
        let a = saved(&st, &alice.id, "staging", "staging.test").await;
        let b = saved(&st, &bob.id, "box", "box.test").await;
        let alices = st.remote.broker().issue_token(&a.id, true);
        let alice_ask = ask(&st, &alices.token, "ubuntu@staging.test's password: ");
        let p1 = waiting_prompt(&st, &a.id).await;
        let bobs = st.remote.broker().issue_token(&b.id, true);
        let bob_ask = ask(&st, &bobs.token, "ubuntu@box.test's password: ");
        let q1 = waiting_prompt(&st, &b.id).await;

        let mut bob_ws = open_socket(&st, &bob_token).await;
        next_frame(&mut bob_ws).await;
        send_frame(
            &mut bob_ws,
            json!({"type": "prompt_answer", "id": p1.id, "answer": "stolen"}),
        )
        .await;
        send_frame(
            &mut bob_ws,
            json!({"type": "prompt_answer", "id": q1.id, "answer": "mine"}),
        )
        .await;
        // Frames are handled in order: once his own answer lands, the other
        // was handled too.
        assert_eq!(
            timeout(WAIT, bob_ask).await.unwrap().unwrap(),
            Ok(Some("mine".into()))
        );
        assert!(!alice_ask.is_finished(), "Bob answered Alice's prompt");
        assert!(st.remote.broker().pending().contains(&p1));
        assert!(st.remote.broker().answer(&p1.id, Some("hers".into())));
        assert_eq!(
            timeout(WAIT, alice_ask).await.unwrap().unwrap(),
            Ok(Some("hers".into()))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_dialog_tests_prompts_reach_only_the_user_testing() {
        let mut st = app_state().await;
        let _fake = use_fake_ssh(&mut st);
        let sign_in = SignIn::new(&mut st).await;
        let (alice, alice_token) = sign_in.user(&st, "alice").await;
        let (AuthUser(bob), bob_token) = sign_in.user(&st, "bob").await;
        let b = saved(&st, &bob.id, "box", "box.test").await;
        let bobs = st.remote.broker().issue_token(&b.id, true);
        let bob_ask = ask(&st, &bobs.token, "ubuntu@box.test's password: ");
        let q1 = waiting_prompt(&st, &b.id).await;
        let mut alice_ws = open_socket(&st, &alice_token).await;
        let mut bob_ws = open_socket(&st, &bob_token).await;
        next_frame(&mut alice_ws).await;
        next_frame(&mut bob_ws).await;

        let body = json!({"name": "new", "host": "needpass.test", "user": "ubuntu"});
        let st2 = st.clone();
        let test = tokio::spawn(async move {
            let resp = test_connection(State(st2), alice, Json(body)).await;
            read(resp.into_response()).await
        });
        let prompt = frame_where(&mut alice_ws, |f| f["type"] == "prompt").await;
        let prompt: PromptRequest = st
            .remote
            .broker()
            .pending()
            .into_iter()
            .find(|p| p.id == prompt["prompt"]["id"].as_str().unwrap())
            .expect("the test's prompt waits");
        assert!(prompt.connection_id.starts_with("test:"), "{prompt:?}");
        // Bob tries the right password on it, then answers his own.
        send_frame(
            &mut bob_ws,
            json!({"type": "prompt_answer", "id": prompt.id, "answer": "hunter2"}),
        )
        .await;
        send_frame(
            &mut bob_ws,
            json!({"type": "prompt_answer", "id": q1.id, "answer": "mine"}),
        )
        .await;
        assert_eq!(
            timeout(WAIT, bob_ask).await.unwrap().unwrap(),
            Ok(Some("mine".into()))
        );
        assert!(
            st.remote.broker().pending().contains(&prompt),
            "Bob answered Alice's test"
        );
        send_frame(
            &mut alice_ws,
            json!({"type": "prompt_answer", "id": prompt.id, "answer": "hunter2"}),
        )
        .await;
        let (status, body) = timeout(WAIT, test).await.unwrap().unwrap();
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], true, "{body}");
        assert_eq!(body["probe"]["platform"], "posix");
        assert_eq!(st.remote.test_owner(&prompt.connection_id), None);

        // Bob's socket: his prompt closing, then his server's change; never
        // the test's prompt.
        start_connect(&st, &b);
        let closed = next_frame(&mut bob_ws).await;
        assert_eq!(closed, json!({"type": "prompt_closed", "id": q1.id}));
        let event = next_frame(&mut bob_ws).await;
        assert_eq!(event["id"], b.id.as_str(), "Bob was sent {event}");
    }
}
