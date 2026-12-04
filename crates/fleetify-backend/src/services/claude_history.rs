//! Faithful port of `app/routers/sessions.py::_parse_claude_history_jsonl`
//! and `_find_claude_project_dir`. Reads Claude Code's native JSONL
//! transcripts at `~/.claude/projects/<encoded-path>/<session_id>.jsonl`
//! and reconstructs Fleet-shaped message rows the renderer's resume
//! picker can hydrate without a backend bridge spin-up.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};

use crate::services::accounts;

const MAX_RETURNED: usize = 120;
const SKIP_PREFIXES: &[&str] = &[
    "<local-command-caveat>",
    "<command-name>",
    "<command-message>",
    "<command-args>",
    // Slash-command stdout/stderr Claude records when the user runs `/bg`,
    // `/compact`, etc. These are CLI plumbing, not conversation — surfacing
    // them in the resumed chat shows the raw `<local-command-stdout>…` markers.
    "<local-command-stdout>",
    "<local-command-stderr>",
    // Placeholder assistant turn Claude emits for a slash command that doesn't
    // request a model response (e.g. `/bg`). Plain text, no marker tags.
    "No response requested.",
];

/// Fleet chat-format message — matches the JSON shape the renderer
/// already consumes from `/api/sessions/{id}/messages`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct HistoryMessage {
    pub id: String,
    pub role: String,
    pub content: Vec<Value>,
    pub timestamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
}

fn home() -> PathBuf {
    PathBuf::from(
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".to_string()),
    )
}

/// Resolve a filesystem path to its `~/.claude/projects/<encoded>` dir.
/// Three-strategy fallback matching the Python original:
///   1. sessions-index.json originalPath exact match (most reliable;
///      Claude writes this for every project).
///   2. `/` → `-` AND `_` → `-` encoding (Claude's current encoding).
///   3. `/` → `-` only (older Claude versions kept underscores).
///
/// Returns None when the projects root doesn't exist or no candidate
/// matches — caller treats that as "no resumable sessions".
pub fn find_claude_project_dir(path: &str) -> Option<PathBuf> {
    find_claude_project_dir_in(&home().join(".claude"), path)
}

/// [`find_claude_project_dir`] under an explicit Claude config dir
/// (`CLAUDE_CONFIG_DIR`) instead of the default `~/.claude`.
pub fn find_claude_project_dir_in(config_dir: &Path, path: &str) -> Option<PathBuf> {
    let projects_root = config_dir.join("projects");
    if !projects_root.is_dir() {
        return None;
    }
    let normalized = path
        .trim_end_matches('/')
        .trim_end_matches('\\')
        .to_string();

    // ── Strategy 1: sessions-index.json originalPath ──
    if let Ok(rd) = std::fs::read_dir(&projects_root) {
        for entry in rd.flatten() {
            let d = entry.path();
            if !d.is_dir() {
                continue;
            }
            let index = d.join("sessions-index.json");
            if let Ok(text) = std::fs::read_to_string(&index) {
                if let Ok(v) = serde_json::from_str::<Value>(&text) {
                    let original = v
                        .get("originalPath")
                        .and_then(|x| x.as_str())
                        .map(|s| s.trim_end_matches('/').trim_end_matches('\\').to_string())
                        .unwrap_or_default();
                    if original == normalized {
                        return Some(d);
                    }
                }
            }
        }
    }

    // ── Strategy 2: '/' and '_' → '-' ──
    let encoded_both = normalized.replace(['/', '_'], "-");
    let cand = projects_root.join(&encoded_both);
    if cand.is_dir() {
        return Some(cand);
    }

    // ── Strategy 3: only '/' → '-' ──
    let encoded_slash = normalized.replace('/', "-");
    let cand2 = projects_root.join(&encoded_slash);
    if cand2.is_dir() {
        return Some(cand2);
    }
    None
}

/// True when `claude --resume <claude_session_id>` has a real transcript to
/// resume for `cwd`. Claude stores transcripts at
/// `~/.claude/projects/<encoded-cwd>/<session_id>.jsonl`, encoding the cwd by
/// replacing every non-alphanumeric character with `-` (e.g. `C:\Users\loseu`
/// → `C--Users-loseu`).
///
/// We check that modern encoding first, then fall back to
/// [`find_claude_project_dir`] (which additionally honours
/// `sessions-index.json` and the legacy `/`/`_` encodings) so a scheme
/// difference never produces a false "missing". The bias is deliberate: a
/// false "missing" would needlessly downgrade a healthy `--resume` to
/// `--continue`, whereas a false "present" merely lets the original
/// `--resume` fail exactly as it does today. So we report "missing" only when
/// no candidate directory holds the transcript at all — the orphaned-id case
/// (cwd changed, `~/.claude` cleared, or the id was persisted before its
/// transcript was durably written).
/// Like [`resume_conversation_exists`] but checks under an explicit Claude
/// config dir (`CLAUDE_CONFIG_DIR`) rather than the default `~/.claude`. Used by
/// the multi-account path: a session pinned to / following the `~/.claude-2`
/// account stores its transcripts under `~/.claude-2/projects/…`, so the resume
/// check must look there — otherwise a conversation that exists under System
/// looks "present" and `claude --resume` hard-fails in the other account with
/// "No conversation found".
pub fn resume_conversation_exists_in(
    config_dir: &std::path::Path,
    cwd: &str,
    claude_session_id: &str,
) -> bool {
    resume_conversation_path_in(config_dir, cwd, claude_session_id).is_some()
}

/// The transcript [`resume_conversation_exists_in`] finds, or `None`.
pub fn resume_conversation_path_in(
    config_dir: &Path,
    cwd: &str,
    claude_session_id: &str,
) -> Option<PathBuf> {
    if claude_session_id.is_empty() {
        return None;
    }
    let projects_root = config_dir.join("projects");
    let file = format!("{claude_session_id}.jsonl");
    // Modern encoding (every non-alphanumeric → '-') and the slash-only
    // encoding both seen in the wild.
    let modern = projects_root.join(encode_project_dir(cwd)).join(&file);
    if modern.is_file() {
        return Some(modern);
    }
    let encoded_slash: String = cwd.replace(['/', '\\'], "-");
    let legacy = projects_root.join(&encoded_slash).join(&file);
    legacy.is_file().then_some(legacy)
}

