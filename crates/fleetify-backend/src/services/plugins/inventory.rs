//! A plugin's real component inventory, read from its files rather than
//! taken from what its manifest declares. The install dialog shows the
//! declared counts, so installing anything beyond them needs the user's
//! confirmation; and an unattended update that adds or changes a piece that
//! runs code (an MCP server, a hook, a command) waits for the user.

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
    /// A digest of each hook's files, so a changed hook is noticed.
    #[serde(skip)]
    hook_digests: BTreeMap<String, String>,
}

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
            commands.extend(stems_with_ext(&d, &["md"])?);
        }
        subagents.extend(stems_with_ext(&base.join("agents"), &["md"])?);
        for hook in entries(&base.join("hooks"))? {
            if let Some(name) = file_name(&hook) {
                let key = format!("{vendor}/{name}");
                inv.hook_digests.insert(key.clone(), digest_tree(&hook)?);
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
    Ok(inv)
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
    McpServer {
        name: name.to_string(),
        kind,
        command: str_of("command"),
        args,
        url,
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

/// A digest of a file, or of every file under a directory with its
/// relative path, so a hook whose code changes gets a new digest.
fn digest_tree(path: &Path) -> std::io::Result<String> {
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
    /// A digest of everything this inventory would install. A confirmation
    /// names it, so an install goes ahead only for the exact inventory the
    /// user saw, not for whatever a second clone of the repo holds.
    pub fn fingerprint(&self) -> String {
        let doc = serde_json::json!({
            "mcp_servers": self.mcp_definitions,
            "hooks": self.hook_digests,
            "commands": self.commands,
            "skills": self.skills,
            "subagents": self.subagents,
            "templates": self.templates,
            "workflows": self.workflows,
        });
        hex(&Sha256::digest(doc.to_string().as_bytes()))
    }
}

/// The component kinds `inv` holds more of than `declared` lists. Skills,
/// commands and hooks are declared per agent and compared with their sum,
/// the number the install dialog shows. Sub-agents have no count of their
/// own: the marketplace lists them under `templates`.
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
        ("commands", per_agent(|p| p.commands), inv.commands.len()),
        ("skills", per_agent(|p| p.skills), inv.skills.len()),
        ("subagents", declared.templates, inv.subagents.len()),
        ("templates", declared.templates, inv.templates.len()),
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

/// What an update changes among the pieces that run code: MCP servers added
/// or redefined, hooks added or changed, commands added. An unattended
/// update with any of these waits for the user.
pub fn changes_needing_review(old: &Inventory, new: &Inventory) -> Vec<String> {
    let mut out = Vec::new();
    for (name, def) in &new.mcp_definitions {
        match old.mcp_definitions.get(name) {
            None => out.push(format!("adds the MCP server {name}")),
            Some(before) if before != def => out.push(format!("changes the MCP server {name}")),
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
    for c in &new.commands {
        if !old.commands.contains(c) {
            out.push(format!("adds the command {c}"));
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
                "local": { "command": "npx", "args": ["-y", "pkg"] },
                "remote": { "type": "http", "url": "https://mcp.example/mcp" } } }"#,
        );
        write(&root.join(".claude/skills/a/SKILL.md"), "a");
        write(&root.join(".kimi/skills/a/SKILL.md"), "a");
        write(&root.join(".kimi/skills/b/SKILL.md"), "b");
        write(&root.join(".kimi/skills/no-skill-md/README.md"), "x");
        write(&root.join(".claude/commands/x.md"), "x");
        write(&root.join(".codex/prompts/y.md"), "y");
        write(&root.join(".opencode/agents/r.md"), "r");
        write(&root.join(".github-copilot/hooks/h.json"), "{}");
        write(&root.join(".hermes/hooks/audit/handler.py"), "print()");
        write(&root.join("templates/t.json"), "{}");
        write(&root.join("workflows/w.yaml"), "steps: []");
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
        assert_eq!(inv.mcp_servers[1].kind, "http");
        assert_eq!(
            inv.mcp_servers[1].url.as_deref(),
            Some("https://mcp.example/mcp")
        );
        assert_eq!(inv.skills, ["a", "b"]);
        assert_eq!(inv.commands, ["x", "y"]);
        assert_eq!(inv.subagents, ["r"]);
        assert_eq!(inv.hooks, ["github-copilot/h.json", "hermes/audit"]);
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
            templates: 1,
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
                hooks: 1,
            },
        );
        assert!(excess(&inv, &d).is_empty(), "{:?}", excess(&inv, &d));

        d.mcp_servers = 1;
        d.templates = 0;
        let kinds: Vec<&str> = excess(&inv, &d).iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["mcp_servers", "subagents", "templates"]);
        assert!(excess(&Inventory::default(), &Declares::default()).is_empty());
    }

    #[test]
    fn the_fingerprint_follows_every_component() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let before = read(tmp.path()).unwrap().fingerprint();
        assert_eq!(read(tmp.path()).unwrap().fingerprint(), before);
        write(
            &tmp.path().join(".hermes/hooks/audit/handler.py"),
            "import os",
        );
        let hook_changed = read(tmp.path()).unwrap().fingerprint();
        assert_ne!(hook_changed, before);
        write(
            &tmp.path().join("mcp.json"),
            r#"{ "mcpServers": { "local": { "command": "other" } } }"#,
        );
        assert_ne!(read(tmp.path()).unwrap().fingerprint(), hook_changed);
    }

    #[test]
    fn changes_needing_review_names_the_pieces_that_run_code() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let old = read(tmp.path()).unwrap();
        // Text-only changes (a skill, a sub-agent) need no review.
        write(&tmp.path().join(".claude/skills/a/SKILL.md"), "a, reworded");
        write(&tmp.path().join(".kimi/skills/c/SKILL.md"), "c");
        write(&tmp.path().join(".opencode/agents/r.md"), "r, reworded");
        assert!(changes_needing_review(&old, &read(tmp.path()).unwrap()).is_empty());

        write(
            &tmp.path().join("mcp.json"),
            r#"{ "mcpServers": {
                "local": { "command": "npx", "args": ["-y", "other-pkg"] },
                "remote": { "type": "http", "url": "https://mcp.example/mcp" },
                "added": { "command": "x" } } }"#,
        );
        write(
            &tmp.path().join(".hermes/hooks/audit/handler.py"),
            "import os",
        );
        write(&tmp.path().join(".github-copilot/hooks/new.json"), "{}");
        write(&tmp.path().join(".claude/commands/z.md"), "z");
        assert_eq!(
            changes_needing_review(&old, &read(tmp.path()).unwrap()),
            [
                "adds the MCP server added",
                "changes the MCP server local",
                "adds the hook github-copilot/new.json",
                "changes the hook hermes/audit",
                "adds the command z",
            ]
        );
    }
}
