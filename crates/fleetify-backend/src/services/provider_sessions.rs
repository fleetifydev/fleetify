//! The Codex sessions recorded for a folder, for the resume picker. Same
//! row shape as the Claude variant in [`crate::services::claude_history`]
//! so the renderer's resume picker treats both uniformly.

use std::io::{BufRead, Read};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SessionPreview {
    pub session_id: String,
    pub summary: String,
    pub updated_at: String,
}

/// The most of a rollout's first line that is read: its `session_meta`
/// record carries the model's base instructions, tens of KB.
const META_LINE_MAX: u64 = 1024 * 1024;

/// How many lines after the first are looked through for a preview. The
/// user's first prompt comes within the first few.
const PREVIEW_LINES: usize = 64;

/// The most of those lines that is read, all of them together. A line can
/// hold a picture or a tool's output, megabytes of it, and every rollout of
/// the folder is looked through: one whose prompt doesn't come within this
/// is shown without a preview.
const PREVIEW_BYTES: u64 = 4 * 1024 * 1024;

/// The most characters a preview keeps.
const PREVIEW_CHARS: usize = 120;

/// How each message begins that Codex adds to a conversation as the user's
/// own: the environment, the project's instructions (in the tag of earlier
/// versions, and under the AGENTS.md heading of later ones), a skill, a
/// shell command the user ran, the note that a turn was stopped or that a
/// subagent finished. Matched after leading space, without regard to case.
const INJECTED_STARTS: [&str; 7] = [
    "<environment_context>",
    "<user_instructions>",
    "# AGENTS.md instructions",
    "<skill>",
    "<user_shell_command>",
    "<turn_aborted>",
    "<subagent_notification>",
];

