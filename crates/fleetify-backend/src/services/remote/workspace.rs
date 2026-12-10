//! The Files and Git panels' view of a server session's folder (spec §12).
//!
//! [`open`] resolves the server and folder a session runs in and takes a
//! lease only while its connection is already up: the panels never connect
//! and never ask the user anything. Each operation runs one script through
//! the exec primitive ([`exec`], [`write_remote_if`]), so a dropped request, a
//! timeout or a lost connection stops it on the server. Every path stays
//! inside the session's folder ([`inside`]) and reaches a script quoted and
//! absolute; file contents travel staged, never on a command line.
//!
//! The scripts are POSIX `sh`, built in private `posix_*` functions here.
//! Windows servers get PowerShell siblings ([`win::files`]), picked by the
//! shell [`open`] found: a server whose probe couldn't tell is POSIX.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use fleetify_core::git::{
    invocation, is_valid_branch_name, overrides_from_listing, reads_config_first, Override,
    Profile, CONFIG_PATTERN,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::errors::{stderr_tail, RemoteError};
use super::exec::{exec, exec_windows, write_remote_if, ExecInput, ExecLimits, ExecOutput};
use super::manager::{Lease, RemoteManager};
use super::platform::{shell_from, shell_of, Shell};
use super::run_target::SERVER_GONE;
use super::ssh_cmd::sh_quote;
use super::state::ConnState;
use super::store;
use super::win;
use crate::models::session::Session;
use crate::routers::workspace::{
    joined_diffs, parse_grep, parse_oneline_log, parse_porcelain_z, score_hit,
    search_should_skip_top_level, should_skip, take_ranked, untracked_diff, untracked_files,
    GitStatusLists, Ranked, MAX_EDIT_FILE_BYTES, SEARCH_SKIP_DIRS, UNTRACKED_DIFF_BYTES,
    UNTRACKED_FILE_BYTES, UNTRACKED_SHOWN,
};
use crate::routers::{list_dir_script, parse_dir_listing};
use crate::services::exec_target::{ExecTarget, SSH_UNTIED};

/// The longest a folder listing may take, and the most of it kept.
const LIST_WAIT: Duration = Duration::from_secs(15);
const LIST_CAP: usize = 4 * 1024 * 1024;
/// The longest a file read may take.
const READ_WAIT: Duration = Duration::from_secs(120);
/// The most of a script's errors kept.
const ERRORS_CAP: usize = 16 * 1024;

/// The longest one git script may take, and the most of its output kept.
const GIT_WAIT: Duration = Duration::from_secs(30);
const GIT_CAP: usize = 16 * 1024 * 1024;
/// What the Diff pane keys its empty state on.
const NOT_A_REPO: &str = "Not a git repository";
/// How many untracked files one script reads: each is a git call in it.
const UNTRACKED_PER_SCRIPT: usize = 25;
/// The status a git script exits with when its folder isn't one.
const NO_FOLDER: i32 = win::files::NO_FOLDER;
/// The candidates for the base branch after `origin/HEAD`, with the names
/// of the sections that look each up here and on `origin`.
const BASE_CANDIDATES: &[(&str, &str, &str)] = &[
    ("main", "h_main", "o_main"),
    ("master", "h_master", "o_master"),
    ("develop", "h_develop", "o_develop"),
];

