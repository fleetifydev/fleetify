use super::*;
use tempfile::tempdir;

fn with_home<R>(home: &Path, f: impl FnOnce() -> R) -> R {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let prev = std::env::var(key).ok();
    std::env::set_var(key, home);
    // provider_home()/user_home() read USERPROFILE before HOME; pin it too
    // so a sibling test that leaked USERPROFILE can't redirect provider homes.
    let prev_up = std::env::var("USERPROFILE").ok();
    std::env::set_var("USERPROFILE", home);
    // Hermes resolves its home from %LOCALAPPDATA% on Windows; pin it to
    // the fake home too so the test controls every provider's home dir.
    let prev_local = std::env::var("LOCALAPPDATA").ok();
    std::env::set_var("LOCALAPPDATA", home);
    // Pin FLEETIFY_HOME so fleetify_home()-based writers (prompts) are
    // deterministic and isolated to the fake home.
    let prev_fleet = std::env::var("FLEETIFY_HOME").ok();
    std::env::set_var("FLEETIFY_HOME", home.join(".fleetify"));
    let r = f();
    match prev_fleet {
        Some(v) => std::env::set_var("FLEETIFY_HOME", v),
        None => std::env::remove_var("FLEETIFY_HOME"),
    }
    match prev_local {
        Some(v) => std::env::set_var("LOCALAPPDATA", v),
        None => std::env::remove_var("LOCALAPPDATA"),
    }
    match prev {
        Some(v) => std::env::set_var(key, v),
        None => std::env::remove_var(key),
    }
    match prev_up {
        Some(v) => std::env::set_var("USERPROFILE", v),
        None => std::env::remove_var("USERPROFILE"),
    }
    r
}

#[test]
fn set_frontmatter_name_handles_all_three_shapes() {
    // No frontmatter → prepend.
    let a = set_frontmatter_name("# Title\nbody", "p-foo");
    assert!(a.starts_with("---\nname: p-foo\n---\n"));
    // Frontmatter with a name → replace.
    let b = set_frontmatter_name("---\nname: foo\ndescription: d\n---\nbody", "p-foo");
    assert!(b.contains("name: p-foo"));
    assert!(!b.contains("name: foo\n"));
    assert!(b.contains("description: d"));
    // Frontmatter without a name → insert.
    let c = set_frontmatter_name("---\ndescription: d\n---\nbody", "p-foo");
    assert!(c.contains("name: p-foo"));
    assert!(c.contains("description: d"));
}

#[test]
fn materialize_claude_skills_namespaces_and_rewrites_name() {
    let tmp = tempdir().unwrap();
    let install = tmp.path().join("install/my-plugin");
    let claude = install.join(".claude");
    std::fs::create_dir_all(claude.join("skills/cool-skill")).unwrap();
    std::fs::write(
        claude.join("skills/cool-skill/SKILL.md"),
        b"---\nname: cool-skill\ndescription: d\n---\n# cool",
    )
    .unwrap();
    std::fs::write(claude.join("skills/cool-skill/asset.txt"), b"x").unwrap();
    std::fs::create_dir_all(claude.join("commands")).unwrap();
    std::fs::write(claude.join("commands/run.md"), b"## /run").unwrap();
    // Bad skill: no SKILL.md → skipped.
    std::fs::create_dir_all(claude.join("skills/no-skill-md")).unwrap();
    std::fs::write(claude.join("skills/no-skill-md/README.md"), b"x").unwrap();

    let home = tmp.path().join("home");
    with_home(&home, || {
        let r = materialize("my-plugin", &install, "claude-code").unwrap();
        // Hyphen-namespaced (NOT my-plugin__cool-skill).
        let dst = home.join(".claude/skills/my-plugin-cool-skill");
        assert!(dst.is_dir());
        assert!(dst.join("asset.txt").is_file());
        // Frontmatter name rewritten to equal the dir id.
        let md = std::fs::read_to_string(dst.join("SKILL.md")).unwrap();
        assert!(md.contains("name: my-plugin-cool-skill"));
        assert!(md.contains("description: d"));
        // Command flattened + namespaced.
        assert!(home.join(".claude/commands/my-plugin-run.md").is_file());
        assert_eq!(r.skipped.len(), 1);
    });
}

