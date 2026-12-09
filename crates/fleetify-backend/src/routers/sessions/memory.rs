//! A session's memory entries and the agent memory files of its folder.

use super::*;

/// The CLAUDE.md memory files that govern a session: the project CLAUDE.md (in
/// the session cwd) and the user-global ~/.claude/CLAUDE.md. Missing files are
/// omitted. Distinct from `get_memory` (the session_memory notes table).
pub(super) fn collect_claude_memory_files(cwd: &str, home: &str) -> Vec<Value> {
    let mut candidates: Vec<(std::path::PathBuf, &str)> = Vec::new();
    if !cwd.is_empty() {
        candidates.push((std::path::Path::new(cwd).join("CLAUDE.md"), "project"));
    }
    if !home.is_empty() {
        candidates.push((
            std::path::Path::new(home).join(".claude").join("CLAUDE.md"),
            "user",
        ));
    }
    let mut out: Vec<Value> = Vec::new();
    for (path, scope) in candidates {
        if let Ok(content) = std::fs::read_to_string(&path) {
            out.push(json!({
                "path": path.to_string_lossy(),
                "content": trunc(&content, 20_000),
                "scope": scope,
            }));
        }
    }
    out
}

/// `GET /api/sessions/{id}/memory-files` — the CLAUDE.md memory files governing
/// the session (project + user-global). Distinct from `/memory` (session_memory).
pub(super) async fn get_memory_files(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let cwd = s
        .worktree_path
        .clone()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| s.project_path.clone());
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let files = collect_claude_memory_files(&cwd, &home);
    Ok(Json(json!({ "files": files })))
}

/// The folder name Claude Code keeps a project's data under in
/// `~/.claude/projects`: the project's path with every character that is not
/// an ASCII letter or digit turned into `-` (`/a/mw3_app` → `-a-mw3-app`).
fn claude_project_slug(path: &str) -> String {
    path.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The `key: value` lines of a memory file's front matter (between the
/// leading `---` lines), nested keys included, and the body after it.
fn split_front_matter(text: &str) -> (Vec<(String, String)>, String) {
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (Vec::new(), text.to_string());
    };
    let Some(end) = rest.find("\n---") else {
        return (Vec::new(), text.to_string());
    };
    let head = &rest[..end];
    let body = rest[end + 4..]
        .trim_start_matches(['-', '\r'])
        .trim_start_matches('\n');
    let pairs = head
        .lines()
        .filter_map(|l| {
            let (k, v) = l.trim().split_once(':')?;
            let v = v.trim().trim_matches(['"', '\'']).to_string();
            Some((k.trim().to_string(), v))
        })
        .collect();
    (pairs, body.to_string())
}

/// Whether `path`, links followed, lies inside `root` (links followed too).
/// A memory or instruction file that links out of the folder it is found in
/// is left out, so the pane never shows or saves over a file elsewhere as
/// if it were this project's or this account's.
fn resolves_inside(path: &std::path::Path, root: &std::path::Path) -> bool {
    match (std::fs::canonicalize(path), std::fs::canonicalize(root)) {
        (Ok(p), Ok(r)) => p.starts_with(r),
        _ => false,
    }
}

