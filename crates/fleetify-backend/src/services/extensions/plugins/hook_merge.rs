//! Reversible lifecycle-hook merging for the merge-strategy providers:
//! Claude and Codex (`settings.json` / `hooks.json`), Antigravity/agy
//! (`~/.gemini/config/hooks.json`, named-group), and Kimi (`config.toml`,
//! `[[hooks]]`). Formats are verified against each vendor's docs (see the
//! design spec §6.2). The retired Cursor CLI's `.cursor/hooks.json` is only
//! ever reverted: see [`unmerge_cursor`].
//!
//! Reversal is **out-of-band**: a merge returns a [`HookMergeRecord`] (stored
//! on the library item), and removal re-reads the config and deletes the
//! matching entry — we never write a foreign marker field into a user's config.
//! Reads parse-fail-propagate (we never overwrite a config we couldn't parse).
//! Merges are idempotent: re-applying the same `(event, matcher, command)` is a
//! no-op.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::providers;

/// A hook authored in the Library form: a lifecycle event (canonical
/// PascalCase, e.g. `PreToolUse`), an optional matcher, and a shell command.
pub struct NormalizedHook<'a> {
    pub event: &'a str,
    pub matcher: Option<&'a str>,
    pub command: &'a str,
}

/// What a merge wrote, sufficient to reverse it precisely. Persisted on the
/// owning library item (NOT in the provider config).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookMergeRecord {
    pub provider: String,
    pub file: String,
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    pub command: String,
}

/// The config file a provider's hooks merge into, for the given scope.
/// Delegated to `providers::hook_config_file` — the single source of truth for
/// per-provider, per-scope hook paths (incl. agy's `~/.gemini/config/`).
fn hook_file(provider: &str, base: Option<&Path>) -> Option<PathBuf> {
    providers::hook_config_file(provider, base)
}

/// Merge `hook` into `provider`'s GLOBAL config, returning the reversal record
/// (or `None` if the provider isn't a merge provider).
pub fn materialize_hook_item(
    provider: &str,
    hook: &NormalizedHook,
) -> Result<Option<HookMergeRecord>> {
    materialize_hook_item_at(provider, hook, None)
}

/// Merge `hook` into `provider`'s config for the given scope (`base = None` ⇒
/// the global home; `Some(folder)` ⇒ that project dir's vendor config file).
pub fn materialize_hook_item_at(
    provider: &str,
    hook: &NormalizedHook,
    base: Option<&Path>,
) -> Result<Option<HookMergeRecord>> {
    let Some(file) = hook_file(provider, base) else {
        return Ok(None);
    };
    match provider {
        "claude-code" | "codex-cli" => merge_claude(&file, hook)?,
        "antigravity-cli" => merge_agy(&file, hook)?,
        "kimi-code" => merge_kimi(&file, hook)?,
        _ => return Ok(None),
    }
    Ok(Some(HookMergeRecord {
        provider: provider.to_string(),
        file: file.to_string_lossy().into_owned(),
        event: hook.event.to_string(),
        matcher: hook.matcher.map(|s| s.to_string()),
        command: hook.command.to_string(),
    }))
}

/// Reverse one merge by removing the matching entry from the config.
pub fn unmaterialize_hook(rec: &HookMergeRecord) -> Result<()> {
    let file = Path::new(&rec.file);
    if !file.exists() {
        return Ok(());
    }
    match rec.provider.as_str() {
        "claude-code" | "codex-cli" => unmerge_claude(file, rec),
        "antigravity-cli" => unmerge_agy(file, rec),
        "kimi-code" => unmerge_kimi(file, rec),
        "cursor-cli" => unmerge_cursor(file, rec),
        _ => Ok(()),
    }
}

// ── JSON helpers ────────────────────────────────────────────────────────────

fn read_json(file: &Path) -> Result<Value> {
    match crate::services::fs::atomic_file::read_existing(file)
        .map_err(|e| anyhow!("read {}: {e}", file.display()))?
    {
        Some(s) if !s.trim().is_empty() => {
            serde_json::from_str(&s).map_err(|e| anyhow!("parse {}: {e}", file.display()))
        }
        _ => Ok(json!({})),
    }
}

fn write_json(file: &Path, v: &Value) -> Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::services::fs::atomic_file::write(
        file,
        serde_json::to_string_pretty(v)?.as_bytes(),
        crate::services::fs::atomic_file::Access::Inherit,
    )?;
    Ok(())
}

