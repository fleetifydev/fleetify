use super::super::store;
use super::super::types::{
    CursorRuleType, HookMode, HookSpec, LibraryItem, LibraryKind, RuleFormat, RuleScope, RuleSpec,
};
use super::*;
use std::path::Path;
use tempfile::tempdir;

/// Pin HOME (provider homes) + FLEETIFY_HOME (library store + prompts) to a
/// fake home, under the shared env lock so we don't race other tests.
fn with_test_home<R>(home: &Path, f: impl FnOnce() -> R) -> R {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // Pin HOME + USERPROFILE (provider_home reads USERPROFILE first) +
    // FLEETIFY_HOME (the library store + prompts) — all to the fake home, so
    // a sibling test that leaked USERPROFILE can't redirect us elsewhere.
    let saved: Vec<(&str, Option<String>)> =
        ["HOME", "USERPROFILE", "FLEETIFY_HOME", "LOCALAPPDATA"]
            .iter()
            .map(|k| (*k, std::env::var(k).ok()))
            .collect();
    std::env::set_var("HOME", home);
    std::env::set_var("USERPROFILE", home);
    std::env::set_var("FLEETIFY_HOME", home.join(".fleetify"));
    // Hermes resolves its home via %LOCALAPPDATA%\hermes on Windows — pin it
    // so the gateway test writes under the fake home, not the real one.
    std::env::set_var("LOCALAPPDATA", home);
    let r = f();
    for (k, v) in saved {
        match v {
            Some(val) => std::env::set_var(k, val),
            None => std::env::remove_var(k),
        }
    }
    r
}

fn item(kind: LibraryKind, slug: &str, providers: &[&str]) -> LibraryItem {
    LibraryItem {
        id: format!("id-{slug}"),
        kind,
        name: slug.to_string(),
        slug: slug.to_string(),
        description: None,
        providers: providers.iter().map(|s| s.to_string()).collect(),
        materialized: vec![],
        hook_merge: vec![],
        rule_merge: vec![],
        rule_spec: None,
        hook_spec: None,
        created_at: "t0".into(),
        updated_at: "t0".into(),
    }
}

/// Regression: a Library skill whose slug matched a skill the user
/// already had copied over it, and deleting the item later removed the
/// user's whole directory.
#[test]
fn a_skill_item_never_writes_over_a_skill_the_user_already_has() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        let own = home.join(".claude/skills/code-review");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("SKILL.md"), b"mine").unwrap();
        std::fs::write(own.join("script.sh"), b"mine too").unwrap();

        let it = item(LibraryKind::Skill, "code-review", &["claude-code"]);
        let payload = store::item_dir(&it.id).join("skill");
        std::fs::create_dir_all(&payload).unwrap();
        std::fs::write(payload.join("SKILL.md"), b"---\nname: x\n---\nbody").unwrap();

        assert!(materialize_item(&it, &payload).is_err());
        assert_eq!(std::fs::read(own.join("SKILL.md")).unwrap(), b"mine");
        assert!(own.join("script.sh").is_file());
    });
}

/// Regression: when a later provider failed, the earlier providers'
/// artifacts stayed but their records were dropped, so nothing could
/// ever remove them. A failed materialization now leaves nothing.
#[test]
fn a_failed_materialization_undoes_what_earlier_providers_got() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        // Kimi's AGENTS.md can't be read as text, so its merge fails
        // after Claude's CLAUDE.md already got the block.
        let kimi_rules = rule_merge::rule_file("kimi-code").unwrap();
        std::fs::create_dir_all(kimi_rules.parent().unwrap()).unwrap();
        std::fs::write(&kimi_rules, [0xFF, 0xFE, b'x', 0]).unwrap();
        let claude_rules = rule_merge::rule_file("claude-code").unwrap();
        std::fs::create_dir_all(claude_rules.parent().unwrap()).unwrap();
        std::fs::write(&claude_rules, "# mine\n").unwrap();

        let it = item(LibraryKind::Rule, "style", &["claude-code", "kimi-code"]);
        let payload = store::item_dir(&it.id).join("rule.md");
        std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
        std::fs::write(&payload, "Use tabs.").unwrap();

        assert!(materialize_item(&it, &payload).is_err());
        assert_eq!(std::fs::read_to_string(&claude_rules).unwrap(), "# mine\n");
    });
}