/// The `@` search's walk of a folder: the longest it may take, the most of
/// it kept, the most entries it lists, and how long and how many walks are
/// reused.
const WALK_WAIT: Duration = Duration::from_secs(15);
const WALK_CAP: usize = 4 * 1024 * 1024;
const WALK_BUDGET: usize = 20_000;
const WALK_TTL: Duration = Duration::from_secs(30);
const WALKS_KEPT: usize = 16;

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
    /// What the server's scripts are written for.
    shell: Shell,
    /// The server's `git.exe`, from its probe: Windows only.
    git: Option<String>,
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
    let probe = mgr.last_probe(&conn.id).await;
    // Before the first probe, the shell's ping tells; a ping that fails
    // leaves POSIX, whose call then says why.
    let shell = match &probe {
        Some(probe) => shell_from(probe),
        None => shell_of(mgr, &lease).await.unwrap_or(Shell::Posix),
    };
    let (workdir, git) = match shell {
        Shell::Posix => {
            let workdir = match workdir.trim_end_matches('/') {
                "" => "/".to_string(),
                trimmed => trimmed.to_string(),
            };
            (workdir, None)
        }
        Shell::Windows(_) => (
            win::paths::normalize_dir(&workdir),
            probe.and_then(|probe| probe.windows).and_then(|w| w.git),
        ),
    };
    Ok(ServerFiles {
        mgr: Arc::clone(mgr),
        lease,
        server,
        workdir,
        shell,
        git,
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

    /// `path` inside the folder `base` (absolute), by the server's path
    /// rules: [`inside`], or [`win::paths::inside`] on Windows.
    fn within(&self, base: &str, path: &str) -> Option<String> {
        match self.shell {
            Shell::Posix => inside(base, path),
            Shell::Windows(_) => win::paths::inside(base, path),
        }
    }

    /// `name` in the folder `dir`, by the server's path rules.
    fn join_in(&self, dir: &str, name: &str) -> String {
        match self.shell {
            Shell::Posix => join(dir, name),
            Shell::Windows(_) => win::paths::join(dir, name),
        }
    }

    /// Runs `body`, written for the server's shell, through the exec
    /// primitive within `limits`.
    async fn run(&self, body: &str, limits: ExecLimits) -> Result<ExecOutput, RemoteError> {
        match self.shell {
            Shell::Posix => exec(&self.mgr, &self.lease, body, ExecInput::None, limits).await,
            Shell::Windows(_) => {
                exec_windows(&self.mgr, &self.lease, body, ExecInput::None, limits).await
            }
        }
    }

    /// The folder `path`'s entries, as the local `/fs/dir` lists them:
    /// `{name, path, type}`, folders first, by name. A folder that can't
    /// be opened (or is outside) lists nothing; `Err` only when the call to
    /// the server failed.
    pub async fn list(&self, path: &str) -> Result<Vec<Value>, RemoteError> {
        let Some(dir) = self.within(&self.workdir, path) else {
            return Ok(Vec::new());
        };
        let Some(entries) = self.dir_entries(&dir).await? else {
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
                    "path": self.join_in(&dir, name),
                    "type": entry.get("type").cloned().unwrap_or(Value::Null),
                }))
            })
            .collect())
    }

    /// The entries of the folder `dir` (absolute), as [`parse_dir_listing`]
    /// gives them; none when it can't be opened or the listing took too
    /// long.
    async fn dir_entries(&self, dir: &str) -> Result<Option<Vec<Value>>, RemoteError> {
        let body = match self.shell {
            Shell::Posix => list_dir_script(&sh_quote(dir)),
            Shell::Windows(_) => match win::files::list(dir) {
                Some(body) => body,
                None => return Ok(None),
            },
        };
        let limits = ExecLimits {
            timeout: LIST_WAIT,
            max_stdout: LIST_CAP,
            max_stderr: ERRORS_CAP,
        };
        let out = self.run(&body, limits).await?;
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
        let Some(file) = self.within(&self.workdir, path) else {
            return Err(self.outside());
        };
        let body = match self.shell {
            Shell::Posix => posix_read(&file),
            Shell::Windows(_) => {
                win::files::read(&file, MAX_EDIT_FILE_BYTES).ok_or_else(|| self.outside())?
            }
        };
        let limits = ExecLimits {
            timeout: READ_WAIT,
            max_stdout: MAX_EDIT_FILE_BYTES as usize,
            max_stderr: ERRORS_CAP,
        };
        let out = self.run(&body, limits).await.map_err(|e| e.to_string())?;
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
    /// staged transfer: the contents never ride a command line. On a POSIX
    /// server, not through a link that leads out of the session's folder.
    pub async fn write_text(&self, path: &str, content: &str) -> Result<(), String> {
        let Some(file) = self.within(&self.workdir, path) else {
            return Err(self.outside());
        };
        let guard = posix_target_inside(
            &self.workdir,
            &file,
            &self.linked_out(),
            &self.folder_gone(),
        );
        write_remote_if(&self.mgr, &self.lease, &file, content.as_bytes(), &guard)
            .await
            .map_err(|e| e.to_string())
    }

    /// What a file action or a save says when the session's folder isn't
    /// there (any more), or can't be entered.
    fn folder_gone(&self) -> String {
        format!(
            "This session's folder isn't on {} any more, or can't be opened.",
            self.server
        )
    }

    /// Why a path that a link takes out of the session's folder is refused.
    fn linked_out(&self) -> String {
        format!(
            "That path leads outside this session's folder on {} through a link.",
            self.server
        )
    }
}

/// How long a file action (create, delete, rename) may take: a delete of
/// a big tree (`node_modules`) takes a while.
const ACTION_WAIT: Duration = Duration::from_secs(120);

impl ServerFiles {
    /// Whether `path` (inside the folder, normalized) is the session's
    /// folder itself, which the Files pane's actions leave alone.
    fn is_root(&self, path: &str) -> bool {
        match self.shell {
            Shell::Posix => path == self.workdir,
            Shell::Windows(_) => path.eq_ignore_ascii_case(&self.workdir),
        }
    }

    /// Creates an empty file at `path`, or the folder `path` (`is_dir`),
    /// with the folders above it, inside the session's folder. Nothing
    /// that is there already is overwritten.
    pub async fn create(&self, path: &str, is_dir: bool) -> Result<(), String> {
        let Some(target) = self.within(&self.workdir, path) else {
            return Err(self.outside());
        };
        let body = match self.shell {
            Shell::Posix => posix_create(&self.workdir, &target, is_dir),
            Shell::Windows(_) => {
                win::files::create(&target, is_dir).ok_or_else(|| self.outside())?
            }
        };
        self.act(&body).await
    }

    /// Deletes the file, or the folder with everything in it, at `path`
    /// inside the session's folder; never the folder itself. A link goes
    /// alone, never what it points at.
    pub async fn delete(&self, path: &str) -> Result<(), String> {
        let Some(target) = self.within(&self.workdir, path) else {
            return Err(self.outside());
        };
        if self.is_root(&target) {
            return Err("That's this session's folder, which can't be deleted here.".into());
        }
        let body = match self.shell {
            Shell::Posix => posix_delete(&self.workdir, &target),
            Shell::Windows(_) => win::files::delete(&target).ok_or_else(|| self.outside())?,
        };
        self.act(&body).await
    }

    /// Renames `from` to `to`, both inside the session's folder (never the
    /// folder itself), making the folders above `to`. A name that is taken
    /// is refused, so nothing is overwritten.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        let (Some(source), Some(target)) = (
            self.within(&self.workdir, from),
            self.within(&self.workdir, to),
        ) else {
            return Err(self.outside());
        };
        if self.is_root(&source) || self.is_root(&target) {
            return Err("That's this session's folder, which can't be renamed here.".into());
        }
        let body = match self.shell {
            Shell::Posix => posix_rename(&self.workdir, &source, &target),
            Shell::Windows(_) => {
                win::files::rename(&source, &target).ok_or_else(|| self.outside())?
            }
        };
        self.act(&body).await
    }

    /// Runs a file action's `body`: the user's words for what went wrong
    /// when it didn't work.
    async fn act(&self, body: &str) -> Result<(), String> {
        let limits = ExecLimits {
            timeout: ACTION_WAIT,
            max_stdout: ERRORS_CAP,
            max_stderr: ERRORS_CAP,
        };
        let out = self.run(body, limits).await.map_err(|e| e.to_string())?;
        if out.timed_out {
            return Err(format!(
                "That took too long on {}, so it was stopped.",
                self.server
            ));
        }
        match out.status {
            Some(0) => Ok(()),
            Some(win::files::MISSING) => Err("No such file or directory".into()),
            Some(win::files::TAKEN) => Err("Something with that name is already there.".into()),
            Some(LINKED_OUT) => Err(self.linked_out()),
            Some(NO_FOLDER) => Err(self.folder_gone()),
            _ => {
                let tail = stderr_tail(&String::from_utf8_lossy(&out.stderr));
                Err(if tail.is_empty() {
                    format!("That didn't work on {}.", self.server)
                } else {
                    tail
                })
            }
        }
    }
}