/// Claude's folder name under `projects/` for a working directory: every
/// character that is not an ASCII letter or digit becomes `-`
/// (`C:\Users\me` → `C--Users-me`).
pub fn encode_project_dir(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// [`resume_conversation_exists_in`] for a `claude` started with no account
/// of its own: under the System account's config dir, which is where
/// `CLAUDE_CONFIG_DIR` points when the environment sets it, and `~/.claude`
/// otherwise ([`accounts::claude_system_config_dir`]). Such a `claude` inherits
/// the variable. Besides the folder names, it also follows the project
/// index ([`find_claude_project_dir_in`]).
pub fn resume_conversation_exists(cwd: &str, claude_session_id: &str) -> bool {
    if claude_session_id.is_empty() {
        return false;
    }
    let config_dir = accounts::claude_system_config_dir();
    let projects_root = config_dir.join("projects");
    let file = format!("{claude_session_id}.jsonl");

    // Modern Claude encoding: every non-alphanumeric char → '-'.
    let encoded = encode_project_dir(cwd);
    if projects_root.join(&encoded).join(&file).is_file() {
        return true;
    }

    // Fallback: Fleet's existing resolver (index + legacy encodings).
    if let Some(dir) = find_claude_project_dir_in(&config_dir, cwd) {
        if dir.join(&file).is_file() {
            return true;
        }
    }
    false
}

/// One row in the resume-picker list — a Claude Code session's id,
/// modification timestamp, and a short user-prompt preview.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ClaudeSessionPreview {
    pub session_id: String,
    pub summary: String,
    pub updated_at: String,
    /// Friendly label of the Claude account this transcript belongs to —
    /// `"System"` for the primary `~/.claude` config dir, or the discovered
    /// dir name (e.g. `".claude-2"`, `".claude-work"`) for sibling dirs.
    /// Populated by `scan_sessions_all_accounts`; the legacy `scan_sessions`
    /// (System-only) leaves it empty for back-compat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
    /// Original project path (Claude's encoded dir → human path) so the
    /// resume picker can show which folder the conversation belongs to.
    /// Recovered from `sessions-index.json::originalPath` when available,
    /// otherwise decoded from the dir name (`-Users-…` → `/Users/…`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
}

/// Walk `~/.claude/projects/<encoded>/*.jsonl` and return one row per
/// transcript file (newest first). Faithful with
/// `sessions.py::_scan_claude_sessions_sync`. Heavy I/O — call from
/// a blocking task.
pub fn scan_sessions(project_path: &str) -> Vec<ClaudeSessionPreview> {
    let Some(project_dir) = find_claude_project_dir(project_path) else {
        return Vec::new();
    };
    let Ok(rd) = std::fs::read_dir(&project_dir) else {
        return Vec::new();
    };
    let mut out: Vec<ClaudeSessionPreview> = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("jsonl") {
            continue;
        }
        let Some(session_id) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let mtime = match entry.metadata().and_then(|m| m.modified()) {
            Ok(t) => chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339(),
            Err(_) => chrono::Utc::now().to_rfc3339(),
        };
        let summary = first_user_text(&p).unwrap_or_else(|| "No preview".to_string());
        out.push(ClaudeSessionPreview {
            session_id: session_id.to_string(),
            summary,
            updated_at: mtime,
            account_label: None,
            project_path: project_path_for_dir(&project_dir),
        });
    }
    // Sort newest first.
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

/// Walks EVERY Claude config dir on disk — the primary `~/.claude/projects/`
/// (label `"System"`) and every discovered sibling `~/.claude-*/projects/`
/// (label = the dir name, e.g. `".claude-2"`). When `project_path` is `Some`,
/// only that project's transcripts are returned (back-compat); when `None`,
/// EVERY project across EVERY account is returned — the "general history" the
/// resume picker uses so the user sees their full Claude conversation history.
/// Capped to `MAX_RETURNED` entries (newest first) so the picker stays snappy.
pub fn scan_sessions_all_accounts(project_path: Option<&str>) -> Vec<ClaudeSessionPreview> {
    let mut out: Vec<ClaudeSessionPreview> = Vec::new();
    let mut found: Vec<(
        std::time::SystemTime,
        String,
        PathBuf,
        String,
        Option<String>,
    )> = Vec::new();
    let home = home();

    // Build the list of (label, config_dir) pairs we'll walk.
    let mut accounts: Vec<(String, std::path::PathBuf)> =
        vec![("System".into(), home.join(".claude"))];
    if let Ok(rd) = std::fs::read_dir(&home) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(".claude-") && e.path().is_dir() {
                accounts.push((name, e.path()));
            }
        }
    }
    accounts.sort_by(|a, b| a.0.cmp(&b.0));

    for (label, config_dir) in accounts {
        // Project dirs to scan inside this account.
        let project_dirs: Vec<PathBuf> = match project_path {
            // Path-filtered: the exact project dir AND any sub-project dirs
            // Claude carved off for worktrees / nested checkouts (Claude
            // encodes each unique path as its own `projects/<dir>` —
            // `canadiantire`, `canadiantire--fleetify-worktrees-XXX`, etc.).
            // Without the prefix match the worktree transcripts were
            // invisible in the resume picker even though they belong to the
            // same logical project.
            Some(p) => find_claude_project_dirs_prefix(&config_dir, p),
            // Global history: every project under this account.
            None => {
                let root = config_dir.join("projects");
                std::fs::read_dir(&root)
                    .map(|rd| {
                        rd.flatten()
                            .map(|e| e.path())
                            .filter(|p| p.is_dir())
                            .collect()
                    })
                    .unwrap_or_default()
            }
        };
        for project_dir in project_dirs {
            let Ok(rd) = std::fs::read_dir(&project_dir) else {
                continue;
            };
            // Once per project, not once per transcript: it may read the
            // project's sessions-index.json.
            let project = project_path_for_dir(&project_dir);
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                    continue;
                }
                let Some(session_id) = p.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or_else(|_| std::time::SystemTime::now());
                found.push((
                    modified,
                    session_id.to_string(),
                    p,
                    label.clone(),
                    project.clone(),
                ));
            }
        }
    }
    // Newest first across all accounts + cap so a user with hundreds of
    // transcripts (we've seen 100+ per account) doesn't ship a megabyte of
    // history through the resume picker's tiny menu. Capped BEFORE reading
    // any transcript: the preview used to be read from every file, all of
    // them in full, to then show the newest 120 (hundreds of MB per open).
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.truncate(MAX_RETURNED);
    for (modified, session_id, path, label, project) in found {
        out.push(ClaudeSessionPreview {
            session_id,
            summary: first_user_text(&path).unwrap_or_else(|| "No preview".to_string()),
            updated_at: chrono::DateTime::<chrono::Utc>::from(modified).to_rfc3339(),
            account_label: Some(label),
            project_path: project,
        });
    }
    out
}

/// Resolve a Claude project dir (`~/.claude*/projects/<encoded>/`) back to
/// the original filesystem path. Prefers `sessions-index.json::originalPath`
/// when present (authoritative); otherwise reconstructs from the dir name by
/// stripping the leading `-` (which Claude uses for the path's leading `/`)
/// and replacing the remaining `-` separators with `/`. Reconstruction is
/// best-effort — a path with intentional dashes (e.g. `~/my-folder`) can't
/// be perfectly recovered, but the resulting string is still enough for the
/// resume picker to display "which folder?". Returns `None` only when neither
/// signal is available.
fn project_path_for_dir(project_dir: &Path) -> Option<String> {
    // 1) Authoritative: Claude writes `originalPath` into sessions-index.json.
    if let Ok(text) = std::fs::read_to_string(project_dir.join("sessions-index.json")) {
        if let Ok(v) = serde_json::from_str::<Value>(&text) {
            if let Some(p) = v.get("originalPath").and_then(|x| x.as_str()) {
                if !p.is_empty() {
                    return Some(p.to_string());
                }
            }
        }
    }
    // 2) Best-effort: decode the dir name. `-Users-cryonicx-Desktop-foo`
    //    → `/Users/cryonicx/Desktop/foo`.
    let name = project_dir.file_name()?.to_string_lossy().into_owned();
    if let Some(body) = name.strip_prefix('-') {
        return Some(format!("/{}", body.replace('-', "/")));
    }
    None
}