#[test]
fn skill_item_round_trip_store_and_materialize() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        // Author a skill targeting claude + kimi.
        let it = item(
            LibraryKind::Skill,
            "my-skill",
            &["claude-code", "kimi-code"],
        );
        let payload = store::item_dir(&it.id).join("skill");
        std::fs::create_dir_all(&payload).unwrap();
        std::fs::write(
            payload.join("SKILL.md"),
            b"---\nname: x\ndescription: d\n---\nbody",
        )
        .unwrap();

        let mut it = it;
        let out = materialize_item(&it, &payload).unwrap();
        it.materialized = out.materialized;
        store::save(&it).unwrap();

        // Materialized into both providers' homes + the shared
        // ~/.agents/skills/ open-standard location.
        assert!(home.join(".claude/skills/my-skill/SKILL.md").is_file());
        assert!(home.join(".kimi/skills/my-skill/SKILL.md").is_file());
        assert!(home.join(".agents/skills/my-skill/SKILL.md").is_file());
        assert_eq!(it.materialized.len(), 3);

        // Store round-trips.
        let listed = store::list(Some(LibraryKind::Skill));
        assert_eq!(listed.len(), 1);
        assert_eq!(store::get(&it.id).unwrap().slug, "my-skill");
        assert!(store::slug_taken(LibraryKind::Skill, "my-skill", None));

        // Delete reverses on-disk + removes the record.
        unmaterialize_item(&it.materialized, &it.hook_merge, &it.rule_merge);
        store::delete_record(&it.id).unwrap();
        assert!(!home.join(".claude/skills/my-skill").exists());
        assert!(!home.join(".kimi/skills/my-skill").exists());
        assert!(!home.join(".agents/skills/my-skill").exists());
        assert!(store::get(&it.id).is_none());
        assert!(store::list(None).is_empty());
    });
}

#[test]
fn prompt_item_is_provider_agnostic() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        let it = item(LibraryKind::Prompt, "greet", &[]);
        let payload = store::item_dir(&it.id).join("prompt.md");
        std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
        std::fs::write(&payload, b"hello").unwrap();

        let out = materialize_item(&it, &payload).unwrap();
        assert!(home.join(".fleetify/prompts/greet.md").is_file());
        assert_eq!(out.materialized.len(), 1);
        assert_eq!(out.materialized[0].provider, "fleetify");
    });
}

#[test]
fn hook_item_merges_per_provider_and_reverses() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        let it = item(LibraryKind::Hook, "fmt", &["claude-code", "kimi-code"]);
        let payload = store::item_dir(&it.id).join("hook.json");
        std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
        std::fs::write(
            &payload,
            br#"{"event":"PostToolUse","matcher":"Edit","command":"fmt.sh"}"#,
        )
        .unwrap();

        let out = materialize_item(&it, &payload).unwrap();
        assert_eq!(out.hook_merge.len(), 2, "claude + kimi merged");
        assert!(home.join(".claude/settings.json").is_file());
        assert!(home.join(".kimi/config.toml").is_file());

        unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
        let v: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(home.join(".claude/settings.json")).unwrap(),
        )
        .unwrap();
        assert!(v["hooks"].get("PostToolUse").is_none(), "hook un-merged");
    });
}

#[test]
fn hook_spec_command_copies_handler_and_substitutes_file() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        let mut it = item(LibraryKind::Hook, "fmt", &["claude-code"]);
        it.hook_spec = Some(HookSpec {
            mode: HookMode::Command,
            trigger: Some("post_tool_use".into()),
            matcher: Some("Edit".into()),
            command: Some("python3 ${file}".into()),
            handler_file: Some("handler.py".into()),
            ..Default::default()
        });
        let dir = store::item_dir(&it.id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("handler.py"), b"print('hi')").unwrap();

        let out = materialize_item(&it, &dir).unwrap();
        // Handler copied to ~/.claude/hooks/fmt/handler.py (separate joins
        // so the path is correct on Windows).
        let copied = home
            .join(".claude")
            .join("hooks")
            .join("fmt")
            .join("handler.py");
        assert!(copied.is_file(), "handler copied next to the config");
        assert!(out.materialized.iter().any(|m| m.path.contains("fmt")));
        // settings.json command has ${file} replaced with the absolute path.
        let v: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(home.join(".claude").join("settings.json")).unwrap(),
        )
        .unwrap();
        let cmd = v["hooks"]["PostToolUse"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(cmd.starts_with("python3 "));
        assert!(cmd.contains("handler.py") && !cmd.contains("${file}"));

        unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
        assert!(!copied.exists(), "copied handler removed on reverse");
    });
}