/// The status a POSIX file action exits with when the folder it acts in
/// lies outside the session's folder once links are followed.
const LINKED_OUT: i32 = 96;

/// Shell lines that exit [`LINKED_OUT`] unless the folder holding `path`
/// (its deepest existing ancestor, for one not made yet) is inside `root`
/// once links are followed (`pwd -P`). The entry itself isn't resolved: a
/// link is acted on, never what it points at, as on this machine.
fn posix_inside(root: &str, path: &str) -> String {
    format!(
        "fl_p={}\n{}",
        sh_quote(posix_parent(path)),
        posix_folder_inside(
            root,
            &format!("exit {LINKED_OUT}"),
            &format!("exit {NO_FOLDER}")
        )
    )
}

/// [`posix_inside`] for a write to the file `path`, which goes through a
/// link to what it points at: that file's folder must be inside `root` too.
/// Refuses with `why` on stderr, or with `gone` when `root` isn't there.
fn posix_target_inside(root: &str, path: &str, why: &str, gone: &str) -> String {
    let say = |why: &str, status: i32| {
        format!("{{ printf '%s\\n' {} >&2; exit {status}; }}", sh_quote(why))
    };
    let refuse = say(why, LINKED_OUT);
    format!(
        "fl_f={}\nfl_n=0\n\
         while [ -L \"$fl_f\" ]; do\n\
         fl_n=$((fl_n + 1)); [ \"$fl_n\" -le 40 ] || {refuse}\n\
         fl_t=$(readlink -- \"$fl_f\") || {refuse}\n\
         case $fl_t in /*) fl_f=$fl_t ;; *) fl_f=$(dirname -- \"$fl_f\")/$fl_t ;; esac\n\
         done\n\
         fl_p=$(dirname -- \"$fl_f\")\n{}",
        sh_quote(path),
        posix_folder_inside(root, &refuse, &say(gone, NO_FOLDER))
    )
}

/// Shell lines that run `refuse` unless the folder `$fl_p` (its deepest
/// existing ancestor) is inside `root` once links are followed, and `gone`
/// when `root` can't be entered.
fn posix_folder_inside(root: &str, refuse: &str, gone: &str) -> String {
    format!(
        "fl_root=$(cd -P -- {} 2>/dev/null && pwd -P) || {gone}\n\
         while [ ! -d \"$fl_p\" ]; do fl_p=$(dirname -- \"$fl_p\"); done\n\
         fl_dir=$(cd -P -- \"$fl_p\" 2>/dev/null && pwd -P) || {refuse}\n\
         if [ \"$fl_root\" != / ]; then\n\
         case \"$fl_dir/\" in \"$fl_root\"/*) ;; *) {refuse} ;; esac\n\
         fi\n",
        sh_quote(root),
    )
}

/// The folder holding the absolute POSIX path `path`.
fn posix_parent(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some(("", _)) | None => "/",
        Some((parent, _)) => parent,
    }
}

/// The script that creates the folder `path` (with its parents), or an
/// empty file there with the folders above it: exit 95 when anything is
/// there already. `set -C` makes the file's `>` refuse one that appeared
/// in between rather than empty it.
fn posix_create(root: &str, path: &str, is_dir: bool) -> String {
    let p = sh_quote(path);
    let inside = posix_inside(root, path);
    let taken = format!(
        "if [ -e {p} ] || [ -L {p} ]; then exit {}; fi\n",
        win::files::TAKEN
    );
    if is_dir {
        format!("{inside}{taken}mkdir -p -- {p}\n")
    } else {
        format!(
            "{inside}{taken}mkdir -p -- {} || exit 1\n(set -C; : > {p})\n",
            sh_quote(posix_parent(path))
        )
    }
}

/// The script that deletes the file, link or folder (with everything in
/// it) at `path`: exit 93 when nothing is there. `rm -rf` removes a link,
/// never what it points at.
fn posix_delete(root: &str, path: &str) -> String {
    let p = sh_quote(path);
    format!(
        "{}if [ ! -e {p} ] && [ ! -L {p} ]; then exit {}; fi\nrm -rf -- {p}\n",
        posix_inside(root, path),
        win::files::MISSING
    )
}

