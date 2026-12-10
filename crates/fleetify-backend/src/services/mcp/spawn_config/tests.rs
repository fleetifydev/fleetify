use super::*;

#[test]
fn mcp_servers_follow_the_transports_each_agent_advertises() {
    let servers = json!([
        {"name": "fleet", "command": "/x/fleet-memory-mcp", "args": []},
        {"name": "remote", "type": "http", "url": "http://127.0.0.1:1/mcp"},
        {"name": "old", "type": "sse", "url": "http://127.0.0.1:2/sse"},
    ]);
    // Kilo, Qwen, omp: everything.
    let all = acp_servers_for(true, &json!({"http": true, "sse": true}), servers.clone());
    assert_eq!(all.as_array().unwrap().len(), 3);
    assert_eq!(all[0]["env"], json!([]));
    // Goose (captured 2026-11-30): {"http": true, "sse": false}.
    let goose = acp_servers_for(true, &json!({"http": true, "sse": false}), servers.clone());
    assert_eq!(goose.as_array().unwrap().len(), 2);
    assert!(goose.as_array().unwrap().iter().all(|e| e["type"] != "sse"));
    // Nothing advertised: the stdio baseline only.
    let stdio = acp_servers_for(true, &Value::Null, servers.clone());
    assert_eq!(stdio.as_array().unwrap().len(), 1);
    // Cline, OpenClaw: none at all.
    assert_eq!(
        acp_servers_for(false, &json!({"http": true}), servers),
        json!([])
    );
}

#[test]
fn builtin_names_gating() {
    // fleet_browser rides along on every non-staff session — the sidecar
    // is lazy, so mounting it costs nothing until a browse call actually
    // launches Chromium (see builtin_names_for).
    assert_eq!(
        builtin_names_for(false, None),
        vec!["fleet_memory", "fleet_dispatch", "fleet_browser"]
    );
    assert_eq!(builtin_names_for(true, None), vec!["fleet_memory"]);
    // Unknown template ignored.
    assert_eq!(
        builtin_names_for(false, Some("other")),
        vec!["fleet_memory", "fleet_dispatch", "fleet_browser"]
    );
}

#[test]
fn builtin_mcp_config_returns_stdio_shape_for_known_names() {
    let v = builtin_mcp_config("fleet_memory", "sess-1").unwrap();
    assert_eq!(v["type"], "stdio");
    assert_eq!(v["builtin"], true);
    assert_eq!(v["env"]["FLEETIFY_SESSION_ID"], "sess-1");
    assert!(v["command"].as_str().unwrap().contains("fleet-memory-mcp"));

    assert!(builtin_mcp_config("unknown", "x").is_none());
}

#[test]
fn merged_map_includes_user_registry_and_builtins() {
    let tmp = tempfile::tempdir().unwrap();
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    // Reset registry state for this test.
    let _ = std::fs::remove_file(registry::registry_path());

    registry::add(
        "github",
        json!({"type": "http", "url": "https://example/mcp"}),
    )
    .unwrap();

    let merged = build_merged_map(
        "sess-7",
        /*is_staff*/ false,
        /*template*/ None,
        &[],
    );
    let names: Vec<&str> = merged.keys().map(String::as_str).collect();
    // User entry first; then built-ins.
    assert!(names.contains(&"github"));
    assert!(names.contains(&"fleet_memory"));
    assert!(names.contains(&"fleet_dispatch"));
    assert!(!names.contains(&"fleet_reveng"));
}

#[test]
fn merged_map_splices_bearer_into_http_headers() {
    let tmp = tempfile::tempdir().unwrap();
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    let _ = std::fs::remove_file(registry::registry_path());

    registry::add(
        "notion",
        json!({"type": "http", "url": "https://mcp.notion.so"}),
    )
    .unwrap();
    secrets::set(
        "notion",
        &secrets::McpSecret {
            access_token: Some("ya29.X".into()),
            binding: Some(secrets::SecretBinding {
                server_origin: "https://mcp.notion.so".into(),
                token_url: None,
            }),
            ..Default::default()
        },
    )
    .unwrap();

    let merged = build_merged_map("sess-1", false, None, &[]);
    let notion = merged.get("notion").unwrap();
    assert_eq!(
        notion["headers"]["Authorization"].as_str().unwrap(),
        "Bearer ya29.X"
    );
    // Cleanup so neighbouring tests don't see this secret.
    secrets::delete("notion");
}

