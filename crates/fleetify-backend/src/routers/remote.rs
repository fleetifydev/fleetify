//! Saved servers (remote connections) for the renderer: the list and its
//! changes, connecting, probing and browsing a server, the hosts in the
//! user's ssh config, and the one-time import of the old Remote tab's
//! hosts. `/ws/remote` streams each of the user's servers' states and
//! probes and ssh's questions to the user, and takes their answers back.
//! The askpass program ssh runs posts those questions to
//! `/api/internal/remote/askpass`.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt as _, StreamExt as _};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::broadcast::{self, error::RecvError};

use crate::auth::AuthUser;
use crate::routers::{ApiError, AppState};
use crate::services::remote::errors::{stderr_tail, ErrorKind, RemoteError};
use crate::services::remote::model::{
    alias_re, ConnKind, ConnectionInput, ConnectionPatch, RemoteConnection, BAD_PORT,
};
use crate::services::remote::probe::ProbeResult;
use crate::services::remote::prompts::AskError;
use crate::services::remote::ssh_cmd::{sh_quote, SshDest};
use crate::services::remote::ssh_config::{config_hosts, ConfigHost};
use crate::services::remote::state::{ConnState, RemoteEvent};
use crate::services::remote::store::{self, DeleteOutcome, LegacyHost, StoreError};

/// How long listing a folder may take.
const LIST_DIR_LIMIT: Duration = Duration::from_secs(10);
/// Starts the line on which the listing script reports the folder it
/// listed.
const CWD_MARK: &str = "@@FLEETIFY cwd=";

/// Mounted under `/api`.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/remote/connections", get(list).post(create))
        .route("/remote/connections/test", post(test_connection))
        .route("/remote/connections/{id}", patch(update).delete(delete))
        .route("/remote/connections/{id}/connect", post(connect))
        .route("/remote/connections/{id}/disconnect", post(disconnect))
        .route("/remote/connections/{id}/probe", post(probe))
        .route("/remote/connections/{id}/list-dir", post(list_dir))
        .route("/remote/ssh-config-hosts", get(ssh_config_hosts))
        .route("/remote/import", post(import))
}

/// Mounted under `/api/internal`: the askpass program has no user token,
/// only its ssh run's askpass token.
pub fn internal_router() -> Router<AppState> {
    Router::new().route("/remote/askpass", post(askpass))
}

/// Mounted at the root, beside the other renderer sockets.
pub fn ws_router() -> Router<AppState> {
    Router::new().route("/ws/remote", get(ws_entry))
}

/// A connection as the renderer gets it: the saved fields, where it stands
/// and its last probe.
#[derive(Serialize)]
struct ConnectionView {
    #[serde(flatten)]
    connection: RemoteConnection,
    state: ConnState,
    probe: Option<ProbeResult>,
}

async fn view(st: &AppState, connection: RemoteConnection) -> ConnectionView {
    let state = st.remote.state(&connection.id).await;
    let probe = st.remote.last_probe(&connection.id).await;
    ConnectionView {
        connection,
        state,
        probe,
    }
}

/// A route's failure: an [`ApiError`], or a server that couldn't be
/// reached or didn't answer (502 with the error the UI shows).
enum Failure {
    Api(ApiError),
    Remote(RemoteError),
}

impl From<ApiError> for Failure {
    fn from(e: ApiError) -> Self {
        Failure::Api(e)
    }
}

impl From<RemoteError> for Failure {
    fn from(e: RemoteError) -> Self {
        Failure::Remote(e)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Failure::Api(e) => e.into_response(),
            Failure::Remote(e) => (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": error_body(&e) })),
            )
                .into_response(),
        }
    }
}

/// A failed remote operation as the UI shows it: its kind, the message
/// for the user, and the end of ssh's stderr for "Details".
fn error_body(err: &RemoteError) -> Value {
    let detail = match err {
        RemoteError::Ssh { detail, .. } => detail.as_str(),
        RemoteError::Timeout(_) | RemoteError::Io(_) => "",
    };
    json!({ "kind": err.kind(), "message": err.to_string(), "detail": detail })
}

fn store_error(e: StoreError) -> ApiError {
    match e {
        StoreError::Invalid(message) => ApiError::BadRequest(message),
        StoreError::DuplicateName => ApiError::Conflict(json!({ "error": "duplicate_name" })),
        StoreError::Db(e) => e.into(),
    }
}