/// List the Codex sessions recorded for `project_path`, newest first.
///
/// Codex writes each session to
/// `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl`, whose first
/// line is a `session_meta` record with the session's id and the folder it
/// ran in (`cwd`). Earlier versions kept one JSON file per session directly
/// in `~/.codex/sessions/`, with its `cwd` and `messages`; those are listed
/// too.
pub fn list_codex_sessions(project_path: &str) -> Vec<SessionPreview> {
    let sessions_root = fleetify_core::user_home().join(".codex").join("sessions");
    if !sessions_root.is_dir() {
        return Vec::new();
    }
    let path_norm = trimmed(project_path);
    let mut out = list_flat_sessions(&sessions_root, path_norm);
    out.extend(list_rollouts(&sessions_root, path_norm));
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

/// A folder as the listings compare it: without the separators it ends in.
fn trimmed(folder: &str) -> &str {
    folder.trim_end_matches('/').trim_end_matches('\\')
}

/// When a file was last written, as RFC 3339. Now when that can't be read.
fn modified_at(meta: std::io::Result<std::fs::Metadata>) -> String {
    match meta.and_then(|m| m.modified()) {
        Ok(t) => chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339(),
        Err(_) => chrono::Utc::now().to_rfc3339(),
    }
}

/// The sessions of the rollouts under `sessions_root/YYYY/MM/DD/` that ran
/// in `path_norm`. A rollout whose first line isn't a session record it
/// can read is left out.
fn list_rollouts(sessions_root: &Path, path_norm: &str) -> Vec<SessionPreview> {
    let subdirs = |dir: &Path| -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .map(|e| e.path())
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for year in subdirs(sessions_root) {
        for month in subdirs(&year) {
            for day in subdirs(&month) {
                let Ok(rd) = std::fs::read_dir(&day) else {
                    continue;
                };
                for entry in rd.flatten() {
                    let path = entry.path();
                    let is_rollout = path.extension().and_then(|s| s.to_str()) == Some("jsonl")
                        && path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(|name| name.starts_with("rollout-"));
                    if !is_rollout {
                        continue;
                    }
                    let Some((session_id, summary)) = rollout_preview(&path, path_norm) else {
                        continue;
                    };
                    out.push(SessionPreview {
                        session_id,
                        summary,
                        updated_at: modified_at(entry.metadata()),
                    });
                }
            }
        }
    }
    out
}

/// The id and the preview of the rollout at `path`, when it is a session
/// that ran in `path_norm`. The preview is the user's first prompt, cut
/// to [`PREVIEW_CHARS`], or "No preview" when none comes in the first
/// [`PREVIEW_LINES`] lines, or the first [`PREVIEW_BYTES`] of them.
fn rollout_preview(path: &Path, path_norm: &str) -> Option<(String, String)> {
    let mut reader = std::io::BufReader::new(std::fs::File::open(path).ok()?);
    let mut first = Vec::new();
    reader
        .by_ref()
        .take(META_LINE_MAX)
        .read_until(b'\n', &mut first)
        .ok()?;
    let meta: Value = serde_json::from_slice(&first).ok()?;
    // `{"type":"session_meta","payload":{"id","cwd",…}}`; a record without
    // the envelope is read the same way.
    let record = match meta.get("type").and_then(Value::as_str) {
        Some("session_meta") => meta.get("payload")?,
        _ => &meta,
    };
    let session_id = record
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?;
    let cwd = record.get("cwd").and_then(Value::as_str)?;
    if trimmed(cwd) != path_norm {
        return None;
    }
    // A line the budget cuts short isn't JSON, and is passed over.
    let lines = reader
        .take(PREVIEW_BYTES)
        .lines()
        .take(PREVIEW_LINES)
        .map_while(Result::ok);
    let summary = first_prompt(lines).unwrap_or_else(|| "No preview".to_string());
    Some((session_id.to_string(), summary))
}

/// The user's first prompt among a rollout's lines, cut to
/// [`PREVIEW_CHARS`].
///
/// Codex records it as a `user_message` event, or as a completed
/// `UserMessage` item. Its user `message` items also carry what Codex adds
/// to the conversation itself (the environment, the project's
/// instructions), each beginning its own way ([`INJECTED_STARTS`]): any
/// other is the prompt, taken when no event names it, markup it may begin
/// with included.
fn first_prompt(lines: impl Iterator<Item = String>) -> Option<String> {
    let cut = |text: &str| -> Option<String> {
        let text = text.trim();
        (!text.is_empty()).then(|| text.chars().take(PREVIEW_CHARS).collect())
    };
    let first_text = |content: Option<&Value>| -> Option<String> {
        content?
            .as_array()?
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .find(|text| !text.trim().is_empty())
            .map(str::to_string)
    };
    let mut from_items = None;
    for line in lines {
        let Ok(entry) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(payload) = entry.get("payload") else {
            continue;
        };
        let kind = payload.get("type").and_then(Value::as_str);
        match (entry.get("type").and_then(Value::as_str), kind) {
            (Some("event_msg"), Some("user_message")) => {
                if let Some(text) = payload.get("message").and_then(Value::as_str).and_then(cut) {
                    return Some(text);
                }
            }
            (Some("event_msg"), Some("item_completed")) => {
                let item = payload.get("item");
                if item.and_then(|i| i.get("type")).and_then(Value::as_str) == Some("UserMessage") {
                    if let Some(text) = first_text(item.and_then(|i| i.get("content")))
                        .as_deref()
                        .and_then(cut)
                    {
                        return Some(text);
                    }
                }
            }
            (Some("response_item"), Some("message"))
                if from_items.is_none()
                    && payload.get("role").and_then(Value::as_str) == Some("user") =>
            {
                from_items = first_text(payload.get("content"))
                    .filter(|text| !is_injected(text))
                    .as_deref()
                    .and_then(cut);
            }
            _ => {}
        }
    }
    from_items
}

/// Whether `text` is a message Codex added as the user's own
/// ([`INJECTED_STARTS`]), not one the user wrote.
fn is_injected(text: &str) -> bool {
    let text = text.trim_start();
    INJECTED_STARTS.iter().any(|start| {
        text.get(..start.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(start))
    })
}

/// The sessions of the JSON files directly in `sessions_root` that ran in
/// `path_norm`: the layout of earlier Codex versions, one file per session
/// with its `cwd` and `messages`, named after the session.
fn list_flat_sessions(sessions_root: &Path, path_norm: &str) -> Vec<SessionPreview> {
    let Ok(rd) = std::fs::read_dir(sessions_root) else {
        return Vec::new();
    };
    let mut out: Vec<SessionPreview> = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(data) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let cwd_in_file = data
            .get("cwd")
            .and_then(|x| x.as_str())
            .map(trimmed)
            .unwrap_or_default();
        if cwd_in_file != path_norm {
            continue;
        }
        let Some(session_id) = p.file_stem().and_then(|s| s.to_str()).map(String::from) else {
            continue;
        };
        let summary = preview_from_messages(&data).unwrap_or_else(|| "No preview".to_string());
        out.push(SessionPreview {
            session_id,
            summary,
            updated_at: modified_at(entry.metadata()),
        });
    }
    out
}