fn modified_ms(path: &std::path::Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

/// The most characters of one memory file the pane is sent. A longer file is
/// cut there and marked `truncated`, so the pane never saves the cut text
/// over the whole file.
const AGENT_MEMORY_MAX_CHARS: usize = 20_000;

/// `text` cut to [`AGENT_MEMORY_MAX_CHARS`], and whether it was cut.
fn cut(text: &str) -> (String, bool) {
    let out = trunc(text, AGENT_MEMORY_MAX_CHARS);
    let cut = out.len() < text.len();
    (out, cut)
}

/// What the agent itself remembers for session `s`'s project, and the
/// instruction files it reads: Claude Code's memory notes
/// (`<config dir>/projects/<project>/memory/*.md`, kept for the repository
/// even when the session runs in a worktree, so the project folder comes
/// first), their `MEMORY.md` index, and the CLAUDE.md / AGENTS.md files of
/// the project and of the user.
///
/// `claude_dir` is the Claude Code config dir of the session's account
/// (`~/.claude`, or the account's `CLAUDE_CONFIG_DIR`), where Claude Code
/// keeps both its project memory and the user's CLAUDE.md. A file that
/// cannot be read is left out, so the pane never shows it as empty.
pub(super) fn collect_agent_memory(s: &Session, home: &str, claude_dir: &std::path::Path) -> Value {
    let cwd = s
        .worktree_path
        .clone()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| s.project_path.clone());
    let mut roots: Vec<String> = vec![s.project_path.clone()];
    if cwd != s.project_path {
        roots.push(cwd.clone());
    }
    roots.retain(|r| !r.is_empty());

    let projects = claude_dir.join("projects");
    let mut entries: Vec<Value> = Vec::new();
    let mut index: Option<Value> = None;
    let mut memory_dir: Option<String> = None;
    for root in &roots {
        let dir = projects.join(claude_project_slug(root)).join("memory");
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        memory_dir.get_or_insert_with(|| dir.to_string_lossy().into_owned());
        let mut files: Vec<std::path::PathBuf> = read
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "md") && p.is_file())
            .collect();
        files.sort();
        // The index of this folder's notes, which a deleted note's line is
        // removed from: each folder (project, worktree) has its own.
        let own_index = dir.join("MEMORY.md");
        let own_index = (own_index.is_file() && resolves_inside(&own_index, &dir))
            .then(|| own_index.to_string_lossy().into_owned());
        for path in files {
            if !resolves_inside(&path, &dir) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let file = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if file == "MEMORY.md" {
                if index.is_none() {
                    let (content, truncated) = cut(&text);
                    index = Some(json!({
                        "path": path.to_string_lossy(),
                        "content": content,
                        "truncated": truncated,
                        "modified": modified_ms(&path),
                    }));
                }
                continue;
            }
            let (meta, body) = split_front_matter(&text);
            let get = |k: &str| {
                meta.iter()
                    .find(|(mk, _)| mk == k)
                    .map(|(_, v)| v.clone())
                    .filter(|v| !v.is_empty())
            };
            let (body, truncated) = cut(body.trim());
            entries.push(json!({
                "path": path.to_string_lossy(),
                "file": file,
                "name": get("name").unwrap_or_else(|| file.trim_end_matches(".md").to_string()),
                "description": get("description"),
                "type": get("type"),
                "body": body,
                "truncated": truncated,
                "index_path": own_index,
                "modified": modified_ms(&path),
            }));
        }
    }

    let mut instructions: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    // `root`: the folder the file must resolve inside (the project, or the
    // agent's config dir).
    let mut add = |path: std::path::PathBuf, scope: &str, root: &std::path::Path| {
        if !path.is_file() || !resolves_inside(&path, root) || !seen.insert(path.clone()) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let (content, truncated) = cut(&text);
        instructions.push(json!({
            "path": path.to_string_lossy(),
            "scope": scope,
            "content": content,
            "truncated": truncated,
            "modified": modified_ms(&path),
        }));
    };
    for name in [
        "CLAUDE.md",
        "CLAUDE.local.md",
        ".claude/CLAUDE.md",
        "AGENTS.md",
    ] {
        add(
            std::path::Path::new(&cwd).join(name),
            "project",
            std::path::Path::new(&cwd),
        );
    }
    add(claude_dir.join("CLAUDE.md"), "user", claude_dir);
    if !home.is_empty() {
        let codex = std::path::Path::new(home).join(".codex");
        add(codex.join("AGENTS.md"), "user", &codex);
    }

    json!({
        "memory_dir": memory_dir,
        "index": index,
        "entries": entries,
        "instructions": instructions,
    })
}

