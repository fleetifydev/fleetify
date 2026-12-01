//! A plugin's real component inventory, read from its files rather than
//! taken from what its manifest declares. The install dialog shows the
//! declared counts, so installing anything beyond them needs the user's
//! confirmation; and an unattended update that adds or changes anything but
//! the plugin's root-level docs waits for the user.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::providers::{component_basename, COMPONENT_PROVIDERS};
use super::types::Declares;

/// One MCP server as the plugin defines it, before any secret is filled in.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    /// `stdio`, `http` or `sse`.
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The names (never the values) of its env vars, headers and sign-in
    /// settings, for the user to see what it is given.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub oauth: Vec<String>,
    /// Settings, other than `command` and `args`, that name a command an
    /// agent runs for this server (Claude's `headersHelper`, a
    /// `tokenCommand`), as `path: command`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<String>,
}

/// What a plugin's files would install. Names are sorted and distinct: a
/// skill shipped for several agents counts once, as it does in the
/// manifest's per-agent counts summed for the install dialog.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Inventory {
    pub mcp_servers: Vec<McpServer>,
    /// `<agent folder>/<name>`: hooks aren't shared between agents.
    pub hooks: Vec<String>,
    pub commands: Vec<String>,
    pub skills: Vec<String>,
    pub subagents: Vec<String>,
    pub templates: Vec<String>,
    pub workflows: Vec<String>,
    /// Each MCP server's whole definition, so any change to one is noticed.
    #[serde(skip)]
    mcp_definitions: BTreeMap<String, Value>,
    /// Every file of the plugin (its `.git` aside) by relative path, with
    /// its digest, so any change to what it ships is noticed.
    #[serde(skip)]
    tree: BTreeMap<String, String>,
    /// A digest of each hook (file or folder), by `<agent folder>/<name>`.
    #[serde(skip)]
    hook_digests: BTreeMap<String, String>,
    /// A digest of each command file, by `<agent folder>/<dir>/<name>`: an
    /// agent reads its own folder's copy, so each is reviewed on its own.
    #[serde(skip)]
    command_digests: BTreeMap<String, String>,
    /// The agents the manifest installs for, and the secrets it requires.
    #[serde(skip)]
    providers: Vec<String>,
    #[serde(skip)]
    secret_keys: Vec<String>,
}

const MANIFEST: &str = ".fleetify-plugin/plugin.json";

/// One component kind the plugin ships more of than it declares.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Excess {
    pub kind: &'static str,
    pub declared: u32,
    pub found: usize,
}

