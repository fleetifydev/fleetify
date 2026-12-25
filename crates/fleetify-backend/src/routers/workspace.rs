//! `/api/fs/*` workspace endpoints for the renderer's Files / Workspace
//! panel: directory listing, file read/write, create/delete/rename, git
//! status and diff, and `@` search. There is no terminal route here: the
//! Tauri shell runs the terminal's PTY itself (portable-pty, `shell::pty`),
//! and the renderer's xterm talks to it directly.

use std::io::Read;
use std::path::{Path, PathBuf};

use axum::extract::{DefaultBodyLimit, FromRequestParts, Query, State};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::routers::{sessions, ApiError, AppState};
use crate::services::remote::workspace::{self as server_files, ServerFiles};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/fs/dir", get(dir_route))
        .route(
            "/fs/file",
            get(read_route)
                .put(write_route)
                .layer(DefaultBodyLimit::max(MAX_SAVE_BODY_BYTES)),
        )
        .route("/fs/create", post(create_entry))
        .route("/fs/delete", axum::routing::delete(delete_entry))
        .route("/fs/rename", post(rename_entry))
        .route("/fs/git", get(git_status_route))
        .route("/fs/git/diff", get(git_diff_route))
        .route("/fs/search", get(search_route))
        .route("/fs/grep", get(grep_route))
        .route("/fs/task-output", get(task_output))
        .route("/net/ports", get(open_ports))
}

// ── Which machine a request is for ───────────────────────────────
// A request without `session` runs the handler for this machine, as it
// always has. With one, the session must be the signed-in user's; a
// session that runs on a server is answered there, and a failed
// resolution is a 409, never this machine's files.

/// The optional session of a panel's request: a query parameter on a GET.
#[derive(Deserialize, Default)]
struct SessionQ {
    #[serde(default)]
    session: Option<String>,
}

/// Where a request's files are.
/// The server's files are boxed: they are large, and `Host` carries nothing.
enum Place {
    Host,
    Server(Box<ServerFiles>),
}

/// Where the files of a request naming `session` are: this machine when
/// it names none or a session that runs here, else the session's server.
/// Boxed: a `Response` is large, and only the refused path carries one.
async fn place(
    st: &AppState,
    parts: &mut Parts,
    session: Option<&str>,
) -> Result<Place, Box<Response>> {
    let Some(id) = session else {
        return Ok(Place::Host);
    };
    let AuthUser(user) = AuthUser::from_request_parts(parts, st)
        .await
        .map_err(|e| Box::new(e.into_response()))?;
    let s = sessions::owned(st, id, &user.id)
        .await
        .map_err(|e| Box::new(e.into_response()))?;
    if !s.runs_on_server() {
        return Ok(Place::Host);
    }
    server_files::open(&st.auth.pool, &st.remote, &s)
        .await
        .map(|files| Place::Server(Box::new(files)))
        .map_err(|r| Box::new(refused(r.reason, r.message)))
}

/// The 409 a request the server can't answer gets.
fn refused(reason: &str, message: String) -> Response {
    ApiError::Conflict(json!({ "error": message, "reason": reason })).into_response()
}

async fn dir_route(
    State(st): State<AppState>,
    mut parts: Parts,
    Query(s): Query<SessionQ>,
    q: Query<PathQ>,
) -> Response {
    match place(&st, &mut parts, s.session.as_deref()).await {
        Err(response) => *response,
        Ok(Place::Host) => list_directory(q).await.into_response(),
        // A failed call is a 409, not `[]`: the tree keeps its entries.
        Ok(Place::Server(files)) => match files.list(&q.path).await {
            Ok(entries) => Json(Value::Array(entries)).into_response(),
            Err(e) => refused("connection", e.to_string()),
        },
    }
}

async fn read_route(
    State(st): State<AppState>,
    mut parts: Parts,
    Query(s): Query<SessionQ>,
    q: Query<PathQ>,
) -> Response {
    match place(&st, &mut parts, s.session.as_deref()).await {
        Err(response) => *response,
        Ok(Place::Host) => read_file(q).await.into_response(),
        Ok(Place::Server(files)) => match files.read_text(&q.path).await {
            Ok(content) => Json(json!({ "content": content })).into_response(),
            Err(error) => Json(json!({ "error": error })).into_response(),
        },
    }
}

async fn write_route(
    State(st): State<AppState>,
    mut parts: Parts,
    Json(b): Json<WriteBody>,
) -> Response {
    match place(&st, &mut parts, b.session.as_deref()).await {
        Err(response) => *response,
        Ok(Place::Host) => write_file(Json(b)).await.into_response(),
        Ok(Place::Server(files)) => match files.write_text(&b.path, &b.content).await {
            Ok(()) => Json(json!({ "ok": true })).into_response(),
            Err(error) => Json(json!({ "ok": false, "error": error })).into_response(),
        },
    }
}

async fn git_status_route(
    State(st): State<AppState>,
    mut parts: Parts,
    Query(s): Query<SessionQ>,
    q: Query<PathQ>,
) -> Response {
    match place(&st, &mut parts, s.session.as_deref()).await {
        Err(response) => *response,
        Ok(Place::Host) => git_status(q).await.into_response(),
        Ok(Place::Server(files)) => Json(files.git_status(&q.path).await).into_response(),
    }
}

async fn git_diff_route(
    State(st): State<AppState>,
    mut parts: Parts,
    Query(s): Query<SessionQ>,
    q: Query<DiffQ>,
) -> Response {
    match place(&st, &mut parts, s.session.as_deref()).await {
        Err(response) => *response,
        Ok(Place::Host) => git_diff(q).await.into_response(),
        Ok(Place::Server(files)) => {
            // As `git_diff` reads it: anything else is `auto`.
            let scope = match q.scope.as_deref() {
                Some("working") => "working",
                Some("branch") => "branch",
                _ => "auto",
            };
            Json(files.git_diff(&q.path, q.file.as_deref(), scope).await).into_response()
        }
    }
}

