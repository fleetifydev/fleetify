//! Claude Code plugins, installed as Fleetify plugins.
//!
//! A Claude plugin is `.claude-plugin/plugin.json` plus, at its root,
//! `skills/<skill>/SKILL.md`, `commands/*.md`, `agents/*.md`, `hooks/` and
//! MCP servers (`.mcp.json`, or `mcpServers` in the manifest). [`convert`]
//! rewrites such a clone, in its staging directory, into Fleetify's layout
//! before the usual checks run:
//!
//! - skills and commands move under `.claude/` (Fleetify installs them for
//!   every agent from there);
//! - agents become agent templates (`templates/*.md`);
//! - MCP servers go to `mcp.json`, keeping only what Fleetify accepts
//!   (`type`, `command`, `args`, `env`, `url`, `headers`); a server's own
//!   `oauth` block or helper command is dropped. `${CLAUDE_PLUGIN_ROOT}`
//!   stays, and is filled in with the install path when the servers are
//!   added (`mcp_materialize`);
//! - hooks are left out (Fleetify doesn't accept plugin hooks yet);
//! - `.fleetify-plugin/plugin.json` is written from the Claude manifest, with
//!   counts taken from what the plugin really ships.
//!
//! The install still goes through the inventory review: what a Claude
//! catalog lists has no counts, so the user confirms what the plugin adds.

use std::path::Path;

use serde_json::{json, Map, Value};

use super::inventory;
use super::types::KNOWN_PROVIDERS;

const CLAUDE_MANIFEST: &str = ".claude-plugin/plugin.json";
const FLEETIFY_MANIFEST: &str = ".fleetify-plugin/plugin.json";
/// Keys of an MCP server entry Fleetify accepts from a plugin.
const SERVER_KEYS: [&str; 6] = ["type", "command", "args", "env", "url", "headers"];

/// Whether `dir` holds a Claude plugin and no Fleetify manifest.
pub fn is_claude_plugin(dir: &Path) -> bool {
    dir.join(CLAUDE_MANIFEST).is_file() && !dir.join(FLEETIFY_MANIFEST).is_file()
}

/// A Claude plugin name as a Fleetify one (`^[a-z0-9][a-z0-9-]*$`).
pub fn fleetify_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// Rewrite the Claude plugin at `dir` into Fleetify's layout (see the
/// module docs). An error says what is wrong with the plugin.
pub fn convert(dir: &Path) -> Result<(), String> {
    let raw = std::fs::read_to_string(dir.join(CLAUDE_MANIFEST))
        .map_err(|e| format!("read {CLAUDE_MANIFEST}: {e}"))?;
    let claude: Value =
        serde_json::from_str(&raw).map_err(|e| format!("{CLAUDE_MANIFEST}: invalid JSON: {e}"))?;
    let original_name = claude
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{CLAUDE_MANIFEST} has no name"))?;
    let name = fleetify_name(original_name);
    if name.is_empty() {
        return Err(format!(
            "the plugin name {original_name:?} has no usable characters"
        ));
    }

    let servers = mcp_servers(dir, &claude)?;
    let has_mcp = !servers.is_empty();
    if has_mcp {
        write_json(dir.join("mcp.json"), &json!({ "mcpServers": servers }))?;
    }
    move_dir(dir, "skills", ".claude/skills")?;
    move_dir(dir, "commands", ".claude/commands")?;
    move_dir(dir, "agents", "templates")?;
    // Hooks run commands on agent events; Fleetify doesn't take a plugin's
    // hooks yet, so a converted plugin has none.
    let _ = std::fs::remove_dir_all(dir.join("hooks"));
    let _ = std::fs::remove_dir_all(dir.join("prompts"));

    let inv = inventory::read(dir).map_err(|e| format!("read the plugin's contents: {e}"))?;
    let has_components = !inv.skills.is_empty() || !inv.commands.is_empty();
    if !has_mcp && !has_components && inv.templates.is_empty() && inv.subagents.is_empty() {
        return Err("the Claude plugin has nothing Fleetify can install".into());
    }
    // MCP reaches every agent but Kimi; skills and commands every agent
    // with a skills folder (not the Antigravity SDK).
    let providers: Vec<&str> = KNOWN_PROVIDERS
        .iter()
        .copied()
        .filter(|p| (has_mcp && *p != "kimi-code") || (has_components && *p != "antigravity-sdk"))
        .collect();
    let version = claude
        .get("version")
        .and_then(Value::as_str)
        .filter(|v| super::types::is_valid_semver(v))
        .unwrap_or("0.1.0");
    let description: String = claude
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("A Claude Code plugin")
        .chars()
        .take(120)
        .collect();
    let mut manifest = json!({
        "name": name,
        "display_name": original_name,
        "version": version,
        "description": description,
        "providers": providers,
        "tags": ["dev"],
        "requires_secrets": [],
        "declares": {
            "mcp_servers": inv.mcp_servers.len(),
            "templates": inv.templates.len() + inv.subagents.len(),
            "workflows": 0,
            "prompts": 0,
            "providers": if has_components {
                json!({ "claude-code": { "skills": inv.skills.len(), "commands": inv.commands.len(), "hooks": 0 } })
            } else {
                json!({})
            },
        },
    });
    if let Some(author) = claude.get("author") {
        let author = match author {
            Value::String(s) => json!({ "name": s }),
            Value::Object(o) => {
                let mut a = Map::new();
                if let Some(n) = o.get("name").and_then(Value::as_str) {
                    a.insert("name".into(), json!(n));
                }
                if let Some(u) = o
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|u| u.starts_with("https://"))
                {
                    a.insert("url".into(), json!(u));
                }
                Value::Object(a)
            }
            _ => Value::Null,
        };
        if author.get("name").is_some() {
            manifest["author"] = author;
        }
    }
    for key in ["homepage", "license"] {
        if let Some(v) = claude.get(key).and_then(Value::as_str) {
            manifest[key] = json!(v);
        }
    }
    if manifest.get("homepage").is_none() {
        if let Some(repo) = claude
            .get("repository")
            .and_then(|r| r.as_str().or_else(|| r.get("url").and_then(Value::as_str)))
            .filter(|u| u.starts_with("https://"))
        {
            manifest["homepage"] = json!(repo);
        }
    }
    std::fs::create_dir_all(dir.join(".fleetify-plugin"))
        .map_err(|e| format!("create .fleetify-plugin: {e}"))?;
    write_json(dir.join(FLEETIFY_MANIFEST), &manifest)
}

