use super::*;
use crate::services::extensions::plugins::types::ProviderDeclares;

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