async fn search_route(
    State(st): State<AppState>,
    mut parts: Parts,
    Query(s): Query<SessionQ>,
    q: Query<SearchQ>,
) -> Response {
    match place(&st, &mut parts, s.session.as_deref()).await {
        Err(response) => *response,
        Ok(Place::Host) => search_files(q).await.into_response(),
        Ok(Place::Server(files)) => {
            // As `search_files` reads them.
            let limit = q.limit.unwrap_or(50).clamp(1, 200);
            let query = q.q.as_deref().unwrap_or("").trim().to_lowercase();
            let hits = files.search(&q.root, &query, limit).await;
            Json(Value::Array(hits)).into_response()
        }
    }
}

async fn grep_route(
    State(st): State<AppState>,
    mut parts: Parts,
    Query(s): Query<SessionQ>,
    q: Query<SearchQ>,
) -> Response {
    match place(&st, &mut parts, s.session.as_deref()).await {
        Err(response) => *response,
        Ok(Place::Host) => grep_files(q).await.into_response(),
        Ok(Place::Server(files)) => {
            // As `grep_files` reads them.
            let limit = q.limit.unwrap_or(200).clamp(1, 500);
            let query = q.q.as_deref().unwrap_or("").trim();
            if query.is_empty() {
                return Json(json!([])).into_response();
            }
            let hits = files.grep(&q.root, query, limit).await;
            Json(Value::Array(hits)).into_response()
        }
    }
}

pub(crate) fn should_skip(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "__pycache__"
            | "node_modules"
            | ".DS_Store"
            | ".Spotlight-V100"
            | ".Trashes"
            | ".fseventsd"
            | ".Thumbs.db"
            | ".idea"
            | ".vscode"
            | ".cache"
            | ".mypy_cache"
            | ".pytest_cache"
            | ".ruff_cache"
            | ".turbo"
            | ".next"
            | ".nuxt"
            | ".svelte-kit"
            | ".parcel-cache"
    )
}

#[derive(Deserialize)]
struct PathQ {
    path: String,
}

/// The panel polls this every few seconds: read the folder off the async
/// runtime, where a slow (network-mounted) one stalled a worker thread.
async fn list_directory(Query(q): Query<PathQ>) -> Json<Value> {
    let listed = tokio::task::spawn_blocking(move || list_directory_sync(&q.path)).await;
    Json(listed.unwrap_or_else(|_| json!([])))
}

fn list_directory_sync(raw: &str) -> Value {
    let raw = raw.trim();
    if raw.is_empty() {
        return json!([]);
    }
    let p = PathBuf::from(raw);
    let resolved = fleetify_core::canonicalize_or_keep(&p);
    if !resolved.is_dir() {
        return json!([]);
    }
    let Ok(rd) = std::fs::read_dir(&resolved) else {
        return json!([]);
    };
    let mut entries: Vec<Value> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if should_skip(&name) {
                return None;
            }
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            Some(json!({
                "name": name,
                "path": e.path().to_string_lossy(),
                "type": if is_dir { "folder" } else { "file" }
            }))
        })
        .collect();
    // Folders first, then files, alpha-insensitive within each (parity).
    entries.sort_by(|a, b| {
        let af = a["type"].as_str() == Some("folder");
        let bf = b["type"].as_str() == Some("folder");
        bf.cmp(&af).then_with(|| {
            let an = a["name"].as_str().unwrap_or("");
            let bn = b["name"].as_str().unwrap_or("");
            an.to_lowercase().cmp(&bn.to_lowercase())
        })
    });
    Value::Array(entries)
}

/// Largest file the editor and the chat preview open.
pub(crate) const MAX_EDIT_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Body limit for saving one: the file inside JSON, where escaping can
/// grow it. axum's 2 MiB default made every file over 2 MB unsavable.
pub(crate) const MAX_SAVE_BODY_BYTES: usize = 4 * MAX_EDIT_FILE_BYTES as usize;

/// Read a text file of at most `cap` bytes. Only regular files: opening a
/// FIFO blocked the handler forever, and a device like `/dev/zero` (or a
/// multi-gigabyte log) was read until memory ran out. The `take` bounds
/// files whose size the metadata doesn't tell, like those in `/proc`.
fn read_text_capped(path: &Path, cap: u64) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a regular file".into());
    }
    let too_large = || {
        format!(
            "File is too large to open here (over {} MB)",
            cap / (1024 * 1024)
        )
    };
    if meta.len() > cap {
        return Err(too_large());
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(cap + 1).read_to_string(&mut text))
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > cap {
        return Err(too_large());
    }
    Ok(text)
}

