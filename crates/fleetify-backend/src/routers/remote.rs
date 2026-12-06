//! Saved servers (remote connections) for the renderer: the list and its
//! changes, connecting, probing and browsing a server, the hosts in the
//! user's ssh config, and the one-time import of the old Remote tab's
//! hosts. The live side, `/ws/remote` and the askpass route, is in
//! [`super::remote_live`], whose routers this module passes on.

use std::collections::HashSet;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routers::{ApiError, AppState};
use crate::services::remote::agent_run;
use crate::services::remote::errors::{stderr_tail, ErrorKind, RemoteError};
use crate::services::remote::model::{
    alias_re, ConnKind, ConnectionInput, ConnectionPatch, RemoteConnection, BAD_PORT,
};
use crate::services::remote::platform::{shell_of, Shell};
use crate::services::remote::probe::ProbeResult;
use crate::services::remote::profiles::{self, RemoteSupport};
use crate::services::remote::run_target;
use crate::services::remote::ssh_cmd::{sh_quote, SshDest};
use crate::services::remote::ssh_config::{config_hosts, ConfigHost};
use crate::services::remote::state::ConnState;
use crate::services::remote::store::{self, DeleteOutcome, LegacyHost, StoreError};
use crate::services::remote::win;

pub use super::remote_live::ws_router;

/// Mounted under `/api/internal`: ssh's questions from the askpass program,
/// each attached server's tools for the session's CLI agent, and the
/// shell's terminals on a server.
pub fn internal_router() -> Router<AppState> {
    super::remote_live::internal_router()
        .merge(super::remote_mcp::router())
        .route("/remote/terminal", post(terminal))
        .route("/remote/signed-in", post(signed_in))
}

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
    // The sessions that run on it follow: their markers show the new name,
    // and their modes stay within the new policy.
    if before.name != after.name {
        run_target::rename_markers(&st.auth.pool, &id, &after.name).await?;
    }
    if before.policy != after.policy {
        run_target::reclamp_sessions(&st.auth.pool, &after).await?;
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
            // A connect that read the row before this starts nothing, and
            // one under way leaves no master, socket or state behind.
            st.remote.delete(&id).await;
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
pub(super) async fn test_connection(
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
    // Deleted while it connected.
    if st.remote.was_deleted(&id) {
        return Err(not_found());
    }
    Ok(Json(json!({ "state": st.remote.state(&id).await })))
}

/// `POST /api/remote/connections/{id}/disconnect`.
async fn disconnect(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &user.id, &id).await?;
    // The agents running there stop first: their kills ride the master
    // while it is still up.
    crate::services::remote::run::stop_runs_on(&id).await;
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
    /// On a Windows server, list its drives instead ("This PC").
    #[serde(default)]
    drives: bool,
}

/// `POST /api/remote/connections/{id}/list-dir`: a folder on the server,
/// folders first. Without a path, the server's default folder, else the
/// home folder. `path` in the reply is the folder listed, as the server
/// names it (empty for a Windows server's drives), and `platform` says
/// whose paths they are: `posix` or `windows`.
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
    let shell = shell_of(&st.remote, &lease).await?;
    let (cmd, script, platform) = match shell {
        Shell::Posix => {
            let script = format!(
                "{}\nprintf '{CWD_MARK}%s\\n' \"$PWD\"\n",
                super::list_dir_script(&cd_target(&path))
            );
            ("sh -s".to_owned(), script, "posix")
        }
        Shell::Windows(login) => {
            let script = win::tools::list_dir_route(Some(&path), body.drives).ok_or_else(|| {
                RemoteError::Ssh {
                    kind: ErrorKind::Other,
                    message: format!("Couldn't open {path}."),
                    detail: String::new(),
                }
            })?;
            (win::stdin_line(login), script, "windows")
        }
    };
    let out = st
        .remote
        .run(&lease, &cmd, Some(script.into_bytes()), LIST_DIR_LIMIT)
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
    let drives = body.drives && platform == "windows";
    let listed = if drives {
        String::new()
    } else {
        cwd.map_or(path, str::to_owned)
    };
    let entries = super::parse_dir_listing(listing);
    Ok(Json(
        json!({ "path": listed, "entries": entries, "platform": platform }),
    ))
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

/// What a terminal on a server is for.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TerminalPurpose {
    /// The agent's own sign-in (`<binary> <login args>`).
    SignIn,
    /// The agent's install command.
    Install,
    /// The login shell.
    Shell,
}

/// A `POST /api/internal/remote/terminal` body. The shell sends the
/// signed-in user's OIDC `sub` and what the renderer asked for: never an
/// argv.
#[derive(Deserialize)]
struct TerminalBody {
    #[serde(default)]
    sub: Option<String>,
    connection_id: String,
    purpose: TerminalPurpose,
    #[serde(default)]
    provider_id: Option<String>,
}

