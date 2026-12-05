//! Hooks an agent runs, from its settings files.

use super::*;

/// One row from `_flatten_hooks_block` — a hook is one handler within
/// a `{event:[{matcher,hooks:[…]}]}` block. Faithful with the Python
/// `ProviderItem` for hook items.
#[derive(Debug, Clone, Serialize)]
pub struct Hook {
    pub kind: &'static str, // "hook"
    pub provider: &'static str,
    pub name: String,
    pub source_tier: &'static str,
    pub path: String,
    pub event: String,
    pub matcher: Option<String>,
    /// Free-form handler payload — `command` for shell handlers,
    /// `url` for webhook handlers, `prompt` for LLM-prompt handlers.
    pub command: String,
    /// Hint to the renderer for icon / format selection ("json" |
    /// "toml"). Matches `ProviderItem.config_format`.
    pub config_format: &'static str,
    pub description: Option<String>,
}

/// Generic hooks-block flattener — handles both the nested
/// `[{matcher, hooks:[{command}]}]` and the flat `[{matcher, command}]`
/// shapes used in the wild. Faithful with Python `_flatten_hooks_block`.
fn flatten_hooks_block(
    block: &serde_json::Value,
    provider: &'static str,
    tier: &'static str,
    source_path: &Path,
    fmt: &'static str,
) -> Vec<Hook> {
    let Some(hooks) = block.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (event, groups) in hooks {
        let Some(arr) = groups.as_array() else {
            continue;
        };
        for group in arr {
            let Some(obj) = group.as_object() else {
                continue;
            };
            let matcher = obj
                .get("matcher")
                .and_then(|x| x.as_str())
                .map(String::from);
            // Shape 1: { matcher, hooks: [...] } — Claude convention.
            // Shape 2: { matcher, command } directly — older Codex configs.
            let handlers: Vec<&serde_json::Value> =
                if let Some(arr) = obj.get("hooks").and_then(|x| x.as_array()) {
                    arr.iter().collect()
                } else if obj.contains_key("command")
                    || obj.contains_key("url")
                    || obj.contains_key("prompt")
                {
                    vec![group]
                } else {
                    Vec::new()
                };
            for handler in handlers {
                let Some(h) = handler.as_object() else {
                    continue;
                };
                let command = h
                    .get("command")
                    .or_else(|| h.get("url"))
                    .or_else(|| h.get("prompt"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                if command.is_empty() {
                    continue;
                }
                let name = match h.get("name").and_then(|x| x.as_str()) {
                    Some(n) => n.to_string(),
                    None => format!(
                        "{event}:{}",
                        matcher.as_deref().filter(|s| !s.is_empty()).unwrap_or("*")
                    ),
                };
                let desc_src = command.replace('\n', " ");
                let desc = if desc_src.chars().count() > 120 {
                    Some(format!(
                        "{}…",
                        desc_src.chars().take(120).collect::<String>()
                    ))
                } else if desc_src.is_empty() {
                    None
                } else {
                    Some(desc_src)
                };
                out.push(Hook {
                    kind: "hook",
                    provider,
                    name,
                    source_tier: tier,
                    path: source_path.to_string_lossy().into_owned(),
                    event: event.clone(),
                    matcher: matcher.clone(),
                    command,
                    config_format: fmt,
                    description: desc,
                });
            }
        }
    }
    out
}

/// Read a JSON settings file and flatten its top-level `hooks` block.
/// Empty result on missing-file / malformed-JSON / missing-`hooks` key.
fn scan_settings_hooks(path: &Path, provider: &'static str, tier: &'static str) -> Vec<Hook> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return Vec::new();
    };
    let Some(block) = v.get("hooks") else {
        return Vec::new();
    };
    flatten_hooks_block(block, provider, tier, path, "json")
}

/// Codex accepts hooks in either `hooks.json` or `[hooks]` of
/// `config.toml`; when both exist `hooks.json` wins. Faithful with
/// `_scan_codex_hooks`.
fn scan_codex_hooks(json_path: &Path, toml_path: &Path, tier: &'static str) -> Vec<Hook> {
    if json_path.is_file() {
        if let Ok(text) = std::fs::read_to_string(json_path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                // Codex accepts either {"hooks": {...}} or the bare
                // {...} at top level.
                let block = v.get("hooks").cloned().unwrap_or_else(|| v.clone());
                return flatten_hooks_block(&block, "codex-cli", tier, json_path, "json");
            }
        }
    }
    if toml_path.is_file() {
        if let Ok(text) = std::fs::read_to_string(toml_path) {
            if let Ok(v) = toml::from_str::<toml::Value>(&text) {
                let Some(hooks) = v.get("hooks") else {
                    return Vec::new();
                };
                // Round-trip TOML→JSON via serde_json so the JSON-based
                // flattener can reuse its logic.
                if let Ok(json_v) = serde_json::to_value(hooks) {
                    return flatten_hooks_block(&json_v, "codex-cli", tier, toml_path, "toml");
                }
            }
        }
    }
    Vec::new()
}

/// Claude hooks: `~/.claude/settings.json` + `<project>/.claude/settings.json`
/// + `<project>/.claude/settings.local.json` (project-local overrides).
pub fn list_claude_hooks(home: &Path, project: Option<&Path>) -> Vec<Hook> {
    let mut all = scan_settings_hooks(
        &home.join(".claude").join("settings.json"),
        "claude-code",
        "user",
    );
    if let Some(p) = project {
        all.extend(scan_settings_hooks(
            &p.join(".claude").join("settings.json"),
            "claude-code",
            "project",
        ));
        all.extend(scan_settings_hooks(
            &p.join(".claude").join("settings.local.json"),
            "claude-code",
            "project",
        ));
    }
    all
}

/// Codex hooks: `~/.codex/hooks.json` (preferred) or `~/.codex/config.toml`
/// `[hooks]` (fallback). Same precedence in the project tier.
pub fn list_codex_hooks(home: &Path, project: Option<&Path>) -> Vec<Hook> {
    let mut all = scan_codex_hooks(
        &home.join(".codex").join("hooks.json"),
        &home.join(".codex").join("config.toml"),
        "user",
    );
    if let Some(p) = project {
        all.extend(scan_codex_hooks(
            &p.join(".codex").join("hooks.json"),
            &p.join(".codex").join("config.toml"),
            "project",
        ));
    }
    all
}

/// Provider-aware hook scanner — same dispatch shape as
/// `list_skills_for_provider`. Unknown tools return [].
pub fn list_hooks_for_provider(provider: &str, home: &Path, project: Option<&Path>) -> Vec<Hook> {
    match provider {
        "claude-code" => list_claude_hooks(home, project),
        "codex-cli" => list_codex_hooks(home, project),
        _ => Vec::new(),
    }
}