/// `GET /api/sessions/{id}/agent-memory` — [`collect_agent_memory`].
pub(super) async fn get_agent_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let (home, claude_dir) = agent_memory_dirs(&st, &s).await;
    let out = tokio::task::spawn_blocking(move || collect_agent_memory(&s, &home, &claude_dir))
        .await
        .unwrap_or_else(|_| json!({ "entries": [], "instructions": [] }));
    Ok(Json(out))
}

/// The user's home and the Claude Code config dir of session `s`'s account.
/// Claude Code keeps its memory and the user's CLAUDE.md in the config dir of
/// the account the session runs on: that account's CLAUDE_CONFIG_DIR, else
/// the System account's dir. Only a Claude session's own account is a Claude
/// account; for any other agent, Claude's main account (`None`) says where
/// its files are.
async fn agent_memory_dirs(st: &AppState, s: &Session) -> (String, std::path::PathBuf) {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let claude_session = matches!(s.tool.as_str(), "claude-code" | "claude");
    let account_env = crate::services::accounts::resolve_env(
        &st.auth.pool,
        "claude-code",
        if claude_session {
            s.account_id.as_deref()
        } else {
            None
        },
        s.user_id.as_deref().unwrap_or(""),
    )
    .await;
    let claude_dir = account_env
        .into_iter()
        .find(|(k, v)| k == crate::services::accounts::CLAUDE_CONFIG_DIR && !v.is_empty())
        .map(|(_, v)| std::path::PathBuf::from(v))
        .unwrap_or_else(crate::services::accounts::claude_system_config_dir);
    (home, claude_dir)
}

/// The folders the Memories pane may read and write agent files in, for
/// session `s`: its memory folders (whose notes may also be deleted), the
/// project (its CLAUDE.md / AGENTS.md), and the agents' config dirs.
fn agent_memory_roots(
    s: &Session,
    home: &str,
    claude_dir: &std::path::Path,
) -> Vec<(std::path::PathBuf, bool)> {
    let cwd = s
        .worktree_path
        .clone()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| s.project_path.clone());
    let mut out: Vec<(std::path::PathBuf, bool)> = Vec::new();
    for root in [&s.project_path, &cwd] {
        if !root.is_empty() {
            out.push((
                claude_dir
                    .join("projects")
                    .join(claude_project_slug(root))
                    .join("memory"),
                true,
            ));
        }
    }
    if !cwd.is_empty() {
        out.push((std::path::PathBuf::from(&cwd), false));
    }
    out.push((claude_dir.to_path_buf(), false));
    if !home.is_empty() {
        out.push((std::path::Path::new(home).join(".codex"), false));
    }
    out
}

/// The root `path` belongs to, by the pane's own naming of it: the most
/// specific of `roots` it lies in, read from its words alone (absolute, no
/// `.` or `..`). Each file is bound to that one folder, so a project
/// CLAUDE.md that links to the user's can't be saved as the project's.
fn root_of<'a>(
    path: &std::path::Path,
    roots: &'a [(std::path::PathBuf, bool)],
) -> Option<&'a (std::path::PathBuf, bool)> {
    use std::path::Component;
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return None;
    }
    roots
        .iter()
        .filter(|(r, _)| path.starts_with(r))
        .max_by_key(|(r, _)| r.components().count())
}

/// For a read or a save: `path`'s root (links resolved) and where `path`
/// resolves under it, when that is a Markdown file inside that same root (one
/// holding notes, when `notes`). `None` for anything else.
fn resolve_in_root(
    path: &str,
    roots: &[(std::path::PathBuf, bool)],
    notes: bool,
) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let given = std::path::Path::new(path);
    let (root, holds_notes) = root_of(given, roots)?;
    if notes && !holds_notes {
        return None;
    }
    let root = std::fs::canonicalize(root).ok()?;
    let target = std::fs::canonicalize(given).ok()?;
    if !target.is_file() || target.extension().is_none_or(|x| x != "md") {
        return None;
    }
    let rel = target.strip_prefix(&root).ok()?.to_path_buf();
    Some((root, rel))
}