/// The script that renames `from` to `to`, making the folders above `to`:
/// exit 93 when `from` isn't there, 95 when `to` is (so `mv` never moves
/// into a folder of that name, or overwrites a file).
fn posix_rename(root: &str, from: &str, to: &str) -> String {
    let (a, b) = (sh_quote(from), sh_quote(to));
    format!(
        "{}{}if [ ! -e {a} ] && [ ! -L {a} ]; then exit {}; fi\n\
         if [ -e {b} ] || [ -L {b} ]; then exit {}; fi\n\
         mkdir -p -- {} || exit 1\nmv -- {a} {b}\n",
        posix_inside(root, from),
        posix_inside(root, to),
        win::files::MISSING,
        win::files::TAKEN,
        sh_quote(posix_parent(to))
    )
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

/// The sections of a [`sections_script`] run, by name: each line's exit
/// status and output.
type Sections = HashMap<String, (i32, Vec<u8>)>;

// ── Git ──────────────────────────────────────────────────────────
// As hardened as git here: every call is rendered from the same
// `invocation` settings `fleetify_core::git::tokio_command` applies, after
// a read of the repository's own config whose overrides neutralise what
// it names. A config that can't be read stops the call. The decisions
// (base branch, auto scope, untracked files) mirror the local `git_diff`.
impl ServerFiles {
    /// The Git panel's status of the repository at `path`, in the local
    /// `/fs/git` shape; `{error}` when it can't be had.
    pub async fn git_status(&self, path: &str) -> Value {
        self.try_git_status(path)
            .await
            .unwrap_or_else(|error| json!({ "error": error }))
    }

    /// The diff of the repository at `path` (of `file` in it, when given)
    /// for `scope` (`working`, `branch` or `auto`), in the local
    /// `/fs/git/diff` shape; `{error}` when it can't be had.
    pub async fn git_diff(&self, path: &str, file: Option<&str>, scope: &str) -> Value {
        self.try_git_diff(path, file, scope)
            .await
            .unwrap_or_else(|error| json!({ "error": error }))
    }

    async fn try_git_status(&self, path: &str) -> Result<Value, String> {
        let dir = self
            .within(&self.workdir, path)
            .ok_or_else(|| self.outside())?;
        let overrides = self.repo_overrides(&dir).await?;
        let git = |args: &[&str]| self.git_in(&dir, args, &overrides);
        let lines = [
            ("branch", git(&["rev-parse", "--abbrev-ref", "HEAD"])?),
            ("status", git(&["status", "--porcelain", "-z"])?),
            ("log", git(&["log", "--oneline", "-8"])?),
            ("stat", git(&["diff", "--stat"])?),
        ];
        let sections = self.run_sections(&dir, &lines).await?;
        let branch = text(&sections, "branch");
        let branch = branch.trim();
        if branch.is_empty() {
            return Err(NOT_A_REPO.into());
        }
        // Untrimmed: a porcelain status line starts with a meaningful space.
        let GitStatusLists {
            staged,
            modified,
            untracked,
        } = parse_porcelain_z(&text(&sections, "status"));
        let commits = parse_oneline_log(&text(&sections, "log"));
        Ok(json!({
            "branch": branch,
            "staged": staged,
            "modified": modified,
            "untracked": untracked,
            "commits": commits,
            "diff_stat": text(&sections, "stat").trim(),
        }))
    }

    async fn try_git_diff(
        &self,
        path: &str,
        file: Option<&str>,
        scope: &str,
    ) -> Result<Value, String> {
        let dir = self
            .within(&self.workdir, path)
            .ok_or_else(|| self.outside())?;
        // The file as an absolute path, and relative to `dir` for git,
        // after `--`.
        let target = match file {
            Some(f) => {
                let abs = self.within(&dir, f).ok_or_else(|| self.outside())?;
                let rel = match self.shell {
                    Shell::Posix => relative_to(&dir, &abs),
                    Shell::Windows(_) => win::paths::relative_to(&dir, &abs),
                };
                Some((f, abs, rel))
            }
            None => None,
        };
        let rel = target.as_ref().map(|(_, _, rel)| rel.as_str());
        let overrides = self.repo_overrides(&dir).await?;
        let git = |args: &[&str]| self.git_in(&dir, args, &overrides);

        // A: what every answer needs, and what picks the base branch.
        let mut lines = vec![("repo", git(&["rev-parse", "--is-inside-work-tree"])?)];
        if let Some(rel) = rel {
            lines.push(("untracked", git(&["status", "--porcelain", "--", rel])?));
        }
        lines.push((
            "working",
            git(&with_file(
                &["-c", "core.quotePath=false", "diff", "HEAD", "--no-color"],
                rel,
            ))?,
        ));
        lines.push((
            "plain",
            git(&with_file(
                &["-c", "core.quotePath=false", "diff", "--no-color"],
                rel,
            ))?,
        ));
        // The folder's new files: `git diff` leaves them out.
        let with_new_files = rel.is_none() && scope != "branch";
        if with_new_files {
            lines.push((
                "others",
                git(&["ls-files", "--others", "--exclude-standard", "-z"])?,
            ));
        }
        lines.push((
            "origin",
            git(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])?,
        ));
        for (candidate, here, origin) in BASE_CANDIDATES {
            let local_ref = format!("refs/heads/{candidate}");
            let origin_ref = format!("refs/remotes/origin/{candidate}");
            lines.push((here, git(&["rev-parse", "--verify", &local_ref])?));
            lines.push((origin, git(&["rev-parse", "--verify", &origin_ref])?));
        }
        let a = self.run_sections(&dir, &lines).await?;
        if status(&a, "repo") != 0 {
            return Err(NOT_A_REPO.into());
        }

        // An untracked file: all of it added.
        if let Some((f, abs, _)) = &target {
            if text(&a, "untracked").trim_start().starts_with("??") {
                let body = self.read_text(abs).await.unwrap_or_default();
                return Ok(json!({ "diff": untracked_diff(f, &body), "untracked": true }));
            }
        }

        let working = {
            let out = text(&a, "working");
            if status(&a, "working") != 0 && out.is_empty() {
                text(&a, "plain")
            } else {
                out
            }
        };
        let (new_files, new_left) = if with_new_files {
            self.untracked_diffs(&dir, &overrides, &text(&a, "others"))
                .await
        } else {
            Default::default()
        };
        let base = base_branch(&a);
        let unchanged = |base: &Value| json!({ "diff": "", "scope": "empty", "baseBranch": base, "untracked": false });

        match scope {
            "working" => {
                let out = joined_diffs(&working, &new_files);
                let label = if out.is_empty() { "empty" } else { "working" };
                Ok(
                    json!({ "diff": out, "scope": label, "baseBranch": Value::Null, "untracked": false, "untrackedLeft": new_left }),
                )
            }
            "branch" => {
                let Some(base) = base else {
                    let mut answer = unchanged(&Value::Null);
                    answer["note"] = json!("no base branch");
                    return Ok(answer);
                };
                let spec = format!("{base}...HEAD");
                let lines = [(
                    "branch",
                    git(&with_file(
                        &["-c", "core.quotePath=false", "diff", &spec, "--no-color"],
                        rel,
                    ))?,
                )];
                let b = self.run_sections(&dir, &lines).await?;
                let out = text(&b, "branch");
                let label = if out.is_empty() { "empty" } else { "branch" };
                Ok(json!({ "diff": out, "scope": label, "baseBranch": base, "untracked": false }))
            }
            _ => {
                if !working.is_empty() {
                    return Ok(
                        json!({ "diff": joined_diffs(&working, &new_files), "scope": "working", "baseBranch": Value::Null, "untracked": false, "untrackedLeft": new_left }),
                    );
                }
                // Only new files, if anything, is uncommitted: a branch that
                // is ahead shows its commits too.
                let only_new = |base: &Value| {
                    if new_files.is_empty() {
                        unchanged(base)
                    } else {
                        json!({ "diff": new_files, "scope": "working", "baseBranch": base, "untracked": false, "untrackedLeft": new_left })
                    }
                };
                let Some(base) = base else {
                    return Ok(only_new(&Value::Null));
                };
                let ahead_spec = format!("{base}..HEAD");
                let spec = format!("{base}...HEAD");
                let lines = [
                    ("ahead", git(&["rev-list", "--count", &ahead_spec])?),
                    (
                        "branch",
                        git(&with_file(
                            &["-c", "core.quotePath=false", "diff", &spec, "--no-color"],
                            rel,
                        ))?,
                    ),
                ];
                let b = self.run_sections(&dir, &lines).await?;
                let ahead: i64 = text(&b, "ahead").trim().parse().unwrap_or(0);
                if ahead == 0 {
                    return Ok(only_new(&json!(base)));
                }
                let out = joined_diffs(&text(&b, "branch"), &new_files);
                Ok(
                    json!({ "diff": out, "scope": "branch", "baseBranch": base, "untracked": false, "untrackedLeft": new_left }),
                )
            }
        }
    }

    /// The diffs that show the untracked files git `listed` in `dir` as all
    /// added, and how many files they leave out. git reads them, on either
    /// kind of server: `--no-index` against nothing.
    async fn untracked_diffs(
        &self,
        dir: &str,
        overrides: &[Override],
        listed: &str,
    ) -> (String, usize) {
        let files = untracked_files(listed);
        let threshold = format!("core.bigFileThreshold={UNTRACKED_FILE_BYTES}");
        let names: Vec<String> = (0..UNTRACKED_PER_SCRIPT)
            .map(|i| format!("new{i}"))
            .collect();
        let (mut diffs, mut shown) = (String::new(), 0);
        for batch in files[..files.len().min(UNTRACKED_SHOWN)].chunks(UNTRACKED_PER_SCRIPT) {
            let calls: Result<Vec<_>, String> = names
                .iter()
                .zip(batch)
                .map(|(name, file)| {
                    let args = [
                        "-c",
                        &threshold,
                        "-c",
                        "core.quotePath=false",
                        "diff",
                        "--no-index",
                        "--no-color",
                        "--",
                        "/dev/null",
                        file,
                    ];
                    Ok((name.as_str(), self.git_in(dir, &args, overrides)?))
                })
                .collect();
            let Ok(calls) = calls else { break };
            // Too long to show, say: the files so far, and the rest counted.
            let Ok(sections) = self.run_sections(dir, &calls).await else {
                break;
            };
            for name in &names[..batch.len()] {
                if diffs.len() >= UNTRACKED_DIFF_BYTES {
                    return (diffs, files.len() - shown);
                }
                diffs.push_str(&text(&sections, name));
                shown += 1;
            }
        }
        (diffs, files.len() - shown)
    }

    /// The Files pane's text search (`? query`) for `q` in the folder
    /// `root`, as the local `/fs/grep` answers it: `git grep` there, so
    /// .gitignore holds and binaries are skipped, as `{path, line, text}`
    /// hits, at most `limit`. Nothing outside a repository, or on any
    /// failure.
    pub async fn grep(&self, root: &str, q: &str, limit: usize) -> Vec<Value> {
        let Some(dir) = self.within(&self.workdir, root) else {
            return Vec::new();
        };
        let Ok(overrides) = self.repo_overrides(&dir).await else {
            return Vec::new();
        };
        let Ok(line) = self.git_in(
            &dir,
            &[
                "grep",
                "-n",
                "-I",
                "-i",
                "-F",
                "--no-color",
                "-e",
                q,
                "--",
                ".",
            ],
            &overrides,
        ) else {
            return Vec::new();
        };
        let Ok(sections) = self.run_sections(&dir, &[("grep", line)]).await else {
            return Vec::new();
        };
        if status(&sections, "grep") != 0 {
            return Vec::new();
        }
        parse_grep(&text(&sections, "grep"), limit)
    }

    /// The git call for `args` run in `dir` (absolute) with `overrides`:
    /// a [`Self::git_line`], or on Windows a [`Self::git_call_win`].
    fn git_in(&self, dir: &str, args: &[&str], overrides: &[Override]) -> Result<String, String> {
        let mut all = vec!["-C", dir];
        all.extend_from_slice(args);
        match self.shell {
            Shell::Posix => self.git_line(&all, overrides),
            Shell::Windows(_) => self.git_call_win(&all, overrides),
        }
    }

    /// What a server without git is told.
    fn no_git(&self) -> String {
        match self.shell {
            Shell::Posix => format!("git isn't installed on {}.", self.server),
            Shell::Windows(_) => format!(
                "Git for Windows isn't installed on {}, so its changes can't show here.",
                self.server
            ),
        }
    }

    /// [`Self::git_line`]'s sibling on a Windows server: the same
    /// [`invocation`] and overrides, as a [`win::files::git_call`] of the
    /// server's `git.exe`. Hooks point at that `git.exe`, a file, so no
    /// hook can be found below it: never `/dev/null` or `NUL`, which Git
    /// for Windows resolves against a drive any account may write to.
    fn git_call_win(&self, args: &[&str], overrides: &[Override]) -> Result<String, String> {
        let git = self.git.as_deref().ok_or_else(|| self.no_git())?;
        let overrides = if reads_config_first(Profile::Fleetify, args) {
            overrides
        } else {
            &[]
        };
        let call = invocation(Profile::Fleetify, args, overrides);
        let cant = || {
            format!(
                "The repository's git config on {} names a setting Fleetify can't pass on, \
                 so git didn't run.",
                self.server
            )
        };
        let mut envs = vec![("GIT_LITERAL_PATHSPECS".to_string(), "1".to_string())];
        for (name, value) in &call.envs {
            let name = name
                .to_str()
                .filter(|n| {
                    !n.is_empty()
                        && n.bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                })
                .ok_or_else(cant)?;
            let value = value.to_str().ok_or_else(cant)?;
            envs.push((name.to_string(), value.to_string()));
        }
        let hooks = format!("core.hooksPath={git}");
        let mut all: Vec<String> = Vec::with_capacity(call.args.len());
        let mut after_c = false;
        for arg in &call.args {
            let arg = if after_c && arg.as_encoded_bytes().starts_with(b"core.hooksPath=") {
                hooks.clone()
            } else {
                arg.to_str().ok_or_else(cant)?.to_string()
            };
            after_c = arg == "-c";
            all.push(arg);
        }
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        win::files::git_call(git, &all, &envs).ok_or_else(cant)
    }

    /// One `sh` simple command for git with `args` (which start with `-C`,
    /// `<dir>`), rendered from [`invocation`] with the settings Fleetify's
    /// own calls carry here. `overrides` apply where `tokio_command` would
    /// read the config first. Pathspecs are literal, and hooks point at
    /// `/dev/null`: the server is POSIX, whatever this machine is.
    fn git_line(&self, args: &[&str], overrides: &[Override]) -> Result<String, String> {
        let overrides = if reads_config_first(Profile::Fleetify, args) {
            overrides
        } else {
            &[]
        };
        let call = invocation(Profile::Fleetify, args, overrides);
        let cant = || {
            format!(
                "The repository's git config on {} names a setting Fleetify can't pass on, \
                 so git didn't run.",
                self.server
            )
        };
        let mut line = String::from("GIT_LITERAL_PATHSPECS=1");
        for (name, value) in &call.envs {
            let name = name
                .to_str()
                .filter(|n| {
                    !n.is_empty()
                        && n.bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                })
                .ok_or_else(cant)?;
            let value = value.to_str().ok_or_else(cant)?;
            line.push_str(&format!(" {name}={}", sh_quote(value)));
        }
        line.push_str(" git");
        let mut after_c = false;
        for arg in &call.args {
            let arg = arg.to_str().ok_or_else(cant)?;
            let arg = if after_c && arg.starts_with("core.hooksPath=") {
                "core.hooksPath=/dev/null"
            } else {
                arg
            };
            after_c = arg == "-c";
            line.push(' ');
            line.push_str(&sh_quote(arg));
        }
        Ok(line)
    }

    /// The overrides for the repository's own config in `dir`, read on the
    /// server as `fleetify_core::git::repo_overrides` reads it here: a
    /// config that can't be read means git doesn't run.
    async fn repo_overrides(&self, dir: &str) -> Result<Vec<Override>, String> {
        let read = self.git_in(
            dir,
            &[
                "config",
                "--show-scope",
                "-z",
                "--get-regexp",
                CONFIG_PATTERN,
            ],
            &[],
        )?;
        let body = match self.shell {
            Shell::Posix => format!(
                "[ -d {q} ] || exit {NO_FOLDER}\n{read}\n",
                q = sh_quote(dir)
            ),
            Shell::Windows(_) => win::files::git_alone(dir, &read).ok_or_else(|| self.outside())?,
        };
        let out = self.run_git_body(&body).await?;
        let config_error = |reason: String| {
            let hint = if reason.contains("show-scope") {
                " (Fleetify needs git 2.26 or later)"
            } else {
                ""
            };
            format!(
                "Couldn't read the repository's git config on {}{hint}: {reason}",
                self.server
            )
        };
        if out.stdout_dropped > 0 {
            return Err(config_error("its settings were cut short.".into()));
        }
        match out.status {
            Some(0) => Ok(overrides_from_listing(&out.stdout, None)),
            // `--get-regexp` exits 1 when nothing matches.
            Some(1) => Ok(Vec::new()),
            Some(NO_FOLDER) => Err(NOT_A_REPO.into()),
            Some(127) => Err(self.no_git()),
            status => {
                let tail = stderr_tail(&String::from_utf8_lossy(&out.stderr));
                let reason = match (tail.is_empty(), status) {
                    (false, _) => tail,
                    (true, Some(code)) => format!("git exited with status {code}."),
                    (true, None) => "git was stopped.".into(),
                };
                Err(config_error(reason))
            }
        }
    }

    /// Runs the git script `body` in [`GIT_WAIT`] and [`GIT_CAP`]; a
    /// timeout is an error.
    async fn run_git_body(&self, body: &str) -> Result<ExecOutput, String> {
        let limits = ExecLimits {
            timeout: GIT_WAIT,
            max_stdout: GIT_CAP,
            max_stderr: ERRORS_CAP,
        };
        let out = self.run(body, limits).await.map_err(|e| e.to_string())?;
        if out.timed_out {
            return Err(format!(
                "git on {} took too long, so it was stopped.",
                self.server
            ));
        }
        Ok(out)
    }

    /// Runs `lines` in one script in `dir` and gives each one's status and
    /// output, by name.
    async fn run_sections(&self, dir: &str, lines: &[(&str, String)]) -> Result<Sections, String> {
        let body = match self.shell {
            Shell::Posix => sections_script(dir, lines),
            Shell::Windows(_) => win::files::sections(dir, lines).ok_or_else(|| self.outside())?,
        };
        let out = self.run_git_body(&body).await?;
        if out.stdout_dropped > 0 {
            return Err(format!(
                "The changes on {} are larger than 16 MB, so they can't show here.",
                self.server
            ));
        }
        if out.status == Some(NO_FOLDER) {
            return Err(NOT_A_REPO.into());
        }
        parse_sections(&out.stdout)
            .filter(|sections| lines.iter().all(|(name, _)| sections.contains_key(*name)))
            .ok_or_else(|| "The server's answer was cut short.".to_string())
    }
}