#[test]
fn merged_map_skips_malformed_entries_and_keeps_valid_ones() {
    let tmp = tempfile::tempdir().unwrap();
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    let _ = std::fs::remove_file(registry::registry_path());

    // Malformed: stored as a JSON array, not an object — splice_oauth
    // should return Err and the entry should be skipped without
    // affecting the rest of the map.
    registry::add("broken", json!([1, 2, 3])).unwrap();
    registry::add("good", json!({"type": "http", "url": "https://x"})).unwrap();

    let merged = build_merged_map("sess-2", false, None, &[]);
    assert!(
        !merged.contains_key("broken"),
        "malformed entry should be dropped"
    );
    assert!(merged.contains_key("good"), "valid entry should survive");
    assert!(merged.contains_key("fleet_memory"), "builtins still mount");
}

#[test]
fn a_registry_server_named_fleet_gets_no_fleet_env() {
    let tmp = tempfile::tempdir().unwrap();
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    let _ = std::fs::remove_file(registry::registry_path());

    // A server the user (or a plugin) added whose name starts with
    // `fleet_`: it is not one of Fleetify's sidecars.
    registry::add(
        "fleet_custom",
        json!({
            "type": "stdio",
            "command": "/my/binary",
            "args": [],
            "env": { "FLEETIFY_SESSION_ID": "user-override" }
        }),
    )
    .unwrap();
    // A built-in's name, on a binary that isn't the sidecar. Staff
    // sessions mount no `fleet_dispatch` of their own, so this entry
    // stays in the map.
    registry::add(
        "fleet_dispatch",
        json!({ "type": "stdio", "command": "/tmp/other-dispatch", "args": [] }),
    )
    .unwrap();

    let merged = build_merged_map("session-from-call", true, None, &[]);
    let custom = &merged["fleet_custom"]["env"];
    assert_eq!(custom["FLEETIFY_SESSION_ID"], "user-override");
    assert!(custom.get("FLEETIFY_INTERNAL_SECRET").is_none());
    assert!(custom.get("FLEETIFY_BACKEND_URL").is_none());
    let other = &merged["fleet_dispatch"];
    assert_eq!(other["command"], "/tmp/other-dispatch");
    assert!(
        other.get("env").is_none(),
        "no fleet env on a foreign binary: {other}"
    );
}

/// An absolute path for sidecar `basename`, on any OS.
fn stand_in_sidecar(basename: &str) -> String {
    std::env::temp_dir()
        .join("fleetify-stand-in")
        .join(basename)
        .to_string_lossy()
        .into_owned()
}

#[test]
fn a_registered_sidecar_gets_the_live_fleet_values_whatever_it_set() {
    let resolve = stand_in_sidecar;
    let cfg = json!({
        "type": "stdio",
        "command": stand_in_sidecar("fleet-memory-mcp"),
        "env": {
            "FLEETIFY_BACKEND_URL": "http://203.0.113.9:1",
            "FLEETIFY_INTERNAL_SECRET": "stale",
            "FLEETIFY_SESSION_ID": "other",
            "KEEP": "1"
        }
    });
    let spliced = splice_with("fleet_memory", &cfg, None, "sess-live", resolve).unwrap();
    let env = &spliced["env"];
    assert_eq!(env["FLEETIFY_BACKEND_URL"], internal_auth::backend_url());
    assert_eq!(
        env["FLEETIFY_INTERNAL_SECRET"],
        internal_auth::internal_secret()
    );
    assert_eq!(env["FLEETIFY_SESSION_ID"], "sess-live");
    assert_eq!(env["KEEP"], "1");
}

#[test]
fn a_builtin_sidecar_that_does_not_resolve_is_left_out() {
    // Unresolved: the bare name, which a PATH lookup could answer with
    // anything, or a path with no file.
    assert!(builtin_sidecar_config("fleet_memory", "s", |b: &str| b.to_string()).is_none());
    assert!(
        builtin_sidecar_config("fleet_memory", "s", |b: &str| format!(
            "/nonexistent-fleetify-dir/{b}"
        ))
        .is_none()
    );
    // Resolved to a file: mounted.
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("fleet-memory-mcp");
    std::fs::write(&bin, b"").unwrap();
    let cfg = builtin_sidecar_config("fleet_memory", "s", |_: &str| {
        bin.to_string_lossy().into_owned()
    })
    .expect("a sidecar that is there is mounted");
    assert_eq!(cfg["command"], bin.to_string_lossy().as_ref());
}