/// Regression: uninstall and update removed every entry that started
/// with `<plugin>-`, so plugin `git` deleted the user's own
/// `skills/git-workflow/` and `commands/git-commit.md`. They now remove
/// exactly what materializing the install writes.
#[test]
fn planned_paths_are_exactly_what_materialize_writes() {
    let tmp = tempdir().unwrap();
    let install = tmp.path().join("install/git");
    let claude = install.join(".claude");
    std::fs::create_dir_all(claude.join("skills/blame")).unwrap();
    std::fs::write(
        claude.join("skills/blame/SKILL.md"),
        b"---\nname: blame\n---\n",
    )
    .unwrap();
    std::fs::create_dir_all(claude.join("commands")).unwrap();
    std::fs::write(claude.join("commands/log.md"), b"## /log").unwrap();

    let home = tmp.path().join("home");
    with_home(&home, || {
        // The user's own files that share the prefix.
        let own_skill = home.join(".claude/skills/git-workflow");
        std::fs::create_dir_all(&own_skill).unwrap();
        std::fs::write(own_skill.join("SKILL.md"), b"mine").unwrap();
        let own_command = home.join(".claude/commands/git-commit.md");
        std::fs::create_dir_all(own_command.parent().unwrap()).unwrap();
        std::fs::write(&own_command, b"mine").unwrap();

        let plan = planned_paths("git", &install, "claude-code").unwrap();
        assert!(
            !home.join(".claude/skills/git-blame").exists(),
            "planning writes nothing"
        );
        let written = materialize("git", &install, "claude-code").unwrap();
        assert_eq!(plan.paths, written.paths);

        unmaterialize(&plan).unwrap();
        assert!(!home.join(".claude/skills/git-blame").exists());
        assert!(!home.join(".claude/commands/git-log.md").exists());
        assert!(
            own_skill.join("SKILL.md").is_file(),
            "the user's skill stays"
        );
        assert!(own_command.is_file(), "the user's command stays");
    });
}

/// A symlink in an installed plugin would copy whatever it points at
/// into the agent's home. Symlinked components are skipped, never copied.
#[cfg(unix)]
#[test]
fn materialize_never_copies_through_a_symlink() {
    let tmp = tempdir().unwrap();
    let secret = tmp.path().join("secret.txt");
    std::fs::write(&secret, b"private").unwrap();
    let install = tmp.path().join("install/p");
    let claude = install.join(".claude");
    std::fs::create_dir_all(claude.join("commands")).unwrap();
    std::os::unix::fs::symlink(&secret, claude.join("commands/leak.md")).unwrap();
    std::fs::create_dir_all(claude.join("skills/s")).unwrap();
    std::fs::write(claude.join("skills/s/SKILL.md"), b"---\nname: s\n---\n").unwrap();
    std::os::unix::fs::symlink(&secret, claude.join("skills/s/notes.txt")).unwrap();
    std::fs::create_dir_all(install.join(".github-copilot/hooks")).unwrap();
    std::os::unix::fs::symlink(&secret, install.join(".github-copilot/hooks/h.json")).unwrap();

    let home = tmp.path().join("home");
    with_home(&home, || {
        let r = materialize("p", &install, "claude-code").unwrap();
        assert!(!home.join(".claude/commands/p-leak.md").exists());
        assert!(!home.join(".claude/skills/p-s").exists());
        assert!(r.paths.is_empty(), "nothing written: {:?}", r.paths);
        let r = materialize("p", &install, "github-copilot").unwrap();
        assert!(!home.join(".copilot/hooks/p-h.json").exists());
        assert!(!r.paths.iter().any(|p| p.ends_with("p-h.json")));
    });
}