/// For a delete: `path`'s notes root (links resolved) and `path` as named
/// under it, so the note's own entry is removed: a note that links to
/// another loses the link, not the other note.
fn entry_in_root(
    path: &str,
    roots: &[(std::path::PathBuf, bool)],
) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let given = std::path::Path::new(path);
    let (root, holds_notes) = root_of(given, roots)?;
    if !holds_notes || given.extension().is_none_or(|x| x != "md") {
        return None;
    }
    let rel = given.strip_prefix(root).ok()?.to_path_buf();
    Some((std::fs::canonicalize(root).ok()?, rel))
}

/// Opening and removing files beneath a root without following a link on
/// the way: each folder is opened from the one before it with `O_NOFOLLOW`,
/// so nothing swapped in after the checks can send the read, write or
/// delete out of the root.
#[cfg(unix)]
mod beneath {
    use std::ffi::{CString, OsStr};
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Component, Path};

    fn cstr(s: &OsStr) -> io::Result<CString> {
        CString::new(s.as_bytes()).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
    }

    fn owned(fd: libc::c_int) -> io::Result<OwnedFd> {
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `fd` was just returned open by `open`/`openat` and is owned
        // by nothing else, so the OwnedFd is its only owner and closes it.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// The folder holding `rel`'s last part, and that part's name. `root` is
    /// a resolved path (no links in it), so the walk starts at `/` and opens
    /// every folder down to it, and on through `rel`, from the one before
    /// with `O_NOFOLLOW`: a folder or link swapped in anywhere along the way
    /// after the checks fails the walk instead of redirecting it.
    fn parent(root: &Path, rel: &Path) -> io::Result<(OwnedFd, CString)> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
        if !root.is_absolute() {
            return Err(invalid());
        }
        let slash = cstr(OsStr::new("/"))?;
        // SAFETY: `slash` is a valid NUL-terminated path that outlives the call.
        let mut dir = owned(unsafe {
            libc::open(
                slash.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })?;
        let full = root.join(rel);
        let parts: Vec<Component> = full
            .components()
            .filter(|c| !matches!(c, Component::RootDir))
            .collect();
        let (last, dirs) = parts.split_last().ok_or_else(invalid)?;
        for part in dirs {
            let Component::Normal(name) = part else {
                return Err(invalid());
            };
            let name = cstr(name)?;
            // SAFETY: `dir` is an open directory fd and `name` a valid
            // NUL-terminated name, both alive for the call.
            dir = owned(unsafe {
                libc::openat(
                    dir.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            })?;
        }
        let Component::Normal(name) = last else {
            return Err(invalid());
        };
        Ok((dir, cstr(name)?))
    }

    /// Open `rel` under `root` to read it, or to write it over.
    pub(super) fn open(root: &Path, rel: &Path, write: bool) -> io::Result<std::fs::File> {
        let (dir, name) = parent(root, rel)?;
        let mode = if write {
            libc::O_WRONLY | libc::O_TRUNC
        } else {
            libc::O_RDONLY
        };
        // SAFETY: `dir` is an open directory fd and `name` a valid
        // NUL-terminated name, both alive for the call.
        let fd = owned(unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                mode | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        })?;
        Ok(std::fs::File::from(fd))
    }

    /// Remove the entry `rel` under `root` (a link itself, not what it links to).
    pub(super) fn unlink(root: &Path, rel: &Path) -> io::Result<()> {
        let (dir, name) = parent(root, rel)?;
        // SAFETY: `dir` is an open directory fd and `name` a valid
        // NUL-terminated name, both alive for the call.
        if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Elsewhere (Windows): std has no `openat`, so each folder on the way is
/// checked just before the open and refused when it is a link or a junction
/// (a reparse point), and the file itself is opened as the reparse point it
/// may be and refused when it is one, before anything is written to it.
#[cfg(not(unix))]
mod beneath {
    use std::io;
    use std::path::Path;

    /// `FILE_ATTRIBUTE_REPARSE_POINT`: a symlink, a junction or a mount point.
    #[cfg(windows)]
    const REPARSE_POINT: u32 = 0x400;
    /// `FILE_FLAG_OPEN_REPARSE_POINT`: open the reparse point itself, not
    /// what it points to.
    #[cfg(windows)]
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    fn is_link(m: &std::fs::Metadata) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            m.file_type().is_symlink() || m.file_attributes() & REPARSE_POINT != 0
        }
        #[cfg(not(windows))]
        {
            m.file_type().is_symlink()
        }
    }

    fn refused() -> io::Error {
        io::Error::new(io::ErrorKind::PermissionDenied, "a link on the way")
    }

    /// Refuse when any folder of `rel` under `root` (and, with `last`, the
    /// file itself) is a link.
    fn no_links(root: &Path, rel: &Path, last: bool) -> io::Result<()> {
        let parts: Vec<_> = rel.components().collect();
        let upto = if last {
            parts.len()
        } else {
            parts.len().saturating_sub(1)
        };
        let mut p = root.to_path_buf();
        for c in &parts[..upto] {
            p.push(c);
            if is_link(&std::fs::symlink_metadata(&p)?) {
                return Err(refused());
            }
        }
        Ok(())
    }

    pub(super) fn open(root: &Path, rel: &Path, write: bool) -> io::Result<std::fs::File> {
        no_links(root, rel, false)?;
        let mut o = std::fs::OpenOptions::new();
        if write {
            o.write(true);
        } else {
            o.read(true);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            o.custom_flags(OPEN_REPARSE_POINT);
        }
        let f = o.open(root.join(rel))?;
        if is_link(&f.metadata()?) {
            return Err(refused());
        }
        // emptied only once it is known to be the file itself
        if write {
            f.set_len(0)?;
        }
        Ok(f)
    }

    /// Remove the entry `rel` under `root` (a link itself, not what it links to).
    pub(super) fn unlink(root: &Path, rel: &Path) -> io::Result<()> {
        no_links(root, rel, false)?;
        std::fs::remove_file(root.join(rel))
    }
}