/// Walk EVERY `~/.claude*/projects/*/` and return the absolute jsonl path of
/// the transcript whose stem matches `claude_session_id`. The id is a v4 UUID
/// so collisions across accounts are vanishingly unlikely — first match wins.
/// Used by the resume-history fetcher so picking a row from another account
/// loads its transcript instead of silently falling back to an empty body.
pub fn find_jsonl_anywhere(claude_session_id: &str) -> Option<PathBuf> {
    if claude_session_id.is_empty() {
        return None;
    }
    let home = home();
    let mut candidates: Vec<PathBuf> = vec![home.join(".claude")];
    if let Ok(rd) = std::fs::read_dir(&home) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with(".claude-") && e.path().is_dir() {
                candidates.push(e.path());
            }
        }
    }
    let target = format!("{claude_session_id}.jsonl");
    for c in candidates {
        let root = c.join("projects");
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in rd.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let cand = dir.join(&target);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Strip a `<...>/.fleetify-worktrees/<UUID>/...` / `.claude-worktrees/<...>` /
/// `.maestro-worktrees/<...>` suffix so a session opened from a worktree path
/// still resolves to its parent project root. Worktree session lookups would
/// otherwise be siloed: a user editing inside `<project>/.fleetify-worktrees/
/// UUID/` would only see THAT worktree's transcripts, not the project's main
/// history or sibling worktrees. Leaves paths without a worktree segment
/// unchanged.
fn project_root_path(path: &str) -> &str {
    for marker in [
        "/.fleetify-worktrees/",
        "/.claude-worktrees/",
        "/.maestro-worktrees/",
    ] {
        if let Some(idx) = path.find(marker) {
            return &path[..idx];
        }
    }
    path
}

/// Every `~/.claude*/projects/<encoded>/` whose encoded name matches the
/// project root OR starts with `<root>-` — i.e. the project itself AND every
/// sub-project Claude carved off for worktrees / nested checkouts.
/// Worktree directories (`<project>--fleetify-worktrees-<UUID>/`) hold
/// genuine conversations that BELONG to the same logical project; the old
/// single-dir lookup left them invisible in the resume picker. Both modern
/// (every non-alnum → `-`) and legacy (`/` → `-` only) encodings are tried,
/// and any sessions-index.json match wins outright. Empty / non-existent
/// projects root → empty vec.
fn find_claude_project_dirs_prefix(config_dir: &Path, path: &str) -> Vec<PathBuf> {
    let projects_root = config_dir.join("projects");
    if !projects_root.is_dir() {
        return Vec::new();
    }
    // Hop up out of any worktree subdir so the prefix scan covers the whole
    // project (main + every sibling worktree), not just the active worktree.
    let normalized = project_root_path(path)
        .trim_end_matches('/')
        .trim_end_matches('\\');
    let modern = encode_project_dir(normalized);
    let legacy = normalized.replace(['/', '\\'], "-");
    let modern_pfx = format!("{modern}-");
    let legacy_pfx = format!("{legacy}-");

    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(&projects_root) else {
        return out;
    };
    for entry in rd.flatten() {
        let d = entry.path();
        if !d.is_dir() {
            continue;
        }
        // sessions-index.json originalPath — definitive same-project signal.
        let index_match = std::fs::read_to_string(d.join("sessions-index.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| {
                v.get("originalPath").and_then(|x| x.as_str()).map(|s| {
                    s.trim_end_matches('/').trim_end_matches('\\') == normalized
                        || s.trim_end_matches('/')
                            .trim_end_matches('\\')
                            .starts_with(&format!("{normalized}/"))
                })
            })
            .unwrap_or(false);
        if index_match {
            out.push(d);
            continue;
        }
        // Encoded-name match: exact OR project-prefix.
        let Some(name) = d.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name == modern
            || name == legacy
            || name.starts_with(&modern_pfx)
            || name.starts_with(&legacy_pfx)
        {
            out.push(d);
        }
    }
    out
}

/// How far into a transcript to look for its first prompt. The prompt is
/// almost always among the first lines; a transcript that has none there
/// shows "No preview" instead of being read to the end.
const PREVIEW_SCAN_BYTES: u64 = 2 * 1024 * 1024;

/// First meaningful user-prompt preview from a JSONL transcript,
/// capped at 120 chars. Skip-prefixes match Python `_SKIP_PREFIXES`.
///
/// An entry the CLI wrote itself is no prompt (`is_cli_authored`), as in
/// the chat. A conversation that goes on after a compaction starts with
/// the summary of what came before, and that would be its preview, and the
/// title of the row that shows it.
///
/// The file is read a line at a time, and only up to the first prompt: a
/// transcript runs to tens of megabytes, and its first prompt is near the
/// start. Reading the whole file first cost as much as the transcript was
/// long, so no more than its first `PREVIEW_SCAN_BYTES` are looked at. A
/// line that isn't UTF-8 or isn't JSON is skipped. This reads the file:
/// call it from a blocking task.
pub fn first_user_text(jsonl_path: &Path) -> Option<String> {
    use std::io::{BufRead, Read};

    let file = std::fs::File::open(jsonl_path).ok()?;
    let mut reader = std::io::BufReader::new(file.take(PREVIEW_SCAN_BYTES));
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
        // A line cut in the middle of a character says nothing about the
        // lines after it.
        let Ok(raw) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(d) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if d.get("type").and_then(|x| x.as_str()) != Some("user") || is_cli_authored(&d) {
            continue;
        }
        let content = d
            .get("message")
            .and_then(|m| m.get("content"))
            .cloned()
            .unwrap_or(Value::Null);
        let texts: Vec<String> = match &content {
            Value::String(s) => vec![s.clone()],
            Value::Array(arr) => arr
                .iter()
                .filter_map(|b| {
                    let o = b.as_object()?;
                    if o.get("type").and_then(|x| x.as_str()) == Some("text") {
                        o.get("text").and_then(|x| x.as_str()).map(String::from)
                    } else {
                        None
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        for raw in texts {
            let t = raw.trim();
            if t.is_empty() {
                continue;
            }
            if looks_like_skip_prefix(t) {
                continue;
            }
            return Some(t.chars().take(120).collect());
        }
    }
}

/// Tail size read when hydrating a transcript. Comfortably holds the last
/// `MAX_RETURNED` (120) messages for any normal conversation while keeping the
/// parse bounded — a 36 MB history would otherwise take seconds to decode.
const PARSE_TAIL_BYTES: u64 = 4 * 1024 * 1024;

/// Read at most the last `max_bytes` of a file as text. For files <= `max_bytes`
/// the whole file is returned; for larger files we seek to the tail and drop the
/// first (almost certainly partial) line so parsing starts on a clean boundary.
/// UTF-8 is decoded lossily since the seek may split a multibyte char.
fn read_tail(path: &Path, max_bytes: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len <= max_bytes {
        let mut s = String::new();
        f.read_to_string(&mut s).ok()?;
        return Some(s);
    }
    f.seek(SeekFrom::Start(len - max_bytes)).ok()?;
    let mut buf = Vec::with_capacity(max_bytes as usize);
    f.take(max_bytes).read_to_end(&mut buf).ok()?;
    // Drop everything up to and including the first newline (the partial line).
    let start = buf
        .iter()
        .position(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    Some(String::from_utf8_lossy(&buf[start..]).into_owned())
}

/// Parse a `<sid>.jsonl` transcript and return the last 120 Fleet-
/// shaped messages. Best-effort: malformed lines / files are silently
/// skipped — empty result on any catastrophic failure matches the
/// Python behaviour. Heavy disk I/O — call from a blocking task or
/// via `tokio::task::spawn_blocking` to avoid stalling the runtime.
pub fn parse_jsonl(jsonl_file: &Path) -> Vec<HistoryMessage> {
    // Only the LAST MAX_RETURNED messages are kept, so reading + JSON-parsing a
    // multi-MB transcript end-to-end is pure waste — the 36 MB canadiantire
    // history took several seconds and stalled the chat on open. Read just the
    // tail (enough to comfortably hold 120 messages) and parse that.
    let Some(text) = read_tail(jsonl_file, PARSE_TAIL_BYTES) else {
        return Vec::new();
    };
    let mut messages: Vec<HistoryMessage> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(d) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(message) = parse_line(&d) {
            messages.push(message);
        }
    }
    if messages.len() > MAX_RETURNED {
        let cut = messages.len() - MAX_RETURNED;
        messages.drain(..cut);
    }
    messages
}

/// A `user` line's flags that say the CLI wrote the entry itself: a note for
/// the model (`isMeta`), or the summary a compaction leaves in place of the
/// conversation so far (`isCompactSummary`).
const CLI_AUTHORED_FLAGS: [&str; 2] = ["isMeta", "isCompactSummary"];

/// Whether a parsed transcript line carries one of [`CLI_AUTHORED_FLAGS`],
/// set. On a `user` line that says nobody typed it.
fn is_cli_authored(d: &Value) -> bool {
    CLI_AUTHORED_FLAGS
        .iter()
        .any(|flag| d.get(*flag).and_then(Value::as_bool) == Some(true))
}

/// What Claude Code writes into the conversation when the user stops it, as
/// the text of a `user` entry, each with what the chat says in its place.
/// The second is written when a tool call is stopped: at its permission
/// prompt, or while it runs. Nobody typed either.
const INTERRUPTIONS: [(&str, &str); 2] = [
    ("[Request interrupted by user]", "Interrupted by the user"),
    (
        "[Request interrupted by user for tool use]",
        "Interrupted by the user during a tool call",
    ),
];

/// Whether `text` is what the chat says in place of one of [`INTERRUPTIONS`]:
/// the turn it ends was stopped by the user (`services::metrics`).
pub(crate) fn is_interruption_notice(text: &str) -> bool {
    INTERRUPTIONS
        .iter()
        .any(|(_, notice)| *notice == text.trim())
}

/// What the chat says for `text` when it is, as a whole, one of the CLI's
/// [`INTERRUPTIONS`].
fn interruption_notice(text: &str) -> Option<&'static str> {
    let text = text.trim();
    INTERRUPTIONS
        .iter()
        .find(|(marker, _)| *marker == text)
        .map(|(_, notice)| *notice)
}

/// [`interruption_notice`] for a block of a parsed message: a text block
/// that is one of the CLI's interruptions.
fn block_interruption(block: &Value) -> Option<&'static str> {
    if block.get("type").and_then(Value::as_str) != Some("text") {
        return None;
    }
    interruption_notice(block.get("text")?.as_str()?)
}

/// Map one parsed transcript line to a Fleet-shaped message. `None` for a
/// line that is no message of the main conversation: a subagent's sidechain
/// line, any type but `user` / `assistant`, a `user` entry the CLI wrote
/// itself (`is_cli_authored`), or a message left with no blocks once CLI
/// plumbing is dropped.
///
/// A `user` entry that is only the CLI's word that the user stopped it
/// (`INTERRUPTIONS`) becomes a `system` notice: the chat shows that as a
/// muted line, where a `user` message would be a bubble the user typed.
/// Beside other blocks (the result of the tool call that was stopped), the
/// words are dropped and the rest stays.
///
/// This says what is shown, and nothing else. Whether a line continues the
/// conversation is another question, which the mirror answers from the
/// line's content (`cli_sessions::transcript`).
pub fn parse_line(d: &Value) -> Option<HistoryMessage> {
    if d.get("isSidechain").and_then(|x| x.as_bool()) == Some(true) {
        return None;
    }
    let msg_type = d.get("type").and_then(|x| x.as_str()).unwrap_or("");
    if msg_type != "user" && msg_type != "assistant" {
        return None;
    }
    // Nobody typed these, so they are no bubble of the user's.
    if msg_type == "user" && is_cli_authored(d) {
        return None;
    }
    let msg = d.get("message");
    let content_raw = msg.and_then(|m| m.get("content")).unwrap_or(&Value::Null);
    let timestamp = d
        .get("timestamp")
        .and_then(|x| x.as_str())
        .map(String::from)
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339());
    let id = d
        .get("uuid")
        .and_then(|x| x.as_str())
        .map(String::from)
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    match msg_type {
        "user" => {
            let mut blocks = user_blocks(content_raw);
            let interrupted = blocks.iter().find_map(block_interruption);
            blocks.retain(|block| block_interruption(block).is_none());
            let (role, content) = match (blocks.is_empty(), interrupted) {
                (false, _) => ("user", blocks),
                (true, Some(notice)) => ("system", vec![json!({"type": "text", "text": notice})]),
                (true, None) => return None,
            };
            Some(HistoryMessage {
                id,
                role: role.into(),
                content,
                timestamp,
                model: None,
                usage: None,
            })
        }
        "assistant" => {
            let blocks = assistant_blocks(content_raw);
            if blocks.is_empty() {
                return None;
            }
            let model = msg
                .and_then(|m| m.get("model"))
                .and_then(|x| x.as_str())
                .map(String::from);
            let usage = msg
                .and_then(|m| m.get("usage"))
                .filter(|v| v.is_object())
                .map(|u| {
                    let g = |k: &str| u.get(k).and_then(|x| x.as_i64()).unwrap_or(0);
                    json!({
                        "input_tokens": g("input_tokens"),
                        "output_tokens": g("output_tokens"),
                        "cache_read_tokens": g("cache_read_input_tokens"),
                        "cache_write_tokens": g("cache_creation_input_tokens"),
                    })
                });
            Some(HistoryMessage {
                id,
                role: "assistant".into(),
                content: blocks,
                timestamp,
                model,
                usage,
            })
        }
        _ => None,
    }
}

fn looks_like_skip_prefix(text: &str) -> bool {
    SKIP_PREFIXES.iter().any(|p| text.starts_with(p))
}

fn user_blocks(content_raw: &Value) -> Vec<Value> {
    let mut blocks: Vec<Value> = Vec::new();
    match content_raw {
        Value::String(s) => {
            let t = s.trim();
            if !t.is_empty() && !looks_like_skip_prefix(t) {
                blocks.push(json!({"type": "text", "text": t}));
            }
        }
        Value::Array(arr) => {
            for block in arr {
                let Some(obj) = block.as_object() else {
                    continue;
                };
                let btype = obj.get("type").and_then(|x| x.as_str()).unwrap_or("");
                match btype {
                    "text" => {
                        let t = obj
                            .get("text")
                            .and_then(|x| x.as_str())
                            .map(str::trim)
                            .unwrap_or("");
                        if !t.is_empty() && !looks_like_skip_prefix(t) {
                            blocks.push(json!({"type": "text", "text": t}));
                        }
                    }
                    "tool_result" => {
                        let inner = obj.get("content").unwrap_or(&Value::Null);
                        let output = if let Some(arr) = inner.as_array() {
                            arr.iter()
                                .map(|b| {
                                    b.as_object()
                                        .and_then(|o| o.get("text"))
                                        .and_then(|x| x.as_str())
                                        .unwrap_or("")
                                        .to_string()
                                })
                                .collect::<Vec<_>>()
                                .join(" ")
                        } else if let Some(s) = inner.as_str() {
                            s.to_string()
                        } else {
                            inner.to_string()
                        };
                        // A call the user stopped did not run to its end,
                        // whatever its entry flags: a result that is the
                        // CLI's word for that is an error.
                        let is_error = obj
                            .get("is_error")
                            .and_then(|x| x.as_bool())
                            .unwrap_or(false)
                            || interruption_notice(&output).is_some();
                        blocks.push(json!({
                            "type": "tool_result",
                            "tool_id": obj
                                .get("tool_use_id")
                                .and_then(|x| x.as_str())
                                .unwrap_or(""),
                            "output": output,
                            "is_error": is_error,
                        }));
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    blocks
}

fn assistant_blocks(content_raw: &Value) -> Vec<Value> {
    let mut blocks: Vec<Value> = Vec::new();
    let Some(arr) = content_raw.as_array() else {
        return blocks;
    };
    for block in arr {
        let Some(obj) = block.as_object() else {
            continue;
        };
        let btype = obj.get("type").and_then(|x| x.as_str()).unwrap_or("");
        match btype {
            "text" => {
                // Trim + drop CLI-plumbing placeholders (e.g. the slash-command
                // "No response requested." turn) so they don't render as empty
                // assistant bubbles. An assistant message left with no blocks is
                // skipped entirely by the caller.
                if let Some(t) = obj
                    .get("text")
                    .and_then(|x| x.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !looks_like_skip_prefix(s))
                {
                    blocks.push(json!({"type": "text", "text": t}));
                }
            }
            "thinking" => {
                if let Some(t) = obj
                    .get("thinking")
                    .and_then(|x| x.as_str())
                    .filter(|s| !s.is_empty())
                {
                    blocks.push(json!({"type": "thinking", "text": t}));
                }
            }
            "tool_use" => {
                blocks.push(json!({
                    "type": "tool_use",
                    "tool_id": obj.get("id").and_then(|x| x.as_str()).unwrap_or(""),
                    "tool_name": obj.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                    "input": obj.get("input").cloned().unwrap_or(Value::Null),
                }));
            }
            _ => {}
        }
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp_jsonl(lines: &[&str]) -> tempfile::NamedTempFile {
        let mut f = tempfile::Builder::new()
            .suffix(".jsonl")
            .tempfile()
            .unwrap();
        for line in lines {
            writeln!(f, "{line}").unwrap();
        }
        f
    }

    #[test]
    fn user_string_content_becomes_one_text_block() {
        let f = tmp_jsonl(&[
            r#"{"type":"user","timestamp":"2026-05-20T10:00:00Z","uuid":"u1","message":{"content":"hello fleet"}}"#,
        ]);
        let m = parse_jsonl(f.path());
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].role, "user");
        assert_eq!(
            m[0].content,
            vec![json!({"type":"text","text":"hello fleet"})]
        );
    }

    #[test]
    fn user_text_with_skip_prefix_is_dropped_entirely() {
        let f = tmp_jsonl(&[
            r#"{"type":"user","timestamp":"t","uuid":"u","message":{"content":"<local-command-caveat>internal"}}"#,
        ]);
        assert!(parse_jsonl(f.path()).is_empty());
    }

    #[test]
    fn assistant_block_array_emits_text_thinking_and_tool_use() {
        // One physical line per JSONL row — the parser splits on
        // `lines()` so embedded newlines would split a single
        // logical record across many invalid lines.
        let f = tmp_jsonl(&[
            r#"{"type":"assistant","timestamp":"t","uuid":"a1","message":{"model":"claude-opus-4-7","content":[{"type":"text","text":"reply"},{"type":"thinking","thinking":"hmm"},{"type":"tool_use","id":"t1","name":"Bash","input":{"cmd":"ls"}}],"usage":{"input_tokens":12,"output_tokens":34,"cache_read_input_tokens":1,"cache_creation_input_tokens":2}}}"#,
        ]);
        let m = parse_jsonl(f.path());
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].role, "assistant");
        assert_eq!(m[0].model.as_deref(), Some("claude-opus-4-7"));
        assert_eq!(m[0].content.len(), 3);
        assert_eq!(m[0].content[0]["type"], "text");
        assert_eq!(m[0].content[1]["type"], "thinking");
        assert_eq!(m[0].content[2]["type"], "tool_use");
        assert_eq!(m[0].content[2]["tool_id"], "t1");
        assert_eq!(m[0].content[2]["tool_name"], "Bash");
        let usage = m[0].usage.as_ref().unwrap();
        assert_eq!(usage["input_tokens"], 12);
        assert_eq!(usage["output_tokens"], 34);
        assert_eq!(usage["cache_read_tokens"], 1);
        assert_eq!(usage["cache_write_tokens"], 2);
    }

    #[test]
    fn malformed_lines_are_skipped_individually() {
        let f = tmp_jsonl(&[
            "not json at all",
            r#"{"type":"user","timestamp":"t","uuid":"u","message":{"content":"ok"}}"#,
            "{another garbage line",
        ]);
        let m = parse_jsonl(f.path());
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].content[0]["text"], "ok");
    }

    #[test]
    fn output_capped_at_120_messages() {
        let mut lines: Vec<String> = Vec::with_capacity(150);
        for i in 0..150 {
            lines.push(format!(
                r#"{{"type":"user","timestamp":"t{i}","uuid":"u{i}","message":{{"content":"msg-{i}"}}}}"#
            ));
        }
        let borrowed: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
        let f = tmp_jsonl(&borrowed);
        let m = parse_jsonl(f.path());
        assert_eq!(m.len(), 120);
        // The LAST 120 are kept — first kept message should be msg-30.
        assert_eq!(m[0].content[0]["text"], "msg-30");
        assert_eq!(m[119].content[0]["text"], "msg-149");
    }

    #[test]
    fn nonexistent_file_returns_empty() {
        let m = parse_jsonl(Path::new("__does_not_exist_5be2__"));
        assert!(m.is_empty());
    }

    #[test]
    fn parse_line_maps_one_transcript_line() {
        let user = json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:00.000Z",
            "message": {"role": "user", "content": "hello fleet"},
        });
        assert_eq!(
            parse_line(&user),
            Some(HistoryMessage {
                id: "u1".into(),
                role: "user".into(),
                content: vec![json!({"type": "text", "text": "hello fleet"})],
                timestamp: "2026-11-27T10:00:00.000Z".into(),
                model: None,
                usage: None,
            })
        );

        // Lines that carry no conversation message map to nothing.
        let attachment = json!({
            "type": "attachment",
            "uuid": "x1",
            "parentUuid": "u1",
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:01.000Z",
            "attachment": {"type": "date"},
        });
        assert_eq!(parse_line(&attachment), None);
    }

    #[test]
    fn parse_line_skips_sidechain_lines() {
        let sidechain = json!({
            "type": "assistant",
            "uuid": "s1",
            "parentUuid": "u1",
            "isSidechain": true,
            "timestamp": "2026-11-27T10:00:00.000Z",
            "message": {"role": "assistant", "content": [{"type": "text", "text": "a subagent's reply"}]},
        });
        assert_eq!(parse_line(&sidechain), None);
    }

    #[test]
    fn sidechain_lines_are_left_out_of_the_history() {
        let f = tmp_jsonl(&[
            r#"{"type":"user","timestamp":"t","uuid":"u1","isSidechain":false,"message":{"content":"main prompt"}}"#,
            r#"{"type":"user","timestamp":"t","uuid":"s1","isSidechain":true,"message":{"content":"a subagent's prompt"}}"#,
            r#"{"type":"assistant","timestamp":"t","uuid":"s2","isSidechain":true,"message":{"content":[{"type":"text","text":"a subagent's reply"}]}}"#,
            r#"{"type":"assistant","timestamp":"t","uuid":"a1","isSidechain":false,"message":{"content":[{"type":"text","text":"main reply"}]}}"#,
        ]);
        let m = parse_jsonl(f.path());
        let ids: Vec<&str> = m.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["u1", "a1"]);
    }

    /// A `user` line as Claude Code writes it, with one more top-level key.
    fn user_line(uuid: &str, text: &str, flag: Option<(&str, Value)>) -> Value {
        let mut line = json!({
            "type": "user",
            "uuid": uuid,
            "parentUuid": null,
            "isSidechain": false,
            "timestamp": "2026-11-27T10:00:00.000Z",
            "message": {"role": "user", "content": text},
        });
        if let Some((key, value)) = flag {
            line[key] = value;
        }
        line
    }

    /// Claude Code writes `user` entries nobody typed: a note it makes for
    /// the model (`isMeta`), and the summary a compaction leaves in place of
    /// the conversation so far (`isCompactSummary`). Neither is a bubble of
    /// the user's.
    #[test]
    fn parse_line_skips_user_entries_the_cli_wrote_for_itself() {
        let meta = user_line(
            "m1",
            "The user opened the file src/main.rs in the IDE.",
            Some(("isMeta", json!(true))),
        );
        let summary = user_line(
            "s1",
            "This session is being continued from a previous conversation.",
            Some(("isCompactSummary", json!(true))),
        );
        assert_eq!(parse_line(&meta), None);
        assert_eq!(parse_line(&summary), None);

        // With blocks for content as well.
        let mut blocks = meta.clone();
        blocks["message"]["content"] = json!([{"type": "text", "text": "a note for the model"}]);
        assert_eq!(parse_line(&blocks), None);

        // Only a flag that is set hides a prompt.
        for flag in [
            None,
            Some(("isMeta", json!(false))),
            Some(("isCompactSummary", json!(false))),
            Some(("isMeta", Value::Null)),
            Some(("isMeta", json!("true"))),
        ] {
            let shown = parse_line(&user_line("u1", "a prompt the user typed", flag.clone()))
                .unwrap_or_else(|| panic!("{flag:?}: the prompt is shown"));
            assert_eq!(shown.id, "u1");
            assert_eq!(shown.role, "user");
        }
    }

    /// The flags are about `user` entries. An assistant's reply is shown
    /// whatever else its line carries.
    #[test]
    fn parse_line_shows_an_assistant_reply_whatever_flags_its_line_carries() {
        for flag in ["isMeta", "isCompactSummary"] {
            let mut reply = json!({
                "type": "assistant",
                "uuid": "a1",
                "parentUuid": "u1",
                "isSidechain": false,
                "timestamp": "2026-11-27T10:00:01.000Z",
                "message": {"role": "assistant", "content": [{"type": "text", "text": "a reply"}]},
            });
            reply[flag] = json!(true);
            assert_eq!(parse_line(&reply).map(|m| m.id), Some("a1".to_string()));
        }
    }

    /// When the user stops Claude Code, it writes that into the
    /// conversation as a `user` entry of its own words. Nobody typed them:
    /// they are shown as a notice, not as a bubble of the user's.
    #[test]
    fn parse_line_shows_an_interruption_as_a_notice_not_as_a_prompt() {
        for (marker, notice) in [
            ("[Request interrupted by user]", "Interrupted by the user"),
            (
                "[Request interrupted by user for tool use]",
                "Interrupted by the user during a tool call",
            ),
        ] {
            // As blocks, which is how the CLI writes it, and as a string.
            for content in [json!([{"type": "text", "text": marker}]), json!(marker)] {
                let mut line = user_line("i1", "", None);
                line["message"]["content"] = content;
                let shown = parse_line(&line).unwrap_or_else(|| panic!("{marker}: it is shown"));
                assert_eq!(shown.id, "i1");
                assert_eq!(shown.timestamp, "2026-11-27T10:00:00.000Z");
                assert_eq!(shown.role, "system", "{marker}");
                assert_eq!(shown.content, [json!({"type": "text", "text": notice})]);
            }
        }

        // A prompt that only quotes the words is the user's own.
        let quoted = "what does [Request interrupted by user] mean?";
        let shown = parse_line(&user_line("u1", quoted, None)).expect("the prompt is shown");
        assert_eq!(shown.role, "user");
        assert_eq!(shown.content, [json!({"type": "text", "text": quoted})]);
    }

    /// The words can come in the entry that carries the result of the tool
    /// call they stopped. The result stays, for the tool's row, and the
    /// words make no bubble.
    #[test]
    fn parse_line_drops_the_interruption_words_beside_a_tool_result() {
        let mut line = user_line("r1", "", None);
        line["message"]["content"] = json!([
            {"type": "tool_result", "tool_use_id": "t-1", "content": "stopped", "is_error": true},
            {"type": "text", "text": "[Request interrupted by user for tool use]"},
        ]);

        let shown = parse_line(&line).expect("the result is kept");

        assert_eq!(shown.role, "user");
        assert_eq!(
            shown.content,
            [
                json!({"type": "tool_result", "tool_id": "t-1", "output": "stopped", "is_error": true})
            ]
        );
    }

    /// A tool call the user stopped did not run to its end, whatever its
    /// result entry flags: the result that is the CLI's interruption words
    /// counts as an error, so the tool's row doesn't read as done.
    #[test]
    fn a_tool_result_that_is_an_interruption_is_an_error() {
        let result = |content: Value, is_error: Option<bool>| {
            let mut block =
                json!({"type": "tool_result", "tool_use_id": "t-1", "content": content});
            if let Some(flag) = is_error {
                block["is_error"] = json!(flag);
            }
            let mut line = user_line("r1", "", None);
            line["message"]["content"] = json!([block]);
            parse_line(&line).expect("the result is kept").content[0]["is_error"].clone()
        };
        let marker = "[Request interrupted by user for tool use]";

        assert_eq!(result(json!(marker), None), true);
        assert_eq!(result(json!(marker), Some(false)), true);
        assert_eq!(
            result(json!([{"type": "text", "text": marker}]), None),
            true
        );
        assert_eq!(result(json!("[Request interrupted by user]"), None), true);
        // What the CLI writes when the user says no to a tool call: flagged
        // by the CLI itself.
        let rejected = "The user doesn't want to proceed with this tool use. The tool use was \
                        rejected (eg. if it was a file edit, the new_string was NOT written to \
                        the file).";
        assert_eq!(result(json!(rejected), Some(true)), true);
        // Any other result is what its entry says it is.
        assert_eq!(result(json!("all good"), None), false);
        assert_eq!(result(json!("all good"), Some(false)), false);
        assert_eq!(result(json!(format!("grep: {marker}")), None), false);
    }

    #[test]
    fn entries_the_cli_wrote_for_itself_are_left_out_of_the_history() {
        let f = tmp_jsonl(&[
            r#"{"type":"user","timestamp":"t","uuid":"s1","isCompactSummary":true,"message":{"content":"This session is being continued from a previous conversation."}}"#,
            r#"{"type":"user","timestamp":"t","uuid":"m1","isMeta":true,"message":{"content":[{"type":"text","text":"a note for the model"}]}}"#,
            r#"{"type":"user","timestamp":"t","uuid":"u1","message":{"content":"the next prompt"}}"#,
            r#"{"type":"assistant","timestamp":"t","uuid":"a1","message":{"content":[{"type":"text","text":"the reply"}]}}"#,
        ]);
        let m = parse_jsonl(f.path());
        let ids: Vec<&str> = m.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["u1", "a1"]);
    }

    #[test]
    fn first_user_text_returns_the_first_non_skipped_prompt_capped_at_120() {
        let prompt = "this is a normal user prompt that should be returned as the preview";
        let f = tmp_jsonl(&[
            // First user message uses a skip prefix → must be ignored.
            r#"{"type":"user","timestamp":"t1","message":{"content":"<command-name>git"}}"#,
            // Assistant in between — must be skipped (we only want user).
            r#"{"type":"assistant","timestamp":"t2","message":{"content":[{"type":"text","text":"hi"}]}}"#,
            // First real user prompt → returned.
            &format!(r#"{{"type":"user","timestamp":"t3","message":{{"content":"{prompt}"}}}}"#),
            // Should never be reached.
            r#"{"type":"user","timestamp":"t4","message":{"content":"later"}}"#,
        ]);
        let s = first_user_text(f.path()).unwrap();
        assert_eq!(s, prompt);

        // Long-prompt cap.
        let long: String = "abcde".repeat(40); // 200 chars
        let f2 = tmp_jsonl(&[&format!(
            r#"{{"type":"user","timestamp":"t","message":{{"content":"{long}"}}}}"#
        )]);
        let s2 = first_user_text(f2.path()).unwrap();
        assert_eq!(s2.chars().count(), 120);
        assert!(long.starts_with(&s2));
    }

    /// The preview and the title of a conversation are its first prompt.
    /// What the CLI wrote for itself is none, as in the chat
    /// (`parse_line`).
    #[test]
    fn first_user_text_skips_what_the_cli_wrote_for_itself() {
        let f = tmp_jsonl(&[
            r#"{"type":"user","isCompactSummary":true,"message":{"content":"This session is being continued from a previous conversation."}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":[{"type":"text","text":"a note for the model"}]}}"#,
            r#"{"type":"user","isMeta":false,"message":{"content":"the first prompt the user typed"}}"#,
            r#"{"type":"user","message":{"content":"a later prompt"}}"#,
        ]);
        assert_eq!(
            first_user_text(f.path()).as_deref(),
            Some("the first prompt the user typed")
        );

        // Nothing but the CLI's own entries: no prompt to show.
        let f = tmp_jsonl(&[
            r#"{"type":"user","isCompactSummary":true,"message":{"content":"This session is being continued."}}"#,
            r#"{"type":"user","isMeta":true,"message":{"content":"a note for the model"}}"#,
        ]);
        assert_eq!(first_user_text(f.path()), None);
    }

    /// One line that isn't UTF-8, such as a character the CLI was cut off
    /// in the middle of writing, says nothing about the lines after it.
    #[test]
    fn first_user_text_reads_past_a_line_that_is_not_utf8() {
        let mut f = tmp_jsonl(&[]);
        // The first byte of a two-byte character, and no second.
        f.write_all(b"{\"type\":\"user\",\"message\":{\"content\":\"broken \xC3\"}}\n")
            .unwrap();
        writeln!(
            f,
            r#"{{"type":"user","message":{{"content":"the first prompt"}}}}"#
        )
        .unwrap();

        assert_eq!(
            first_user_text(f.path()).as_deref(),
            Some("the first prompt")
        );
    }

    #[test]
    fn first_user_text_handles_array_content_blocks() {
        let f = tmp_jsonl(&[
            r#"{"type":"user","timestamp":"t","message":{"content":[{"type":"tool_result","tool_use_id":"x"},{"type":"text","text":"actual prompt"}]}}"#,
        ]);
        let s = first_user_text(f.path()).unwrap();
        assert_eq!(s, "actual prompt");
    }

    #[test]
    fn the_resume_picker_lists_the_newest_transcripts_across_accounts() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", tmp.path());
        std::env::set_var("USERPROFILE", tmp.path());
        let base =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let total = MAX_RETURNED + 5;
        for i in 0..total {
            let account = if i % 2 == 0 { ".claude" } else { ".claude-2" };
            let dir = tmp.path().join(account).join("projects").join("-work-p");
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("s{i:03}.jsonl"));
            let line = format!(r#"{{"type":"user","message":{{"content":"prompt {i}"}}}}"#);
            std::fs::write(&path, line).unwrap();
            let f = std::fs::File::options().write(true).open(&path).unwrap();
            f.set_modified(base + std::time::Duration::from_secs(i as u64))
                .unwrap();
        }
        let rows = scan_sessions_all_accounts(None);
        assert_eq!(rows.len(), MAX_RETURNED);
        assert_eq!(rows[0].session_id, format!("s{:03}", total - 1));
        assert_eq!(rows[0].summary, format!("prompt {}", total - 1));
        assert_eq!(
            rows.last().unwrap().session_id,
            "s005",
            "the five oldest are left out"
        );
        assert!(rows
            .iter()
            .any(|r| r.account_label.as_deref() == Some(".claude-2")));
    }

    #[test]
    fn a_preview_is_looked_for_only_near_the_start_of_a_transcript() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        use std::io::Write;
        let filler = format!(r#"{{"type":"system","text":"{}"}}"#, "x".repeat(1024));
        for _ in 0..(PREVIEW_SCAN_BYTES / 1024 + 10) {
            writeln!(f, "{filler}").unwrap();
        }
        writeln!(f, r#"{{"type":"user","message":{{"content":"too far"}}}}"#).unwrap();
        assert_eq!(first_user_text(f.path()), None);
    }

    #[test]
    fn scan_sessions_returns_empty_when_projects_root_missing() {
        // Point HOME at a tempdir with no .claude/projects subtree
        // so the function takes the "no projects root" exit.
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", tmp.path());
        std::env::set_var("USERPROFILE", tmp.path());
        let rows = scan_sessions("/some/project");
        assert!(rows.is_empty());
    }

    #[test]
    fn resume_conversation_exists_detects_present_and_orphaned() {
        let tmp = tempfile::tempdir().unwrap();
        // The System account is `<home>/.claude`: the variable is unset.
        let _pin = crate::test_support::PinnedHome::new(tmp.path());

        // Windows-style cwd encoded via the modern non-alphanumeric→'-'
        // rule: C:\Users\me → C--Users-me.
        let cwd = "C:\\Users\\me";
        let dir = tmp
            .path()
            .join(".claude")
            .join("projects")
            .join("C--Users-me");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("good-sid.jsonl"), "{}").unwrap();

        // Present transcript → resumable (healthy --resume preserved).
        assert!(resume_conversation_exists(cwd, "good-sid"));
        // Orphaned id (file absent) → not resumable → caller self-heals.
        assert!(!resume_conversation_exists(cwd, "ghost-sid"));
        // Empty id → not resumable.
        assert!(!resume_conversation_exists(cwd, ""));
    }

    /// L-11: a `claude` started with no account of its own keeps its
    /// transcripts under `$CLAUDE_CONFIG_DIR` when the environment sets it,
    /// and under `~/.claude` otherwise. The check for a resumable id looks
    /// where that `claude` would.
    #[test]
    fn resume_conversation_exists_looks_where_claude_config_dir_points() {
        let tmp = tempfile::tempdir().unwrap();
        let _pin = crate::test_support::PinnedHome::new(tmp.path());
        let cwd = "/work/app";
        let keep = |config_dir: &Path, id: &str| {
            let dir = config_dir.join("projects").join(encode_project_dir(cwd));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{id}.jsonl")), "{}").unwrap();
        };
        let elsewhere = tmp.path().join("configs").join("work");
        keep(&tmp.path().join(".claude"), "in-home");
        keep(&elsewhere, "in-config-dir");

        // Unset, as the pin leaves it.
        assert!(resume_conversation_exists(cwd, "in-home"));
        assert!(!resume_conversation_exists(cwd, "in-config-dir"));

        std::env::set_var("CLAUDE_CONFIG_DIR", &elsewhere);
        assert!(resume_conversation_exists(cwd, "in-config-dir"));
        assert!(!resume_conversation_exists(cwd, "in-home"));
    }

    #[test]
    fn scan_sessions_lists_jsonl_files_newest_first_with_preview() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", tmp.path());
        std::env::set_var("USERPROFILE", tmp.path());

        // Lay out ~/.claude/projects/<encoded>/<sid>.jsonl. Use the
        // simple "/" → "-" encoding strategy that the resolver tries.
        let projects = tmp.path().join(".claude").join("projects");
        let project_path = "/work/myproj";
        let encoded = project_path.trim_start_matches('/').replace('/', "-");
        // strategy 3: only `/` → `-`. But original begins with `/`, so leading dash.
        let project_dir = projects.join(project_path.replace('/', "-"));
        std::fs::create_dir_all(&project_dir).unwrap();
        let older = project_dir.join("aaa.jsonl");
        let newer = project_dir.join("bbb.jsonl");
        std::fs::write(
            &older,
            r#"{"type":"user","timestamp":"t","message":{"content":"older prompt"}}"#,
        )
        .unwrap();
        // Tiny sleep so the newer file's mtime is strictly greater
        // (filesystem timestamp granularity is OS-dependent; 25ms is
        // comfortably above the worst case we care about in CI).
        std::thread::sleep(std::time::Duration::from_millis(25));
        std::fs::write(
            &newer,
            r#"{"type":"user","timestamp":"t","message":{"content":"newer prompt"}}"#,
        )
        .unwrap();
        let _ = encoded;

        let rows = scan_sessions(project_path);
        assert_eq!(rows.len(), 2);
        let ids: std::collections::HashSet<&str> =
            rows.iter().map(|r| r.session_id.as_str()).collect();
        assert!(ids.contains("aaa"));
        assert!(ids.contains("bbb"));
        // Preview text round-trips for both.
        for r in &rows {
            match r.session_id.as_str() {
                "aaa" => assert_eq!(r.summary, "older prompt"),
                "bbb" => assert_eq!(r.summary, "newer prompt"),
                _ => panic!("unexpected sid {}", r.session_id),
            }
        }
    }

    #[test]
    fn user_tool_result_block_carries_output_and_error_flag() {
        let f = tmp_jsonl(&[
            r#"{"type":"user","timestamp":"t","uuid":"u","message":{"content":[{"type":"tool_result","tool_use_id":"t-42","content":"all good","is_error":false}]}}"#,
        ]);
        let m = parse_jsonl(f.path());
        assert_eq!(m.len(), 1);
        let b = &m[0].content[0];
        assert_eq!(b["type"], "tool_result");
        assert_eq!(b["tool_id"], "t-42");
        assert_eq!(b["output"], "all good");
        assert_eq!(b["is_error"], false);
    }
}
