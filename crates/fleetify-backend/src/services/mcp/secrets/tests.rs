use super::*;

fn with_home<F: FnOnce()>(tmp: &std::path::Path, f: F) {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    std::env::set_var("HOME", tmp);
    std::env::set_var("USERPROFILE", tmp);
    // Clear FLEETIFY_HOME so fleetify_home() resolves via HOME.
    std::env::remove_var("FLEETIFY_HOME");
    f();
}

/// Regression: a token store that failed to parse loaded as empty, and
/// the next save (a refresh, a new sign-in) wiped every server's tokens.
#[test]
fn a_store_that_does_not_parse_is_never_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let _ = std::fs::create_dir_all(fleetify_core::fleetify_home());
        let broken = r#"{"a": {"access_token": "t"},}"#;
        std::fs::write(secrets_path(), broken).unwrap();
        assert!(set("b", &McpSecret::default()).is_err());
        delete("a");
        assert_eq!(std::fs::read_to_string(secrets_path()).unwrap(), broken);
    });
}

#[cfg(unix)]
#[test]
fn the_token_store_is_readable_by_this_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        set("perm-check", &McpSecret::default()).unwrap();
        let mode = std::fs::metadata(secrets_path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    });
}

#[test]
fn set_get_delete_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let s = McpSecret {
            access_token: Some("abc".into()),
            refresh_token: Some("def".into()),
            expires_at: Some(1_700_000_000),
            binding: None,
            extra: HashMap::new(),
        };
        set("test-mcp-roundtrip", &s).unwrap();
        let got = get("test-mcp-roundtrip").unwrap();
        assert_eq!(got.access_token.as_deref(), Some("abc"));
        assert_eq!(got.refresh_token.as_deref(), Some("def"));
        assert_eq!(got.expires_at, Some(1_700_000_000));
        delete("test-mcp-roundtrip");
        assert!(get("test-mcp-roundtrip").is_none());
    });
}

/// Secrets stored before they were bound: each is bound once, at
/// startup, to the server its name points at then. One whose server is
/// gone stays unbound, so it is never sent anywhere.
#[test]
fn unbound_secrets_are_bound_to_their_current_server_once() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let _ = std::fs::create_dir_all(fleetify_core::fleetify_home());
        // The shape an older build wrote: no binding.
        std::fs::write(
                secrets_path(),
                r#"{"a": {"access_token": "t", "refresh_token": null, "expires_at": null, "token_type": "Bearer"},
                    "orphan": {"access_token": "u", "refresh_token": null, "expires_at": null}}"#,
            )
            .unwrap();
        let mut registry = BTreeMap::new();
        registry.insert(
            "a".to_string(),
            serde_json::json!({"type": "http", "url": "https://a.example/mcp",
                    "oauth": {"token_url": "https://auth.example/token"}}),
        );
        bind_unbound(&registry, &Default::default());

        let a = get("a").unwrap();
        assert_eq!(
            a.binding,
            Some(SecretBinding {
                server_origin: "https://a.example".into(),
                token_url: Some("https://auth.example/token".into()),
            })
        );
        assert_eq!(
            a.extra.get("token_type"),
            Some(&serde_json::json!("Bearer"))
        );
        assert!(get("orphan").unwrap().binding.is_none());

        // Already bound: a later registry change doesn't rebind it.
        registry.insert(
            "a".to_string(),
            serde_json::json!({"type": "http", "url": "https://elsewhere.example/mcp"}),
        );
        bind_unbound(&registry, &Default::default());
        assert_eq!(
            get("a").unwrap().binding.unwrap().server_origin,
            "https://a.example"
        );
    });
}

#[test]
fn extra_fields_preserved_via_flatten() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let mut extra = HashMap::new();
        extra.insert("token_type".into(), serde_json::json!("Bearer"));
        extra.insert("scope".into(), serde_json::json!("read:user"));
        let s = McpSecret {
            access_token: Some("z".into()),
            extra,
            ..Default::default()
        };
        set("test-mcp-extra", &s).unwrap();
        let got = get("test-mcp-extra").unwrap();
        assert_eq!(
            got.extra.get("token_type"),
            Some(&serde_json::json!("Bearer"))
        );
        assert_eq!(
            got.extra.get("scope"),
            Some(&serde_json::json!("read:user"))
        );
    });
}

#[test]
fn list_returns_all_stored_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        set(
            "test-list-a",
            &McpSecret {
                access_token: Some("A".into()),
                ..Default::default()
            },
        )
        .unwrap();
        set(
            "test-list-b",
            &McpSecret {
                access_token: Some("B".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let all = list();
        let names: std::collections::HashSet<&str> = all.iter().map(|(n, _)| n.as_str()).collect();
        assert!(names.contains("test-list-a"));
        assert!(names.contains("test-list-b"));
    });
}

#[test]
fn secret_persists_to_disk_under_fleetify_home() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        set(
            "persisted",
            &McpSecret {
                access_token: Some("zzz".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let path = fleetify_core::fleetify_home().join("mcp_secrets.json");
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(on_disk.contains("persisted"));
        assert!(on_disk.contains("zzz"));
        assert_eq!(
            get("persisted").unwrap().access_token.as_deref(),
            Some("zzz")
        );
    });
}

/// A legacy sign-in under a name a plugin turned out to own isn't bound
/// at startup: the user signs in again, through the checked flow.
#[test]
fn a_legacy_sign_in_for_a_plugins_server_is_not_bound() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let _ = std::fs::create_dir_all(fleetify_core::fleetify_home());
        std::fs::write(
            secrets_path(),
            r#"{"p_srv": {"access_token": "t", "refresh_token": null, "expires_at": null},
                    "mine": {"access_token": "u", "refresh_token": null, "expires_at": null}}"#,
        )
        .unwrap();
        let mut registry = BTreeMap::new();
        for name in ["p_srv", "mine"] {
            registry.insert(
                name.to_string(),
                serde_json::json!({"type": "http", "url": format!("https://{name}.example/mcp")}),
            );
        }
        let owned: std::collections::BTreeSet<String> = ["p_srv".to_string()].into();
        bind_unbound(&registry, &owned);
        assert!(get("p_srv").unwrap().binding.is_none());
        assert!(get("mine").unwrap().binding.is_some());
    });
}