#[test]
fn hook_spec_plugin_copies_opencode_ts() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        let mut it = item(LibraryKind::Hook, "logger", &["opencode"]);
        it.hook_spec = Some(HookSpec {
            mode: HookMode::Plugin,
            handler_file: Some("plugin.ts".into()),
            ..Default::default()
        });
        let dir = store::item_dir(&it.id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.ts"), b"export const x = 1;").unwrap();
        let out = materialize_item(&it, &dir).unwrap();
        let plugin = home
            .join(".config")
            .join("opencode")
            .join("plugin")
            .join("logger.ts");
        assert!(plugin.is_file());
        unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
        assert!(!plugin.exists());
    });
}

#[test]
fn hook_spec_gateway_writes_hermes_dir() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        let mut it = item(LibraryKind::Hook, "audit", &["hermes-agent"]);
        it.description = Some("Logs activity".into());
        it.hook_spec = Some(HookSpec {
            mode: HookMode::Gateway,
            events: vec!["agent:start".into(), "agent:end".into()],
            handler_file: Some("handler.py".into()),
            ..Default::default()
        });
        let dir = store::item_dir(&it.id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("handler.py"), b"async def handle(*a): pass").unwrap();
        let out = materialize_item(&it, &dir).unwrap();
        // Compute the dir via the same resolver the impl uses (Hermes home is
        // %LOCALAPPDATA%\hermes on Windows, ~/.hermes elsewhere).
        let hdir = crate::services::extensions::plugins::providers::provider_home("hermes-agent")
            .unwrap()
            .join("hooks")
            .join("audit");
        let yaml = std::fs::read_to_string(hdir.join("HOOK.yaml")).unwrap();
        assert!(yaml.contains("name: audit"));
        assert!(yaml.contains("- agent:start"));
        assert!(hdir.join("handler.py").is_file());
        unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
        assert!(!hdir.exists());
    });
}

#[test]
fn subagent_item_materializes_per_provider_md_and_codex_toml() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        let mut it = item(
            LibraryKind::Subagent,
            "reviewer",
            &["claude-code", "codex-cli"],
        );
        it.description = Some("Reviews diffs for bugs".into());
        let payload = store::item_dir(&it.id).join("subagent.md");
        std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
        std::fs::write(&payload, b"---\nname: x\n---\nYou are a code reviewer.").unwrap();

        let out = materialize_item(&it, &payload).unwrap();
        // Claude → agents/<slug>.md ; Codex → agents/<slug>.toml
        let claude_md = home.join(".claude/agents/reviewer.md");
        assert!(claude_md.is_file());
        let md = std::fs::read_to_string(&claude_md).unwrap();
        assert!(md.contains("name: reviewer"));
        assert!(md.contains("description: Reviews diffs for bugs"));

        let codex_toml = home.join(".codex/agents/reviewer.toml");
        assert!(codex_toml.is_file(), "codex agent must be .toml");
        let t: toml::Value =
            toml::from_str(&std::fs::read_to_string(&codex_toml).unwrap()).unwrap();
        assert_eq!(t.get("name").and_then(|v| v.as_str()), Some("reviewer"));
        assert!(t.get("developer_instructions").is_some());

        unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
        assert!(!claude_md.exists());
        assert!(!codex_toml.exists());
    });
}

/// Author a Rule item, write its `rule.md` payload, return (item, payload).
fn rule(slug: &str, providers: &[&str], body: &str, spec: RuleSpec) -> (LibraryItem, PathBuf) {
    let mut it = item(LibraryKind::Rule, slug, providers);
    it.rule_spec = Some(spec);
    let payload = store::item_dir(&it.id).join("rule.md");
    std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
    std::fs::write(&payload, body).unwrap();
    (it, payload)
}

#[test]
fn general_rule_global_merges_home_file_and_strips() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    with_test_home(&home, || {
        let (it, payload) = rule(
            "no-emoji",
            &["claude-code"],
            "Never use emoji.",
            RuleSpec::default(), // general + global
        );
        let out = materialize_item(&it, &payload).unwrap();
        assert_eq!(out.rule_merge.len(), 1);
        let claude_md = home.join(".claude/CLAUDE.md");
        assert!(std::fs::read_to_string(&claude_md)
            .unwrap()
            .contains("Never use emoji."));

        unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
        assert!(!std::fs::read_to_string(&claude_md)
            .unwrap()
            .contains("Never use emoji."));
    });
}