/// The plugin's MCP servers, from the manifest's `mcpServers` (an object, or
/// a path to a JSON file inside the plugin) or `.mcp.json`, cut to the keys
/// Fleetify accepts.
fn mcp_servers(dir: &Path, claude: &Value) -> Result<Map<String, Value>, String> {
    let doc = match claude.get("mcpServers") {
        Some(Value::Object(o)) => Value::Object(o.clone()),
        Some(Value::String(path)) => read_inside(dir, path)?.unwrap_or(Value::Null),
        _ => read_inside(dir, ".mcp.json")?.unwrap_or(Value::Null),
    };
    let map = doc
        .get("mcpServers")
        .and_then(Value::as_object)
        .or_else(|| doc.as_object())
        .cloned()
        .unwrap_or_default();
    let mut out = Map::new();
    for (id, server) in map {
        let Some(obj) = server.as_object() else {
            continue;
        };
        let mut kept: Map<String, Value> = obj
            .iter()
            .filter(|(k, _)| SERVER_KEYS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !kept.contains_key("type") {
            let kind = if kept.contains_key("command") {
                "stdio"
            } else if kept.contains_key("url") {
                "http"
            } else {
                continue;
            };
            kept.insert("type".into(), json!(kind));
        }
        out.insert(id, Value::Object(kept));
    }
    Ok(out)
}

/// Read the JSON file `rel` inside `dir` (never outside it). `None` when it
/// doesn't exist.
fn read_inside(dir: &Path, rel: &str) -> Result<Option<Value>, String> {
    let rel = rel.trim_start_matches("./");
    if rel.split(['/', '\\']).any(|part| part == "..") || Path::new(rel).is_absolute() {
        return Err(format!("{rel:?} points outside the plugin"));
    }
    let path = dir.join(rel);
    if !path.is_file() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| format!("read {rel}: {e}"))?;
    serde_json::from_str(&raw)
        .map(Some)
        .map_err(|e| format!("{rel}: invalid JSON: {e}"))
}

