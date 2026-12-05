use super::*;

fn with_home<F: FnOnce()>(tmp: &std::path::Path, f: F) {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    std::env::set_var("HOME", tmp);
    std::env::set_var("USERPROFILE", tmp);
    f();
}

#[test]
fn empty_load_returns_default_doc() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let doc = load();
        assert!(doc.plugins.is_empty());
    });
}

#[test]
fn set_master_enabled_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        set_master_enabled("plug-1", false).unwrap();
        assert!(!get("plug-1").master_enabled);
        set_master_enabled("plug-1", true).unwrap();
        assert!(get("plug-1").master_enabled);
    });
}

#[test]
fn upsert_scope_replaces_same_key_and_remove_drops_it() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        upsert_scope("p", "user", None, true).unwrap();
        upsert_scope("p", "session", Some("s1"), true).unwrap();
        // Same (scope_type, scope_id) → replace, not duplicate.
        upsert_scope("p", "session", Some("s1"), false).unwrap();
        let s = get("p");
        assert_eq!(s.scopes.len(), 2);
        let sess = s.scopes.iter().find(|x| x.scope_type == "session").unwrap();
        assert!(!sess.enabled);
        remove_scope("p", "session", Some("s1")).unwrap();
        let s = get("p");
        assert_eq!(s.scopes.len(), 1);
        assert_eq!(s.scopes[0].scope_type, "user");
    });
}

#[test]
fn unknown_install_id_get_returns_default_state() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let s = get("never-installed");
        assert!(s.master_enabled); // default true
        assert!(s.scopes.is_empty());
        assert!(s.source_id.is_none());
        assert!(s.plugin_path.is_none());
    });
}

#[test]
fn auto_update_defaults_true_and_round_trips() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        // A plugin with no state entry → default on.
        assert!(get("p").auto_update, "auto_update must default to true");
        // Opt out persists.
        set_auto_update("p", false).unwrap();
        assert!(!get("p").auto_update);
        set_auto_update("p", true).unwrap();
        assert!(get("p").auto_update);
    });
}

#[test]
fn auto_update_absent_field_deserializes_true() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        // Simulate a pre-feature on-disk entry (no auto_update key).
        // master_enabled is deliberately `false` here: it differs from
        // PluginState::default()'s `true`, so the asserts below can only
        // pass if the entry was genuinely deserialized off disk. If the
        // `#[serde(default)]` on auto_update were missing, the whole doc
        // would fail to parse and `load()`'s unwrap_or_default() would
        // hand back an empty doc — `get("p")` would then return the
        // all-defaults state (master_enabled == true), tripping the
        // first assert. This keeps the test honest about what it proves.
        std::fs::create_dir_all(state_path().parent().unwrap()).unwrap();
        std::fs::write(
            state_path(),
            r#"{"p":{"master_enabled":false,"scopes":[]}}"#,
        )
        .unwrap();
        let s = get("p");
        assert!(
            !s.master_enabled,
            "on-disk entry must actually deserialize (not fall back to default doc)"
        );
        assert!(s.auto_update, "missing field must default true");
    });
}

#[test]
fn set_origin_persists_source_and_subpath() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        set_origin("neon", "src-1", "neon").unwrap();
        let s = get("neon");
        assert_eq!(s.source_id.as_deref(), Some("src-1"));
        assert_eq!(s.plugin_path.as_deref(), Some("neon"));
        // Setting origin must not disturb existing scope/enable state.
        assert!(s.master_enabled);
        // Empty subpath (root-manifest repo) stores as None.
        set_origin("rootplug", "src-2", "").unwrap();
        assert!(get("rootplug").plugin_path.is_none());
        assert_eq!(get("rootplug").source_id.as_deref(), Some("src-2"));
    });
}

/// Regression: one malformed entry made the whole doc load as empty, and
/// the next toggle saved that, wiping every plugin's scopes and origin.
#[test]
fn a_state_file_that_does_not_parse_is_never_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let _ = std::fs::create_dir_all(fleetify_dir());
        let broken = r#"{"p1": {"master_enabled": true},}"#;
        std::fs::write(state_path(), broken).unwrap();

        assert!(set_master_enabled("p2", false).is_err());
        assert!(set_origin("p2", "src", "").is_err());
        assert_eq!(std::fs::read_to_string(state_path()).unwrap(), broken);
    });
}

/// Regression: a state file that couldn't be read loaded as empty, and
/// an empty state means every plugin is on. Code deciding what runs now
/// treats every plugin as off then, and every installed plugin's MCP
/// servers as theirs.
#[test]
fn an_unreadable_state_file_turns_every_plugin_off() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        std::env::remove_var("FLEETIFY_HOME");
        let plugin = fleetify_dir().join("plugins/p");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(
            plugin.join("mcp.json"),
            r#"{"mcpServers": {"p_srv": {"type": "stdio", "command": "x"}}}"#,
        )
        .unwrap();
        assert!(toggles().is_enabled("p"));
        assert!(!is_plugin_owned("p_srv"));

        std::fs::write(state_path(), r#"{"p": {"master_enabled": true},}"#).unwrap();
        assert!(!toggles().is_enabled("p"));
        assert!(disabled_mcp_names().contains("p_srv"));
        assert!(is_plugin_owned("p_srv"));
        assert!(!is_plugin_owned("mine"));
    });
}