/// Compare matchers, treating `None` and `Some("")` as equivalent.
fn matcher_eq(a: Option<&str>, b: Option<&str>) -> bool {
    fn norm(m: Option<&str>) -> Option<&str> {
        m.filter(|s| !s.is_empty())
    }
    norm(a) == norm(b)
}

/// `obj[key]` as a mutable array, creating `[]` if absent. Errors if present
/// but not an array (don't clobber a user's unexpected shape).
fn array_at<'a>(
    obj: &'a mut serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a mut Vec<Value>> {
    obj.entry(key.to_string())
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| anyhow!("`{key}` is not an array"))
}

// ── Claude: settings.json → {"hooks":{"<Event>":[{matcher?,hooks:[{type,command}]}]}} ──

fn claude_group_has(group: &Value, command: &str) -> bool {
    group
        .get("hooks")
        .and_then(|h| h.as_array())
        .is_some_and(|arr| {
            arr.iter()
                .any(|h| h.get("command").and_then(|c| c.as_str()) == Some(command))
        })
}

fn merge_claude(file: &Path, h: &NormalizedHook) -> Result<()> {
    let mut root = read_json(file)?;
    let obj = root
        .as_object_mut()
        .ok_or_else(|| anyhow!("settings.json is not an object"))?;
    let hooks = obj
        .entry("hooks".to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow!("`hooks` is not an object"))?;
    let arr = array_at(hooks, h.event)?;
    let already = arr.iter().any(|g| {
        matcher_eq(g.get("matcher").and_then(|m| m.as_str()), h.matcher)
            && claude_group_has(g, h.command)
    });
    if already {
        return Ok(());
    }
    let mut group = serde_json::Map::new();
    if let Some(m) = h.matcher {
        group.insert("matcher".into(), json!(m));
    }
    group.insert(
        "hooks".into(),
        json!([{ "type": "command", "command": h.command }]),
    );
    arr.push(Value::Object(group));
    write_json(file, &root)
}

fn unmerge_claude(file: &Path, rec: &HookMergeRecord) -> Result<()> {
    let mut root = read_json(file)?;
    let Some(obj) = root.as_object_mut() else {
        return Ok(());
    };
    let Some(hooks) = obj.get_mut("hooks").and_then(|h| h.as_object_mut()) else {
        return Ok(());
    };
    if let Some(arr) = hooks.get_mut(&rec.event).and_then(|a| a.as_array_mut()) {
        arr.retain(|g| {
            !(matcher_eq(
                g.get("matcher").and_then(|m| m.as_str()),
                rec.matcher.as_deref(),
            ) && claude_group_has(g, &rec.command))
        });
        if arr.is_empty() {
            hooks.remove(&rec.event);
        }
    }
    write_json(file, &root)
}

// ── Cursor (retired), revert only: .cursor/hooks.json →
//    {"version":1,"hooks":{"<camelEvent>":[{command,matcher?}]}} ──

/// Take out a hook Fleetify merged for the retired Cursor CLI. Nothing writes
/// Cursor hooks any more, but a Library item made before records the entry it
/// merged into a `.cursor/hooks.json`, the user's home or a project's, and
/// deleting the item is meant to stop it. Only that entry goes (event,
/// command and matcher alike); the rest of the file is left as it is, and the
/// file itself stays. A record that names any other file is skipped.
fn unmerge_cursor(file: &Path, rec: &HookMergeRecord) -> Result<()> {
    let in_cursor_dir = file.file_name().is_some_and(|n| n == "hooks.json")
        && file
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == ".cursor");
    if !in_cursor_dir {
        return Ok(());
    }
    let mut root = read_json(file)?;
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    // Cursor's events are camelCase (`preToolUse`); a legacy record holds the
    // canonical `PreToolUse`.
    let mut chars = rec.event.chars();
    let event = match chars.next() {
        Some(first) => first.to_ascii_lowercase().to_string() + chars.as_str(),
        None => return Ok(()),
    };
    let Some(arr) = hooks.get_mut(&event).and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let before = arr.len();
    arr.retain(|e| {
        !(e.get("command").and_then(Value::as_str) == Some(rec.command.as_str())
            && matcher_eq(
                e.get("matcher").and_then(Value::as_str),
                rec.matcher.as_deref(),
            ))
    });
    if arr.len() == before {
        return Ok(());
    }
    if arr.is_empty() {
        hooks.remove(&event);
    }
    write_json(file, &root)
}