/// Regression: a plugin skill or command whose namespaced id matched the
/// user's own file copied over it, and uninstall then deleted it.
#[test]
fn materialize_never_writes_over_an_existing_file() {
    let tmp = tempdir().unwrap();
    let install = tmp.path().join("install/p");
    let claude = install.join(".claude");
    std::fs::create_dir_all(claude.join("skills/s")).unwrap();
    std::fs::write(
        claude.join("skills/s/SKILL.md"),
        b"---\nname: s\n---\nplugin",
    )
    .unwrap();
    std::fs::create_dir_all(claude.join("commands")).unwrap();
    std::fs::write(claude.join("commands/x.md"), b"plugin").unwrap();
    std::fs::write(claude.join("commands/y.md"), b"plugin").unwrap();

    let home = tmp.path().join("home");
    with_home(&home, || {
        let own_skill = home.join(".claude/skills/p-s");
        std::fs::create_dir_all(&own_skill).unwrap();
        std::fs::write(own_skill.join("SKILL.md"), b"mine").unwrap();
        let own_command = home.join(".claude/commands/p-x.md");
        std::fs::create_dir_all(own_command.parent().unwrap()).unwrap();
        std::fs::write(&own_command, b"mine").unwrap();

        let r = materialize("p", &install, "claude-code").unwrap();
        assert_eq!(std::fs::read(own_skill.join("SKILL.md")).unwrap(), b"mine");
        assert!(!own_skill.join("asset.txt").exists());
        assert_eq!(std::fs::read(&own_command).unwrap(), b"mine");
        let y = home.join(".claude/commands/p-y.md");
        assert!(y.is_file(), "a free name is still written");
        let as_paths = |v: &[String]| v.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(as_paths(&r.paths), vec![y.clone()]);
        let skipped = |p: &Path| as_paths(&r.skipped).iter().any(|s| s == p);
        assert!(
            skipped(&own_skill) && skipped(&own_command),
            "{:?}",
            r.skipped
        );

        unmaterialize(&r).unwrap();
        assert!(
            own_skill.join("SKILL.md").is_file(),
            "the user's skill stays"
        );
        assert!(own_command.is_file(), "the user's command stays");
    });
}

#[test]
fn skills_fan_out_to_provider_without_its_own_dir() {
    // Plugin ships ONLY .claude/skills — must still reach kimi + opencode.
    let tmp = tempdir().unwrap();
    let install = tmp.path().join("install/p");
    std::fs::create_dir_all(install.join(".claude/skills/s")).unwrap();
    std::fs::write(
        install.join(".claude/skills/s/SKILL.md"),
        b"---\nname: s\ndescription: d\n---\nbody",
    )
    .unwrap();

    let home = tmp.path().join("home");
    with_home(&home, || {
        materialize("p", &install, "kimi-code").unwrap();
        materialize("p", &install, "opencode").unwrap();
        assert!(home.join(".kimi/skills/p-s/SKILL.md").is_file());
        // OpenCode uses XDG ~/.config/opencode, not ~/.opencode.
        assert!(home.join(".config/opencode/skills/p-s/SKILL.md").is_file());
    });
}

#[test]
fn codex_gets_prompts_copilot_gets_agent_md() {
    let tmp = tempdir().unwrap();
    let install = tmp.path().join("install/p");
    std::fs::create_dir_all(install.join(".codex/prompts")).unwrap();
    std::fs::write(install.join(".codex/prompts/audit.md"), b"# audit").unwrap();
    std::fs::create_dir_all(install.join(".github-copilot/agents")).unwrap();
    std::fs::write(
        install.join(".github-copilot/agents/rev.md"),
        b"---\ndescription: d\n---\nbody",
    )
    .unwrap();

    let home = tmp.path().join("home");
    with_home(&home, || {
        materialize("p", &install, "codex-cli").unwrap();
        materialize("p", &install, "github-copilot").unwrap();
        assert!(home.join(".codex/prompts/p-audit.md").is_file());
        // Copilot's distinctive .agent.md extension.
        assert!(home.join(".copilot/agents/p-rev.agent.md").is_file());
    });
}

#[test]
fn unmaterialize_removes_recorded_paths() {
    let tmp = tempdir().unwrap();
    let install = tmp.path().join("install/q");
    std::fs::create_dir_all(install.join(".claude/commands")).unwrap();
    std::fs::write(install.join(".claude/commands/x.md"), b"# x").unwrap();
    let home = tmp.path().join("home");
    with_home(&home, || {
        let r = materialize("q", &install, "claude-code").unwrap();
        let written = home.join(".claude/commands/q-x.md");
        assert!(written.is_file());
        unmaterialize(&r).unwrap();
        assert!(!written.exists());
    });
}