async fn read_file(Query(q): Query<PathQ>) -> Json<Value> {
    let read = tokio::task::spawn_blocking(move || {
        read_text_capped(Path::new(&q.path), MAX_EDIT_FILE_BYTES)
    })
    .await;
    match read {
        Ok(Ok(s)) => Json(json!({ "content": s })),
        Ok(Err(e)) => Json(json!({ "error": e })),
        Err(e) => Json(json!({ "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct WriteBody {
    path: String,
    content: String,
    /// The session whose machine the file is on; [`write_route`] reads it,
    /// [`write_file`] ignores it.
    #[serde(default)]
    session: Option<String>,
}

async fn write_file(Json(b): Json<WriteBody>) -> Json<Value> {
    if let Some(parent) = Path::new(&b.path).parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    match tokio::fs::write(&b.path, b.content).await {
        Ok(_) => Json(json!({ "ok": true })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

// ── The Files pane's actions ─────────────────────────────────────
// Create, delete and rename name their session, which must be the
// signed-in user's, and act only inside its folders: on this machine its
// worktree or project folder, on a server its folder there.

/// Where a Files-pane action acts.
enum ChangePlace {
    /// The session's folders on this machine: its worktree, its project.
    Host(Vec<String>),
    Server(Box<ServerFiles>),
}

/// What an action on a path outside the session's folders is told.
const OUTSIDE_SESSION: &str = "That path is outside this session's folder.";

/// Where the action naming `session` acts; a refusal without one, or for a
/// session that isn't the signed-in user's.
async fn change_place(
    st: &AppState,
    parts: &mut Parts,
    session: Option<&str>,
) -> Result<ChangePlace, Box<Response>> {
    let Some(id) = session else {
        return Err(Box::new(
            ApiError::BadRequest("A file action names its session.".into()).into_response(),
        ));
    };
    let AuthUser(user) = AuthUser::from_request_parts(parts, st)
        .await
        .map_err(|e| Box::new(e.into_response()))?;
    let s = sessions::owned(st, id, &user.id)
        .await
        .map_err(|e| Box::new(e.into_response()))?;
    if s.runs_on_server() {
        return server_files::open(&st.auth.pool, &st.remote, &s)
            .await
            .map(|files| ChangePlace::Server(Box::new(files)))
            .map_err(|r| Box::new(refused(r.reason, r.message)));
    }
    let roots = [s.worktree_path.clone(), Some(s.project_path.clone())]
        .into_iter()
        .flatten()
        .filter(|root| !root.trim().is_empty())
        .collect();
    Ok(ChangePlace::Host(roots))
}

/// `path` on this machine when it lies in one of the session's folders
/// `roots`: the folder it is in, resolved through links, has to be inside
/// a root, and the entry itself (its last name) is kept as named, so a
/// link is acted on, never what it points at. None for anything else: a
/// root itself, a path with `..`, a folder elsewhere.
fn inside_roots(roots: &[String], path: &str) -> Option<std::path::PathBuf> {
    let p = Path::new(path);
    if p.components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let name = p.file_name()?;
    let parent = p.parent()?.to_string_lossy().into_owned();
    roots.iter().find_map(|root| {
        let folder = crate::agentic::Workspace::new(root)
            .ok()?
            .resolve(&parent)
            .ok()?;
        Some(folder.join(name))
    })
}

#[derive(Deserialize)]
struct CreateBody {
    path: String,
    #[serde(default)]
    is_dir: bool,
    /// A server session's id: the entry is made in its folder there.
    #[serde(default)]
    session: Option<String>,
}

/// Creates an empty file at `path` (with the folders above it), or the
/// folder `path` with its parents. Nothing that is there already is
/// overwritten: a file the Files pane's "New file" names twice keeps its
/// contents.
async fn create_entry(
    State(st): State<AppState>,
    mut parts: Parts,
    Json(b): Json<CreateBody>,
) -> Response {
    match change_place(&st, &mut parts, b.session.as_deref()).await {
        Err(response) => *response,
        Ok(ChangePlace::Host(roots)) => {
            let Some(path) = inside_roots(&roots, &b.path) else {
                return action_reply(Err(OUTSIDE_SESSION.into()));
            };
            let res = tokio::task::spawn_blocking(move || create_here(&path, b.is_dir))
                .await
                .unwrap_or_else(|e| Err(std::io::Error::other(e)));
            action_reply(res.map_err(|e| e.to_string()))
        }
        Ok(ChangePlace::Server(files)) => action_reply(files.create(&b.path, b.is_dir).await),
    }
}

/// [`create_entry`] on this machine.
fn create_here(path: &Path, is_dir: bool) -> std::io::Result<()> {
    if path.exists() || path.symlink_metadata().is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Something with that name is already there.",
        ));
    }
    if is_dir {
        return std::fs::create_dir_all(path);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(|_| ())
}

/// A file action's reply: `{ ok: true }`, or `{ ok: false, error }`.
fn action_reply(res: Result<(), String>) -> Response {
    match res {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(error) => Json(json!({ "ok": false, "error": error })).into_response(),
    }
}

#[derive(Deserialize)]
struct DeleteBody {
    path: String,
    /// A server session's id: the entry is deleted in its folder there.
    #[serde(default)]
    session: Option<String>,
}

async fn delete_entry(
    State(st): State<AppState>,
    mut parts: Parts,
    Json(b): Json<DeleteBody>,
) -> Response {
    match change_place(&st, &mut parts, b.session.as_deref()).await {
        Err(response) => *response,
        Ok(ChangePlace::Host(roots)) => {
            let Some(path) = inside_roots(&roots, &b.path) else {
                return action_reply(Err(OUTSIDE_SESSION.into()));
            };
            // Off the async runtime: deleting a big tree (node_modules)
            // takes seconds. A link goes alone, never what it points at.
            let res = tokio::task::spawn_blocking(move || match path.symlink_metadata() {
                Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path),
                Ok(_) => std::fs::remove_file(&path),
                Err(e) => Err(e),
            })
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e)));
            action_reply(res.map_err(|e| e.to_string()))
        }
        Ok(ChangePlace::Server(files)) => action_reply(files.delete(&b.path).await),
    }
}

#[derive(Deserialize)]
struct RenameBody {
    from: String,
    to: String,
    /// A server session's id: the entry is renamed in its folder there.
    #[serde(default)]
    session: Option<String>,
}

/// Renames `from` to `to`, making the folders above `to`. A name that is
/// taken is refused: `rename` would replace a file there on Linux and
/// macOS.
async fn rename_entry(
    State(st): State<AppState>,
    mut parts: Parts,
    Json(b): Json<RenameBody>,
) -> Response {
    match change_place(&st, &mut parts, b.session.as_deref()).await {
        Err(response) => *response,
        Ok(ChangePlace::Host(roots)) => {
            let (Some(from), Some(to)) =
                (inside_roots(&roots, &b.from), inside_roots(&roots, &b.to))
            else {
                return action_reply(Err(OUTSIDE_SESSION.into()));
            };
            let res = tokio::task::spawn_blocking(move || rename_here(&from, &to))
                .await
                .unwrap_or_else(|e| Err(std::io::Error::other(e)));
            action_reply(res.map_err(|e| e.to_string()))
        }
        Ok(ChangePlace::Server(files)) => action_reply(files.rename(&b.from, &b.to).await),
    }
}

/// [`rename_entry`] on this machine. A rename that only changes the case
/// of a name passes on a file system that ignores case, where `to`
/// "exists" as `from` itself.
fn rename_here(from: &Path, to: &Path) -> std::io::Result<()> {
    let case_only = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
    if !case_only && (to.exists() || to.symlink_metadata().is_ok()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "Something with that name is already there.",
        ));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(from, to)
}