/// Move `<dir>/<from>` to `<dir>/<to>` when the source exists and the target
/// doesn't.
fn move_dir(dir: &Path, from: &str, to: &str) -> Result<(), String> {
    let src = dir.join(from);
    let dst = dir.join(to);
    if !src.is_dir() || dst.exists() {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    std::fs::rename(&src, &dst).map_err(|e| format!("move {from} to {to}: {e}"))
}

fn write_json(path: std::path::PathBuf, value: &Value) -> Result<(), String> {
    let body = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(&path, body).map_err(|e| format!("write {}: {e}", path.display()))
}

/// A listing manifest for a Claude plugin, from what a Claude catalog (or the
/// plugin's own manifest) says about it. Its component counts are unknown
/// until the plugin is fetched, so they are zero, and installing goes through
/// the inventory review.
pub fn listing_manifest(entry: &Value) -> Option<super::types::PluginManifest> {
    let original = entry.get("name").and_then(Value::as_str)?;
    let name = fleetify_name(original);
    if name.is_empty() {
        return None;
    }
    let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_string);
    let author = match entry.get("author") {
        Some(Value::String(s)) => Some(super::types::Author {
            name: s.clone(),
            url: None,
        }),
        Some(Value::Object(o)) => {
            o.get("name")
                .and_then(Value::as_str)
                .map(|n| super::types::Author {
                    name: n.to_string(),
                    url: o
                        .get("url")
                        .and_then(Value::as_str)
                        .filter(|u| u.starts_with("https://"))
                        .map(str::to_string),
                })
        }
        _ => None,
    };
    Some(super::types::PluginManifest {
        name,
        display_name: Some(original.to_string()),
        version: text("version")
            .filter(|v| super::types::is_valid_semver(v))
            .unwrap_or_else(|| "0.1.0".to_string()),
        description: text("description")
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect(),
        author,
        min_fleetify_version: None,
        providers: KNOWN_PROVIDERS.iter().map(|p| p.to_string()).collect(),
        tags: vec!["dev".to_string()],
        provides: Vec::new(),
        icon: None,
        requires_secrets: Vec::new(),
        declares: super::types::Declares::default(),
        homepage: text("homepage").filter(|u| u.starts_with("https://")),
        license: text("license"),
    })
}

/// A Claude catalog (`.claude-plugin/marketplace.json`) as Fleetify's
/// listing: every plugin whose `source` is a folder in the same repo.
/// Plugins kept in other repos are left out (not supported from a Claude
/// catalog yet).
pub fn claude_marketplace(raw: &Value) -> super::types::MarketplaceManifest {
    let plugins = raw
        .get("plugins")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|entry| {
                    let manifest = listing_manifest(entry)?;
                    let (path, remote) = match entry.get("source") {
                        Some(Value::String(path)) => {
                            let path = path.trim_start_matches("./").trim_end_matches('/');
                            if !path.is_empty()
                                && path.split('/').any(|p| p == ".." || p.is_empty())
                            {
                                return None;
                            }
                            (path.to_string(), None)
                        }
                        // Kept in another repository: listed under its name,
                        // installed from there.
                        Some(source) => (manifest.name.clone(), Some(remote_source(source)?)),
                        None => return None,
                    };
                    Some(super::types::MarketplaceEntry {
                        path,
                        remote,
                        description: Some(manifest.description.clone()),
                        homepage: manifest.homepage.clone(),
                        author: manifest.author.clone(),
                        manifest: Some(manifest),
                        featured: false,
                        connector: false,
                        source: None,
                        tags: Vec::new(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    super::types::MarketplaceManifest {
        name: raw
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        description: raw
            .pointer("/metadata/description")
            .or_else(|| raw.get("description"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        plugins,
    }
}

/// A Claude catalog's object `source` (`github`, `url` or `git-subdir`) as a
/// [`super::types::RemoteSource`]; only github.com repositories.
fn remote_source(source: &Value) -> Option<super::types::RemoteSource> {
    let text = |key: &str| source.get(key).and_then(Value::as_str);
    let repo = match text("source")? {
        "github" => format!("https://github.com/{}", text("repo")?),
        "url" | "git-subdir" => text("url")?.trim_end_matches(".git").to_string(),
        _ => return None,
    };
    if !repo.starts_with("https://github.com/") {
        return None;
    }
    Some(super::types::RemoteSource {
        repo,
        path: text("path")
            .unwrap_or("")
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_string(),
        sha: text("sha").map(str::to_string),
    })
}