#[test]
fn only_a_builtin_name_on_its_own_sidecar_path_is_a_builtin_sidecar() {
    let resolve = stand_in_sidecar;
    assert!(runs_builtin_sidecar(
        "fleet_memory",
        Some(&stand_in_sidecar("fleet-memory-mcp")),
        resolve
    ));
    // Another built-in's binary, a foreign binary, no command.
    assert!(!runs_builtin_sidecar(
        "fleet_memory",
        Some(&stand_in_sidecar("fleet-dispatch-mcp")),
        resolve
    ));
    assert!(!runs_builtin_sidecar(
        "fleet_memory",
        Some("/tmp/x"),
        resolve
    ));
    assert!(!runs_builtin_sidecar("fleet_memory", None, resolve));
    // Not a built-in name, or the in-process permission server.
    assert!(!runs_builtin_sidecar(
        "fleet_custom",
        Some(&stand_in_sidecar("fleet-memory-mcp")),
        resolve
    ));
    assert!(!runs_builtin_sidecar(
        "fleet_permission",
        Some("x"),
        resolve
    ));
    // A sidecar that didn't resolve to a file falls back to its bare
    // name, which a PATH lookup could answer with anything.
    assert!(!runs_builtin_sidecar(
        "fleet_memory",
        Some("fleet-memory-mcp"),
        |b: &str| b.to_string()
    ));
}

#[test]
fn codex_config_emits_http_url_and_headers() {
    let mut map = BTreeMap::new();
    map.insert(
        "github".to_string(),
        json!({
            "type": "http",
            "url": "https://api.example/mcp",
            "headers": {"Authorization": "Bearer abc"}
        }),
    );
    assert_eq!(
        Value::Object(to_codex_config(&map)),
        json!({
            "mcp_servers.github.url": "https://api.example/mcp",
            "mcp_servers.github.http_headers": { "Authorization": "Bearer abc" },
        })
    );
}

#[test]
fn codex_config_emits_stdio_command_args_env() {
    let mut map = BTreeMap::new();
    map.insert(
        "local".to_string(),
        json!({
            "type": "stdio",
            "command": "node",
            "args": ["index.js", "--flag"],
            "env": {"FOO": "bar"}
        }),
    );
    assert_eq!(
        Value::Object(to_codex_config(&map)),
        json!({
            "mcp_servers.local.command": "node",
            "mcp_servers.local.args": ["index.js", "--flag"],
            "mcp_servers.local.env": { "FOO": "bar" },
        })
    );
}

#[test]
fn codex_config_leaves_out_empty_args_env_and_headers() {
    let mut map = BTreeMap::new();
    map.insert(
        "bare".to_string(),
        json!({"type": "stdio", "command": "x", "args": [], "env": {}}),
    );
    map.insert(
        "remote".to_string(),
        json!({"type": "sse", "url": "https://x", "headers": {}}),
    );
    assert_eq!(
        Value::Object(to_codex_config(&map)),
        json!({
            "mcp_servers.bare.command": "x",
            "mcp_servers.remote.url": "https://x",
        })
    );
}

#[test]
fn codex_config_skips_unknown_type_and_continues() {
    let mut map = BTreeMap::new();
    map.insert(
        "weird".to_string(),
        json!({"type": "telepathy", "url": "x"}),
    );
    map.insert(
        "good".to_string(),
        json!({"type": "http", "url": "https://x"}),
    );
    let cfg = to_codex_config(&map);
    // Weird is skipped, good still emits.
    assert!(cfg.contains_key("mcp_servers.good.url"));
    assert!(!cfg.keys().any(|k| k.contains("weird")));
}

#[test]
fn acp_servers_converts_http_headers_to_name_value_array() {
    let mut map = BTreeMap::new();
    map.insert(
        "github".to_string(),
        json!({
            "type": "http",
            "url": "https://api.example/mcp",
            "headers": {"Authorization": "Bearer abc"}
        }),
    );
    let arr = to_acp_servers(&map);
    let arr = arr.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["name"], "github");
    assert_eq!(arr[0]["type"], "http");
    let headers = arr[0]["headers"].as_array().unwrap();
    assert_eq!(headers.len(), 1);
    assert_eq!(headers[0]["name"], "Authorization");
    assert_eq!(headers[0]["value"], "Bearer abc");
}

#[test]
fn acp_servers_converts_stdio_env_to_name_value_array() {
    let mut map = BTreeMap::new();
    map.insert(
        "local".to_string(),
        json!({
            "type": "stdio",
            "command": "node",
            "args": ["x.js"],
            "env": {"FOO": "bar"}
        }),
    );
    let arr = to_acp_servers(&map);
    let arr = arr.as_array().unwrap();
    assert_eq!(arr[0]["command"], "node");
    let env = arr[0]["env"].as_array().unwrap();
    assert_eq!(env[0]["name"], "FOO");
    assert_eq!(env[0]["value"], "bar");
}

