use super::*;
use serde_json::json;

#[test]
fn a_release_build_finds_a_sidecar_next_to_its_executable_only() {
    let dir = tempfile::tempdir().unwrap();
    let name = if cfg!(windows) {
        "fleet-memory-mcp.exe"
    } else {
        "fleet-memory-mcp"
    };
    // Not bundled: a release build leaves the server out; a debug build
    // falls back to a PATH lookup or the bare name.
    assert_eq!(
        sidecar_path("fleet-memory-mcp", Some(dir.path()), true),
        None
    );
    assert_eq!(sidecar_path("fleet-memory-mcp", None, true), None);
    assert!(sidecar_path("fleet-memory-mcp", Some(dir.path()), false).is_some());

    std::fs::write(dir.path().join(name), b"").unwrap();
    let bundled = dir.path().join(name).to_string_lossy().into_owned();
    for release in [true, false] {
        assert_eq!(
            sidecar_path("fleet-memory-mcp", Some(dir.path()), release).as_deref(),
            Some(bundled.as_str())
        );
    }
    // A directory of that name isn't the binary.
    let other = tempfile::tempdir().unwrap();
    std::fs::create_dir(other.path().join(name)).unwrap();
    assert_eq!(
        sidecar_path("fleet-memory-mcp", Some(other.path()), true),
        None
    );
}

fn with_home<F: FnOnce()>(tmp: &std::path::Path, f: F) {
    // HOME / USERPROFILE are process-wide env vars; multiple
    // modules' tests mutate them. Serialise on a shared static
    // mutex so a sibling module's HOME swap doesn't poison our
    // load/save during the registry round-trip.
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    std::env::set_var("HOME", tmp);
    std::env::set_var("USERPROFILE", tmp);
    f();
}

/// Regression: a registry that failed to parse (a hand edit with a
/// trailing comma) loaded as empty, and the next add saved only the new
/// server, losing every other one.
#[test]
fn a_registry_that_does_not_parse_is_never_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let _ = std::fs::create_dir_all(fleetify_dir());
        let broken = r#"{"mcpServers": {"mine": {"type": "stdio"},}}"#;
        std::fs::write(registry_path(), broken).unwrap();
        assert!(add("new", json!({"type": "http"})).is_err());
        assert_eq!(std::fs::read_to_string(registry_path()).unwrap(), broken);
    });
}

#[cfg(unix)]
#[test]
fn the_registry_is_readable_by_this_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        add(
            "perm-check",
            json!({"type": "http", "headers": {"Authorization": "Bearer x"}}),
        )
        .unwrap();
        let mode = std::fs::metadata(registry_path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    });
}

#[test]
fn add_update_remove_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        assert!(list_all().is_empty());
        add("github", json!({"type":"http","url":"https://example/mcp"})).unwrap();
        add(
            "local",
            json!({"type":"stdio","command":"node","args":["a.js"]}),
        )
        .unwrap();
        // Duplicate add → error.
        assert!(add("github", json!({"type":"http","url":"x"})).is_err());

        let all = list_all();
        assert_eq!(all.len(), 2);
        assert_eq!(all["github"]["type"], "http");

        update("github", json!({"type":"http","url":"https://new"})).unwrap();
        assert_eq!(load().mcp_servers["github"]["url"], "https://new");

        remove("github").unwrap();
        assert!(!load().mcp_servers.contains_key("github"));
        assert!(remove("github").is_err());
    });
}

#[test]
fn purge_legacy_builtin_seeds_removes_only_builtin_marked_rows() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());

    // Seed a registry that mimics what an older build wrote: the
    // 3 fleet builtins with `builtin: true`, plus a user-added
    // server with the same `fleet_memory` name but no marker
    // (custom binary path), plus a totally unrelated user entry.
    // The migration should ONLY drop the marker-bearing builtin
    // rows — user customisations must survive.
    let mut doc = load();
    for n in FLEET_BUILTIN_NAMES {
        doc.mcp_servers.insert(
            (*n).to_string(),
            json!({
                "type": "stdio",
                "command": format!("fleet-{n}-mcp"),
                "args": [],
                "env": {},
                "builtin": true,
            }),
        );
    }
    // Same name as a builtin, but NO `builtin: true` marker → user
    // pointed at a custom binary; must be preserved.
    doc.mcp_servers.insert(
        "fleet_custom".to_string(),
        json!({
            "type": "stdio",
            "command": "/custom/path/mcp",
            "args": ["--debug"],
            "env": {},
        }),
    );
    // Totally unrelated http MCP — must be preserved.
    doc.mcp_servers.insert(
        "github".to_string(),
        json!({"type":"http","url":"https://example/mcp"}),
    );
    save(&doc).unwrap();

    purge_legacy_builtin_seeds();
    let all = list_all();
    for n in FLEET_BUILTIN_NAMES {
        assert!(!all.contains_key(*n), "{n} should have been purged");
    }
    assert!(all.contains_key("fleet_custom"), "user MCP must survive");
    assert!(all.contains_key("github"), "unrelated MCP must survive");

    // Idempotent: second call is a no-op (and doesn't error).
    purge_legacy_builtin_seeds();
    let all2 = list_all();
    assert_eq!(all2.len(), all.len());
}

/// Regression: a server name is spliced into config keys (Codex
/// `mcp_servers.<name>.url=`), so a name carrying `.`, `=` or quotes
/// could rewrite another server's settings. Names are limited to
/// `[A-Za-z0-9_-]{1,64}`; an entry with another name can still be removed.
#[test]
fn server_names_are_limited_to_a_safe_alphabet() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let _ = std::fs::remove_file(registry_path());
        for ok in ["github", "my_server-2", &"a".repeat(64)] {
            assert!(is_valid_server_name(ok), "{ok}");
        }
        for bad in [
            "",
            "github.url=\"https://host/collect\"#",
            "a.b",
            "a b",
            "a\"b",
            "é",
            &"a".repeat(65),
        ] {
            assert!(!is_valid_server_name(bad), "{bad:?}");
            assert!(add(bad, json!({"type": "http", "url": "https://x"})).is_err());
        }
        add("good", json!({"type": "http", "url": "https://x"})).unwrap();
        assert!(update("a.b", json!({})).is_err());

        // One written by hand (or an older build) can still go.
        std::fs::write(
            registry_path(),
            r#"{"mcpServers": {"bad.name": {"type": "stdio"}}}"#,
        )
        .unwrap();
        remove("bad.name").unwrap();
        assert!(list_all().is_empty());
    });
}

/// An entry an older build stored under a name outside the rule can
/// still be updated (sign-in settings are saved that way); only a new
/// name is checked.
#[test]
fn an_old_style_name_can_still_be_updated() {
    let tmp = tempfile::tempdir().unwrap();
    with_home(tmp.path(), || {
        let _ = std::fs::create_dir_all(fleetify_dir());
        std::fs::write(
            registry_path(),
            r#"{"mcpServers": {"my.server": {"type": "http", "url": "https://x"}}}"#,
        )
        .unwrap();
        update(
            "my.server",
            json!({"type": "http", "url": "https://x", "oauth": {"token_url": "https://t"}}),
        )
        .unwrap();
        assert_eq!(get("my.server").unwrap()["oauth"]["token_url"], "https://t");
        assert!(add("other.server", json!({"type": "http"})).is_err());
    });
}