/// What the shell sends after a sign-in or a sign-out: the OIDC `sub` of
/// whoever is signed in now, none after a sign-out.
#[derive(Deserialize)]
struct SignedInBody {
    #[serde(default)]
    sub: Option<String>,
}

/// `POST /api/internal/remote/signed-in`, shell only: someone signed in or
/// out. Closes the connections of every other account (all of them after a
/// sign-out): the agents running there stop first, while their master is
/// up, then the masters go with all the manager knew of them. Returns once
/// they are gone, `{ closed }` with how many. Without sign-in (no-auth)
/// there is nobody else, and nothing closes.
async fn signed_in(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    super::internal::check_internal_secret(&headers, &st.shell_secret)?;
    if crate::auth::is_no_auth() {
        return Ok(Json(json!({ "closed": 0 })));
    }
    let body: SignedInBody = super::internal::json_body(&body)?;
    let sub = body.sub.as_deref().unwrap_or_default().trim();
    let user_id: Option<String> = if sub.is_empty() {
        None
    } else {
        sqlx::query_scalar("SELECT id FROM users WHERE external_sub = ?")
            .bind(sub)
            .fetch_optional(&st.auth.pool)
            .await?
    };
    let others = st.remote.connections_not_of(user_id.as_deref()).await;
    for id in &others {
        crate::services::remote::run::stop_runs_on(id).await;
        st.remote.forget(id).await;
    }
    if !others.is_empty() {
        // How many alone: ids say nothing, but less is logged the better.
        tracing::info!(
            closed = others.len(),
            "remote: closed the connections of an account no longer signed in"
        );
    }
    Ok(Json(json!({ "closed": others.len() })))
}

/// `POST /api/internal/remote/terminal`, shell only: the argv of a
/// terminal on one of the user's servers, `{ program, args }`, for the
/// shell to run in a PTY. A sign-in or an install is staged on the server
/// first, as a 0600 script that deletes itself once it starts, with the
/// server's login `PATH`; a sign-in forwards the agent's callback port. On
/// a Windows server the script is PowerShell ([`windows_terminal_body`]),
/// owner-only, and sets no `PATH`.
/// The terminal's ssh signs in by itself, in the terminal. A failure is
/// `{ error }` with what the user is told. Hosts and paths aren't logged.
async fn terminal(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    match terminal_argv(&st, &headers, &body).await {
        Ok(argv) => Json(argv).into_response(),
        Err((status, error)) => (status, Json(json!({ "error": error }))).into_response(),
    }
}

async fn terminal_argv(
    st: &AppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Value, (StatusCode, String)> {
    super::internal::check_internal_secret(headers, &st.shell_secret).map_err(api_failure)?;
    let body: TerminalBody = super::internal::json_body(body).map_err(api_failure)?;
    let sub = body.sub.as_deref().unwrap_or_default().trim();
    let user_id: Option<String> = if sub.is_empty() {
        None
    } else {
        sqlx::query_scalar("SELECT id FROM users WHERE external_sub = ?")
            .bind(sub)
            .fetch_optional(&st.auth.pool)
            .await
            .map_err(|e| api_failure(e.into()))?
    };
    let user_id = user_id.ok_or_else(|| api_failure(not_found()))?;
    let conn = owned(st, &user_id, &body.connection_id)
        .await
        .map_err(api_failure)?;

    let (remote_cmd, forward) = match body.purpose {
        TerminalPurpose::Shell => (None, None),
        purpose => {
            let provider = body.provider_id.as_deref().unwrap_or_default();
            let refused = |message: String| (StatusCode::BAD_REQUEST, message);
            let profile = profiles::profile_for(provider)
                .filter(|p| p.support == RemoteSupport::Supported)
                .ok_or_else(|| refused(profiles::unsupported_reason(provider)))?;
            let mgr = &st.remote;
            let lease = mgr.lease(&conn, true).await.map_err(remote_failure)?;
            let probe = mgr.last_probe(&conn.id).await;
            // The path the last check found, else the binary's name on the
            // login `PATH`.
            let binary = || {
                probe
                    .as_ref()
                    .and_then(|p| p.agents.iter().find(|a| a.provider_id == provider))
                    .and_then(|a| a.path.clone())
                    .filter(|p| !p.is_empty())
                    .or_else(|| profile.container().map(|s| s.binary.to_string()))
                    .ok_or_else(|| refused(profiles::unsupported_reason(provider)))
            };
            let shell = shell_of(mgr, &lease).await.map_err(remote_failure)?;
            let script = if shell == Shell::Posix {
                let mut script = String::new();
                if let Some(path) = probe
                    .as_ref()
                    .map(|p| p.path.as_str())
                    .filter(|p| !p.is_empty())
                {
                    script.push_str(&format!("PATH={}\nexport PATH\n", sh_quote(path)));
                }
                if purpose == TerminalPurpose::SignIn {
                    let binary = binary()?;
                    script.push_str("exec");
                    for word in
                        std::iter::once(binary.as_str()).chain(profile.login_args.iter().copied())
                    {
                        script.push(' ');
                        script.push_str(&sh_quote(word));
                    }
                    script.push('\n');
                } else {
                    let install = profile
                        .container()
                        .and_then(|s| s.install_sh)
                        .ok_or_else(|| refused(profiles::unsupported_reason(provider)))?;
                    // The install's own status is the terminal's, so a good one
                    // can check the server again by itself.
                    script.push_str(&format!(
                        "/bin/sh -c {}\nfl_rc=$?\nprintf '\\nDone. You can close this window.\\n'\nexit \"$fl_rc\"\n",
                        sh_quote(install)
                    ));
                }
                script
            } else {
                let command = if purpose == TerminalPurpose::SignIn {
                    WindowsTerminal::SignIn {
                        binary: binary()?,
                        args: profile.login_args,
                    }
                } else {
                    let install = profile
                        .install_ps
                        .ok_or_else(|| refused(profiles::unsupported_reason(provider)))?;
                    WindowsTerminal::Install(install)
                };
                windows_terminal_body(&command).ok_or_else(|| {
                    refused("Couldn't prepare the terminal: its script isn't plain.".into())
                })?
            };
            let run_id = format!("term-{}", uuid::Uuid::new_v4());
            let cmd = agent_run::stage_script(mgr, &lease, &run_id, script)
                .await
                .map_err(remote_failure)?;
            let forward = profile
                .login_forward
                .filter(|_| purpose == TerminalPurpose::SignIn);
            (Some(cmd), forward)
        }
    };
    let argv = st
        .remote
        .terminal_argv(&conn, remote_cmd.as_deref(), forward);
    let Some((program, args)) = argv.split_first() else {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "Couldn't build the terminal's command.".into(),
        ));
    };
    Ok(json!({ "program": program, "args": args }))
}