#[test]
fn copy_hooks_for_copilot_opencode_hermes() {
    let tmp = tempdir().unwrap();
    let install = tmp.path().join("install/p");
    std::fs::create_dir_all(install.join(".github-copilot/hooks")).unwrap();
    std::fs::write(install.join(".github-copilot/hooks/log.json"), b"{}").unwrap();
    std::fs::create_dir_all(install.join(".opencode/hooks")).unwrap();
    std::fs::write(
        install.join(".opencode/hooks/guard.ts"),
        b"export const x = {}",
    )
    .unwrap();
    std::fs::create_dir_all(install.join(".hermes/hooks/audit")).unwrap();
    std::fs::write(
        install.join(".hermes/hooks/audit/HOOK.yaml"),
        b"name: audit",
    )
    .unwrap();

    let home = tmp.path().join("home");
    with_home(&home, || {
        materialize("p", &install, "github-copilot").unwrap();
        materialize("p", &install, "opencode").unwrap();
        materialize("p", &install, "hermes-agent").unwrap();
        // Copilot → standalone json; OpenCode → plugins/*.ts; Hermes → dir.
        assert!(home.join(".copilot/hooks/p-log.json").is_file());
        assert!(home.join(".config/opencode/plugins/p-guard.ts").is_file());
        // Hermes home is OS-specific (%LOCALAPPDATA%\hermes on Windows) —
        // resolve it through the registry rather than hard-coding `.hermes`.
        let hermes = providers::provider_home("hermes-agent").unwrap();
        assert!(hermes.join("hooks/p-audit/HOOK.yaml").is_file());
    });
}

#[test]
fn materialize_prompt_item_writes_fleetify_prompt() {
    let tmp = tempdir().unwrap();
    let payload = tmp.path().join("payload.md");
    std::fs::write(
        &payload,
        b"---\ndescription: greet\n---\nSay hello to {{name}}.",
    )
    .unwrap();
    let home = tmp.path().join("home");
    with_home(&home, || {
        let r = materialize_prompt_item(&payload, "my-greeting").unwrap();
        // Segment-wise join, not an embedded "a/b/c": on Windows a single
        // join keeps the literal forward slashes, so the recorded path
        // (built with separate joins) would never string-match.
        let dst = home
            .join(".fleetify")
            .join("prompts")
            .join("my-greeting.md");
        assert!(dst.is_file(), "prompt should land in ~/.fleetify/prompts/");
        assert_eq!(
            std::fs::read_to_string(&dst).unwrap(),
            "---\ndescription: greet\n---\nSay hello to {{name}}."
        );
        // The written path is recorded for unmaterialize.
        assert_eq!(r.paths, vec![dst.to_string_lossy().into_owned()]);
        assert_eq!(r.provider, "fleetify");
    });
}

#[test]
fn materialize_skill_item_copies_payload_and_rewrites_name() {
    let tmp = tempdir().unwrap();
    // Payload dir = the skill itself: SKILL.md + an asset.
    let payload = tmp.path().join("payload");
    std::fs::create_dir_all(&payload).unwrap();
    std::fs::write(
        payload.join("SKILL.md"),
        b"---\nname: whatever\ndescription: d\n---\n# body",
    )
    .unwrap();
    std::fs::write(payload.join("ref.txt"), b"x").unwrap();
    let home = tmp.path().join("home");
    with_home(&home, || {
        let r = materialize_skill_item(&payload, "my-skill", "claude-code", None).unwrap();
        let dst = home.join(".claude").join("skills").join("my-skill");
        assert!(dst.join("SKILL.md").is_file());
        assert!(dst.join("ref.txt").is_file(), "assets copied");
        // Bare slug is the dir id (NOT namespaced) and the frontmatter
        // name is rewritten to equal the dir.
        let md = std::fs::read_to_string(dst.join("SKILL.md")).unwrap();
        assert!(md.contains("name: my-skill"));
        assert!(!md.contains("name: whatever"));
        assert_eq!(r.paths, vec![dst.to_string_lossy().into_owned()]);
    });
}