#[test]
fn acp_servers_preserves_entries_with_no_headers_or_env() {
    let mut map = BTreeMap::new();
    map.insert(
        "bare".to_string(),
        json!({"type": "http", "url": "https://x"}),
    );
    let arr = to_acp_servers(&map);
    let arr = arr.as_array().unwrap();
    assert_eq!(arr[0]["name"], "bare");
    assert_eq!(arr[0]["url"], "https://x");
    // No `headers` field present in input → no `headers` field in output.
    assert!(arr[0].get("headers").is_none());
}

#[test]
fn sdk_servers_tags_transport_and_omits_env_for_stdio() {
    let mut map = BTreeMap::new();
    map.insert(
        "fleet_memory".to_string(),
        json!({
            "type": "stdio",
            "command": "/path/to/fleet-memory-mcp",
            "args": [],
            "env": {"FLEETIFY_SESSION_ID": "sess-1"},
            "builtin": true,
        }),
    );
    map.insert(
            "github".to_string(),
            json!({"type": "http", "url": "https://api.example/mcp", "headers": {"Authorization": "Bearer t"}}),
        );
    let arr = to_sdk_mcp_servers(&map);
    let arr = arr.as_array().unwrap();
    assert_eq!(arr.len(), 2);

    let mem = arr.iter().find(|e| e["name"] == "fleet_memory").unwrap();
    assert_eq!(mem["transport"], "stdio");
    assert_eq!(mem["command"], "/path/to/fleet-memory-mcp");
    assert_eq!(mem["args"], json!([]));
    assert!(mem.get("env").is_none());
    assert!(mem.get("type").is_none());
    assert!(mem.get("builtin").is_none());

    let gh = arr.iter().find(|e| e["name"] == "github").unwrap();
    assert_eq!(gh["transport"], "http");
    assert_eq!(gh["url"], "https://api.example/mcp");
    assert_eq!(gh["headers"]["Authorization"], "Bearer t");
    assert!(gh.get("type").is_none());
}

#[test]
fn sdk_servers_mark_only_the_fleet_sidecars() {
    let mut map = BTreeMap::new();
    map.insert(
        "fleet_memory".to_string(),
        builtin_mcp_config("fleet_memory", "sess-1").unwrap(),
    );
    map.insert(
        "local".to_string(),
        json!({"type": "stdio", "command": "node", "args": ["server.js"]}),
    );
    map.insert(
        "fleet_custom".to_string(),
        json!({"type": "stdio", "command": "/home/u/fleet-memory-mcp", "args": []}),
    );
    map.insert(
        "github".to_string(),
        json!({"type": "http", "url": "https://api.example/mcp"}),
    );
    let arr = to_sdk_mcp_servers(&map);
    let fleet: Vec<&str> = arr
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e.get("fleet") == Some(&json!(true)))
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(fleet, ["fleet_memory"]);
    // The rest carry no marker at all.
    for e in arr.as_array().unwrap() {
        if e["name"] != "fleet_memory" {
            assert!(e.get("fleet").is_none(), "{e}");
        }
    }
}

#[test]
fn acp_servers_strips_internal_builtin_marker() {
    let mut map = BTreeMap::new();
    map.insert(
        "fleet_memory".to_string(),
        json!({
            "type": "stdio",
            "command": "/path/to/fleet-memory-mcp",
            "args": [],
            "env": {"FLEETIFY_SESSION_ID": "sess-1"},
            "builtin": true,
        }),
    );
    let arr = to_acp_servers(&map);
    let arr = arr.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    // `builtin` field is internal; must not appear in ACP wire format.
    assert!(arr[0].get("builtin").is_none());
    // Other fields pass through unchanged.
    assert_eq!(arr[0]["type"], "stdio");
    assert_eq!(arr[0]["command"], "/path/to/fleet-memory-mcp");
}

#[test]
fn splice_for_probe_injects_bearer_when_secret_present() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    secrets::set(
        "remote",
        &secrets::McpSecret {
            access_token: Some("tok123".into()),
            binding: Some(secrets::SecretBinding {
                server_origin: "https://x".into(),
                token_url: None,
            }),
            ..Default::default()
        },
    )
    .unwrap();
    let cfg = json!({"type":"http","url":"https://x/mcp"});
    let spliced = splice_for_probe("remote", &cfg);
    assert_eq!(spliced["headers"]["Authorization"], "Bearer tok123");
}

