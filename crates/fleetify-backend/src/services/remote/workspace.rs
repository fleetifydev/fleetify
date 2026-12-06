//! The Files and Git panels' view of a server session's folder (spec §12).
//!
//! [`open`] resolves the server and folder a session runs in and takes a
//! lease only while its connection is already up: the panels never connect
//! and never ask the user anything. Each operation runs one script through
//! the exec primitive ([`exec`], [`write_remote`]), so a dropped request, a
//! timeout or a lost connection stops it on the server. Every path stays
//! inside the session's folder ([`inside`]) and reaches a script quoted and
//! absolute; file contents travel staged, never on a command line.
//!
//! The scripts are POSIX `sh`, built in private `posix_*` functions; a
//! Windows server is refused for now.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::errors::{stderr_tail, RemoteError};
use super::exec::{exec, write_remote, ExecInput, ExecLimits};
use super::manager::{Lease, RemoteManager};
use super::probe::Platform;
use super::run_target::SERVER_GONE;
use super::ssh_cmd::sh_quote;
use super::state::ConnState;
use super::store;
use crate::models::session::Session;
use crate::routers::workspace::{should_skip, MAX_EDIT_FILE_BYTES};
use crate::routers::{list_dir_script, parse_dir_listing};
use crate::services::exec_target::{ExecTarget, SSH_UNTIED};

/// What a Windows server is told until phase 6.
const WINDOWS_SERVER: &str = "Fleetify can't show files on Windows servers yet.";
/// The longest a folder listing may take, and the most of it kept.
const LIST_WAIT: Duration = Duration::from_secs(15);
const LIST_CAP: usize = 4 * 1024 * 1024;
/// The longest a file read may take.
const READ_WAIT: Duration = Duration::from_secs(120);
/// The most of a script's errors kept.
const ERRORS_CAP: usize = 16 * 1024;

/// The statuses [`ServerFiles::read_text`]'s script exits with.
const READ_MISSING: i32 = 93;
const READ_NOT_REGULAR: i32 = 92;
const READ_TOO_LARGE: i32 = 90;

/// Why a session's server can't answer the panels. `reason` is the code the
/// renderer keys on, `message` what the user is told.
#[derive(Debug)]
pub struct Refusal {
    pub reason: &'static str,
    pub message: String,
}

impl Refusal {
    fn new(reason: &'static str, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
        }
    }
}

/// A server session's folder, on a connection that was up when it was
/// opened. The lease keeps the connection from closing idle while a
/// request runs.
pub struct ServerFiles {
    mgr: Arc<RemoteManager>,
    lease: Lease,
    server: String,
    workdir: String,
}

/// The server and folder `session` runs in, on its live connection; a
/// refusal that says why not otherwise. Never connects or prompts.
pub async fn open(
    pool: &SqlitePool,
    mgr: &Arc<RemoteManager>,
    session: &Session,
) -> Result<ServerFiles, Refusal> {
    let ExecTarget::Ssh {
        connection_id,
        workdir,
    } = session.exec_target()
    else {
        return Err(Refusal::new("untied", SSH_UNTIED));
    };
    let conn = match store::get(pool, session.user_id.as_deref(), &connection_id).await {
        Ok(Some(conn)) => conn,
        Ok(None) => return Err(Refusal::new("server_missing", SERVER_GONE)),
        Err(e) => {
            tracing::debug!(
                session_id = %session.id,
                "remote files: the session's server is unreadable: {e}"
            );
            return Err(Refusal::new("server_missing", SERVER_GONE));
        }
    };
    let server = conn.name;
    let state = mgr.state(&conn.id).await;
    if !matches!(state, ConnState::Connected { .. }) {
        return Err(Refusal::new("not_connected", not_connected(&server, state)));
    }
    let Some(lease) = mgr.lease_connected(&conn.id).await else {
        return Err(Refusal::new(
            "not_connected",
            not_connected(&server, ConnState::Disconnected),
        ));
    };
    let windows = mgr
        .last_probe(&conn.id)
        .await
        .is_some_and(|probe| probe.platform == Platform::Windows);
    if windows {
        return Err(Refusal::new("windows_server", WINDOWS_SERVER));
    }
    let workdir = match workdir.trim_end_matches('/') {
        "" => "/".to_string(),
        trimmed => trimmed.to_string(),
    };
    Ok(ServerFiles {
        mgr: Arc::clone(mgr),
        lease,
        server,
        workdir,
    })
}

/// What a connection in `state` (anything but connected) is told.
fn not_connected(server: &str, state: ConnState) -> String {
    match state {
        ConnState::Connecting => format!("Connecting to {server}…"),
        ConnState::NeedsYou { .. } => format!("{server} needs you to sign in to the server."),
        ConnState::Error { message, .. } => message,
        ConnState::Disconnected | ConnState::Connected { .. } => {
            format!("Not connected to {server}.")
        }
    }
}

/// `path` as an absolute path inside `workdir` (itself absolute), or none
/// when it isn't inside. An absolute `path` must be `workdir` or below it,
/// a relative one is taken from `workdir`; `.` segments and repeated
/// slashes go, and any `..` segment or NUL refuses. Symlinks inside the
/// folder are followed where the path is used, as on this machine.
pub fn inside(workdir: &str, path: &str) -> Option<String> {
    if !workdir.starts_with('/') || workdir.contains('\0') || path.contains('\0') {
        return None;
    }
    let base = segments(workdir)?;
    let full = if path.starts_with('/') {
        let full = segments(path)?;
        if full.len() < base.len() || full[..base.len()] != base[..] {
            return None;
        }
        full
    } else {
        let mut full = base;
        full.extend(segments(path)?);
        full
    };
    Some(format!("/{}", full.join("/")))
}

