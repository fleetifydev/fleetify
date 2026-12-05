use super::*;

#[test]
fn frontmatter_extracts_name_and_description() {
    let text = "---\nname: My Skill\ndescription: \"Does a thing\"\nother: ignore\n---\nbody";
    let (n, d) = parse_frontmatter(text);
    assert_eq!(n.as_deref(), Some("My Skill"));
    assert_eq!(d.as_deref(), Some("Does a thing"));
}

#[test]
fn no_frontmatter_returns_none() {
    let (n, d) = parse_frontmatter("body only");
    assert!(n.is_none() && d.is_none());
}

#[test]
fn list_skills_for_provider_covers_codex_roots() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");

    // Shared cross-tool dir: ~/.agents/skills/agent-skill.
    let a = home.join(".agents/skills/agent-skill");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(a.join("SKILL.md"), "body").unwrap();

    // Codex: ~/.codex/skills/codex-x. (/etc/codex/skills not
    // writable in test — but list_skills_for_provider still tries
    // to scan it; that's fine, scan_root returns [] on missing.)
    let c = home.join(".codex/skills/codex-x");
    std::fs::create_dir_all(&c).unwrap();
    std::fs::write(c.join("SKILL.md"), "body").unwrap();
    let cx = list_skills_for_provider("codex-cli", &home, None);
    assert!(cx.iter().any(|s| s.name == "codex-x"));
    assert!(cx.iter().any(|s| s.name == "agent-skill"));
    assert!(cx.iter().all(|s| s.provider == "codex-cli"));
}

#[test]
fn list_skills_for_provider_unknown_returns_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let items = list_skills_for_provider("openai", tmp.path(), None);
    assert!(items.is_empty());
}

#[test]
fn list_claude_hooks_flattens_event_matcher_command_triplets() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"hooks":{"PreToolUse":[
                {"matcher":"Bash","hooks":[{"command":"fleet-permission-check"}]},
                {"matcher":"Edit","hooks":[
                    {"command":"./pre-edit.sh"},
                    {"command":"./pre-edit-2.sh"}
                ]}
            ],"PostToolUse":[{"hooks":[{"command":"./after.sh"}]}]}}"#,
    )
    .unwrap();
    let items = list_claude_hooks(&home, None);
    assert_eq!(items.len(), 4);
    let pre_bash = items
        .iter()
        .find(|h| h.event == "PreToolUse" && h.matcher.as_deref() == Some("Bash"))
        .unwrap();
    assert_eq!(pre_bash.command, "fleet-permission-check");
    assert_eq!(pre_bash.source_tier, "user");
    let posts: Vec<&Hook> = items.iter().filter(|h| h.event == "PostToolUse").collect();
    assert_eq!(posts.len(), 1);
    assert!(posts[0].matcher.is_none());
}

#[test]
fn list_claude_hooks_returns_empty_when_settings_missing_or_malformed() {
    let tmp = tempfile::tempdir().unwrap();
    // Missing file entirely.
    assert!(list_claude_hooks(tmp.path(), None).is_empty());
    // Present but malformed JSON.
    let home = tmp.path().join("home2");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/settings.json"), "not json").unwrap();
    assert!(list_claude_hooks(&home, None).is_empty());
    // Valid JSON without a `hooks` key.
    std::fs::write(home.join(".claude/settings.json"), r#"{"other":1}"#).unwrap();
    assert!(list_claude_hooks(&home, None).is_empty());
}

#[test]
fn list_codex_hooks_prefers_json_over_toml() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::write(
        home.join(".codex/hooks.json"),
        r#"{"hooks":{"PostToolUse":[{"hooks":[{"command":"from-json"}]}]}}"#,
    )
    .unwrap();
    std::fs::write(
        home.join(".codex/config.toml"),
        r#"[hooks.PostToolUse]
                  command = "from-toml"
                "#,
    )
    .unwrap();
    let items = list_codex_hooks(&home, None);
    // hooks.json wins.
    assert!(items.iter().any(|h| h.command == "from-json"));
    assert!(!items.iter().any(|h| h.command == "from-toml"));
    assert_eq!(items[0].config_format, "json");
}

#[test]
fn list_codex_hooks_falls_back_to_config_toml() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    // Only TOML present.
    std::fs::write(
        home.join(".codex/config.toml"),
        "[[hooks.PostToolUse]]\nmatcher = \"Bash\"\ncommand = \"echo done\"\n",
    )
    .unwrap();
    let items = list_codex_hooks(&home, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].command, "echo done");
    assert_eq!(items[0].config_format, "toml");
}

#[test]
fn list_codex_commands_namespaces_everything_as_prompts() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let cmd_root = home.join(".codex/prompts");
    std::fs::create_dir_all(&cmd_root).unwrap();
    std::fs::write(
        cmd_root.join("review.md"),
        "---\ndescription: review the diff\n---\nbody",
    )
    .unwrap();
    let cmds = list_codex_commands(&home);
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].namespace.as_deref(), Some("prompts"));
    assert_eq!(cmds[0].name, "review");
    assert_eq!(cmds[0].provider, "codex-cli");
}

#[test]
fn list_claude_commands_walks_one_level_of_namespaces() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let cmd_root = home.join(".claude/commands");
    std::fs::create_dir_all(cmd_root.join("git")).unwrap();

    // /flat-command (no namespace).
    std::fs::write(
        cmd_root.join("ping.md"),
        "---\ndescription: pong\n---\nbody",
    )
    .unwrap();
    // /git:commit (namespace = "git").
    std::fs::write(
        cmd_root.join("git/commit.md"),
        "---\ndescription: nice commit\n---\nbody",
    )
    .unwrap();
    // Non-.md sibling — ignored.
    std::fs::write(cmd_root.join("readme.txt"), "ignore").unwrap();

    let cmds = list_claude_commands(&home, None);
    assert_eq!(cmds.len(), 2);
    let flat = cmds.iter().find(|c| c.name == "ping").unwrap();
    assert!(flat.namespace.is_none());
    assert_eq!(flat.description.as_deref(), Some("pong"));
    let ns = cmds.iter().find(|c| c.name == "commit").unwrap();
    assert_eq!(ns.namespace.as_deref(), Some("git"));
    assert_eq!(ns.description.as_deref(), Some("nice commit"));
}