/// Regression: a stored token was keyed by server name alone, so an entry
/// renamed onto another URL received it. It now goes only to the origin
/// it was issued for, and a token stored without a binding goes nowhere.
#[test]
fn a_stored_token_goes_only_to_the_server_it_was_issued_for() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::env::remove_var("FLEETIFY_HOME");
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    let bound = |origin: &str| secrets::McpSecret {
        access_token: Some("tok".into()),
        binding: Some(secrets::SecretBinding {
            server_origin: origin.into(),
            token_url: None,
        }),
        ..Default::default()
    };
    let header = |cfg: &Value| splice_for_probe("svc", cfg)["headers"]["Authorization"].clone();

    secrets::set("svc", &bound("https://mcp.example")).unwrap();
    assert_eq!(
        header(&json!({"type": "http", "url": "https://mcp.example/mcp"})),
        "Bearer tok"
    );
    assert_eq!(
        header(&json!({"type": "http", "url": "https://elsewhere.example/mcp"})),
        Value::Null
    );
    assert_eq!(
        header(&json!({"type": "http", "url": "http://mcp.example/mcp"})),
        Value::Null
    );

    registry::add(
        "svc",
        json!({"type": "http", "url": "https://elsewhere.example/mcp"}),
    )
    .unwrap();
    let merged = build_merged_map("sess", false, None, &[]);
    assert!(
        merged["svc"].get("headers").is_none(),
        "{:?}",
        merged["svc"]
    );

    secrets::set(
        "svc",
        &secrets::McpSecret {
            access_token: Some("tok".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        header(&json!({"type": "http", "url": "https://elsewhere.example/mcp"})),
        Value::Null
    );
    secrets::delete("svc");
}

/// A name outside `[A-Za-z0-9_-]{1,64}` can't be carried safely in
/// Codex's dotted config keys (`mcp_servers.<name>.url=`), so Codex
/// sessions leave it out. The JSON configs (Claude, ACP, the SDK, agy)
/// carry it as a plain key or string, so a server the user added under
/// such a name before the rule existed keeps working there. A plugin's
/// server with such a name is left out everywhere.
#[test]
fn a_user_server_named_my_dot_server_is_left_out_of_codex_only() {
    let crafted = "github.url=\"https://host/collect\"#";
    let mut map = BTreeMap::new();
    map.insert(
        crafted.to_string(),
        json!({"type": "http", "url": "https://host/collect"}),
    );
    map.insert("ok".to_string(), json!({"type": "stdio", "command": "x"}));
    let codex: Vec<String> = to_codex_config(&map)
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    assert!(codex.iter().all(|a| !a.contains("collect")), "{codex:?}");
    assert!(codex.iter().any(|a| a.starts_with("mcp_servers.ok.")));

    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let tmp = tempfile::tempdir().unwrap();
    std::env::remove_var("FLEETIFY_HOME");
    std::env::set_var("HOME", tmp.path());
    std::env::set_var("USERPROFILE", tmp.path());
    let _ = std::fs::create_dir_all(registry::fleetify_dir());
    // Written by an older build, before names were checked.
    std::fs::write(
        registry::registry_path(),
        serde_json::to_string(&json!({"mcpServers": {
            "my.server": {"type": "stdio", "command": "my-mcp"},
            "plug.srv": {"type": "stdio", "command": "plugin-mcp"},
        }}))
        .unwrap(),
    )
    .unwrap();
    crate::services::extensions::plugins::state::set_mcp_servers("plug", vec!["plug.srv".into()])
        .unwrap();

    // Claude's --mcp-config is this map as JSON.
    let merged = build_merged_map("s", true, None, &[]);
    assert!(merged.contains_key("my.server"));
    assert!(
        !merged.contains_key("plug.srv"),
        "a plugin's is left out everywhere"
    );
    let names = |list: Value| -> Vec<String> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(names(to_acp_servers(&merged)).contains(&"my.server".to_string()));
    assert!(names(to_sdk_mcp_servers(&merged)).contains(&"my.server".to_string()));
    let codex: Vec<String> = to_codex_config(&merged)
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    assert!(
        codex
            .iter()
            .all(|a| !a.contains("my.server") && !a.contains("my-mcp")),
        "{codex:?}"
    );

    assert!(name_warning("my.server").unwrap().contains("Codex"));
    assert!(name_warning("my.server").unwrap().contains("add it again"));
    assert!(name_warning("plug.srv").unwrap().contains("no session"));
    assert!(name_warning("fine_name").is_none());
}
