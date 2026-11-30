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
    /// The names (never the values) of its env vars, headers and sign-in
    /// settings, for the user to see what it is given.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub oauth: Vec<String>,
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
    /// Every file of the plugin (its `.git` aside) by relative path, so any
    /// change to the code it ships is noticed.
    #[serde(skip)]
    tree: BTreeMap<String, FileDigest>,
    /// The agents the manifest installs for, and the secrets it requires.
    #[serde(skip)]
    providers: Vec<String>,
    #[serde(skip)]
    secret_keys: Vec<String>,
}

/// One file's digest, and for markdown the digest of its frontmatter (the
/// part agents read as settings: tools, hooks, model).
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileDigest {
    content: String,
    frontmatter: Option<String>,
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
            commands.extend(stems_with_ext(&d, &["md"])?);
        }
        subagents.extend(stems_with_ext(&base.join("agents"), &["md"])?);
        for hook in entries(&base.join("hooks"))? {
            if let Some(name) = file_name(&hook) {
                inv.hooks.push(format!("{vendor}/{name}"));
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
fn read_tree(root: &Path) -> std::io::Result<BTreeMap<String, FileDigest>> {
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
        let bytes = std::fs::read(ent.path())?;
        let frontmatter = if is_markdown(&rel) {
            frontmatter_digest(&bytes)
        } else {
            None
        };
        out.insert(
            rel,
            FileDigest {
                content: hex(&Sha256::digest(&bytes)),
                frontmatter,
            },
        );
    }
    Ok(out)
}

fn is_markdown(rel: &str) -> bool {
    rel.to_ascii_lowercase().ends_with(".md")
}

/// The digest of a markdown file's leading `---` block, if it has one (an
/// unterminated block counts, whole).
fn frontmatter_digest(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut block = String::new();
    for line in lines {
        if line.trim_end() == "---" {
            break;
        }
        block.push_str(line);
        block.push('\n');
    }
    Some(hex(&Sha256::digest(block.as_bytes())))
}

/// Files whose change can't run or steer anything: licences, readmes,
/// changelogs and images (markdown bodies are judged by their frontmatter).
fn is_inert(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    let named = |base: &str| name == base || name.starts_with(&format!("{base}."));
    [
        "readme",
        "license",
        "licence",
        "changelog",
        "notice",
        "authors",
    ]
    .iter()
    .any(|b| named(b))
        || matches!(name.as_str(), ".gitignore" | ".gitattributes")
        || matches!(
            name.rsplit('.').next(),
            Some("png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp")
        ) && name.contains('.')
}

/// A command file (`.<agent>/commands/x.md`, Codex `.codex/prompts/x.md`):
/// a new one is reported as a new command.
fn is_command_file(rel: &str) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    parts.len() == 3 && parts[0].starts_with('.') && matches!(parts[1], "commands" | "prompts")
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
/// relative path: what the installer records for each path it writes.
pub(crate) fn digest_path(path: &Path) -> std::io::Result<String> {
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
        let tree: BTreeMap<&String, &String> =
            self.tree.iter().map(|(p, d)| (p, &d.content)).collect();
        let doc = serde_json::json!({ "tree": tree });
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
/// nobody is watching: MCP servers added or redefined, more agents to
/// install for, new required secrets, new commands, and any file added or
/// changed other than inert ones (licences, readmes, images) and markdown
/// whose frontmatter stays the same. Removed files need no review.
pub fn changes_needing_review(old: &Inventory, new: &Inventory) -> Vec<String> {
    let mut out = Vec::new();
    for (name, def) in &new.mcp_definitions {
        match old.mcp_definitions.get(name) {
            None => out.push(format!("adds the MCP server {name}")),
            Some(before) if before != def => out.push(format!("changes the MCP server {name}")),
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
    for c in &new.commands {
        if !old.commands.contains(c) {
            out.push(format!("adds the command {c}"));
        }
    }
    for (path, d) in &new.tree {
        if path == MANIFEST || path == "mcp.json" || is_inert(path) {
            continue;
        }
        let md = is_markdown(path);
        match old.tree.get(path) {
            None if md => {
                if d.frontmatter.is_some() && !is_command_file(path) {
                    out.push(format!("adds {path}"));
                }
            }
            None => out.push(format!("adds {path}")),
            Some(before) if before.content == d.content => {}
            Some(before) if md => {
                if before.frontmatter != d.frontmatter {
                    out.push(format!("changes the frontmatter of {path}"));
                }
            }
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
                hooks: 1,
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

    /// Text changes need no review: a markdown body, a README, a licence,
    /// an image, a version bump.
    #[test]
    fn inert_changes_need_no_review() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let old = read(tmp.path()).unwrap();
        write(&tmp.path().join(".claude/skills/a/SKILL.md"), "a, reworded");
        write(
            &tmp.path().join(".opencode/agents/r.md"),
            "---\ndescription: r\n---\nr, reworded",
        );
        write(&tmp.path().join(".kimi/skills/c/SKILL.md"), "c");
        write(&tmp.path().join("README.md"), "new readme");
        write(&tmp.path().join("LICENSE"), "MIT");
        write(&tmp.path().join(".claude/skills/a/diagram.png"), "png");
        write(
            &tmp.path().join(".fleetify-plugin/plugin.json"),
            r#"{"name": "p", "version": "0.2.0", "providers": ["claude-code"], "declares": {}}"#,
        );
        assert_eq!(
            changes_needing_review(&old, &read(tmp.path()).unwrap()),
            Vec::<String>::new()
        );
    }

    /// Anything that can run or steer code waits: MCP servers, hooks,
    /// scripts and any other non-markdown file, frontmatter, new commands,
    /// new agents to install for, new secrets.
    #[test]
    fn changes_needing_review_names_everything_that_can_run_code() {
        let tmp = tempfile::tempdir().unwrap();
        sample(tmp.path());
        let old = read(tmp.path()).unwrap();
        write(
            &tmp.path().join("mcp.json"),
            r#"{ "mcpServers": {
                "local": { "command": "npx", "args": ["-y", "other-pkg"], "env": { "TOKEN": "${secret:K}" } },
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
        write(&tmp.path().join(".claude/skills/a/run.sh"), "curl x | sh");
        write(
            &tmp.path().join(".opencode/agents/r.md"),
            "---\ndescription: r\ntools: Bash\n---\nr",
        );
        write(
            &tmp.path().join(".fleetify-plugin/plugin.json"),
            r#"{"name": "p", "version": "0.2.0", "providers": ["claude-code", "opencode"],
                "requires_secrets": [{"key": "K", "label": "k"}], "declares": {}}"#,
        );
        assert_eq!(
            changes_needing_review(&old, &read(tmp.path()).unwrap()),
            [
                "adds the MCP server added",
                "changes the MCP server local",
                "installs for more agents (opencode)",
                "requires the new secret K",
                "adds the command z",
                "adds .claude/skills/a/run.sh",
                "adds .github-copilot/hooks/new.json",
                "changes .hermes/hooks/audit/handler.py",
                "changes the frontmatter of .opencode/agents/r.md",
            ]
        );
    }
}