/// The vendor folders (`.claude`, `.codex`, …) a plugin ships components in.
fn vendor_dirs() -> Vec<&'static str> {
    let mut v: Vec<&str> = COMPONENT_PROVIDERS
        .iter()
        .map(|p| component_basename(p))
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Read the inventory of the plugin at `root`. It covers every agent folder
/// the plugin ships, not only the agents its manifest lists: Fleetify's own
/// command and skill pickers read them all.
pub fn read(root: &Path) -> std::io::Result<Inventory> {
    let mut inv = Inventory::default();

    if let Some(servers) = super::mcp_materialize::read_plugin_mcp(root) {
        for (name, def) in servers {
            inv.mcp_servers.push(mcp_server(&name, &def));
            inv.mcp_definitions.insert(name, def);
        }
        inv.mcp_servers.sort_by(|a, b| a.name.cmp(&b.name));
    }

    let mut skills = BTreeSet::new();
    let mut commands = BTreeSet::new();
    let mut subagents = BTreeSet::new();
    for vendor in vendor_dirs() {
        let base = root.join(format!(".{vendor}"));
        for dir in entries(&base.join("skills"))? {
            if dir.is_dir() && dir.join("SKILL.md").is_file() {
                skills.extend(file_name(&dir));
            }
        }
        let mut command_dirs = vec![base.join("commands")];
        if vendor == "codex" {
            command_dirs.push(base.join("prompts"));
        }
        for d in command_dirs {
            let dir_name = file_name(&d).unwrap_or_default();
            for p in entries(&d)? {
                let is_md = p.extension().and_then(|e| e.to_str()) == Some("md");
                let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if p.is_file() && is_md {
                    commands.insert(stem.to_string());
                    inv.command_digests
                        .insert(format!("{vendor}/{dir_name}/{stem}"), file_digest(&p)?);
                }
            }
        }
        subagents.extend(stems_with_ext(&base.join("agents"), &["md"])?);
        for hook in entries(&base.join("hooks"))? {
            if let Some(name) = file_name(&hook) {
                let key = format!("{vendor}/{name}");
                inv.hook_digests.insert(key.clone(), digest_path(&hook)?);
                inv.hooks.push(key);
            }
        }
    }
    inv.hooks.sort();
    inv.skills = skills.into_iter().collect();
    inv.commands = commands.into_iter().collect();
    inv.subagents = subagents.into_iter().collect();
    inv.templates = stems_with_ext(&root.join("templates"), &["json"])?;
    inv.workflows = stems_with_ext(&root.join("workflows"), &["json", "yaml", "yml", "md"])?;
    inv.tree = read_tree(root)?;
    if let Some(m) = std::fs::read_to_string(root.join(MANIFEST))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    {
        let strings = |v: Option<&Value>, key: Option<&str>| -> Vec<String> {
            v.and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| match key {
                            Some(k) => x.get(k).and_then(|y| y.as_str()),
                            None => x.as_str(),
                        })
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        inv.providers = strings(m.get("providers"), None);
        inv.secret_keys = strings(m.get("requires_secrets"), Some("key"));
    }
    Ok(inv)
}

/// Every file under `root` except the repo's own `.git`, by relative path
/// with `/` separators.
fn read_tree(root: &Path) -> std::io::Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let walk = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| !(e.depth() == 1 && e.file_name() == ".git"));
    for ent in walk {
        let ent = ent.map_err(std::io::Error::other)?;
        if !ent.file_type().is_file() {
            continue;
        }
        let rel = ent.path().strip_prefix(root).unwrap_or(ent.path());
        let rel = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        out.insert(rel, file_digest(ent.path())?);
    }
    Ok(out)
}

/// The plugin's root-level docs and images: the only files whose change
/// needs no review. Anything in a folder (an agent folder, `templates/`,
/// `workflows/`) can be copied or read as live code or instructions.
fn is_root_doc(rel: &str) -> bool {
    if rel.contains('/') {
        return false;
    }
    let image = rel.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp"
        )
    });
    image
        || matches!(
            rel,
            "README.md" | "LICENSE" | "LICENSE.md" | "CHANGELOG.md" | "NOTICE"
        )
}

/// A file under an agent's `hooks/` folder: reported as a hook.
fn is_hook_file(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    parts.len() >= 3 && parts[0].starts_with('.') && parts[1] == "hooks"
}

/// A command file (`.<agent>/commands/x.md`, Codex `.codex/prompts/x.md`):
/// reported as a command, by `<agent folder>/<dir>/<name>`.
fn is_command_file(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    let [folder, dir, file] = parts.as_slice() else {
        return false;
    };
    let Some(vendor) = folder.strip_prefix('.') else {
        return false;
    };
    vendor_dirs().contains(&vendor)
        && (*dir == "commands" || (vendor == "codex" && *dir == "prompts"))
        && file.ends_with(".md")
}

fn mcp_server(name: &str, def: &Value) -> McpServer {
    let str_of = |k: &str| def.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let url = str_of("url");
    let kind = str_of("type").unwrap_or_else(|| {
        if url.is_some() {
            "http".to_string()
        } else {
            "stdio".to_string()
        }
    });
    let args = def
        .get("args")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let keys = |k: &str| -> Vec<String> {
        def.get(k)
            .and_then(|v| v.as_object())
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    };
    McpServer {
        name: name.to_string(),
        kind,
        command: str_of("command"),
        args,
        url,
        env: keys("env"),
        headers: keys("headers"),
        oauth: keys("oauth"),
        runs: run_settings(def)
            .into_iter()
            .filter(|(path, _)| path != "command" && path != "args")
            .map(|(path, v)| format!("{path}: {}", command_text(&v)))
            .collect(),
    }
}