// ── agy: ~/.gemini/config/hooks.json → {"fleetify":{"<Event>":[{matcher?,hooks:[{type,command}]}]}} ──

const AGY_GROUP: &str = "fleetify";

fn merge_agy(file: &Path, h: &NormalizedHook) -> Result<()> {
    let mut root = read_json(file)?;
    let obj = root
        .as_object_mut()
        .ok_or_else(|| anyhow!("hooks.json is not an object"))?;
    let group = obj
        .entry(AGY_GROUP.to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow!("`{AGY_GROUP}` is not an object"))?;
    let arr = array_at(group, h.event)?;
    let already = arr.iter().any(|g| {
        matcher_eq(g.get("matcher").and_then(|m| m.as_str()), h.matcher)
            && claude_group_has(g, h.command)
    });
    if already {
        return Ok(());
    }
    let mut g = serde_json::Map::new();
    if let Some(m) = h.matcher {
        g.insert("matcher".into(), json!(m));
    }
    g.insert(
        "hooks".into(),
        json!([{ "type": "command", "command": h.command }]),
    );
    arr.push(Value::Object(g));
    write_json(file, &root)
}

fn unmerge_agy(file: &Path, rec: &HookMergeRecord) -> Result<()> {
    let mut root = read_json(file)?;
    let Some(obj) = root.as_object_mut() else {
        return Ok(());
    };
    let Some(group) = obj.get_mut(AGY_GROUP).and_then(|g| g.as_object_mut()) else {
        return Ok(());
    };
    if let Some(arr) = group.get_mut(&rec.event).and_then(|a| a.as_array_mut()) {
        arr.retain(|g| {
            !(matcher_eq(
                g.get("matcher").and_then(|m| m.as_str()),
                rec.matcher.as_deref(),
            ) && claude_group_has(g, &rec.command))
        });
        if arr.is_empty() {
            group.remove(&rec.event);
        }
    }
    write_json(file, &root)
}

// ── Kimi: config.toml → [[hooks]] {event,command,matcher?} ──

fn read_toml(file: &Path) -> Result<toml::Table> {
    match crate::services::fs::atomic_file::read_existing(file)
        .map_err(|e| anyhow!("read {}: {e}", file.display()))?
    {
        Some(s) if !s.trim().is_empty() => {
            toml::from_str(&s).map_err(|e| anyhow!("parse {}: {e}", file.display()))
        }
        _ => Ok(toml::Table::new()),
    }
}

fn write_toml(file: &Path, t: &toml::Table) -> Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::services::fs::atomic_file::write(
        file,
        toml::to_string_pretty(t)?.as_bytes(),
        crate::services::fs::atomic_file::Access::Inherit,
    )?;
    Ok(())
}

fn kimi_entry_matches(t: &toml::Value, event: &str, matcher: Option<&str>, command: &str) -> bool {
    let get = |k: &str| t.get(k).and_then(|v| v.as_str());
    get("event") == Some(event)
        && matcher_eq(get("matcher"), matcher)
        && get("command") == Some(command)
}

fn merge_kimi(file: &Path, h: &NormalizedHook) -> Result<()> {
    let mut root = read_toml(file)?;
    let hooks = root
        .entry("hooks".to_string())
        .or_insert_with(|| toml::Value::Array(vec![]));
    let arr = hooks
        .as_array_mut()
        .ok_or_else(|| anyhow!("`hooks` is not an array"))?;
    if arr
        .iter()
        .any(|t| kimi_entry_matches(t, h.event, h.matcher, h.command))
    {
        return Ok(());
    }
    let mut entry = toml::Table::new();
    entry.insert("event".into(), toml::Value::String(h.event.to_string()));
    if let Some(m) = h.matcher {
        entry.insert("matcher".into(), toml::Value::String(m.to_string()));
    }
    entry.insert("command".into(), toml::Value::String(h.command.to_string()));
    arr.push(toml::Value::Table(entry));
    write_toml(file, &root)
}

fn unmerge_kimi(file: &Path, rec: &HookMergeRecord) -> Result<()> {
    let mut root = read_toml(file)?;
    if let Some(arr) = root.get_mut("hooks").and_then(|h| h.as_array_mut()) {
        arr.retain(|t| !kimi_entry_matches(t, &rec.event, rec.matcher.as_deref(), &rec.command));
        if arr.is_empty() {
            root.remove("hooks");
        }
    }
    write_toml(file, &root)
}

#[cfg(test)]
mod tests;