/// `args`, then `-- <rel>` when there is a file.
fn with_file<'a>(args: &[&'a str], rel: Option<&'a str>) -> Vec<&'a str> {
    let mut all = args.to_vec();
    if let Some(rel) = rel {
        all.extend(["--", rel]);
    }
    all
}

/// `abs` (inside `dir`) relative to `dir`; `.` for `dir` itself.
fn relative_to(dir: &str, abs: &str) -> String {
    let rel = abs.strip_prefix(dir).unwrap_or(abs).trim_start_matches('/');
    if rel.is_empty() {
        ".".into()
    } else {
        rel.into()
    }
}

/// The base branch the sections of script A name: `origin/HEAD`'s branch,
/// else the first of main, master and develop that exists here or on
/// origin. A name git could take for an option counts as none.
fn base_branch(a: &Sections) -> Option<String> {
    let origin = text(a, "origin");
    let origin = origin.trim();
    let base = if status(a, "origin") == 0 && !origin.is_empty() {
        Some(match origin.split_once('/') {
            Some((_, tail)) => tail.to_string(),
            None => origin.to_string(),
        })
    } else {
        BASE_CANDIDATES
            .iter()
            .find(|(_, here, there)| status(a, here) == 0 || status(a, there) == 0)
            .map(|(candidate, _, _)| candidate.to_string())
    };
    base.filter(|b| is_valid_branch_name(b))
}