/// What a terminal on a Windows server runs.
enum WindowsTerminal {
    /// `binary` (the probe's path, a `.cmd` shim included: the arguments
    /// are the catalog's fixed words) with `args`.
    SignIn {
        binary: String,
        args: &'static [&'static str],
    },
    /// This PowerShell install command.
    Install(&'static str),
}

/// The PowerShell body of a terminal on a Windows server (staged after the
/// body prelude, `agent_run::stage_script`). A sign-in exits with the
/// CLI's status; an install says it's done and exits with its own status,
/// so a good one can check the server again by itself. Every value is
/// base64 ([`win::ps_str`]). None for a NUL in a value.
fn windows_terminal_body(command: &WindowsTerminal) -> Option<String> {
    match command {
        WindowsTerminal::SignIn { binary, args } => {
            let mut body = format!("& {}", win::ps_str(binary)?);
            for arg in *args {
                body.push(' ');
                body.push_str(&win::ps_str(arg)?);
            }
            body.push_str("\nFl-Done $LASTEXITCODE\n");
            Some(body)
        }
        WindowsTerminal::Install(install) => Some(format!(
            "$ErrorActionPreference='Continue'\n\
             $global:LASTEXITCODE=$null\n\
             . ([scriptblock]::Create({}))\n\
             $fl_ok=$?\n\
             if($null -ne $global:LASTEXITCODE){{$fl_ok=($global:LASTEXITCODE -eq 0)}}\n\
             $fl_out.WriteLine('')\n\
             $fl_out.WriteLine('Done. You can close this window.')\n\
             Fl-Done $(if($fl_ok){{0}}else{{1}})\n",
            win::ps_str(install)?
        )),
    }
}

/// An [`ApiError`] as the terminal route's status and message.
fn api_failure(e: ApiError) -> (StatusCode, String) {
    match e {
        ApiError::NotFound(m) => (StatusCode::NOT_FOUND, m),
        ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
        ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
        ApiError::Conflict(v) => (StatusCode::CONFLICT, v.to_string()),
        ApiError::Internal(m) => {
            tracing::error!(target: "fleet-backend", error = %m, "remote terminal failed (500)");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong.".into(),
            )
        }
    }
}

/// A server that couldn't be reached, as the terminal route's status and
/// the message the user is told (ssh's own output stays out of it).
fn remote_failure(e: RemoteError) -> (StatusCode, String) {
    (StatusCode::BAD_GATEWAY, e.to_string())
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

/// Also used by [`super::remote_live`]'s tests.
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::services::remote::model::{DefaultMode, Policy};
    use crate::test_support::{app_state, me};

    pub(in crate::routers) async fn read(resp: Response) -> (StatusCode, Value) {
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
    pub(in crate::routers) async fn saved(
        st: &AppState,
        user_id: &str,
        name: &str,
        host: &str,
    ) -> RemoteConnection {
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

    /// The state on a fake ssh whose questions go through its broker.
    #[cfg(unix)]
    pub(in crate::routers) fn use_fake_ssh(
        st: &mut AppState,
    ) -> crate::services::remote::testing::FakeSsh {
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
                Json(ListDirBody {
                    path: None,
                    drives: false,
                }),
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
                drives: false,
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
                drives: false,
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
}
