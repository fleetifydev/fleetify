//! Terminals on a saved server ([`fleetify_host::servers`]).

pub(crate) use fleetify_host::servers::close_other_accounts_servers;
use serde_json::{json, Value};

use crate::shell::desktop_host::TauriHost;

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
    let opened = fleetify_host::servers::open_terminal(
        TauriHost::events(app),
        connection_id,
        purpose,
        provider_id,
        cols,
        rows,
    );
    match opened.await {
        Ok(id) => json!({ "ok": true, "pty_id": id }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}