#[derive(Deserialize)]
pub(super) struct AgentFileQuery {
    path: String,
}

#[derive(Deserialize)]
pub(super) struct AgentFileWrite {
    path: String,
    content: String,
}

/// `GET /api/sessions/{id}/agent-memory/file?path=` — one of the session's
/// agent memory or instruction files, read whole, only from inside the
/// folders [`agent_memory_roots`] names.
pub(super) async fn read_agent_memory_file(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Query(q): Query<AgentFileQuery>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let (home, claude_dir) = agent_memory_dirs(&st, &s).await;
    tokio::task::spawn_blocking(move || {
        let roots = agent_memory_roots(&s, &home, &claude_dir);
        let (root, rel) = resolve_in_root(&q.path, &roots, false)
            .ok_or_else(|| ApiError::Forbidden("not one of this session's memory files".into()))?;
        let mut text = String::new();
        std::io::Read::read_to_string(
            &mut beneath::open(&root, &rel, false)
                .map_err(|e| ApiError::Internal(e.to_string()))?,
            &mut text,
        )
        .map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(Json(json!({ "content": text })))
    })
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?
}

/// `PUT /api/sessions/{id}/agent-memory/file` — save one of the session's
/// agent memory or instruction files. The target is checked where it is at
/// the moment of saving, so a link put in its place since the pane listed it
/// can't send the write elsewhere.
pub(super) async fn save_agent_memory_file(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(b): Json<AgentFileWrite>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let (home, claude_dir) = agent_memory_dirs(&st, &s).await;
    tokio::task::spawn_blocking(move || {
        let roots = agent_memory_roots(&s, &home, &claude_dir);
        let (root, rel) = resolve_in_root(&b.path, &roots, false)
            .ok_or_else(|| ApiError::Forbidden("not one of this session's memory files".into()))?;
        std::io::Write::write_all(
            &mut beneath::open(&root, &rel, true).map_err(|e| ApiError::Internal(e.to_string()))?,
            b.content.as_bytes(),
        )
        .map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(Json(json!({ "ok": true })))
    })
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?
}