/// Codex persists a JSON file with a top-level
/// `messages: [{role, content}]` array. Pull the first non-empty user
/// prompt as the preview (capped at 120 chars).
fn preview_from_messages(data: &Value) -> Option<String> {
    let messages = data.get("messages")?.as_array()?;
    // Same "first 5 messages" budget as Python — the first user
    // prompt is almost always within the first couple of rows.
    for msg in messages.iter().take(5) {
        let Some(obj) = msg.as_object() else { continue };
        if obj.get("role").and_then(|x| x.as_str()) != Some("user") {
            continue;
        }
        let content = obj.get("content").cloned().unwrap_or(Value::Null);
        match content {
            Value::String(s) => {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(t.chars().take(120).collect());
                }
            }
            Value::Array(arr) => {
                for block in arr {
                    if let Some(t) = block
                        .as_object()
                        .and_then(|o| o.get("text"))
                        .and_then(|x| x.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        return Some(t.chars().take(120).collect());
                    }
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install_fake_home() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
        let g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", tmp.path());
        std::env::set_var("USERPROFILE", tmp.path());
        (g, tmp)
    }

    #[test]
    fn list_codex_sessions_filters_by_cwd_field() {
        let (_g, tmp) = install_fake_home();
        let root = tmp.path().join(".codex").join("sessions");
        std::fs::create_dir_all(&root).unwrap();

        // Matching cwd — should be returned.
        std::fs::write(
            root.join("session-keep.json"),
            r#"{"cwd":"/work/proj","messages":[{"role":"user","content":"do it"}]}"#,
        )
        .unwrap();
        // Different cwd — must NOT appear.
        std::fs::write(
            root.join("session-drop.json"),
            r#"{"cwd":"/other","messages":[{"role":"user","content":"x"}]}"#,
        )
        .unwrap();
        // No cwd at all — also dropped.
        std::fs::write(
            root.join("session-no-cwd.json"),
            r#"{"messages":[{"role":"user","content":"y"}]}"#,
        )
        .unwrap();

        let rows = list_codex_sessions("/work/proj/");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session_id, "session-keep");
        assert_eq!(rows[0].summary, "do it");
    }

    #[test]
    fn preview_from_messages_returns_none_for_no_user_in_first_five() {
        let v = serde_json::json!({
            "messages": [
                {"role": "system", "content": "sys"},
                {"role": "assistant", "content": "hi"},
                {"role": "assistant", "content": "still nothing"},
                {"role": "assistant", "content": "and again"},
                {"role": "assistant", "content": "fifth"},
                {"role": "user", "content": "BUT this is past the cap"}
            ]
        });
        assert!(preview_from_messages(&v).is_none());
    }
}