// ── /api/fs/git — branch + porcelain status + recent commits ─────
// Faithful with workspace.py git_status: fan out 4 probes in parallel.
async fn run_git(args: &[&str], cwd: &str) -> (String, i32) {
    let cmd = async {
        fleetify_core::git::tokio_command(Some(std::path::Path::new(cwd)), args)
            .await?
            .output()
            .await
    };
    let out = match tokio::time::timeout(std::time::Duration::from_secs(5), cmd).await {
        Ok(Ok(o)) => o,
        _ => {
            return (
                String::new(),
                -1, // timeout/spawn-error sentinel
            );
        }
    };
    // Untrimmed: a porcelain status line starts with a meaningful space.
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    let rc = out.status.code().unwrap_or(-1);
    (s, rc)
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct GitStatusLists {
    pub(crate) staged: Vec<String>,
    pub(crate) modified: Vec<String>,
    pub(crate) untracked: Vec<String>,
}

/// Parse `git status --porcelain -z`. Trimming the whole output used to
/// eat the leading space of the first entry (` M a.rs` became `M a.rs`:
/// listed as staged, named `.rs`), and with a multi-byte name the shifted
/// byte offsets panicked the handler. `-z` also gives raw names, not
/// C-quoted ones, and puts a rename's old path in a field of its own.
pub(crate) fn parse_porcelain_z(out: &str) -> GitStatusLists {
    let mut lists = GitStatusLists::default();
    let mut fields = out.split('\0');
    while let Some(entry) = fields.next() {
        let (Some(xy), Some(name)) = (entry.get(..2), entry.get(3..)) else {
            continue;
        };
        let mut xy_chars = xy.chars();
        let x = xy_chars.next().unwrap_or(' ');
        let y = xy_chars.next().unwrap_or(' ');
        if matches!(x, 'R' | 'C') {
            // The next field is the path it was renamed or copied from.
            fields.next();
        }
        if matches!(x, 'M' | 'A' | 'D' | 'R' | 'C') {
            lists.staged.push(name.to_string());
        } else if matches!(y, 'M' | 'D') {
            lists.modified.push(name.to_string());
        } else if xy == "??" {
            lists.untracked.push(name.to_string());
        }
    }
    lists
}

/// Parse `git log --oneline`. The abbreviated hash grows past seven
/// characters in big repositories, so split on the first space instead
/// of at a fixed offset.
pub(crate) fn parse_oneline_log(out: &str) -> Vec<Value> {
    out.lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (hash, msg) = l.split_once(' ').unwrap_or((l, ""));
            json!({ "hash": hash, "msg": msg })
        })
        .collect()
}

async fn git_status(Query(q): Query<PathQ>) -> Json<Value> {
    let path = q.path.clone();
    let (branch_r, status_r, log_r, diff_r) = tokio::join!(
        run_git(&["rev-parse", "--abbrev-ref", "HEAD"], &path),
        run_git(&["status", "--porcelain", "-z"], &path),
        run_git(&["log", "--oneline", "-8"], &path),
        run_git(&["diff", "--stat"], &path),
    );
    let branch = branch_r.0.trim();
    if branch.is_empty() {
        return Json(json!({ "error": "Not a git repository" }));
    }
    let GitStatusLists {
        staged,
        modified,
        untracked,
    } = parse_porcelain_z(&status_r.0);
    let commits = parse_oneline_log(&log_r.0);
    Json(json!({
        "branch": branch,
        "staged": staged,
        "modified": modified,
        "untracked": untracked,
        "commits": commits,
        "diff_stat": diff_r.0.trim(),
    }))
}

// ── /api/fs/git/diff — working|branch|auto unified diff ──────────
#[derive(Deserialize)]
struct DiffQ {
    path: String,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    scope: Option<String>,
}

async fn run_git_keep_out(args: Vec<String>, cwd: String) -> (String, i32) {
    let cmd = async {
        fleetify_core::git::tokio_command(Some(std::path::Path::new(&cwd)), &args)
            .await?
            .output()
            .await
    };
    let out = match tokio::time::timeout(std::time::Duration::from_secs(8), cmd).await {
        Ok(Ok(o)) => o,
        _ => return (String::new(), -1),
    };
    (
        String::from_utf8_lossy(&out.stdout).to_string(),
        out.status.code().unwrap_or(-1),
    )
}