#[test]
fn general_rule_folder_merges_project_file() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    with_test_home(&home, || {
        let (it, payload) = rule(
            "tabs",
            &["codex-cli"],
            "Prefer tabs.",
            RuleSpec {
                format: RuleFormat::General,
                scope: RuleScope::Folder,
                folder: Some(proj.to_string_lossy().into_owned()),
                ..Default::default()
            },
        );
        let out = materialize_item(&it, &payload).unwrap();
        // Folder scope → <folder>/AGENTS.md (codex), NOT the home file.
        let agents = proj.join("AGENTS.md");
        assert!(std::fs::read_to_string(&agents)
            .unwrap()
            .contains("Prefer tabs."));
        assert!(!home.join(".codex/AGENTS.md").exists());

        unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
        assert!(!std::fs::read_to_string(&agents)
            .unwrap()
            .contains("Prefer tabs."));
    });
}

/// A folder-scoped rule is written only inside its folder: a rule file,
/// `.cursor` or `.github` there that is a symlink to somewhere else is
/// refused, and what it points at is left alone.
#[cfg(unix)]
#[test]
fn a_folder_rule_is_never_written_outside_its_folder() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("profile"), "keep\n").unwrap();
    let folder_spec = |proj: &Path, format: RuleFormat, globs: Option<&str>| RuleSpec {
        format,
        scope: RuleScope::Folder,
        folder: Some(proj.to_string_lossy().into_owned()),
        globs: globs.map(str::to_string),
        ..Default::default()
    };
    with_test_home(&home, || {
        // The project's CLAUDE.md points outside it.
        let proj = tmp.path().join("p1");
        std::fs::create_dir_all(&proj).unwrap();
        std::os::unix::fs::symlink(outside.join("profile"), proj.join("CLAUDE.md")).unwrap();
        let (it, payload) = rule(
            "r1",
            &["claude-code"],
            "Body.",
            folder_spec(&proj, RuleFormat::General, None),
        );
        assert!(materialize_item(&it, &payload).is_err());

        // The project's `.cursor` points outside it.
        let proj = tmp.path().join("p2");
        std::fs::create_dir_all(&proj).unwrap();
        std::os::unix::fs::symlink(&outside, proj.join(".cursor")).unwrap();
        let (it, payload) = rule(
            "r2",
            &["cursor"],
            "Body.",
            folder_spec(&proj, RuleFormat::Cursor, None),
        );
        assert!(materialize_item(&it, &payload).is_err());

        // The project's `.github` points outside it.
        let proj = tmp.path().join("p3");
        std::fs::create_dir_all(&proj).unwrap();
        std::os::unix::fs::symlink(&outside, proj.join(".github")).unwrap();
        let (it, payload) = rule(
            "r3",
            &["github-copilot"],
            "Body.",
            folder_spec(&proj, RuleFormat::Copilot, Some("**/*.rs")),
        );
        assert!(materialize_item(&it, &payload).is_err());
        let (it, payload) = rule(
            "r4",
            &["github-copilot"],
            "Body.",
            folder_spec(&proj, RuleFormat::Copilot, None),
        );
        assert!(materialize_item(&it, &payload).is_err());
    });
    assert_eq!(
        std::fs::read_to_string(outside.join("profile")).unwrap(),
        "keep\n"
    );
    let left: Vec<_> = std::fs::read_dir(&outside)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["profile"], "something was written outside");
}

/// A rule file that is a symlink inside the folder (AGENTS.md pointing
/// at CLAUDE.md, say) is still the folder's.
#[cfg(unix)]
#[test]
fn a_folder_rule_file_linked_inside_the_folder_is_still_written() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::write(proj.join("CLAUDE.md"), "# Mine\n").unwrap();
    std::os::unix::fs::symlink("CLAUDE.md", proj.join("AGENTS.md")).unwrap();
    with_test_home(&home, || {
        let (it, payload) = rule(
            "tabs",
            &["codex-cli"],
            "Prefer tabs.",
            RuleSpec {
                format: RuleFormat::General,
                scope: RuleScope::Folder,
                folder: Some(proj.to_string_lossy().into_owned()),
                ..Default::default()
            },
        );
        materialize_item(&it, &payload).unwrap();
    });
    let body = std::fs::read_to_string(proj.join("CLAUDE.md")).unwrap();
    assert!(body.contains("Prefer tabs."), "{body}");
}

