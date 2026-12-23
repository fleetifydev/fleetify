//! Terminals on a saved server, in a PTY (`shell::pty`): an agent's
//! sign-in or install there, or a plain shell. And, after a sign-in or a
//! sign-out, closing the servers of the account no longer signed in.

use serde_json::{json, Value};

use crate::shell::desktop_host::TauriHost;
use crate::shell::pty;

/// How long the backend may take to hand back the terminal's command: a
/// sign-in or an install connects first, and ssh may ask the user in the
/// app's sign-in dialog while it does.
const PREPARE_WAIT: std::time::Duration = std::time::Duration::from_secs(300);
/// How long the backend may take to close the previous account's servers:
/// the agents running there get 10 s to stop, each server's master a few
/// more to exit.
const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// After a sign-in or a sign-out: the backend closes the connections to
/// the servers of every account but the one signed in now, all of them
/// after a sign-out, and stops the agents running there (`POST
/// /api/internal/remote/signed-in`). Returns once they are closed.
pub(crate) async fn close_other_accounts_servers() {
    let Some(port) = crate::shell::backend_ready::bound_port() else {
        return;
    };
    let url = crate::shell::backend_ready::backend_url(port, "/api/internal/remote/signed-in");
    // The shell's own secret: the sidecars' one doesn't open this route.
    let secret = fleetify_backend::services::internal_auth::shell_secret();
    let sub = crate::shell::auth::get_user_id().await;
    // Never through a proxy (fleetify_core::loopback).
    let client = match fleetify_core::loopback::http_client_builder()
        .timeout(CLOSE_WAIT)
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            tracing::warn!(target: "fleet-shell", error = %e, "couldn't build the HTTP client");
            return;
        }
    };
    let sent = client
        .post(&url)
        .header("X-Fleet-Internal", secret)
        .json(&json!({ "sub": sub }))
        .send()
        .await;
    match sent {
        Ok(resp) if resp.status().is_success() => {}
        Ok(resp) => tracing::warn!(
            target: "fleet-shell",
            status = resp.status().as_u16(),
            "the backend didn't close the previous account's servers"
        ),
        Err(e) => tracing::warn!(
            target: "fleet-shell",
            error = %e,
            "couldn't ask the backend to close the previous account's servers"
        ),
    }
}

/// Opens a terminal on saved server `connection_id`: `purpose` is
/// `sign_in` or `install` (agent `provider_id`'s sign-in or install), or
/// `shell`. The backend builds the ssh argv (`POST
/// /api/internal/remote/terminal`), for the signed-in user only; the
/// renderer never passes one. `{ ok: true, pty_id }`, or
/// `{ ok: false, error }` with what the user is told.
#[tauri::command]
pub async fn remote_open_terminal(
    app: tauri::AppHandle,
    connection_id: String,
    purpose: String,
    provider_id: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
) -> Value {
    match open(app, connection_id, purpose, provider_id, cols, rows).await {
        Ok(id) => json!({ "ok": true, "pty_id": id }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

async fn open(
    app: tauri::AppHandle,
    connection_id: String,
    purpose: String,
    provider_id: Option<String>,
    cols: Option<u16>,
    rows: Option<u16>,
) -> Result<String, String> {
    if !matches!(purpose.as_str(), "sign_in" | "install" | "shell") {
        return Err("That isn't a terminal Fleetify opens on a server.".into());
    }
    let port = crate::shell::backend_ready::bound_port()
        .ok_or_else(|| "the app's backend isn't up yet".to_string())?;
    let url = crate::shell::backend_ready::backend_url(port, "/api/internal/remote/terminal");
    // The shell's own secret: the sidecars' one doesn't open this route.
    let secret = fleetify_backend::services::internal_auth::shell_secret();
    let sub = crate::shell::auth::get_user_id().await;
    // Never through a proxy (fleetify_core::loopback).
    let client = fleetify_core::loopback::http_client_builder()
        .timeout(PREPARE_WAIT)
        .build()
        .map_err(|e| format!("couldn't reach the app's backend ({e})"))?;
    let resp = client
        .post(&url)
        .header("X-Fleet-Internal", secret)
        .json(&json!({
            "sub": sub,
            "connection_id": connection_id,
            "purpose": purpose,
            "provider_id": provider_id,
        }))
        .send()
        .await
        .map_err(|e| format!("couldn't reach the app's backend ({e})"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(body
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("the app's backend answered {status}")));
    }
    let program = body
        .get("program")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "the app's backend gave no command".to_string())?
        .to_owned();
    let args: Vec<String> = body
        .get("args")
        .and_then(Value::as_array)
        .and_then(|args| {
            args.iter()
                .map(|a| a.as_str().map(str::to_owned))
                .collect::<Option<Vec<String>>>()
        })
        .ok_or_else(|| "the app's backend gave no command".to_string())?;
    pty::spawn_argv(
        TauriHost::events(app),
        program,
        args,
        None,
        None,
        cols,
        rows,
    )
}