fn sv(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// The diff that shows the untracked `file`, whose text is `body`, as all
/// added. The Git panel's diff of one untracked file, here and on a server.
pub(crate) fn untracked_diff(file: &str, body: &str) -> String {
    let mut lines: Vec<&str> = body.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let added = lines
        .iter()
        .map(|l| format!("+{l}"))
        .collect::<Vec<_>>()
        .join("\n");
    let header = format!(
        "diff --git a/{file} b/{file}\nnew file mode 100644\n--- /dev/null\n+++ b/{file}\n@@ -0,0 +1,{} @@\n",
        lines.len()
    );
    let tail = if added.is_empty() { "" } else { "\n" };
    format!("{header}{added}{tail}")
}

/// Most untracked files a diff shows.
pub(crate) const UNTRACKED_SHOWN: usize = 100;
/// Most bytes of one untracked file a diff shows: a bigger one counts as
/// binary. Every line of it is a row in the Changes panel.
pub(crate) const UNTRACKED_FILE_BYTES: u64 = 256 * 1024;
/// Once the untracked files' diffs are this long, the rest are left out.
pub(crate) const UNTRACKED_DIFF_BYTES: usize = 1024 * 1024;

/// The files `git ls-files --others -z` listed, without the repositories
/// among them (a nested worktree), which it lists as folders.
pub(crate) fn untracked_files(listed: &str) -> Vec<String> {
    listed
        .split('\0')
        .filter(|f| !f.is_empty() && !f.ends_with('/'))
        .map(String::from)
        .collect()
}

/// The diffs that show the untracked files in the folder `path` as all
/// added, and how many files they leave out.
async fn untracked_diffs(path: &str) -> (String, usize) {
    let (listed, rc) = run_git_keep_out(
        sv(&["ls-files", "--others", "--exclude-standard", "-z"]),
        path.to_string(),
    )
    .await;
    if rc != 0 {
        return Default::default();
    }
    let files = untracked_files(&listed);
    let root = PathBuf::from(path);
    tokio::task::spawn_blocking(move || {
        let mut diffs = String::new();
        let mut shown = 0;
        for file in files.iter().take(UNTRACKED_SHOWN) {
            if diffs.len() >= UNTRACKED_DIFF_BYTES {
                break;
            }
            diffs.push_str(&untracked_file_diff(&root.join(file), file));
            shown += 1;
        }
        (diffs, files.len() - shown)
    })
    .await
    .unwrap_or_default()
}

/// The diff of the untracked `file`, at `abs`: its text as all added, a
/// link's target as git shows it, and no text for a binary or a big file.
fn untracked_file_diff(abs: &Path, file: &str) -> String {
    let body = match std::fs::read_link(abs) {
        Ok(target) => Some(target.to_string_lossy().into_owned()),
        Err(_) => read_text_capped(abs, UNTRACKED_FILE_BYTES).ok(),
    };
    match body.filter(|text| !text.contains('\0')) {
        Some(text) => untracked_diff(file, &text),
        None => format!(
            "diff --git a/{file} b/{file}\nnew file mode 100644\n\
             Binary files /dev/null and b/{file} differ\n"
        ),
    }
}

/// The diffs `tracked` and then `untracked`.
pub(crate) fn joined_diffs(tracked: &str, untracked: &str) -> String {
    let gap = if tracked.is_empty() || tracked.ends_with('\n') || untracked.is_empty() {
        ""
    } else {
        "\n"
    };
    format!("{tracked}{gap}{untracked}")
}

async fn git_diff(Query(q): Query<DiffQ>) -> Json<Value> {
    let path = q.path.clone();
    let file = q.file.clone();
    let scope = q
        .scope
        .as_deref()
        .map(|s| match s {
            "working" | "branch" | "auto" => s.to_string(),
            _ => "auto".to_string(),
        })
        .unwrap_or_else(|| "auto".to_string());

    // Repo check.
    let (_, rc) = run_git(&["rev-parse", "--is-inside-work-tree"], &path).await;
    if rc != 0 {
        return Json(json!({ "error": "Not a git repository" }));
    }

    // Untracked-single-file: synthesise an "all added" diff.
    if let Some(f) = file.as_deref() {
        let (so, _) = run_git_keep_out(sv(&["status", "--porcelain", "--", f]), path.clone()).await;
        if so.trim_start().starts_with("??") {
            let abs = std::path::Path::new(&path).join(f);
            let body = read_text_capped(&abs, MAX_EDIT_FILE_BYTES).unwrap_or_default();
            return Json(json!({
                "diff": untracked_diff(f, &body),
                "untracked": true,
            }));
        }
    }

    let working_diff = |path: String, file: Option<String>| async move {
        let mut args = sv(&["-c", "core.quotePath=false", "diff", "HEAD", "--no-color"]);
        if let Some(f) = file.clone() {
            args.push("--".into());
            args.push(f);
        }
        let (out, rc) = run_git_keep_out(args, path.clone()).await;
        if rc != 0 && out.is_empty() {
            let mut args2 = sv(&["-c", "core.quotePath=false", "diff", "--no-color"]);
            if let Some(f) = file.clone() {
                args2.push("--".into());
                args2.push(f);
            }
            let (out2, _) = run_git_keep_out(args2, path).await;
            return out2;
        }
        out
    };

    let resolve_base = |path: String| async move {
        let (head_out, head_rc) = run_git_keep_out(
            sv(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]),
            path.clone(),
        )
        .await;
        if head_rc == 0 && !head_out.trim().is_empty() {
            let r = head_out.trim().to_string();
            return Some(match r.split_once('/') {
                Some((_, tail)) => tail.to_string(),
                None => r,
            });
        }
        let candidates = ["main", "master", "develop"];
        let mut futs = Vec::with_capacity(candidates.len() * 2);
        for c in &candidates {
            futs.push(run_git_keep_out(
                sv(&["rev-parse", "--verify"])
                    .into_iter()
                    .chain(std::iter::once(format!("refs/heads/{c}")))
                    .collect(),
                path.clone(),
            ));
        }
        for c in &candidates {
            futs.push(run_git_keep_out(
                sv(&["rev-parse", "--verify"])
                    .into_iter()
                    .chain(std::iter::once(format!("refs/remotes/origin/{c}")))
                    .collect(),
                path.clone(),
            ));
        }
        let results = futures_util::future::join_all(futs).await;
        for (i, c) in candidates.iter().enumerate() {
            let local_ok = results[i].1 == 0;
            let remote_ok = results[candidates.len() + i].1 == 0;
            if local_ok || remote_ok {
                return Some(c.to_string());
            }
        }
        None
    };

    let branch_diff = |path: String, file: Option<String>, base: String| async move {
        let spec = format!("{base}...HEAD");
        let mut args = sv(&["-c", "core.quotePath=false", "diff"]);
        args.push(spec);
        args.push("--no-color".into());
        if let Some(f) = file {
            args.push("--".into());
            args.push(f);
        }
        let (out, _) = run_git_keep_out(args, path).await;
        out
    };

    // The folder's new files: `git diff` leaves them out.
    let (new_files, new_left) = if file.is_none() && scope != "branch" {
        untracked_diffs(&path).await
    } else {
        Default::default()
    };

    match scope.as_str() {
        "working" => {
            let out = working_diff(path.clone(), file.clone()).await;
            let out = joined_diffs(&out, &new_files);
            let scope_label = if out.is_empty() { "empty" } else { "working" };
            Json(
                json!({ "diff": out, "scope": scope_label, "baseBranch": Value::Null, "untracked": false, "untrackedLeft": new_left }),
            )
        }
        "branch" => {
            let base = resolve_base(path.clone()).await;
            let Some(base) = base else {
                return Json(json!({
                    "diff": "",
                    "scope": "empty",
                    "baseBranch": Value::Null,
                    "untracked": false,
                    "note": "no base branch"
                }));
            };
            let out = branch_diff(path.clone(), file.clone(), base.clone()).await;
            let scope_label = if out.is_empty() { "empty" } else { "branch" };
            Json(
                json!({ "diff": out, "scope": scope_label, "baseBranch": base, "untracked": false }),
            )
        }
        _ => {
            // "auto"
            let working = working_diff(path.clone(), file.clone()).await;
            if !working.is_empty() {
                return Json(
                    json!({ "diff": joined_diffs(&working, &new_files), "scope": "working", "baseBranch": Value::Null, "untracked": false, "untrackedLeft": new_left }),
                );
            }
            // Only new files, if anything, is uncommitted: a branch that is
            // ahead shows its commits too.
            let uncommitted = if new_files.is_empty() {
                "empty"
            } else {
                "working"
            };
            let base = resolve_base(path.clone()).await;
            let Some(base) = base else {
                return Json(
                    json!({ "diff": new_files, "scope": uncommitted, "baseBranch": Value::Null, "untracked": false, "untrackedLeft": new_left }),
                );
            };
            let spec = format!("{base}..HEAD");
            let (ahead_out, _) = run_git_keep_out(
                sv(&["rev-list", "--count"])
                    .into_iter()
                    .chain(std::iter::once(spec))
                    .collect(),
                path.clone(),
            )
            .await;
            let ahead: i64 = ahead_out.trim().parse().unwrap_or(0);
            if ahead == 0 {
                return Json(
                    json!({ "diff": new_files, "scope": uncommitted, "baseBranch": base, "untracked": false, "untrackedLeft": new_left }),
                );
            }
            let out = branch_diff(path.clone(), file.clone(), base.clone()).await;
            Json(
                json!({ "diff": joined_diffs(&out, &new_files), "scope": "branch", "baseBranch": base, "untracked": false, "untrackedLeft": new_left }),
            )
        }
    }
}