fn not_found() -> ApiError {
    ApiError::NotFound("Server not found.".into())
}

/// The user's connection `id`.
async fn owned(st: &AppState, user_id: &str, id: &str) -> Result<RemoteConnection, ApiError> {
    store::get(&st.auth.pool, Some(user_id), id)
        .await?
        .ok_or_else(not_found)
}

/// A create or change body as `T`. A port out of range gets the form's
/// message: serde would refuse it as a `u16` with a bare 422.
fn parse_body<T: DeserializeOwned>(body: Value) -> Result<T, ApiError> {
    let port = body.get("port").filter(|p| !p.is_null());
    if port.is_some_and(|p| !p.as_u64().is_some_and(|p| (1..=65535).contains(&p))) {
        return Err(ApiError::BadRequest(BAD_PORT.into()));
    }
    serde_json::from_value(body).map_err(|e| ApiError::BadRequest(e.to_string()))
}

/// `s` trimmed; none when that leaves nothing.
fn trimmed(s: String) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

/// The input with its strings trimmed and blank optional fields left out,
/// as the form sends an empty field.
fn normalize_input(mut i: ConnectionInput) -> ConnectionInput {
    i.name = i.name.trim().to_owned();
    for field in [
        &mut i.ssh_alias,
        &mut i.host,
        &mut i.user,
        &mut i.identity_file,
        &mut i.default_path,
    ] {
        *field = field.take().and_then(trimmed);
    }
    i
}

/// The patch with its strings trimmed; a blank optional field clears it.
fn normalize_patch(mut p: ConnectionPatch) -> ConnectionPatch {
    if let Some(name) = &mut p.name {
        *name = name.trim().to_owned();
    }
    // Only the fields the patch sets.
    for value in [
        &mut p.ssh_alias,
        &mut p.host,
        &mut p.user,
        &mut p.identity_file,
        &mut p.default_path,
    ]
    .into_iter()
    .flatten()
    {
        *value = value.take().and_then(trimmed);
    }
    p
}