/// The output of section `name`, as text; empty when it's missing.
fn text(sections: &Sections, name: &str) -> String {
    sections
        .get(name)
        .map(|(_, out)| String::from_utf8_lossy(out).into_owned())
        .unwrap_or_default()
}

/// The exit status of section `name`; -1 when it's missing.
fn status(sections: &Sections, name: &str) -> i32 {
    sections.get(name).map_or(-1, |(rc, _)| *rc)
}

/// The script that runs each of `lines` in turn in `dir`, keeping its
/// output and status in a temporary folder, then prints each as a section:
/// a `@@FL <name> <status> <length>` header line, then exactly `<length>`
/// bytes. Names are fixed ASCII; nothing from the server is a name.
fn sections_script(dir: &str, lines: &[(&str, String)]) -> String {
    let mut script = format!(
        "[ -d {q} ] || exit {NO_FOLDER}\n\
         t=$(mktemp -d) || exit 1\n\
         trap 'rm -rf \"$t\"' EXIT HUP TERM\n",
        q = sh_quote(dir)
    );
    for (name, line) in lines {
        script.push_str(&format!(
            "{line} >\"$t/{name}\" 2>/dev/null; echo $? >\"$t/{name}.rc\"\n"
        ));
    }
    for (name, _) in lines {
        script.push_str(&format!(
            "printf '@@FL %s %s %s\\n' {name} \"$(cat \"$t/{name}.rc\")\" \
             \"$(wc -c <\"$t/{name}\" | tr -d ' ')\"\n\
             cat \"$t/{name}\"\n"
        ));
    }
    script
}