// ── /api/fs/search — `@` mention picker file/folder search ───────
// Faithful with workspace.py:_search_project: empty q = first-level
// entries (folders first), non-empty q = case-insensitive substring
// match on path with rank-then-position scoring.
#[derive(Deserialize)]
struct SearchQ {
    root: String,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

pub(crate) const SEARCH_SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "__pycache__",
    ".venv",
    "venv",
    "dist",
    "build",
    ".next",
    ".turbo",
    ".cache",
    ".mypy_cache",
    ".pytest_cache",
    ".idea",
    ".vscode",
];

pub(crate) fn search_should_skip_top_level(name: &str) -> bool {
    should_skip(name) || SEARCH_SKIP_DIRS.contains(&name)
}

/// Text search for the Files pane's "? query" filter: `git grep`, so it
/// honours .gitignore and skips binaries. Outside a repository, or with
/// no query, it answers an empty list.
async fn grep_files(Query(q): Query<SearchQ>) -> Json<Value> {
    Json(
        grep_in_root(q, |args, root| async move {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            run_git(&args, &root).await
        })
        .await,
    )
}

/// [`grep_files`], with `git` running git's arguments in the requested root.
/// No folder check here: git answers a root that is not a work tree with an
/// error code, which is the empty result below, so the path from the request
/// goes to git as it came.
async fn grep_in_root<G, F>(q: SearchQ, git: G) -> Value
where
    G: FnOnce(Vec<String>, String) -> F,
    F: std::future::Future<Output = (String, i32)>,
{
    let limit = q.limit.unwrap_or(200).clamp(1, 500);
    let query = q.q.as_deref().unwrap_or("").trim().to_string();
    if query.is_empty() || q.root.is_empty() {
        return json!([]);
    }
    let args = sv(&[
        "grep",
        "-n",
        "-I",
        "-i",
        "-F",
        "--no-color",
        "-e",
        &query,
        "--",
        ".",
    ]);
    let (out, rc) = git(args, q.root).await;
    if rc != 0 {
        return json!([]);
    }
    Value::Array(parse_grep(&out, limit))
}

/// Parse `git grep -n` lines (`path:line:text`) into `{ path, line, text }`,
/// keeping at most `limit` and cutting long lines.
pub(crate) fn parse_grep(out: &str, limit: usize) -> Vec<Value> {
    out.lines()
        .filter_map(|l| {
            let (path, rest) = l.split_once(':')?;
            let (line, text) = rest.split_once(':')?;
            let line: u64 = line.parse().ok()?;
            let text: String = text.trim().chars().take(240).collect();
            Some(json!({ "path": path, "line": line, "text": text }))
        })
        .take(limit)
        .collect()
}

async fn search_files(Query(q): Query<SearchQ>) -> Json<Value> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let root = std::path::PathBuf::from(&q.root);
    if !root.is_dir() {
        return Json(json!([]));
    }
    let query = q.q.as_deref().unwrap_or("").trim().to_lowercase();
    // Off-thread walk (tokio doesn't have a real fs walker; the Python
    // version used `asyncio.to_thread` for the same reason).
    let result = tokio::task::spawn_blocking(move || search_project(&root, &query, limit))
        .await
        .unwrap_or_default();
    Json(Value::Array(result))
}