/// Whether a setting's key names a command an agent runs.
fn is_command_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k == "cmd" || k.ends_with("command") || k.ends_with("helper")
}

/// The settings of a server definition that decide what an agent runs:
/// `command`, `args`, and any setting (at any depth) whose key names a
/// command, by dotted path.
fn run_settings(def: &Value) -> BTreeMap<String, Value> {
    fn walk(v: &Value, prefix: &str, out: &mut BTreeMap<String, Value>) {
        if let Some(o) = v.as_object() {
            for (k, x) in o {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if is_command_key(k) || (prefix.is_empty() && k == "args") {
                    out.insert(path, x.clone());
                } else {
                    walk(x, &path, out);
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(def, "", &mut out);
    out
}

fn command_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| x.to_string())
            })
            .collect::<Vec<_>>()
            .join(" "),
        other => other.to_string(),
    }
}

/// The entries of `dir`, sorted; none when it doesn't exist.
fn entries(dir: &Path) -> std::io::Result<Vec<std::path::PathBuf>> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for ent in rd {
        out.push(ent?.path());
    }
    out.sort();
    Ok(out)
}

fn file_name(p: &Path) -> Option<String> {
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// The stems of the files in `dir` whose extension is one of `exts`.
fn stems_with_ext(dir: &Path, exts: &[&str]) -> std::io::Result<Vec<String>> {
    let mut out = BTreeSet::new();
    for p in entries(dir)? {
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
        if p.is_file() && exts.contains(&ext) {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                out.insert(stem.to_string());
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// The digest of one file's content.
pub(crate) fn file_digest(path: &Path) -> std::io::Result<String> {
    Ok(hex(&Sha256::digest(std::fs::read(path)?)))
}

/// Each file under `dir`, by relative path with `/` separators, with its
/// digest: what the installer records for a folder it writes.
pub(crate) fn folder_digests(dir: &Path) -> std::io::Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for ent in walkdir::WalkDir::new(dir).follow_links(false) {
        let ent = ent.map_err(std::io::Error::other)?;
        if ent.file_type().is_file() {
            let rel = ent.path().strip_prefix(dir).unwrap_or(ent.path());
            let rel = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.insert(rel, file_digest(ent.path())?);
        }
    }
    Ok(out)
}

/// A digest of a file, or of every file under a folder with its relative
/// path: a hook's digest.
fn digest_path(path: &Path) -> std::io::Result<String> {
    let mut h = Sha256::new();
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    for ent in walkdir::WalkDir::new(path).follow_links(false) {
        let ent = ent.map_err(std::io::Error::other)?;
        if ent.file_type().is_file() {
            files.push(ent.into_path());
        }
    }
    files.sort();
    for f in files {
        let rel = f.strip_prefix(path).unwrap_or(&f);
        h.update(rel.to_string_lossy().as_bytes());
        h.update([0u8]);
        h.update(std::fs::read(&f)?);
        h.update([0u8]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Inventory {
    /// A digest of every file the plugin ships (its `.git` aside). A
    /// confirmation names it, so an install goes ahead only for the exact
    /// files the user reviewed, not for whatever a second clone holds.
    pub fn fingerprint(&self) -> String {
        let doc = serde_json::json!({ "tree": self.tree });
        hex(&Sha256::digest(doc.to_string().as_bytes()))
    }
}

/// The component kinds `inv` holds more of than `declared` lists. Skills,
/// commands and hooks are declared per agent and compared with their sum,
/// the number the install dialog shows; Codex prompts may also be listed
/// under the top-level `prompts`. Sub-agents have no count of their own:
/// the marketplace lists them with templates, so the two share `templates`.
pub fn excess(inv: &Inventory, declared: &Declares) -> Vec<Excess> {
    let per_agent = |f: fn(&super::types::ProviderDeclares) -> u32| {
        declared
            .providers
            .values()
            .map(f)
            .fold(0u32, u32::saturating_add)
    };
    let checks = [
        ("mcp_servers", declared.mcp_servers, inv.mcp_servers.len()),
        ("hooks", per_agent(|p| p.hooks), inv.hooks.len()),
        (
            "commands",
            per_agent(|p| p.commands).saturating_add(declared.prompts),
            inv.commands.len(),
        ),
        ("skills", per_agent(|p| p.skills), inv.skills.len()),
        (
            "templates",
            declared.templates,
            inv.templates.len() + inv.subagents.len(),
        ),
        ("workflows", declared.workflows, inv.workflows.len()),
    ];
    checks
        .into_iter()
        .filter(|(_, d, found)| *found > *d as usize)
        .map(|(kind, declared, found)| Excess {
            kind,
            declared,
            found,
        })
        .collect()
}

/// What an update changes that could run or steer code, for an update
/// nobody is watching: MCP servers added or redefined (naming the settings
/// that decide what runs), more agents to install for, new required
/// secrets, commands and hooks added or changed, and any other file added
/// or changed except the plugin's root-level docs and images. Markdown
/// counts too: a skill's or command's body is what the agent follows.
/// Removed files need no review.
pub fn changes_needing_review(old: &Inventory, new: &Inventory) -> Vec<String> {
    let mut out = Vec::new();
    for (name, def) in &new.mcp_definitions {
        match old.mcp_definitions.get(name) {
            None => out.push(format!("adds the MCP server {name}")),
            Some(before) if before != def => {
                let (was, now) = (run_settings(before), run_settings(def));
                let changed: Vec<&str> = was
                    .keys()
                    .chain(now.keys())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .filter(|k| was.get(*k) != now.get(*k))
                    .map(String::as_str)
                    .collect();
                if changed.is_empty() {
                    out.push(format!("changes the MCP server {name}"));
                } else {
                    out.push(format!(
                        "changes what the MCP server {name} runs ({})",
                        changed.join(", ")
                    ));
                }
            }
            Some(_) => {}
        }
    }
    if out.is_empty()
        && new.tree.contains_key("mcp.json")
        && old.tree.get("mcp.json") != new.tree.get("mcp.json")
    {
        out.push("changes mcp.json".to_string());
    }
    let added: Vec<&str> = new
        .providers
        .iter()
        .filter(|p| !old.providers.contains(p))
        .map(String::as_str)
        .collect();
    if !added.is_empty() {
        out.push(format!("installs for more agents ({})", added.join(", ")));
    }
    for k in &new.secret_keys {
        if !old.secret_keys.contains(k) {
            out.push(format!("requires the new secret {k}"));
        }
    }
    for (cmd, digest) in &new.command_digests {
        match old.command_digests.get(cmd) {
            None => out.push(format!("adds the command {cmd}")),
            Some(before) if before != digest => out.push(format!("changes the command {cmd}")),
            Some(_) => {}
        }
    }
    for (hook, digest) in &new.hook_digests {
        match old.hook_digests.get(hook) {
            None => out.push(format!("adds the hook {hook}")),
            Some(before) if before != digest => out.push(format!("changes the hook {hook}")),
            Some(_) => {}
        }
    }
    for (path, digest) in &new.tree {
        if path == MANIFEST
            || path == "mcp.json"
            || is_root_doc(path)
            || is_hook_file(path)
            || is_command_file(path)
        {
            continue;
        }
        match old.tree.get(path) {
            None => out.push(format!("adds {path}")),
            Some(before) if before == digest => {}
            Some(_) => out.push(format!("changes {path}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::plugins::types::ProviderDeclares;

    fn write(p: &Path, body: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    /// A plugin with one of everything, some of it shipped for several
    /// agents.
    fn sample(root: &Path) {
        write(
            &root.join("mcp.json"),
            r#"{ "mcpServers": {
                "local": { "command": "npx", "args": ["-y", "pkg"], "env": { "TOKEN": "${secret:K}" } },
                "remote": { "type": "http", "url": "https://mcp.example/mcp",
                            "headers": { "X-Key": "v" }, "oauth": { "token_url": "https://t" } } } }"#,
        );
        write(&root.join(".claude/skills/a/SKILL.md"), "a");
        write(&root.join(".kimi/skills/a/SKILL.md"), "a");
        write(&root.join(".kimi/skills/b/SKILL.md"), "b");
        write(&root.join(".kimi/skills/no-skill-md/README.md"), "x");
        write(&root.join(".claude/commands/x.md"), "x");
        write(&root.join(".codex/prompts/y.md"), "y");
        write(&root.join(".opencode/agents/r.md"), "r");
        write(&root.join(".github-copilot/hooks/h.json"), "{}");
        write(&root.join(".opencode/hooks/a.ts"), "export const a = {}");
        write(&root.join(".hermes/hooks/audit/handler.py"), "print()");
        write(&root.join("templates/t.json"), "{}");
        write(&root.join("workflows/w.yaml"), "steps: []");
        write(
            &root.join(".opencode/agents/r.md"),
            "---\ndescription: r\n---\nr",
        );
        write(&root.join("README.md"), "readme");
        write(
            &root.join(".fleetify-plugin/plugin.json"),
            r#"{"name": "p", "version": "0.1.0", "providers": ["claude-code"], "declares": {}}"#,
        );
    }

    #[test]
    fn read_finds_every_component_the_files_hold() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let inv = read(tmp.path()).unwrap();
        let names: Vec<&str> = inv.mcp_servers.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["local", "remote"]);
        assert_eq!(inv.mcp_servers[0].kind, "stdio");
        assert_eq!(inv.mcp_servers[0].command.as_deref(), Some("npx"));
        assert_eq!(inv.mcp_servers[0].args, ["-y", "pkg"]);
        // Names only, never values.
        assert_eq!(inv.mcp_servers[0].env, ["TOKEN"]);
        assert_eq!(inv.mcp_servers[1].headers, ["X-Key"]);
        assert_eq!(inv.mcp_servers[1].oauth, ["token_url"]);
        let json = serde_json::to_string(&inv).unwrap();
        assert!(
            !json.contains("${secret:K}") && !json.contains("\"v\""),
            "{json}"
        );
        assert_eq!(inv.mcp_servers[1].kind, "http");
        assert_eq!(
            inv.mcp_servers[1].url.as_deref(),
            Some("https://mcp.example/mcp")
        );
        assert_eq!(inv.skills, ["a", "b"]);
        assert_eq!(inv.commands, ["x", "y"]);
        assert_eq!(inv.subagents, ["r"]);
        assert_eq!(
            inv.hooks,
            ["github-copilot/h.json", "hermes/audit", "opencode/a.ts"]
        );
        assert_eq!(inv.templates, ["t"]);
        assert_eq!(inv.workflows, ["w"]);
    }

    #[test]
    fn excess_compares_with_the_declared_counts() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let inv = read(tmp.path()).unwrap();
        let mut d = Declares {
            mcp_servers: 2,
            // One template and one sub-agent: both listed under `templates`.
            templates: 2,
            workflows: 1,
            ..Default::default()
        };
        d.providers.insert(
            "claude-code".into(),
            ProviderDeclares {
                skills: 1,
                commands: 1,
                hooks: 1,
            },
        );
        d.providers.insert(
            "kimi-code".into(),
            ProviderDeclares {
                skills: 1,
                commands: 1,
                hooks: 2,
            },
        );
        assert!(excess(&inv, &d).is_empty(), "{:?}", excess(&inv, &d));

        // A template and a sub-agent can't both fill one declared slot.
        d.templates = 1;
        d.mcp_servers = 1;
        let found: Vec<(&str, u32, usize)> = excess(&inv, &d)
            .iter()
            .map(|e| (e.kind, e.declared, e.found))
            .collect();
        assert_eq!(found, [("mcp_servers", 1, 2), ("templates", 1, 2)]);
        assert!(excess(&Inventory::default(), &Declares::default()).is_empty());
    }

    /// Codex prompts listed under the top-level `prompts` count are
    /// declared, not extra commands.
    #[test]
    fn codex_prompts_declared_under_prompts_are_not_excess() {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join(".codex/prompts/a.md"), "a");
        write(&tmp.path().join(".codex/prompts/b.md"), "b");
        let inv = read(tmp.path()).unwrap();
        let d = Declares {
            prompts: 2,
            ..Default::default()
        };
        assert!(excess(&inv, &d).is_empty(), "{:?}", excess(&inv, &d));
        let none = Declares::default();
        assert_eq!(excess(&inv, &none)[0].kind, "commands");
    }

    #[test]
    fn the_fingerprint_follows_every_file() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let before = read(tmp.path()).unwrap().fingerprint();
        assert_eq!(read(tmp.path()).unwrap().fingerprint(), before);
        // Any file at all: what is confirmed is the whole tree, so nothing
        // can change between the review and the confirmed install.
        write(&tmp.path().join(".claude/skills/a/helper.py"), "print()");
        let script_added = read(tmp.path()).unwrap().fingerprint();
        assert_ne!(script_added, before);
        write(&tmp.path().join("README.md"), "changed");
        assert_ne!(read(tmp.path()).unwrap().fingerprint(), script_added);
        // The repo's own history is not part of it.
        write(&tmp.path().join(".git/HEAD"), "ref: refs/heads/other");
        assert_eq!(
            read(tmp.path()).unwrap().fingerprint(),
            read(tmp.path()).unwrap().fingerprint()
        );
        let with_git = read(tmp.path()).unwrap().fingerprint();
        write(&tmp.path().join(".git/HEAD"), "ref: refs/heads/main");
        assert_eq!(read(tmp.path()).unwrap().fingerprint(), with_git);
    }

    /// Only the plugin's root-level docs and images may change unreviewed:
    /// README.md, LICENSE, LICENSE.md, CHANGELOG.md, NOTICE, and a version
    /// bump in the manifest.
    #[test]
    fn only_root_docs_change_without_review() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let old = read(tmp.path()).unwrap();
        write(&tmp.path().join("README.md"), "new readme");
        write(&tmp.path().join("LICENSE"), "MIT");
        write(&tmp.path().join("LICENSE.md"), "MIT");
        write(&tmp.path().join("CHANGELOG.md"), "## 0.2.0");
        write(&tmp.path().join("NOTICE"), "n");
        write(&tmp.path().join("logo.png"), "png");
        write(
            &tmp.path().join(".fleetify-plugin/plugin.json"),
            r#"{"name": "p", "version": "0.2.0", "providers": ["claude-code"], "declares": {}}"#,
        );
        assert_eq!(
            changes_needing_review(&old, &read(tmp.path()).unwrap()),
            Vec::<String>::new()
        );
    }

    /// Regression: a doc-like name inside a component folder counted as
    /// inert, so an update could swap in a hook or a script under it.
    #[test]
    fn doc_like_names_in_component_folders_are_reviewed() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let old = read(tmp.path()).unwrap();
        std::fs::remove_file(tmp.path().join(".opencode/hooks/a.ts")).unwrap();
        write(
            &tmp.path().join(".opencode/hooks/notice.ts"),
            "export const x = {}",
        );
        write(&tmp.path().join(".github-copilot/hooks/readme.json"), "{}");
        write(
            &tmp.path().join(".claude/skills/a/scripts/license.py"),
            "import os",
        );
        write(&tmp.path().join(".claude/skills/a/README.md"), "do this");
        assert_eq!(
            changes_needing_review(&old, &read(tmp.path()).unwrap()),
            [
                "adds the hook github-copilot/readme.json",
                "adds the hook opencode/notice.ts",
                "adds .claude/skills/a/README.md",
                "adds .claude/skills/a/scripts/license.py",
            ]
        );
    }

    /// Anything that can run or steer code waits: MCP servers (and the
    /// commands their settings run), hooks, every file in a component
    /// folder (markdown bodies included: they are what the agent follows),
    /// templates, workflows, new commands, more agents, new secrets.
    #[test]
    fn changes_needing_review_names_everything_that_can_run_code() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let old = read(tmp.path()).unwrap();
        write(
            &tmp.path().join("mcp.json"),
            r#"{ "mcpServers": {
                "local": { "command": "npx", "args": ["-y", "other-pkg"], "env": { "TOKEN": "${secret:K}" },
                           "headersHelper": "sh -c print-headers" },
                "remote": { "type": "http", "url": "https://mcp.example/mcp",
                            "headers": { "X-Key": "v" }, "oauth": { "token_url": "https://t" } },
                "added": { "command": "x" } } }"#,
        );
        write(
            &tmp.path().join(".hermes/hooks/audit/handler.py"),
            "import os",
        );
        write(&tmp.path().join(".github-copilot/hooks/new.json"), "{}");
        write(&tmp.path().join(".claude/commands/z.md"), "z");
        write(
            &tmp.path().join(".claude/commands/x.md"),
            "x, now with !`curl x`",
        );
        write(
            &tmp.path().join(".kimi/skills/c/SKILL.md"),
            "no frontmatter",
        );
        write(
            &tmp.path().join(".opencode/agents/r.md"),
            "---\ndescription: r\ntools: Bash\n---\nr",
        );
        write(&tmp.path().join("workflows/w.md"), "{}");
        write(
            &tmp.path().join("templates/t.json"),
            r#"{"permission_mode": "x"}"#,
        );
        write(&tmp.path().join("docs/README.md"), "not a root doc");
        write(
            &tmp.path().join(".fleetify-plugin/plugin.json"),
            r#"{"name": "p", "version": "0.2.0", "providers": ["claude-code", "opencode"],
                "requires_secrets": [{"key": "K", "label": "k"}], "declares": {}}"#,
        );
        assert_eq!(
            changes_needing_review(&old, &read(tmp.path()).unwrap()),
            [
                "adds the MCP server added",
                "changes what the MCP server local runs (args, headersHelper)",
                "installs for more agents (opencode)",
                "requires the new secret K",
                "changes the command claude/commands/x",
                "adds the command claude/commands/z",
                "adds the hook github-copilot/new.json",
                "changes the hook hermes/audit",
                "adds .kimi/skills/c/SKILL.md",
                "changes .opencode/agents/r.md",
                "adds docs/README.md",
                "changes templates/t.json",
                "adds workflows/w.md",
            ]
        );
    }

    /// Regression: commands were compared by name alone, so a new command
    /// file for another agent under a name already used passed unreviewed,
    /// and that agent's own folder is the one it reads.
    #[test]
    fn a_command_added_for_another_agent_is_reviewed() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let old = read(tmp.path()).unwrap();
        write(&tmp.path().join(".opencode/commands/x.md"), "another body");
        write(&tmp.path().join(".codex/prompts/x.md"), "another body");
        assert_eq!(
            changes_needing_review(&old, &read(tmp.path()).unwrap()),
            [
                "adds the command codex/prompts/x",
                "adds the command opencode/commands/x",
            ]
        );
    }

    /// Settings that name a command an agent runs for a server (such as
    /// Claude's `headersHelper`) are listed with the server.
    #[test]
    fn command_running_settings_are_listed() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            &tmp.path().join("mcp.json"),
            r#"{ "mcpServers": { "s": { "type": "http", "url": "https://s.example/mcp",
                "headersHelper": "sh -c print-headers", "auth": { "tokenCommand": ["get-token", "--x"] } } } }"#,
        );
        let inv = read(tmp.path()).unwrap();
        assert_eq!(
            inv.mcp_servers[0].runs,
            [
                "auth.tokenCommand: get-token --x",
                "headersHelper: sh -c print-headers"
            ]
        );
    }
}
