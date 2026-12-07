//! `/api/fs/*` workspace endpoints — faithful subset of
//! routers/workspace.py for the renderer's Files / Workspace panel:
//! directory listing + file read/write + create/delete/rename. The git
//! status/diff endpoints and the /ws/terminal WebSocket are Phase-3
//! follow-ups (those use the backend's own PTY subsystem; the Tauri
//! shell exposes its own native PTY via portable-pty in shell::pty,
//! used by the renderer's xterm-shell directly).

use std::io::Read;
use std::path::{Path, PathBuf};

use axum::extract::{DefaultBodyLimit, Query};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::routers::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/fs/dir", get(list_directory))
        .route(
            "/fs/file",
            get(read_file)
                .put(write_file)
                .layer(DefaultBodyLimit::max(MAX_SAVE_BODY_BYTES)),
        )
        .route("/fs/create", post(create_entry))
        .route("/fs/delete", axum::routing::delete(delete_entry))
        .route("/fs/rename", post(rename_entry))
        .route("/fs/git", get(git_status))
        .route("/fs/git/diff", get(git_diff))
        .route("/fs/search", get(search_files))
        .route("/fs/grep", get(grep_files))
        .route("/fs/task-output", get(task_output))
        .route("/net/ports", get(open_ports))
}

fn should_skip(name: &str) -> bool {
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
const MAX_EDIT_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Body limit for saving one: the file inside JSON, where escaping can
/// grow it. axum's 2 MiB default made every file over 2 MB unsavable.
const MAX_SAVE_BODY_BYTES: usize = 4 * MAX_EDIT_FILE_BYTES as usize;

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

#[derive(Deserialize)]
struct CreateBody {
    path: String,
    #[serde(default)]
    is_dir: bool,
}

async fn create_entry(Json(b): Json<CreateBody>) -> Json<Value> {
    let res = if b.is_dir {
        std::fs::create_dir_all(&b.path).map(|_| ())
    } else {
        if let Some(p) = std::path::Path::new(&b.path).parent() {
            let _ = std::fs::create_dir_all(p);
        }
        std::fs::write(&b.path, "").map(|_| ())
    };
    match res {
        Ok(_) => Json(json!({ "ok": true })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct DeleteBody {
    path: String,
}

async fn delete_entry(Json(b): Json<DeleteBody>) -> Json<Value> {
    // Off the async runtime: deleting a big tree (node_modules) takes
    // seconds.
    let res = tokio::task::spawn_blocking(move || {
        let p = Path::new(&b.path);
        if p.is_dir() {
            std::fs::remove_dir_all(p)
        } else {
            std::fs::remove_file(p)
        }
    })
    .await
    .unwrap_or_else(|e| Err(std::io::Error::other(e)));
    match res {
        Ok(_) => Json(json!({ "ok": true })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

#[derive(Deserialize)]
struct RenameBody {
    from: String,
    to: String,
}

async fn rename_entry(Json(b): Json<RenameBody>) -> Json<Value> {
    if let Some(p) = std::path::Path::new(&b.to).parent() {
        let _ = std::fs::create_dir_all(p);
    }
    match std::fs::rename(&b.from, &b.to) {
        Ok(_) => Json(json!({ "ok": true })),
        Err(e) => Json(json!({ "ok": false, "error": e.to_string() })),
    }
}

// ── /api/fs/git — branch + porcelain status + recent commits ─────
// Faithful with workspace.py git_status: fan out the probes in parallel.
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
struct GitStatusLists {
    staged: Vec<String>,
    modified: Vec<String>,
    untracked: Vec<String>,
}

/// Parse `git status --porcelain -z`. Trimming the whole output used to
/// eat the leading space of the first entry (` M a.rs` became `M a.rs`:
/// listed as staged, named `.rs`), and with a multi-byte name the shifted
/// byte offsets panicked the handler. `-z` also gives raw names, not
/// C-quoted ones, and puts a rename's old path in a field of its own.
fn parse_porcelain_z(out: &str) -> GitStatusLists {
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
fn parse_oneline_log(out: &str) -> Vec<Value> {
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
    let (branch_r, status_r, log_r, diff_r, prefix_r) = tokio::join!(
        run_git(&["rev-parse", "--abbrev-ref", "HEAD"], &path),
        run_git(&["status", "--porcelain", "-z"], &path),
        run_git(&["log", "--oneline", "-8"], &path),
        run_git(&["diff", "--stat"], &path),
        // The status names files from the repository's top: the folder's
        // own path in it ("" at the top, else ending in "/") places them.
        run_git(&["rev-parse", "--show-prefix"], &path),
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
        "prefix": prefix_r.0.trim_end_matches(['\r', '\n']),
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
                "diff --git a/{f} b/{f}\nnew file mode 100644\n--- /dev/null\n+++ b/{f}\n@@ -0,0 +1,{} @@\n",
                lines.len()
            );
            let tail = if added.is_empty() { "" } else { "\n" };
            return Json(json!({
                "diff": format!("{header}{added}{tail}"),
                "untracked": true,
            }));
        }
    }

    let working_diff = |path: String, file: Option<String>| async move {
        let mut args = sv(&["diff", "HEAD", "--no-color"]);
        if let Some(f) = file.clone() {
            args.push("--".into());
            args.push(f);
        }
        let (out, rc) = run_git_keep_out(args, path.clone()).await;
        if rc != 0 && out.is_empty() {
            let mut args2 = sv(&["diff", "--no-color"]);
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
        let mut args = sv(&["diff"]);
        args.push(spec);
        args.push("--no-color".into());
        if let Some(f) = file {
            args.push("--".into());
            args.push(f);
        }
        let (out, _) = run_git_keep_out(args, path).await;
        out
    };

    match scope.as_str() {
        "working" => {
            let out = working_diff(path.clone(), file.clone()).await;
            let scope_label = if out.is_empty() { "empty" } else { "working" };
            Json(
                json!({ "diff": out, "scope": scope_label, "baseBranch": Value::Null, "untracked": false }),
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
                    json!({ "diff": working, "scope": "working", "baseBranch": Value::Null, "untracked": false }),
                );
            }
            let base = resolve_base(path.clone()).await;
            let Some(base) = base else {
                return Json(
                    json!({ "diff": "", "scope": "empty", "baseBranch": Value::Null, "untracked": false }),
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
                    json!({ "diff": "", "scope": "empty", "baseBranch": base, "untracked": false }),
                );
            }
            let out = branch_diff(path.clone(), file.clone(), base.clone()).await;
            Json(json!({ "diff": out, "scope": "branch", "baseBranch": base, "untracked": false }))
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

const SEARCH_SKIP_DIRS: &[&str] = &[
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

fn search_should_skip_top_level(name: &str) -> bool {
    should_skip(name) || SEARCH_SKIP_DIRS.contains(&name)
}

/// The most of `git grep`'s output read for one search: lines can be
/// megabytes long (a minified bundle in the repository).
const GREP_OUTPUT_CAP: u64 = 8 * 1024 * 1024;

/// Text search for the Files pane's "? query" filter: `git grep`, so it
/// honours .gitignore and skips binaries. Outside a repository, or with
/// no query, it answers an empty list.
///
/// git's output is read as it comes, and git is stopped once `limit` hits
/// are in: a one-letter query in a big repository prints far more than is
/// kept, all of which `.output()` held in memory, and past the timeout
/// nothing was answered. What was found by the timeout is answered now.
async fn grep_files(Query(q): Query<SearchQ>) -> Json<Value> {
    use tokio::io::AsyncReadExt;

    let limit = q.limit.unwrap_or(200).clamp(1, 500);
    let query = q.q.as_deref().unwrap_or("").trim().to_string();
    if query.is_empty() || !std::path::Path::new(&q.root).is_dir() {
        return Json(json!([]));
    }
    // With `-z` a path is printed as it is, not C-quoted, and ends at a NUL
    // rather than at the first ':', which a path can hold.
    let args = [
        "-c",
        "core.quotePath=false",
        "grep",
        "-n",
        "-z",
        "-I",
        "-i",
        "-F",
        "--no-color",
        "-e",
        &query,
        "--",
        ".",
    ];
    let mut hits = Vec::new();
    let search = async {
        let mut child = fleetify_core::git::tokio_command(Some(Path::new(&q.root)), &args)
            .await?
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        if let Some(out) = child.stdout.take() {
            let out = tokio::io::BufReader::new(out.take(GREP_OUTPUT_CAP));
            read_grep(out, limit, &mut hits).await;
        }
        // Enough is read: git stops rather than search on.
        let _ = child.start_kill();
        child.wait().await.map(|_| ())
    };
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), search).await;
    Json(Value::Array(hits))
}

/// Read `git grep -n -z` records (`path\0line\0text\n`) into `{ path, line,
/// text }` until there are `limit`, cutting long lines.
async fn read_grep(
    mut out: impl tokio::io::AsyncBufRead + Unpin,
    limit: usize,
    hits: &mut Vec<Value>,
) {
    use tokio::io::AsyncBufReadExt;

    let (mut path, mut line, mut text) = (Vec::new(), Vec::new(), Vec::new());
    while hits.len() < limit {
        path.clear();
        line.clear();
        text.clear();
        let whole = matches!(out.read_until(0, &mut path).await, Ok(n) if n > 0)
            && matches!(out.read_until(0, &mut line).await, Ok(n) if n > 0)
            && matches!(out.read_until(b'\n', &mut text).await, Ok(n) if n > 0);
        if !whole {
            break;
        }
        if let Some(hit) = grep_hit(&path, &line, &text) {
            hits.push(hit);
        }
    }
}

/// One `git grep -n -z` record from its fields, each with its end: the
/// path, the line number and the line.
fn grep_hit(path: &[u8], line: &[u8], text: &[u8]) -> Option<Value> {
    let path = String::from_utf8_lossy(path.strip_suffix(b"\0")?);
    let line: u64 = std::str::from_utf8(line.strip_suffix(b"\0")?)
        .ok()?
        .parse()
        .ok()?;
    let text = String::from_utf8_lossy(text.strip_suffix(b"\n").unwrap_or(text));
    let text: String = text.trim().chars().take(240).collect();
    Some(json!({ "path": path, "line": line, "text": text }))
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

    struct Scored {
        rank: u8,
        pos: usize,
        len: usize,
        rel_lower: String,
        value: Value,
    }
    let mut hits: Vec<Scored> = Vec::new();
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

            if let Some(pos) = name_lower.find(q) {
                let rank: u8 = if is_dir { 0 } else { 1 };
                hits.push(Scored {
                    rank,
                    pos,
                    len: name_lower.len(),
                    rel_lower: rel_lower.clone(),
                    value: json!({
                        "name": name,
                        "path": ent.path().to_string_lossy(),
                        "relative": rel_path,
                        "type": if is_dir { "folder" } else { "file" },
                    }),
                });
            } else if let Some(pos) = rel_lower.find(q) {
                let rank: u8 = if is_dir { 2 } else { 3 };
                hits.push(Scored {
                    rank,
                    pos,
                    len: rel_lower.len(),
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
/// listens on at 127.0.0.1 or ::1: whether a dev server is still up. A
/// server bound to `localhost` is often on ::1 alone (Vite on Node 17 and
/// later, macOS). Loopback only.
async fn open_ports(Query(q): Query<PortsQ>) -> Json<Value> {
    let ports: Vec<u16> = q
        .ports
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .filter(|p| *p > 0)
        .take(32)
        .collect();
    let checks = ports.into_iter().map(|port| async move {
        let (v4, v6) = tokio::join!(
            answers(std::net::Ipv4Addr::LOCALHOST.into(), port),
            answers(std::net::Ipv6Addr::LOCALHOST.into(), port),
        );
        (v4 || v6).then_some(port)
    });
    let open: Vec<u16> = futures_util::future::join_all(checks)
        .await
        .into_iter()
        .flatten()
        .collect();
    Json(json!(open))
}

/// Whether something takes a connection at `ip:port` within 300 ms.
async fn answers(ip: std::net::IpAddr, port: u16) -> bool {
    tokio::time::timeout(
        std::time::Duration::from_millis(300),
        tokio::net::TcpStream::connect(std::net::SocketAddr::new(ip, port)),
    )
    .await
    .is_ok_and(|r| r.is_ok())
}