/// `DELETE /api/sessions/{id}/agent-memory/file?path=` — delete one of the
/// agent's memory notes; only a note inside the session's memory folders.
pub(super) async fn delete_agent_memory_file(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Query(q): Query<AgentFileQuery>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let (home, claude_dir) = agent_memory_dirs(&st, &s).await;
    tokio::task::spawn_blocking(move || {
        let roots = agent_memory_roots(&s, &home, &claude_dir);
        let (root, rel) = entry_in_root(&q.path, &roots)
            .ok_or_else(|| ApiError::Forbidden("not one of this session's memory notes".into()))?;
        beneath::unlink(&root, &rel).map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(Json(json!({ "ok": true })))
    })
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?
}

/// The most notes [`list_session_memory`] returns.
pub(crate) const MEMORY_LIST_MAX: i64 = 200;

/// The memory session `s` sees, newest first: its own notes, and those any
/// session of the same user on the same project saved
/// (`from_other_session`). Another user's sessions on that folder share
/// nothing. At most `limit` notes, `limit` held to 1..=[`MEMORY_LIST_MAX`].
///
/// The window reads it here (`GET /api/sessions/{id}/memory`), the memory
/// sidecar's `recall` through `GET /api/internal/memory`.
pub(crate) async fn list_session_memory(
    pool: &sqlx::SqlitePool,
    s: &Session,
    limit: i64,
) -> Result<Vec<Value>, ApiError> {
    let rows: Vec<(String, String, String, String, String, String, String)> = sqlx::query_as(
        "SELECT id,session_id,title,content,kind,created_at,created_by \
             FROM session_memory WHERE session_id = ? \
             OR (project_path IS NOT NULL AND project_path = ? \
                 AND session_id IN (SELECT id FROM sessions WHERE user_id IS ?)) \
             ORDER BY created_at DESC LIMIT ?",
    )
    .bind(&s.id)
    .bind(&s.project_path)
    .bind(&s.user_id)
    .bind(limit.clamp(1, MEMORY_LIST_MAX))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(rid, sid, title, content, kind, created_at, by)| {
            json!({"id": rid, "title": title, "content": content, "kind": kind,
                   "created_at": created_at, "created_by": by,
                   "from_other_session": sid != s.id})
        })
        .collect())
}

/// Save a note in session `s`'s memory and return it. `created_by` says who
/// wrote it: `user` from the window (`POST /api/sessions/{id}/memory`),
/// `agent` from the memory sidecar's `remember` (`POST /api/internal/memory`).
///
/// The title and content are trimmed, and either one empty is a 400; they
/// are cut to 300 and 4000 characters. A kind outside [`MEMORY_KINDS`] is
/// saved as `note`. The note carries the session's project, so every
/// session on that project recalls it.
pub(crate) async fn add_session_memory(
    pool: &sqlx::SqlitePool,
    s: &Session,
    title: &str,
    content: &str,
    kind: &str,
    created_by: &str,
) -> Result<Value, ApiError> {
    let title = title.trim();
    let content = content.trim();
    if title.is_empty() || content.is_empty() {
        return Err(ApiError::BadRequest(
            "title and content are required".into(),
        ));
    }
    let mut kind = kind.trim().to_lowercase();
    if !MEMORY_KINDS.contains(&kind.as_str()) {
        kind = "note".into();
    }
    let rid = uuid::Uuid::new_v4().to_string();
    let created = chrono::Utc::now().to_rfc3339();
    let pp: Option<&str> = if s.project_path.is_empty() {
        None
    } else {
        Some(s.project_path.as_str())
    };
    let title_t = trunc(title, 300);
    let content_t = trunc(content, 4000);
    sqlx::query(
        "INSERT INTO session_memory (id,session_id,project_path,title,content,kind,created_at,created_by) \
         VALUES (?,?,?,?,?,?,?,?)",
    )
    .bind(&rid)
    .bind(&s.id)
    .bind(pp)
    .bind(title_t.as_str())
    .bind(content_t.as_str())
    .bind(&kind)
    .bind(&created)
    .bind(created_by)
    .execute(pool)
    .await?;
    Ok(json!({"id": rid, "title": title_t, "content": content_t,
        "kind": kind, "created_at": created, "created_by": created_by}))
}