/// The sections [`sections_script`] printed, walked by their byte lengths:
/// NULs and marker-like text inside a section are safe. None when the
/// output is cut short or malformed.
fn parse_sections(out: &[u8]) -> Option<Sections> {
    let mut sections = Sections::new();
    let mut rest = out;
    while !rest.is_empty() {
        let end = rest.iter().position(|&b| b == b'\n')?;
        let header = std::str::from_utf8(&rest[..end]).ok()?;
        let mut fields = header.strip_prefix("@@FL ")?.split(' ');
        let (name, rc, len) = (fields.next()?, fields.next()?, fields.next()?);
        if fields.next().is_some() {
            return None;
        }
        let rc: i32 = rc.trim().parse().ok()?;
        let len: usize = len.trim().parse().ok()?;
        rest = &rest[end + 1..];
        let body = rest.get(..len)?;
        sections.insert(name.to_string(), (rc, body.to_vec()));
        rest = &rest[len..];
    }
    Some(sections)
}

// ── `@` mention search ───────────────────────────────────────────
// The picker's name search, not a content grep: one walk of the folder
// (`find`, or `win::files::walk` on Windows), pruned as the local walk is
// and capped, is kept 30 s per connection and folder, and each keystroke
// ranks it here with the scorer the local search uses. The query never
// reaches the server.

/// One entry of a walk: its path relative to the walked folder, its name.
struct Walked {
    rel: String,
    name: String,
    is_dir: bool,
}

/// (connection id, folder) → a walk, and when it was made.
type WalkKey = (String, String);
type Walks = HashMap<WalkKey, (Instant, Arc<Vec<Walked>>)>;

fn walks() -> MutexGuard<'static, Walks> {
    static MAP: OnceLock<Mutex<Walks>> = OnceLock::new();
    MAP.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