fn search_project(root: &std::path::Path, q: &str, limit: usize) -> Vec<Value> {
    // Empty query → first-level entries, folders first.
    if q.is_empty() {
        let mut entries: Vec<(bool, String, Value)> = Vec::new();
        let rd = match std::fs::read_dir(root) {
            Ok(rd) => rd,
            Err(_) => return Vec::new(),
        };
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            if search_should_skip_top_level(&name) {
                continue;
            }
            let is_file = ent.file_type().map(|t| t.is_file()).unwrap_or(false);
            entries.push((
                is_file,
                name.to_lowercase(),
                json!({
                    "name": name,
                    "path": ent.path().to_string_lossy(),
                    "relative": name,
                    "type": if is_file { "file" } else { "folder" },
                }),
            ));
            if entries.len() >= limit {
                break;
            }
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        return entries.into_iter().map(|(_, _, v)| v).collect();
    }

    // Non-empty query: bounded BFS with skip rules + substring matching.
    const WALK_BUDGET: usize = 20_000;
    let result_cap = std::cmp::max(limit * 4, 200);
    let mut stack: std::collections::VecDeque<std::path::PathBuf> =
        std::collections::VecDeque::new();
    stack.push_back(root.to_path_buf());

    let mut hits: Vec<Ranked> = Vec::new();
    let mut seen = 0usize;

    while let Some(current) = stack.pop_front() {
        if seen >= WALK_BUDGET {
            break;
        }
        let rd = match std::fs::read_dir(&current) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        let mut children: Vec<std::fs::DirEntry> = rd.flatten().collect();
        children.sort_by_key(|e| {
            let is_file = e.file_type().map(|t| t.is_file()).unwrap_or(false);
            (is_file, e.file_name().to_string_lossy().to_lowercase())
        });
        for ent in children {
            seen += 1;
            let name = ent.file_name().to_string_lossy().to_string();
            if SEARCH_SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            if name.starts_with('.') && name != ".env" && name != ".env.local" {
                continue;
            }
            let rel_path = ent
                .path()
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| name.clone());
            let rel_lower = rel_path.to_lowercase();
            let name_lower = name.to_lowercase();
            let is_dir = ent.file_type().map(|t| t.is_dir()).unwrap_or(false);

            if let Some((rank, pos, len)) = score_hit(&name_lower, &rel_lower, is_dir, q) {
                hits.push(Ranked {
                    rank,
                    pos,
                    len,
                    rel_lower: rel_lower.clone(),
                    value: json!({
                        "name": name,
                        "path": ent.path().to_string_lossy(),
                        "relative": rel_path,
                        "type": if is_dir { "folder" } else { "file" },
                    }),
                });
            }

            if is_dir {
                stack.push_back(ent.path());
            }
            if hits.len() >= result_cap {
                break;
            }
        }
        if hits.len() >= result_cap {
            break;
        }
    }

    take_ranked(hits, limit)
}

/// A search hit and what ranks it ([`score_hit`]).
pub(crate) struct Ranked {
    pub(crate) rank: u8,
    pub(crate) pos: usize,
    pub(crate) len: usize,
    pub(crate) rel_lower: String,
    pub(crate) value: Value,
}

/// How an entry named `name_lower` at `rel_lower` (both lowercased) ranks
/// for the lowercased query `q`: (rank, position, length), none when it
/// doesn't match. A match in the name ranks before one in the path, and a
/// folder before a file.
pub(crate) fn score_hit(
    name_lower: &str,
    rel_lower: &str,
    is_dir: bool,
    q: &str,
) -> Option<(u8, usize, usize)> {
    if let Some(pos) = name_lower.find(q) {
        let rank: u8 = if is_dir { 0 } else { 1 };
        Some((rank, pos, name_lower.len()))
    } else if let Some(pos) = rel_lower.find(q) {
        let rank: u8 = if is_dir { 2 } else { 3 };
        Some((rank, pos, rel_lower.len()))
    } else {
        None
    }
}

/// The best `limit` of `hits`: by rank, then position, length and path.
pub(crate) fn take_ranked(mut hits: Vec<Ranked>, limit: usize) -> Vec<Value> {
    hits.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| a.pos.cmp(&b.pos))
            .then_with(|| a.len.cmp(&b.len))
            .then_with(|| a.rel_lower.cmp(&b.rel_lower))
    });
    hits.into_iter().take(limit).map(|s| s.value).collect()
}

#[cfg(test)]
mod tests {
    use axum::extract::Query;
    use axum::Json;
    use fleetify_core::git::trap::TrapRepo;

    /// The Files panel's git status and diffs run git in whatever folder it
    /// shows: none of the commands that folder's git config names runs.
    #[tokio::test]
    async fn the_git_panel_runs_no_command_the_folders_git_config_names() {
        let dir = tempfile::tempdir().unwrap();
        let trap = TrapRepo::create(dir.path());
        let path = trap.repo.to_string_lossy().into_owned();

        let Json(status) = super::git_status(Query(super::PathQ { path: path.clone() })).await;
        assert_eq!(status["branch"], "main", "{status}");
        assert!(status["modified"].to_string().contains("a.txt"), "{status}");
        trap.assert_untouched("the git status");

        for (file, scope) in [
            (None, "working"),
            (None, "branch"),
            (None, "auto"),
            (Some("a.txt"), "auto"),
        ] {
            let Json(diff) = super::git_diff(Query(super::DiffQ {
                path: path.clone(),
                file: file.map(String::from),
                scope: Some(scope.into()),
            }))
            .await;
            if scope != "branch" {
                assert!(diff["diff"].to_string().contains("+two"), "{diff}");
            }
            trap.assert_untouched(&format!("the {scope} diff of {file:?}"));
        }
    }

    #[test]
    fn the_editor_reads_only_regular_files_up_to_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("a.txt");
        std::fs::write(&small, "merhaba").unwrap();
        assert_eq!(read_text_capped(&small, 64).unwrap(), "merhaba");

        let big = dir.path().join("big.log");
        std::fs::write(&big, "x".repeat(65)).unwrap();
        assert!(read_text_capped(&big, 64)
            .unwrap_err()
            .contains("too large"));
        assert!(read_text_capped(dir.path(), 64).is_err(), "a directory");