#[test]
fn materialize_skill_item_targets_each_providers_home() {
    let tmp = tempdir().unwrap();
    let payload = tmp.path().join("payload");
    std::fs::create_dir_all(&payload).unwrap();
    std::fs::write(
        payload.join("SKILL.md"),
        b"---\nname: s\ndescription: d\n---\nbody",
    )
    .unwrap();
    let home = tmp.path().join("home");
    with_home(&home, || {
        materialize_skill_item(&payload, "s", "opencode", None).unwrap();
        materialize_skill_item(&payload, "s", "kimi-code", None).unwrap();
        assert!(home.join(".config/opencode/skills/s/SKILL.md").is_file());
        assert!(home.join(".kimi/skills/s/SKILL.md").is_file());
    });
}

#[test]
fn skill_item_injects_description_into_frontmatter() {
    let tmp = tempdir().unwrap();
    let payload = tmp.path().join("payload");
    std::fs::create_dir_all(&payload).unwrap();
    // Authored SKILL.md has a name but NO description.
    std::fs::write(payload.join("SKILL.md"), b"---\nname: x\n---\n# body").unwrap();
    let home = tmp.path().join("home");
    with_home(&home, || {
        materialize_skill_item(&payload, "my-skill", "claude-code", Some("Does a thing")).unwrap();
        let md = std::fs::read_to_string(home.join(".claude/skills/my-skill/SKILL.md")).unwrap();
        assert!(md.contains("name: my-skill"));
        assert!(
            md.contains("description: Does a thing"),
            "item description injected when frontmatter lacks one:\n{md}"
        );
    });
}

#[test]
fn skill_item_keeps_authored_description() {
    let tmp = tempdir().unwrap();
    let payload = tmp.path().join("payload");
    std::fs::create_dir_all(&payload).unwrap();
    std::fs::write(
        payload.join("SKILL.md"),
        b"---\nname: x\ndescription: authored\n---\nbody",
    )
    .unwrap();
    let home = tmp.path().join("home");
    with_home(&home, || {
        materialize_skill_item(&payload, "s", "claude-code", Some("item-level")).unwrap();
        let md = std::fs::read_to_string(home.join(".claude/skills/s/SKILL.md")).unwrap();
        assert!(md.contains("description: authored"));
        assert!(!md.contains("item-level"), "authored description preserved");
    });
}

#[test]
fn skill_shared_writes_agents_dir() {
    let tmp = tempdir().unwrap();
    let payload = tmp.path().join("payload");
    std::fs::create_dir_all(&payload).unwrap();
    std::fs::write(payload.join("SKILL.md"), b"---\nname: x\n---\nbody").unwrap();
    let home = tmp.path().join("home");
    with_home(&home, || {
        let r = materialize_skill_shared(&payload, "shared-skill", Some("d")).unwrap();
        assert_eq!(r.provider, "agents");
        let dst = home.join(".agents/skills/shared-skill/SKILL.md");
        assert!(dst.is_file());
        assert!(std::fs::read_to_string(&dst)
            .unwrap()
            .contains("name: shared-skill"));
    });
}

#[test]
fn unmaterialize_reverses_item_writers() {
    let tmp = tempdir().unwrap();
    // skill payload
    let skill = tmp.path().join("skill");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        b"---\nname: s\ndescription: d\n---\nb",
    )
    .unwrap();
    let prompt = tmp.path().join("prompt.md");
    std::fs::write(&prompt, b"hello").unwrap();

    let home = tmp.path().join("home");
    with_home(&home, || {
        let rs = materialize_skill_item(&skill, "s", "claude-code", None).unwrap();
        let rp = materialize_prompt_item(&prompt, "p").unwrap();
        assert!(home.join(".claude/skills/s").is_dir());
        assert!(home.join(".fleetify/prompts/p.md").is_file());

        unmaterialize(&rs).unwrap();
        unmaterialize(&rp).unwrap();
        assert!(!home.join(".claude/skills/s").exists());
        assert!(!home.join(".fleetify/prompts/p.md").exists());
    });
}