impl ServerFiles {
    /// The `@` mention picker's hits for `q` (trimmed and lowercased) in
    /// the folder `root`, in the local `/fs/search` shape: an empty `q`
    /// lists the first level, folders first. Nothing on any failure.
    pub async fn search(&self, root: &str, q: &str, limit: usize) -> Vec<Value> {
        let Some(root) = self.within(&self.workdir, root) else {
            return Vec::new();
        };
        if q.is_empty() {
            return self.first_level(&root, limit).await;
        }
        let Some(walk) = self.walk(&root).await else {
            return Vec::new();
        };
        let result_cap = std::cmp::max(limit * 4, 200);
        let mut hits: Vec<Ranked> = Vec::new();
        for entry in walk.iter() {
            let name_lower = entry.name.to_lowercase();
            let rel_lower = entry.rel.to_lowercase();
            let Some((rank, pos, len)) = score_hit(&name_lower, &rel_lower, entry.is_dir, q) else {
                continue;
            };
            hits.push(Ranked {
                rank,
                pos,
                len,
                rel_lower,
                value: json!({
                    "name": entry.name,
                    "path": self.join_in(&root, &entry.rel),
                    "relative": entry.rel,
                    "type": if entry.is_dir { "folder" } else { "file" },
                }),
            });
            if hits.len() >= result_cap {
                break;
            }
        }
        take_ranked(hits, limit)
    }

    /// The first level of `root` (absolute) for an empty query: folders,
    /// then files, each by name, at most `limit`.
    async fn first_level(&self, root: &str, limit: usize) -> Vec<Value> {
        let Ok(Some(entries)) = self.dir_entries(root).await else {
            return Vec::new();
        };
        let mut entries: Vec<(bool, String, Value)> = entries
            .into_iter()
            .filter_map(|entry| {
                let name = entry.get("name")?.as_str()?.to_string();
                if search_should_skip_top_level(&name) {
                    return None;
                }
                let is_file = entry.get("type")?.as_str()? == "file";
                let value = json!({
                    "name": name,
                    "path": self.join_in(root, &name),
                    "relative": name,
                    "type": if is_file { "file" } else { "folder" },
                });
                Some((is_file, name.to_lowercase(), value))
            })
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        entries.truncate(limit);
        entries.into_iter().map(|(_, _, value)| value).collect()
    }

    /// The walk of `root` (absolute): kept for [`WALK_TTL`], else made now.
    /// None when it fails.
    async fn walk(&self, root: &str) -> Option<Arc<Vec<Walked>>> {
        let key = (self.lease.connection_id().to_string(), root.to_string());
        let kept = walks()
            .get(&key)
            .filter(|(at, _)| at.elapsed() < WALK_TTL)
            .map(|(_, walk)| Arc::clone(walk));
        if kept.is_some() {
            return kept;
        }
        let limits = ExecLimits {
            timeout: WALK_WAIT,
            max_stdout: WALK_CAP,
            max_stderr: ERRORS_CAP,
        };
        let body = match self.shell {
            Shell::Posix => posix_walk(root),
            Shell::Windows(_) => win::files::walk(root, WALK_BUDGET, SEARCH_SKIP_DIRS)?,
        };
        let out = self.run(&body, limits).await.ok()?;
        if out.timed_out || out.status != Some(0) {
            return None;
        }
        let walk = Arc::new(parse_walk(&out.stdout, out.stdout_dropped > 0));
        let mut map = walks();
        map.retain(|_, (at, _)| at.elapsed() < WALK_TTL);
        while map.len() >= WALKS_KEPT {
            let oldest = map
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| key.clone());
            match oldest {
                Some(oldest) => map.remove(&oldest),
                None => break,
            };
        }
        map.insert(key, (Instant::now(), Arc::clone(&walk)));
        Some(walk)
    }
}

/// The script that walks `root` (absolute): every entry below it, one per
/// line as `./<path>`, folders with a trailing `/`, without descending into
/// dot-folders or [`SEARCH_SKIP_DIRS`], at most [`WALK_BUDGET`] lines.
fn posix_walk(root: &str) -> String {
    let mut skip = String::from("-name '.?*'");
    for name in SEARCH_SKIP_DIRS {
        skip.push_str(" -o -name ");
        skip.push_str(&sh_quote(name));
    }
    format!(
        "cd {q} || exit 1\n\
         find . \\( -type d \\( {skip} \\) \\) -prune \
         -o -type d -exec printf '%s/\\n' {{}} + \
         -o -print | head -n {WALK_BUDGET}\n",
        q = sh_quote(root)
    )
}

/// [`posix_walk`]'s output as entries, with the local search's filters by
/// name: [`SEARCH_SKIP_DIRS`], and dot-names other than `.env` and
/// `.env.local`. `cut`: the output was cut at the cap, so its last line
/// may be partial. A name with a newline splits into junk lines, which
/// match nothing or name a missing file: harmless in a picker.
fn parse_walk(out: &[u8], cut: bool) -> Vec<Walked> {
    let text = String::from_utf8_lossy(out);
    let mut lines: Vec<&str> = text.split('\n').collect();
    if cut {
        lines.pop();
    }
    lines
        .into_iter()
        .filter_map(|line| {
            let path = line.strip_prefix("./")?;
            let (rel, is_dir) = match path.strip_suffix('/') {
                Some(dir) => (dir, true),
                None => (path, false),
            };
            if rel.is_empty() {
                return None;
            }
            let name = rel.rsplit('/').next().unwrap_or(rel);
            if SEARCH_SKIP_DIRS.contains(&name) {
                return None;
            }
            if name.starts_with('.') && name != ".env" && name != ".env.local" {
                return None;
            }
            Some(Walked {
                rel: rel.to_string(),
                name: name.to_string(),
                is_dir,
            })
        })
        .collect()
}