        #[cfg(unix)]
        {
            // Opening a FIFO for reading blocks until a writer shows up.
            let fifo = dir.path().join("pipe");
            let made = fleetify_core::process::command("mkfifo")
                .arg(&fifo)
                .status();
            if made.is_ok_and(|s| s.success()) {
                assert_eq!(
                    read_text_capped(&fifo, 64).unwrap_err(),
                    "Not a regular file"
                );
            }
            assert!(read_text_capped(Path::new("/dev/zero"), 64).is_err());
        }
    }

    #[test]
    fn porcelain_status_keeps_the_first_entry_and_multibyte_names() {
        let out = " M ğüş.rs\0M  staged.rs\0R  new.rs\0old.rs\0?? yeni dosya.txt\0 D gone.rs\0";
        let lists = parse_porcelain_z(out);
        assert_eq!(lists.modified, ["ğüş.rs", "gone.rs"]);
        assert_eq!(lists.staged, ["staged.rs", "new.rs"]);
        assert_eq!(lists.untracked, ["yeni dosya.txt"]);
    }

    #[test]
    fn oneline_log_splits_long_hashes_at_the_space() {
        let commits =
            parse_oneline_log("1a2b3c4d5e fix: ünicode başlık\nabc1234 short\nlonelyhash\n");
        assert_eq!(commits[0]["hash"], "1a2b3c4d5e");
        assert_eq!(commits[0]["msg"], "fix: ünicode başlık");
        assert_eq!(commits[1]["hash"], "abc1234");
        assert_eq!(commits[2]["msg"], "");
    }

    use super::*;

    #[test]
    fn search_empty_query_lists_first_level_folders_first() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("src")).unwrap();
        std::fs::create_dir(tmp.path().join("docs")).unwrap();
        std::fs::create_dir(tmp.path().join("node_modules")).unwrap(); // must be skipped
        std::fs::write(tmp.path().join("README.md"), b"").unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), b"").unwrap();

        let v = search_project(tmp.path(), "", 50);
        let names: Vec<&str> = v.iter().map(|e| e["name"].as_str().unwrap()).collect();
        // node_modules excluded; folders before files; alpha-insensitive
        // within each group.
        assert_eq!(names, vec!["docs", "src", "Cargo.toml", "README.md"]);
    }

    #[test]
    fn search_matches_name_then_path_with_skip_rules() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("src")).unwrap();
        std::fs::create_dir(tmp.path().join(".git")).unwrap();
        std::fs::write(tmp.path().join("src/foo.rs"), b"").unwrap();
        std::fs::write(tmp.path().join("src/bar.rs"), b"").unwrap();
        std::fs::write(tmp.path().join(".git/foo.txt"), b"").unwrap();

        // .git is in SEARCH_SKIP_DIRS so its foo.txt is invisible.
        let v = search_project(tmp.path(), "foo", 50);
        let names: Vec<&str> = v.iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["foo.rs"]);
    }

    /// The text search hands the requested root to git as it came, with no
    /// check of the path first: a probe of a path from the request is what
    /// the code scan flagged, and git refuses a root that is no work tree on
    /// its own. A file is no folder, and git is asked all the same.
    #[tokio::test]
    async fn the_text_search_asks_git_about_the_root_without_probing_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "needle").unwrap();
        let root = file.to_string_lossy().into_owned();

        let mut asked = None;
        let found = grep_in_root(
            SearchQ {
                root: root.clone(),
                q: Some(" needle ".into()),
                limit: None,
            },
            |args, cwd| {
                asked = Some((args, cwd));
                async { ("a.txt:1:needle".to_string(), 0) }
            },
        )
        .await;

        let (args, cwd) = asked.expect("git is asked about a root that is a file");
        assert_eq!(cwd, root);
        assert!(args.iter().any(|a| a == "needle"), "{args:?}");
        assert_eq!(
            found,
            json!([{ "path": "a.txt", "line": 1, "text": "needle" }])
        );
    }
}

#[derive(Deserialize)]
struct TaskOutputQ {
    path: String,
}

/// The most of a task's output the Tasks pane reads at once: its tail.
const TASK_OUTPUT_TAIL: u64 = 64 * 1024;

/// Whether `path` is an agent's task output: a `*.output` file in a `tasks`
/// folder under the system's temporary folder (where Claude Code writes what
/// a command it left running prints). Nothing else is read.
fn is_task_output(path: &Path) -> bool {
    let Ok(real) = path.canonicalize() else {
        return false;
    };
    let in_tmp = [std::env::temp_dir(), PathBuf::from("/tmp")]
        .iter()
        .filter_map(|d| d.canonicalize().ok())
        .any(|d| real.starts_with(d));
    in_tmp
        && real.extension().is_some_and(|e| e == "output")
        && real
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == "tasks")
        && real.is_file()
}

/// `GET /api/fs/task-output?path=` → `{ text, size, modified }`: the last
/// 64 KB of a background task's output file, `null` when it is gone or is not
/// one (see `is_task_output`).
async fn task_output(Query(q): Query<TaskOutputQ>) -> Json<Value> {
    let path = PathBuf::from(&q.path);
    if !is_task_output(&path) {
        return Json(Value::Null);
    }
    let read = tokio::task::spawn_blocking(move || -> std::io::Result<Value> {
        use std::io::{Seek, SeekFrom};
        let mut f = std::fs::File::open(&path)?;
        let meta = f.metadata()?;
        let size = meta.len();
        let from = size.saturating_sub(TASK_OUTPUT_TAIL);
        f.seek(SeekFrom::Start(from))?;
        let mut buf = Vec::with_capacity((size - from) as usize);
        f.take(TASK_OUTPUT_TAIL).read_to_end(&mut buf)?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64);
        Ok(json!({
            "text": String::from_utf8_lossy(&buf),
            "size": size,
            "truncated": from > 0,
            "modified": modified,
        }))
    })
    .await;
    Json(match read {
        Ok(Ok(v)) => v,
        _ => Value::Null,
    })
}

#[derive(Deserialize)]
struct PortsQ {
    ports: String,
}

/// `GET /api/net/ports?ports=3000,5173` → the ports (at most 32) something
/// listens on at 127.0.0.1: whether a dev server is still up. Loopback only.
async fn open_ports(Query(q): Query<PortsQ>) -> Json<Value> {
    let ports: Vec<u16> = q
        .ports
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .filter(|p| *p > 0)
        .take(32)
        .collect();
    let checks = ports.into_iter().map(|port| async move {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
        let up = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            tokio::net::TcpStream::connect(addr),
        )
        .await
        .is_ok_and(|r| r.is_ok());
        up.then_some(port)
    });
    let open: Vec<u16> = futures_util::future::join_all(checks)
        .await
        .into_iter()
        .flatten()
        .collect();
    Json(json!(open))
}
