//! Writing where a session runs on a server (spec §9.3): checking the
//! server and folder a create or a move names, the display marker a server
//! session's `project_path` holds, and keeping the sessions on a server in
//! step when the server's name or policy changes.

use sqlx::SqlitePool;

use super::model::{is_absolute_remote_path, RemoteConnection};
use super::policy::{cap_mode, cap_sandbox};
use super::probe::{Platform, ProbeResult};
use super::store;
use super::win::paths::{is_drive_path, normalize_dir};

/// What a session naming a server that isn't saved is told.
pub const SERVER_GONE: &str =
    "That server isn't saved any more. Pick it again from the source menu.";
/// What a move or create of the Fleet session onto a server is told.
pub const FLEET_HERE: &str = "The Fleet session runs on this machine.";
/// What a bare folder change on a session that stays on its server is told.
pub const STAYS_ON_SERVER: &str = "This session runs on a server. Pick a folder there from the Remote tab, or a folder on this machine from the Local tab.";
/// What a move off a server that names no folder on this machine is told.
pub const PICK_LOCAL_FOLDER: &str = "Pick a folder on this machine to run this session here.";
/// What a folder that isn't absolute on the server is told.
const NOT_ABSOLUTE: &str = "Use an absolute folder path on the server.";
/// What a session that would run on a server is told on a Windows client:
/// no masters on Windows, so no forward.
pub const CLIENT_UNSUPPORTED: &str = "Running agents on a server needs Fleetify on macOS or Linux \
     for now. On Windows, attach the server to a session instead.";

/// The server and folder a session runs in, checked.
#[derive(Clone, Debug)]
pub struct RunTarget {
    pub connection: RemoteConnection,
    pub workdir: String,
}

/// Why a target can't be written.
#[derive(Debug)]
pub enum RunTargetError {
    /// What the user is told.
    Invalid(String),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for RunTargetError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

/// What a folder on Windows server `server` that isn't a drive path is
/// told.
pub fn drive_folder_message(server: &str) -> String {
    format!("Use a folder path with a drive letter on {server}, such as C:\\work\\app.")
}

/// What a session that already runs on `server` is told when it attaches
/// that server too.
pub fn own_server_message(server: &str) -> String {
    format!("This session already runs on {server}.")
}

/// Checks the target a create or a move names: `connection_id` is one of
/// `user_id`'s servers and `workdir` is absolute there. On a server whose
/// last probe found Windows, the folder must be a drive path, and it is
/// kept with backslashes. Whether the folder exists is checked at the
/// first turn.
pub async fn resolve_for_write(
    pool: &SqlitePool,
    user_id: Option<&str>,
    connection_id: &str,
    workdir: &str,
    last_probe: Option<&ProbeResult>,
) -> Result<RunTarget, RunTargetError> {
    let workdir = workdir.trim();
    if !is_absolute_remote_path(workdir) || workdir.contains('\0') {
        return Err(RunTargetError::Invalid(NOT_ABSOLUTE.into()));
    }
    let Some(connection) = store::get(pool, user_id, connection_id).await? else {
        return Err(RunTargetError::Invalid(SERVER_GONE.into()));
    };
    let workdir = if last_probe.is_some_and(|p| p.platform == Platform::Windows) {
        if !is_drive_path(workdir) {
            return Err(RunTargetError::Invalid(drive_folder_message(
                &connection.name,
            )));
        }
        normalize_dir(workdir)
    } else {
        workdir.to_string()
    };
    Ok(RunTarget {
        connection,
        workdir,
    })
}

/// The `project_path` of a session that runs on server `name`, in
/// `workdir`: `ssh://<name><workdir>`. Shown, never run.
pub fn display_marker(name: &str, workdir: &str) -> String {
    format!("ssh://{name}{workdir}")
}

/// Caps the mode and sandbox of every session that runs on `connection`
/// to its policy; only the rows that change are written. Returns how many
/// did.
pub async fn reclamp_sessions(
    pool: &SqlitePool,
    connection: &RemoteConnection,
) -> sqlx::Result<u64> {
    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, tool, permission_mode, sandbox FROM sessions \
         WHERE remote_connection_id = ? AND exec_mode = 'ssh'",
    )
    .bind(&connection.id)
    .fetch_all(pool)
    .await?;
    let mut changed = 0;
    for (id, tool, mode, sandbox) in rows {
        let new_mode = cap_mode(connection.policy, &tool, &mode);
        let new_sandbox = cap_sandbox(connection.policy, sandbox.as_deref());
        if new_mode.is_none() && new_sandbox.is_none() {
            continue;
        }
        changed += sqlx::query("UPDATE sessions SET permission_mode = ?, sandbox = ? WHERE id = ?")
            .bind(new_mode.unwrap_or(mode.as_str()))
            .bind(new_sandbox.unwrap_or(sandbox.as_deref()))
            .bind(&id)
            .execute(pool)
            .await?
            .rows_affected();
    }
    Ok(changed)
}

/// Gives every session that runs on `connection_id` the display marker of
/// the server's new `name`. Returns how many rows changed.
pub async fn rename_markers(
    pool: &SqlitePool,
    connection_id: &str,
    name: &str,
) -> sqlx::Result<u64> {
    Ok(sqlx::query(
        "UPDATE sessions SET project_path = 'ssh://' || ? || remote_workdir \
         WHERE remote_connection_id = ? AND exec_mode = 'ssh' AND remote_workdir IS NOT NULL",
    )
    .bind(name)
    .bind(connection_id)
    .execute(pool)
    .await?
    .rows_affected())
}