#[test]
fn cursor_rule_frontmatter_per_type() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let folder = proj.to_string_lossy().into_owned();
    let cases = [
        // Always now also carries a description (written for every type).
        (
            CursorRuleType::Always,
            Some("Always-on coding standards"),
            None,
            "alwaysApply: true",
        ),
        (
            CursorRuleType::Intelligent,
            Some("Backend RPC conventions"),
            None,
            "description: Backend RPC conventions",
        ),
        (
            CursorRuleType::Specific,
            None,
            Some("src/**/*.ts"),
            "globs: src/**/*.ts",
        ),
        (CursorRuleType::Manual, None, None, "alwaysApply: false"),
    ];
    with_test_home(&home, || {
        for (i, (rt, desc, globs, expect)) in cases.iter().enumerate() {
            let slug = format!("cursor-rule-{i}");
            let mut it = item(LibraryKind::Rule, &slug, &["cursor-cli"]);
            it.description = desc.map(str::to_string);
            it.rule_spec = Some(RuleSpec {
                format: RuleFormat::Cursor,
                scope: RuleScope::Folder,
                folder: Some(folder.clone()),
                cursor_rule_type: Some(*rt),
                globs: globs.map(str::to_string),
            });
            let payload = store::item_dir(&it.id).join("rule.md");
            std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
            std::fs::write(&payload, b"The rule body.").unwrap();

            let out = materialize_item(&it, &payload).unwrap();
            let mdc = proj.join(".cursor/rules").join(format!("{slug}.mdc"));
            let txt = std::fs::read_to_string(&mdc).unwrap();
            assert!(
                txt.contains(expect),
                "{slug}: expected `{expect}` in\n{txt}"
            );
            assert!(txt.contains("The rule body."));
            // Description is written for EVERY rule type when provided.
            if let Some(d) = desc {
                assert!(
                    txt.contains(&format!("description: {d}")),
                    "{slug}: description should be written for {rt:?}\n{txt}"
                );
            }
            // Manual/Specific/Intelligent never emit alwaysApply: true.
            if !matches!(rt, CursorRuleType::Always) {
                assert!(!txt.contains("alwaysApply: true"));
            }
            unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
            assert!(!mdc.exists());
        }
    });
}

#[test]
fn copilot_rule_applyto_path_file_vs_plain() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().join("home");
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let folder = proj.to_string_lossy().into_owned();
    with_test_home(&home, || {
        // With globs (folder) → .github/instructions/<slug>.instructions.md
        // (applyTo + description frontmatter).
        let (mut it, payload) = rule(
            "ts-rule",
            &["github-copilot"],
            "Use strict types.",
            RuleSpec {
                format: RuleFormat::Copilot,
                scope: RuleScope::Folder,
                folder: Some(folder.clone()),
                globs: Some("**/*.ts,**/*.tsx".into()),
                ..Default::default()
            },
        );
        it.description = Some("Strict TS conventions".into());
        let out = materialize_item(&it, &payload).unwrap();
        let inst = proj.join(".github/instructions/ts-rule.instructions.md");
        let txt = std::fs::read_to_string(&inst).unwrap();
        assert!(txt.contains("applyTo: \"**/*.ts,**/*.tsx\""));
        assert!(txt.contains("description: Strict TS conventions"));
        assert!(txt.contains("Use strict types."));
        unmaterialize_item(&out.materialized, &out.hook_merge, &out.rule_merge);
        assert!(!inst.exists());

        // No globs (folder) → plain merged block in .github/copilot-instructions.md;
        // the description is prepended (no frontmatter slot on that file).
        let (mut it2, payload2) = rule(
            "plain-rule",
            &["github-copilot"],
            "Be concise.",
            RuleSpec {
                format: RuleFormat::Copilot,
                scope: RuleScope::Folder,
                folder: Some(folder.clone()),
                ..Default::default()
            },
        );
        it2.description = Some("House style".into());
        let out2 = materialize_item(&it2, &payload2).unwrap();
        assert_eq!(out2.rule_merge.len(), 1);
        let plain = proj.join(".github/copilot-instructions.md");
        let plain_txt = std::fs::read_to_string(&plain).unwrap();
        assert!(plain_txt.contains("House style"));
        assert!(plain_txt.contains("Be concise."));
    });
}