/// `GET /api/remote/connections`: the user's servers, each with where it
/// stands and its last probe.
async fn list(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<Vec<ConnectionView>>, ApiError> {
    let connections = store::list(&st.auth.pool, Some(&user.id)).await?;
    let mut views = Vec::with_capacity(connections.len());
    for c in connections {
        views.push(view(&st, c).await);
    }
    Ok(Json(views))
}

/// `POST /api/remote/connections`: save a server.
async fn create(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<ConnectionView>, ApiError> {
    let input = normalize_input(parse_body(body)?);
    let c = store::insert(&st.auth.pool, Some(&user.id), &input)
        .await
        .map_err(store_error)?;
    Ok(Json(view(&st, c).await))
}

/// `PATCH /api/remote/connections/{id}`: change a server. A new
/// destination is another server: the live connection to the old one goes,
/// and its last probe with it.
async fn update(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<ConnectionView>, ApiError> {
    let patch = normalize_patch(parse_body(body)?);
    let before = owned(&st, &user.id, &id).await?;
    let after = store::update(&st.auth.pool, Some(&user.id), &id, &patch)
        .await
        .map_err(store_error)?
        .ok_or_else(not_found)?;
    if SshDest::from_connection(&before) != SshDest::from_connection(&after) {
        st.remote.forget(&id).await;
    }
    Ok(Json(view(&st, after).await))
}

/// `DELETE /api/remote/connections/{id}`: refused while sessions use the
/// server, naming them.
async fn delete(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    match store::delete(&st.auth.pool, Some(&user.id), &id)
        .await
        .map_err(store_error)?
    {
        DeleteOutcome::Deleted => {
            st.remote.forget(&id).await;
            Ok(StatusCode::NO_CONTENT)
        }
        DeleteOutcome::NotFound => Err(not_found()),
        DeleteOutcome::InUse { sessions } => Err(ApiError::Conflict(
            json!({ "error": "in_use", "sessions": sessions }),
        )),
    }
}

/// `POST /api/remote/connections/test`: the add-server dialog's "Test
/// connection" on a server that may not be saved yet. A failure to connect
/// is an answer (200), shown in the dialog.
async fn test_connection(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let input = normalize_input(parse_body(body)?);
    // ssh's destination is built from the fields as they are.
    input.validate().map_err(ApiError::BadRequest)?;
    let conn = unsaved(&user.id, input);
    Ok(Json(match st.remote.test_and_probe(&conn).await {
        Ok(probe) => json!({ "ok": true, "probe": probe }),
        Err(err) => json!({ "ok": false, "error": error_body(&err) }),
    }))
}

/// `input` as a connection of `user_id`'s that isn't saved.
fn unsaved(user_id: &str, input: ConnectionInput) -> RemoteConnection {
    RemoteConnection {
        id: String::new(),
        user_id: Some(user_id.to_owned()),
        name: input.name,
        kind: ConnKind::Ssh,
        ssh_alias: input.ssh_alias,
        host: input.host,
        user: input.user,
        port: input.port,
        identity_file: input.identity_file,
        default_path: input.default_path,
        default_mode: input.default_mode,
        policy: input.policy,
        forward_api_keys: input.forward_api_keys,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

/// `POST /api/remote/connections/{id}/connect`: connect and stay connected
/// until the user disconnects. A failure ends in the Error state, which the
/// reply carries.
async fn connect(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let conn = owned(&st, &user.id, &id).await?;
    // The outcome is in the state.
    let _ = st.remote.connect(&conn, true).await;
    Ok(Json(json!({ "state": st.remote.state(&id).await })))
}

/// `POST /api/remote/connections/{id}/disconnect`.
async fn disconnect(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &user.id, &id).await?;
    st.remote.disconnect(&id).await;
    Ok(Json(json!({ "state": st.remote.state(&id).await })))
}

/// `POST /api/remote/connections/{id}/probe`: probe the server again,
/// connecting first if need be.
async fn probe(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<ProbeResult>, Failure> {
    let conn = owned(&st, &user.id, &id).await?;
    let lease = st.remote.lease(&conn, true).await?;
    Ok(Json(st.remote.probe(&lease).await?))
}

#[derive(Deserialize)]
struct ListDirBody {
    #[serde(default)]
    path: Option<String>,
}

/// `POST /api/remote/connections/{id}/list-dir`: a folder on the server,
/// folders first. Without a path, the server's default folder, else the
/// home folder. `path` in the reply is the folder listed, as the server
/// names it.
async fn list_dir(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ListDirBody>,
) -> Result<Json<Value>, Failure> {
    let conn = owned(&st, &user.id, &id).await?;
    // Not trimmed: a name can start or end with a space.
    let path = body
        .path
        .filter(|p| !p.is_empty())
        .or_else(|| conn.default_path.clone())
        .unwrap_or_else(|| "~".to_owned());
    let lease = st.remote.lease(&conn, true).await?;
    let script = format!(
        "{}\nprintf '{CWD_MARK}%s\\n' \"$PWD\"\n",
        super::list_dir_script(&cd_target(&path))
    );
    let out = st
        .remote
        .run(&lease, "sh -s", Some(script.into_bytes()), LIST_DIR_LIMIT)
        .await?;
    if out.ssh_failed() {
        let label = SshDest::from_connection(&conn).label();
        return Err(RemoteError::from_ssh(&out.stderr, &label).into());
    }
    if out.status != 0 {
        return Err(RemoteError::Ssh {
            kind: ErrorKind::Other,
            message: format!("Couldn't open {path}."),
            detail: stderr_tail(&out.stderr),
        }
        .into());
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let (cwd, listing) = split_listing(&stdout);
    let listed = cwd.map_or(path, str::to_owned);
    let entries = super::parse_dir_listing(listing);
    Ok(Json(json!({ "path": listed, "entries": entries })))
}

/// The listing script's output split into the folder it listed and the
/// listing. Only the last line can name the folder: an earlier one that
/// looks like it is part of a file's name, which can hold anything,
/// newlines included.
fn split_listing(stdout: &str) -> (Option<&str>, &str) {
    let out = stdout.strip_suffix('\n').unwrap_or(stdout);
    let (listing, last) = out.rsplit_once('\n').unwrap_or(("", out));
    match last.strip_prefix(CWD_MARK) {
        Some(cwd) => (Some(cwd).filter(|cwd| !cwd.is_empty()), listing),
        None => (None, stdout),
    }
}

/// `path` as the listing script's `cd` takes it: shell-quoted, with a
/// leading `~` standing for the home folder.
fn cd_target(path: &str) -> String {
    if path == "~" {
        "\"$HOME\"".to_owned()
    } else if let Some(rest) = path.strip_prefix("~/") {
        format!("\"$HOME\"/{}", sh_quote(rest))
    } else {
        sh_quote(path)
    }
}

/// `GET /api/remote/ssh-config-hosts`: the hosts in the user's
/// `~/.ssh/config` they could save, leaving out those saved already and
/// aliases a connection can't use.
async fn ssh_config_hosts(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<Json<Vec<ConfigHost>>, ApiError> {
    let saved: HashSet<String> = store::list(&st.auth.pool, Some(&user.id))
        .await?
        .into_iter()
        .filter_map(|c| c.ssh_alias)
        .collect();
    let hosts = config_hosts(st.remote.home())
        .await
        .into_iter()
        .filter(|h| alias_re().is_match(&h.alias) && !saved.contains(&h.alias))
        .collect();
    Ok(Json(hosts))
}

/// Each host is read on its own: one the old tab stored badly (its port
/// had no upper bound) is skipped, not the whole import.
#[derive(Deserialize)]
struct ImportBody {
    hosts: Vec<Value>,
}

/// `POST /api/remote/import`: the old Remote tab's hosts, once.
async fn import(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Json(body): Json<ImportBody>,
) -> Result<Json<Value>, ApiError> {
    let total = body.hosts.len();
    let hosts: Vec<LegacyHost> = body
        .hosts
        .into_iter()
        .filter_map(|h| serde_json::from_value(h).ok())
        .collect();
    let unreadable = total - hosts.len();
    let (imported, skipped) = store::import_legacy(&st.auth.pool, Some(&user.id), &hosts)
        .await
        .map_err(store_error)?;
    Ok(Json(
        json!({ "imported": imported, "skipped": skipped + unreadable }),
    ))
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
    use crate::auth::{AuthConfig, JwksCache, Principal};
    use crate::services::remote::askpass;
    use crate::services::remote::model::{DefaultMode, Policy};
    use crate::services::remote::prompts::PromptRequest;
    use crate::test_support::{app_state, me, LogCapture};
    use base64::Engine as _;
    use jsonwebtoken::{Algorithm, EncodingKey, Header};
    use ring::signature::{Ed25519KeyPair, KeyPair as _};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::JoinHandle;
    use tokio::time::timeout;
    use tokio_tungstenite::tungstenite::Message as Frame;
    use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

    /// Longest a test waits for one step.
    const WAIT: Duration = Duration::from_secs(10);

    async fn read(resp: Response) -> (StatusCode, Value) {
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, body)
    }

    async fn create_as(st: &AppState, user: AuthUser, body: Value) -> (StatusCode, Value) {
        read(
            create(State(st.clone()), user, Json(body))
                .await
                .into_response(),
        )
        .await
    }

    async fn patch_as(st: &AppState, id: &str, body: Value) -> (StatusCode, Value) {
        let resp = update(State(st.clone()), me(), Path(id.into()), Json(body)).await;
        read(resp.into_response()).await
    }

    /// A manual connection to `ubuntu@<host>`, saved for `user_id`.
    async fn saved(st: &AppState, user_id: &str, name: &str, host: &str) -> RemoteConnection {
        let input = ConnectionInput {
            name: name.into(),
            ssh_alias: None,
            host: Some(host.into()),
            user: Some("ubuntu".into()),
            port: None,
            identity_file: None,
            default_path: None,
            default_mode: DefaultMode::Run,
            policy: Policy::Ask,
            forward_api_keys: false,
        };
        store::insert(&st.auth.pool, Some(user_id), &input)
            .await
            .unwrap()
    }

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
    async fn create_then_list_shows_the_connection_disconnected() {
        let st = app_state().await;
        let body = json!({"name": "staging", "host": "10.0.0.5", "user": "ubuntu"});
        let (status, created) = create_as(&st, me(), body).await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["name"], "staging");
        assert_eq!(created["state"], json!({"kind": "disconnected"}));
        assert!(created["probe"].is_null(), "{created}");

        let (status, listed) = read(list(State(st.clone()), me()).await.into_response()).await;
        assert_eq!(status, StatusCode::OK);
        let listed = listed.as_array().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["id"], created["id"]);
        assert_eq!(listed[0]["host"], "10.0.0.5");
        assert_eq!(listed[0]["state"]["kind"], "disconnected");
        assert!(listed[0]["probe"].is_null());
    }

    #[tokio::test]
    async fn invalid_and_duplicate_creates_are_refused_with_reasons() {
        let st = app_state().await;
        let bad = json!({"name": "x", "host": "-oProxyCommand=evil"});
        let (status, body) = create_as(&st, me(), bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, "That host name isn't valid.");

        let (status, _) = create_as(&st, me(), json!({"name": "staging", "host": "h1"})).await;
        assert_eq!(status, StatusCode::OK);
        let (status, body) = create_as(&st, me(), json!({"name": "Staging", "host": "h2"})).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body, json!({"error": "duplicate_name"}));

        // The dialog's test validates before ssh sees anything.
        let resp = test_connection(
            State(st.clone()),
            me(),
            Json(json!({"name": "x", "host": "a b"})),
        );
        let (status, body) = read(resp.await.into_response()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, "That host name isn't valid.");
    }

    #[tokio::test]
    async fn blank_fields_are_left_out_and_text_is_trimmed() {
        let st = app_state().await;
        let body = json!({
            "name": "  staging ", "ssh_alias": "", "host": " 10.0.0.5 ", "user": "  ",
            "identity_file": "", "default_path": " "
        });
        let (status, c) = create_as(&st, me(), body).await;
        assert_eq!(status, StatusCode::OK, "{c}");
        assert_eq!(c["name"], "staging");
        assert_eq!(c["host"], "10.0.0.5");
        for field in ["ssh_alias", "user", "identity_file", "default_path"] {
            assert!(c[field].is_null(), "{field}: {c}");
        }

        let id = c["id"].as_str().unwrap();
        let body = json!({"user": " deploy ", "identity_file": " ~/.ssh/id "});
        let (_, c) = patch_as(&st, id, body).await;
        assert_eq!(
            (&c["user"], &c["identity_file"]),
            (&json!("deploy"), &json!("~/.ssh/id"))
        );
        // A blank field clears it; switching to an alias blanks the host.
        let body = json!({"identity_file": "  ", "host": "", "ssh_alias": " staging "});
        let (status, c) = patch_as(&st, id, body).await;
        assert_eq!(status, StatusCode::OK, "{c}");
        assert!(c["identity_file"].is_null() && c["host"].is_null(), "{c}");
        assert_eq!(c["ssh_alias"], "staging");
    }

    #[tokio::test]
    async fn ports_out_of_range_are_refused_with_the_forms_message() {
        let st = app_state().await;
        for port in [json!(0), json!(70000), json!(-1), json!("22")] {
            let body = json!({"name": "x", "host": "h", "port": port});
            let (status, body) = create_as(&st, me(), body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{port}");
            assert_eq!(body, "Ports run from 1 to 65535.", "{port}");
        }
        let body = json!({"name": "x", "host": "h", "port": 2222});
        let (status, c) = create_as(&st, me(), body).await;
        assert_eq!((status, &c["port"]), (StatusCode::OK, &json!(2222)));
        let id = c["id"].as_str().unwrap();
        let (status, body) = patch_as(&st, id, json!({"port": 65536})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body, "Ports run from 1 to 65535.");
        let (status, c) = patch_as(&st, id, json!({"port": null})).await;
        assert_eq!((status, &c["port"]), (StatusCode::OK, &Value::Null));
    }

    #[tokio::test]
    async fn deleting_a_connection_in_use_lists_the_sessions() {
        let st = app_state().await;
        let (_, c) = create_as(&st, me(), json!({"name": "staging", "host": "h"})).await;
        let id = c["id"].as_str().unwrap().to_owned();
        sqlx::query(
            "INSERT INTO sessions \
             (id,title,project_path,group_path,tool,command,status,use_worktree,\
              permission_mode,session_mode,pinned,order_idx,created_at,budget_used,\
              remote_connection_id) \
             VALUES ('s1','Fix the build','','','claude-code','claude-code','idle',1,\
                     'default','new',0,0,'2026-01-01T00:00:00Z',0.0,?)",
        )
        .bind(&id)
        .execute(&st.auth.pool)
        .await
        .unwrap();
        let delete_it = || delete(State(st.clone()), me(), Path(id.clone()));

        let (status, body) = read(delete_it().await.into_response()).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(
            body,
            json!({"error": "in_use", "sessions": [{"id": "s1", "title": "Fix the build"}]})
        );

        sqlx::query("DELETE FROM sessions")
            .execute(&st.auth.pool)
            .await
            .unwrap();
        let (status, _) = read(delete_it().await.into_response()).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = read(delete_it().await.into_response()).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn ssh_config_hosts_include_alias_only_blocks_and_skip_saved_ones() {
        let mut st = app_state().await;
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".ssh")).unwrap();
        std::fs::write(
            home.path().join(".ssh/config"),
            "Host staging\n  HostName 10.0.0.5\nHost pi\n  User me\nHost *\n  ServerAliveInterval 5\n\
             Host -oProxyCommand=evil\nHost we;ird\n",
        )
        .unwrap();
        let mut cfg = crate::services::remote::RemoteManagerConfig::for_tests();
        cfg.home = home.path().to_owned();
        st.remote = crate::services::remote::RemoteManager::new(st.auth.pool.clone(), cfg);
        let (status, _) = create_as(&st, me(), json!({"name": "s", "ssh_alias": "staging"})).await;
        assert_eq!(status, StatusCode::OK);

        let resp = ssh_config_hosts(State(st.clone()), me()).await;
        let (status, hosts) = read(resp.into_response()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            hosts,
            json!([{"alias": "pi", "host": null, "user": "me", "port": null, "identity_file": null}])
        );
    }

    #[tokio::test]
    async fn an_import_skips_the_hosts_it_cant_read_and_keeps_the_rest() {
        let st = app_state().await;
        // The old panel stored ports without an upper bound.
        let body = json!({"hosts": [
            {"host": "a.example", "user": "u"},
            {"host": "b.example", "user": "u", "port": 70000},
            {"host": "c.example", "user": "u", "port": 2222, "label": "c"},
            {"host": "d.example"}
        ]});
        let body = Json(serde_json::from_value(body).expect("the body parses"));
        let (status, counts) =
            read(import(State(st.clone()), me(), body).await.into_response()).await;
        assert_eq!(status, StatusCode::OK, "{counts}");
        assert_eq!(counts, json!({"imported": 2, "skipped": 2}));
        let (_, listed) = read(list(State(st.clone()), me()).await.into_response()).await;
        let hosts: Vec<&str> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["host"].as_str().unwrap())
            .collect();
        assert_eq!(hosts, ["a.example", "c.example"]);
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

    /// The state on a fake ssh whose questions go through its broker.
    #[cfg(unix)]
    fn use_fake_ssh(st: &mut AppState) -> crate::services::remote::testing::FakeSsh {
        use crate::services::remote::testing::{bridge_fake_askpass, fake_ssh};
        let fake = fake_ssh();
        let mut cfg = crate::services::remote::RemoteManagerConfig::for_tests();
        cfg.ssh_program = fake.program.clone();
        cfg.askpass_program = Some(fake.askpass.clone());
        cfg.control_dir = Some(fake.dir().join("ctl"));
        st.remote = crate::services::remote::RemoteManager::new(st.auth.pool.clone(), cfg);
        bridge_fake_askpass(st.remote.broker_arc(), &fake);
        fake
    }

    #[cfg(unix)]
    fn master_running(fake: &crate::services::remote::testing::FakeSsh) -> bool {
        let pattern = format!("{} .*ControlMaster=yes", fake.program.display());
        fleetify_core::process::command("pgrep")
            .args(["-f", &pattern])
            .output()
            .expect("pgrep runs")
            .status
            .success()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn editing_the_destination_forgets_the_live_connection() {
        let mut st = app_state().await;
        let fake = use_fake_ssh(&mut st);
        let body = json!({"name": "staging", "host": "good.test", "user": "ubuntu"});
        let (_, c) = create_as(&st, me(), body).await;
        let id = c["id"].as_str().unwrap().to_owned();
        let resp = connect(State(st.clone()), me(), Path(id.clone())).await;
        let (status, body) = read(resp.into_response()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["state"]["kind"], "connected", "{body}");
        assert!(master_running(&fake));

        let (_, c) = patch_as(&st, &id, json!({"policy": "read_only"})).await;
        assert_eq!(c["state"]["kind"], "connected", "the same server: {c}");
        let (status, c) = patch_as(&st, &id, json!({"host": "other.test"})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(c["host"], "other.test");
        assert_eq!(c["state"]["kind"], "disconnected", "{c}");
        assert!(!master_running(&fake), "the old server's master still runs");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failures_reach_the_ui_with_their_kind() {
        let mut st = app_state().await;
        let _fake = use_fake_ssh(&mut st);
        let bad = saved(&st, crate::test_support::ME, "bad", "authfail.test").await;
        let resp = connect(State(st.clone()), me(), Path(bad.id.clone())).await;
        let (status, body) = read(resp.into_response()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["state"]["kind"], "error");
        assert_eq!(body["state"]["error"], "auth_failed");
        for resp in [
            probe(State(st.clone()), me(), Path(bad.id.clone()))
                .await
                .into_response(),
            list_dir(
                State(st.clone()),
                me(),
                Path(bad.id.clone()),
                Json(ListDirBody { path: None }),
            )
            .await
            .into_response(),
        ] {
            let (status, body) = read(resp).await;
            assert_eq!(status, StatusCode::BAD_GATEWAY);
            assert_eq!(body["error"]["kind"], "auth_failed", "{body}");
            assert!(body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("refused"));
        }
        let resp = probe(State(st.clone()), me(), Path("nope".into())).await;
        assert_eq!(resp.into_response().status(), StatusCode::NOT_FOUND);

        let good = saved(&st, crate::test_support::ME, "good", "good.test").await;
        let resp = probe(State(st.clone()), me(), Path(good.id.clone())).await;
        let (status, body) = read(resp.into_response()).await;
        assert_eq!(
            (status, &body["platform"]),
            (StatusCode::OK, &json!("posix"))
        );
        let (_, listed) = read(list(State(st.clone()), me()).await.into_response()).await;
        let good_view = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == good.id.as_str());
        assert_eq!(
            good_view.unwrap()["probe"]["platform"],
            "posix",
            "the probe was kept"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn listing_a_folder_starts_at_home_and_names_the_folder() {
        let mut st = app_state().await;
        let fake = use_fake_ssh(&mut st);
        std::fs::create_dir_all(fake.home().join("my project/src")).unwrap();
        std::fs::write(fake.home().join("my project/notes.md"), "hi").unwrap();
        let c = saved(&st, crate::test_support::ME, "box", "good.test").await;
        let list_at = |path: Option<&str>| {
            let body = ListDirBody {
                path: path.map(str::to_owned),
            };
            list_dir(State(st.clone()), me(), Path(c.id.clone()), Json(body))
        };

        let (status, home) = read(list_at(None).await.into_response()).await;
        assert_eq!(status, StatusCode::OK, "{home}");
        assert_eq!(home["path"], fake.home().to_string_lossy().as_ref());
        let names: Vec<&str> = home["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"my project"), "{home}");

        let (status, project) = read(list_at(Some("~/my project")).await.into_response()).await;
        assert_eq!(status, StatusCode::OK, "{project}");
        let project_path = fake.home().join("my project");
        assert_eq!(project["path"], project_path.to_string_lossy().as_ref());
        assert_eq!(
            project["entries"],
            json!([
                {"name": "src", "type": "folder", "size": null},
                {"name": "notes.md", "type": "file", "size": 2}
            ])
        );

        let (status, body) = read(list_at(Some("/no/such/folder")).await.into_response()).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(body["error"]["kind"], "other");
        assert_eq!(body["error"]["message"], "Couldn't open /no/such/folder.");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn names_in_the_folder_are_listed_as_they_are() {
        let mut st = app_state().await;
        let fake = use_fake_ssh(&mut st);
        let dir = fake.home().join("box");
        std::fs::create_dir_all(dir.join(" padded ")).unwrap();
        // Names that look like the line naming the folder listed.
        std::fs::write(dir.join("@@FLEETIFY cwd=spoofed"), "").unwrap();
        std::fs::write(dir.join("evil\n@@FLEETIFY cwd=x"), "").unwrap();
        let c = saved(&st, crate::test_support::ME, "box", "good.test").await;
        let list_at = |path: &str| {
            let body = ListDirBody {
                path: Some(path.to_owned()),
            };
            list_dir(State(st.clone()), me(), Path(c.id.clone()), Json(body))
        };

        let (status, listed) = read(list_at("~/box").await.into_response()).await;
        assert_eq!(status, StatusCode::OK, "{listed}");
        assert_eq!(listed["path"], dir.to_string_lossy().as_ref());
        let names: Vec<&str> = listed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"@@FLEETIFY cwd=spoofed"), "{listed}");
        assert!(names.contains(&" padded "), "{listed}");

        // The name as listed opens, spaces at its ends and all.
        let padded = dir.join(" padded ");
        let (status, listed) = read(list_at(&padded.to_string_lossy()).await.into_response()).await;
        assert_eq!(status, StatusCode::OK, "{listed}");
        assert_eq!(listed["path"], padded.to_string_lossy().as_ref());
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