/// The segments of `path` without empty and `.` ones; none with a `..`.
fn segments(path: &str) -> Option<Vec<&str>> {
    let mut out = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => return None,
            segment => out.push(segment),
        }
    }
    Some(out)
}

/// `name` in the folder `dir`, without a doubled `/` at the root.
fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

impl ServerFiles {
    /// The connection's name, as the user knows the server.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// The session's folder on the server, absolute, without a trailing `/`
    /// (unless it is `/`).
    pub fn workdir(&self) -> &str {
        &self.workdir
    }

    /// What a path outside the session's folder is told.
    fn outside(&self) -> String {
        format!(
            "That path is outside this session's folder on {}.",
            self.server
        )
    }

    /// The folder `path`'s entries, as the local `/fs/dir` lists them:
    /// `{name, path, type}`, folders first, by name. A folder that can't
    /// be opened (or is outside) lists nothing; `Err` only when the call to
    /// the server failed.
    pub async fn list(&self, path: &str) -> Result<Vec<Value>, RemoteError> {
        let Some(dir) = inside(&self.workdir, path) else {
            return Ok(Vec::new());
        };
        let Some(entries) = self.posix_list(&dir).await? else {
            return Ok(Vec::new());
        };
        Ok(entries
            .into_iter()
            .filter_map(|entry| {
                let name = entry.get("name")?.as_str()?;
                if should_skip(name) {
                    return None;
                }
                Some(json!({
                    "name": name,
                    "path": join(&dir, name),
                    "type": entry.get("type").cloned().unwrap_or(Value::Null),
                }))
            })
            .collect())
    }

    /// The entries of the folder `dir` (absolute), as [`parse_dir_listing`]
    /// gives them; none when it can't be opened or the listing took too
    /// long.
    async fn posix_list(&self, dir: &str) -> Result<Option<Vec<Value>>, RemoteError> {
        let body = list_dir_script(&sh_quote(dir));
        let limits = ExecLimits {
            timeout: LIST_WAIT,
            max_stdout: LIST_CAP,
            max_stderr: ERRORS_CAP,
        };
        let out = exec(&self.mgr, &self.lease, &body, ExecInput::None, limits).await?;
        if out.timed_out || out.status != Some(0) {
            return Ok(None);
        }
        Ok(Some(parse_dir_listing(&String::from_utf8_lossy(
            &out.stdout,
        ))))
    }

    /// The text of the file at `path`, at most [`MAX_EDIT_FILE_BYTES`], or
    /// what the editor shows instead. Only regular files are opened: a FIFO
    /// or a device would block or never end.
    pub async fn read_text(&self, path: &str) -> Result<String, String> {
        let Some(file) = inside(&self.workdir, path) else {
            return Err(self.outside());
        };
        let body = posix_read(&file);
        let limits = ExecLimits {
            timeout: READ_WAIT,
            max_stdout: MAX_EDIT_FILE_BYTES as usize,
            max_stderr: ERRORS_CAP,
        };
        let out = exec(&self.mgr, &self.lease, &body, ExecInput::None, limits)
            .await
            .map_err(|e| e.to_string())?;
        if out.timed_out {
            return Err(format!(
                "Reading the file on {} took too long, so it was stopped.",
                self.server
            ));
        }
        let too_large = || {
            format!(
                "File is too large to open here (over {} MB)",
                MAX_EDIT_FILE_BYTES / (1024 * 1024)
            )
        };
        match out.status {
            Some(READ_MISSING) => Err("No such file or directory".into()),
            Some(READ_NOT_REGULAR) => Err("Not a regular file".into()),
            Some(READ_TOO_LARGE) => Err(too_large()),
            _ if out.stdout_dropped > 0 => Err(too_large()),
            Some(0) => String::from_utf8(out.stdout)
                .map_err(|_| "stream did not contain valid UTF-8".to_string()),
            _ => {
                let tail = stderr_tail(&String::from_utf8_lossy(&out.stderr));
                if tail.is_empty() {
                    // Never an empty error: the editor would take it for
                    // an empty file, and a save would overwrite the file.
                    Err(format!("Couldn't read the file on {}.", self.server))
                } else {
                    Err(tail)
                }
            }
        }
    }

    /// Writes `content` to the file at `path`, through the primitive's
    /// staged transfer: the contents never ride a command line.
    pub async fn write_text(&self, path: &str, content: &str) -> Result<(), String> {
        let Some(file) = inside(&self.workdir, path) else {
            return Err(self.outside());
        };
        write_remote(&self.mgr, &self.lease, &file, content.as_bytes())
            .await
            .map_err(|e| e.to_string())
    }
}

/// The script that prints the regular file `file` (absolute) when it is at
/// most [`MAX_EDIT_FILE_BYTES`]. `[ -f ]` comes before anything opens it.
fn posix_read(file: &str) -> String {
    format!(
        r#"f={file}
[ -e "$f" ] || exit {READ_MISSING}
[ -f "$f" ] || exit {READ_NOT_REGULAR}
s=$(wc -c < "$f") || exit 1
s=$(echo $s)
case $s in ''|*[!0-9]*) ;; *) [ "$s" -le {cap} ] || exit {READ_TOO_LARGE} ;; esac
exec cat < "$f"
"#,
        file = sh_quote(file),
        cap = MAX_EDIT_FILE_BYTES,
    )
}
