use super::*;
use tempfile::tempdir;

fn with_home<R>(home: &Path, f: impl FnOnce() -> R) -> R {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    // Pin both HOME and USERPROFILE (provider_home reads USERPROFILE first;
    // sibling modules leak it without restoring).
    let saved: Vec<(&str, Option<String>)> = ["HOME", "USERPROFILE"]
        .iter()
        .map(|k| (*k, std::env::var(k).ok()))
        .collect();
    std::env::set_var("HOME", home);
    std::env::set_var("USERPROFILE", home);
    let r = f();
    for (k, v) in saved {
        match v {
            Some(val) => std::env::set_var(k, val),
            None => std::env::remove_var(k),
        }
    }
    r
}

fn hook<'a>(event: &'a str, matcher: Option<&'a str>, command: &'a str) -> NormalizedHook<'a> {
    NormalizedHook {
        event,
        matcher,
        command,
    }
}

/// Regression: a settings file that couldn't be read (not UTF-8, no
/// permission) was treated as `{}`, and the merge wrote just the hook
/// over the user's whole settings.
#[test]
fn a_settings_file_it_cannot_read_is_left_alone() {
    let tmp = tempdir().unwrap();
    let file = tmp.path().join("settings.json");
    let unreadable: Vec<u8> = vec![0xFF, 0xFE, b'{', 0, b'}', 0];
    std::fs::write(&file, &unreadable).unwrap();

    assert!(merge_claude(&file, &hook("PreToolUse", None, "echo hi")).is_err());
    assert_eq!(std::fs::read(&file).unwrap(), unreadable);
}

#[test]
fn claude_merge_is_idempotent_preserves_existing_and_reverses() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().to_path_buf();
    with_home(&home, || {
        let file = home.join(".claude/settings.json");
        // A user already has a hand-written hook + an unrelated setting.
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
                &file,
                r#"{"theme":"dark","hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"user-thing"}]}]}}"#,
            )
            .unwrap();

        let rec = materialize_hook_item("claude-code", &hook("PreToolUse", Some("Edit"), "fmt.sh"))
            .unwrap()
            .unwrap();
        // Idempotent: second apply is a no-op.
        materialize_hook_item("claude-code", &hook("PreToolUse", Some("Edit"), "fmt.sh")).unwrap();

        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let groups = v["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(groups.len(), 2, "user hook preserved + ours added once");
        assert_eq!(v["theme"], "dark", "unrelated settings untouched");

        unmaterialize_hook(&rec).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let groups = v["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(groups.len(), 1, "ours removed, user hook intact");
        assert_eq!(groups[0]["matcher"], "Bash");
    });
}

#[test]
fn cursor_uses_camel_events_and_flat_entries() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().to_path_buf();
    with_home(&home, || {
        let rec = materialize_hook_item("cursor-cli", &hook("PreToolUse", None, "guard.sh"))
            .unwrap()
            .unwrap();
        let file = home.join(".cursor/hooks.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["version"], 1);
        // camelCase event key, flat {command} entry (no inner hooks array).
        let arr = v["hooks"]["preToolUse"].as_array().unwrap();
        assert_eq!(arr[0]["command"], "guard.sh");
        assert!(arr[0].get("hooks").is_none());

        unmaterialize_hook(&rec).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(v["hooks"].get("preToolUse").is_none());
    });
}

#[test]
fn agy_writes_named_group_under_gemini_config() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().to_path_buf();
    with_home(&home, || {
        let rec = materialize_hook_item(
            "antigravity-cli",
            &hook("PostToolUse", Some("run_command"), "lint.sh"),
        )
        .unwrap()
        .unwrap();
        // NOT under antigravity-cli — under ~/.gemini/config/. Build with
        // separate joins so the separator matches rec.file on Windows.
        let file = home.join(".gemini").join("config").join("hooks.json");
        assert!(file.is_file());
        assert_eq!(rec.file, file.to_string_lossy());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let arr = v["fleetify"]["PostToolUse"].as_array().unwrap();
        assert_eq!(arr[0]["matcher"], "run_command");
        assert_eq!(arr[0]["hooks"][0]["command"], "lint.sh");

        unmaterialize_hook(&rec).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(v["fleetify"].get("PostToolUse").is_none());
    });
}

#[test]
fn kimi_toml_array_of_tables_roundtrip() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().to_path_buf();
    with_home(&home, || {
        let file = home.join(".kimi/config.toml");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "model = \"kimi\"\n").unwrap();

        let rec = materialize_hook_item(
            "kimi-code",
            &hook("PreToolUse", Some("WriteFile"), "protect.sh"),
        )
        .unwrap()
        .unwrap();
        let parsed: toml::Table = toml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(parsed.get("model").and_then(|v| v.as_str()), Some("kimi"));
        let arr = parsed.get("hooks").and_then(|v| v.as_array()).unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(
            arr[0].get("event").and_then(|v| v.as_str()),
            Some("PreToolUse")
        );
        assert_eq!(
            arr[0].get("command").and_then(|v| v.as_str()),
            Some("protect.sh")
        );

        unmaterialize_hook(&rec).unwrap();
        let parsed: toml::Table = toml::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(parsed.get("hooks").is_none(), "empty hooks array removed");
        assert_eq!(parsed.get("model").and_then(|v| v.as_str()), Some("kimi"));
    });
}

#[test]
fn merge_into_folder_scoped_config() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().to_path_buf();
    let proj = tmp.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    with_home(&home, || {
        let rec = materialize_hook_item_at(
            "claude-code",
            &hook("PreToolUse", Some("Bash"), "x.sh"),
            Some(&proj),
        )
        .unwrap()
        .unwrap();
        // Wrote <proj>/.claude/settings.json, NOT the home file. Build the
        // expected path with separate joins so the separator matches rec.file.
        let f = proj.join(".claude").join("settings.json");
        assert!(f.is_file());
        assert!(!home.join(".claude").join("settings.json").exists());
        assert_eq!(rec.file, f.to_string_lossy());
        unmaterialize_hook(&rec).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert!(v["hooks"].get("PreToolUse").is_none());
    });
}

#[test]
fn codex_merges_nested_json() {
    let tmp = tempdir().unwrap();
    let home = tmp.path().to_path_buf();
    with_home(&home, || {
        let c = materialize_hook_item("codex-cli", &hook("PreToolUse", None, "c.sh"))
            .unwrap()
            .unwrap();
        let cf = home.join(".codex/hooks.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&cf).unwrap()).unwrap();
        assert_eq!(v["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "c.sh");
        unmaterialize_hook(&c).unwrap();
    });
}

#[test]
fn non_merge_provider_returns_none() {
    let tmp = tempdir().unwrap();
    with_home(tmp.path(), || {
        assert!(
            materialize_hook_item("github-copilot", &hook("PreToolUse", None, "x"))
                .unwrap()
                .is_none()
        );
        // opencode + hermes are handled by the library materializer, not here.
        assert!(
            materialize_hook_item("opencode", &hook("PreToolUse", None, "x"))
                .unwrap()
                .is_none()
        );
    });
}