pub(super) async fn get_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let notes = list_session_memory(&st.auth.pool, &s, MEMORY_LIST_MAX).await?;
    Ok(Json(Value::Array(notes)))
}

#[derive(Deserialize)]
pub(super) struct MemCreate {
    title: String,
    content: String,
    #[serde(default = "note_kind")]
    kind: String,
}

fn note_kind() -> String {
    "note".into()
}

pub(super) async fn create_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path(id): Path<String>,
    Json(b): Json<MemCreate>,
) -> Result<Json<Value>, ApiError> {
    let s = owned(&st, &id, &user.id).await?;
    let note = add_session_memory(&st.auth.pool, &s, &b.title, &b.content, &b.kind, "user").await?;
    Ok(Json(note))
}

#[derive(Deserialize)]
pub(super) struct MemUpdate {
    title: Option<String>,
    content: Option<String>,
    kind: Option<String>,
}

pub(super) async fn update_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path((id, item)): Path<(String, String)>,
    Json(b): Json<MemUpdate>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    let exists: Option<(String,)> =
        sqlx::query_as("SELECT id FROM session_memory WHERE id = ? AND session_id = ?")
            .bind(&item)
            .bind(&id)
            .fetch_optional(&st.auth.pool)
            .await?;
    if exists.is_none() {
        return Err(ApiError::NotFound("Memory item not found".into()));
    }
    if let Some(t) = b.title.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
        sqlx::query("UPDATE session_memory SET title = ? WHERE id = ?")
            .bind(trunc(t, 300))
            .bind(&item)
            .execute(&st.auth.pool)
            .await?;
    }
    if let Some(c) = b
        .content
        .as_ref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        sqlx::query("UPDATE session_memory SET content = ? WHERE id = ?")
            .bind(trunc(c, 4000))
            .bind(&item)
            .execute(&st.auth.pool)
            .await?;
    }
    if let Some(k) = b.kind.as_ref().map(|s| s.trim().to_lowercase()) {
        if MEMORY_KINDS.contains(&k.as_str()) {
            sqlx::query("UPDATE session_memory SET kind = ? WHERE id = ?")
                .bind(&k)
                .bind(&item)
                .execute(&st.auth.pool)
                .await?;
        }
    }
    let r: (String, String, String, String, String, String) = sqlx::query_as(
        "SELECT id,title,content,kind,created_at,created_by FROM session_memory WHERE id = ?",
    )
    .bind(&item)
    .fetch_one(&st.auth.pool)
    .await?;
    Ok(Json(
        json!({"id": r.0, "title": r.1, "content": r.2, "kind": r.3,
        "created_at": r.4, "created_by": r.5}),
    ))
}

pub(super) async fn delete_memory(
    State(st): State<AppState>,
    AuthUser(user): AuthUser,
    Path((id, item)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    owned(&st, &id, &user.id).await?;
    let res = sqlx::query("DELETE FROM session_memory WHERE id = ? AND session_id = ?")
        .bind(&item)
        .bind(&id)
        .execute(&st.auth.pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(ApiError::NotFound("Memory item not found".into()));
    }
    Ok(Json(json!({"ok": true})))
}
