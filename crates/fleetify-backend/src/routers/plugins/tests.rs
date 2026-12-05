use super::*;

#[test]
fn install_body_parses_marketplace_payload() {
    // The exact shape the renderer's InstallDialog POSTs. The old
    // handler read `{ repo_url }` and silently no-op'd on this body
    // (repo_url defaulted empty → "repo_url is required" at HTTP 200).
    let v = json!({
        "source_id": "s1",
        "plugin_path": "plugins/diff-summarizer",
        "scope": { "scope_type": "user", "scope_id": null },
        "secrets": { "GITHUB_TOKEN": "x" }
    });
    let b: InstallBody = serde_json::from_value(v).unwrap();
    assert_eq!(b.source_id, "s1");
    assert_eq!(b.plugin_path, "plugins/diff-summarizer");
    assert_eq!(b.scope.scope_type, "user");
    assert_eq!(b.scope.scope_id, None);
    assert_eq!(b.secrets.get("GITHUB_TOKEN").map(String::as_str), Some("x"));
}

#[test]
fn install_body_defaults_optional_fields() {
    // Project scope, no secrets, omitted plugin_path (root repo).
    let v = json!({
        "source_id": "s2",
        "scope": { "scope_type": "project", "scope_id": "/home/me/proj" }
    });
    let b: InstallBody = serde_json::from_value(v).unwrap();
    assert_eq!(b.plugin_path, "");
    assert!(b.secrets.is_empty());
    assert_eq!(b.scope.scope_id.as_deref(), Some("/home/me/proj"));
}

#[test]
fn install_body_requires_source_and_scope() {
    // Missing source_id or scope is a hard parse error — the contract
    // the renderer must satisfy, not a silently-defaulted field.
    assert!(serde_json::from_value::<InstallBody>(json!({
        "scope": { "scope_type": "user" }
    }))
    .is_err());
    assert!(serde_json::from_value::<InstallBody>(json!({ "source_id": "s1" })).is_err());
}

#[test]
fn install_and_update_bodies_carry_what_the_user_was_shown() {
    let b: InstallBody = serde_json::from_value(json!({
        "source_id": "s1",
        "plugin_path": "p",
        "scope": { "scope_type": "user" },
        "expected_version": "1.2.0",
        "expected_declares": { "mcp_servers": 1 },
        "confirm_inventory": "abc"
    }))
    .unwrap();
    let a = b.approval();
    assert_eq!(a.expected_version.as_deref(), Some("1.2.0"));
    assert_eq!(a.expected_declares.unwrap().mcp_servers, 1);
    assert_eq!(a.confirm_inventory.as_deref(), Some("abc"));
    assert!(a.attended, "the user installs a plugin themselves");

    // An update with no body, or without `attended`, counts as one
    // nobody is watching.
    let a = update_approval(b"").unwrap();
    assert!(a.expected_version.is_none() && !a.attended);
    let a = update_approval(br#"{"expected_version": "2.0.0"}"#).unwrap();
    assert!(!a.attended);
    let a = update_approval(br#"{"attended": true}"#).unwrap();
    assert!(a.attended);
    assert!(update_approval(b"{not json").is_err());
}

#[test]
fn approval_errors_reach_the_renderer_as_readable_409s() {
    use crate::services::extensions::plugins::installer::InstallError;
    let Err(ApiError::Conflict(v)) = Err::<(), _>(install_error(InstallError::NeedsReview(vec![
        "adds the hook x".into(),
    ]))) else {
        panic!("expected a 409");
    };
    assert_eq!(v["code"], "update_needs_review");
    assert_eq!(v["reasons"][0], "adds the hook x");
    assert!(v["detail"].as_str().unwrap().contains("adds the hook x"));

    let ApiError::Conflict(v) = install_error(InstallError::VersionMismatch {
        expected: "1.0.0".into(),
        found: "0.9.0".into(),
    }) else {
        panic!("expected a 409");
    };
    assert_eq!(v["code"], "version_mismatch");
    assert_eq!(v["found"], "0.9.0");
}

fn write_install(home: &std::path::Path, id: &str, requires: &str) {
    let pdir = home.join("plugins").join(id).join(".fleetify-plugin");
    std::fs::create_dir_all(&pdir).unwrap();
    std::fs::write(
        pdir.join("plugin.json"),
        format!(
            r#"{{ "name": "{id}", "version": "0.1.0", "providers": ["claude-code"],
                    "requires_secrets": {requires}, "declares": {{ "mcp_servers": 0,
                    "templates": 0, "workflows": 0, "prompts": 0, "providers": {{}} }} }}"#
        ),
    )
    .unwrap();
}

#[test]
fn secret_status_reports_set_without_values() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("FLEETIFY_HOME", dir.path());
    write_install(
        dir.path(),
        "p",
        r#"[{"key":"A","label":"Token A"},{"key":"B","label":"Token B"}]"#,
    );
    let v = secret_status_list("p").unwrap();
    let arr = v["secrets"].as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["key"], "A");
    assert_eq!(arr[0]["set"], false);
    let mut patch = std::collections::BTreeMap::new();
    patch.insert("A".to_string(), "secret-val".to_string());
    crate::services::extensions::plugins::plugin_secrets::merge(dir.path(), "p", &patch).unwrap();
    let v = secret_status_list("p").unwrap();
    let arr = v["secrets"].as_array().unwrap();
    assert_eq!(arr[0]["set"], true);
    assert_eq!(arr[1]["set"], false);
    assert!(arr[0].get("value").is_none(), "must never return values");
    assert!(!serde_json::to_string(&v).unwrap().contains("secret-val"));
    std::env::remove_var("FLEETIFY_HOME");
}

#[test]
fn install_dir_rejects_escape_and_missing() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("FLEETIFY_HOME", dir.path());
    assert!(matches!(install_dir("../x"), Err(ApiError::BadRequest(_))));
    assert!(matches!(install_dir("ghost"), Err(ApiError::NotFound(_))));
    std::env::remove_var("FLEETIFY_HOME");
}

#[test]
fn update_rejects_install_without_source() {
    // An install with no recorded marketplace provenance can't be
    // updated — there's no source_id to resolve to a repo_url. The
    // helper must reject it with a 400, not silently proceed. (write_install
    // creates the dir + plugin.json but never writes a plugin_state.json
    // origin, so state::get(id).source_id == None.)
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("FLEETIFY_HOME", dir.path());
    write_install(dir.path(), "p", "[]");
    let err = update_source_for("p").unwrap_err();
    assert!(matches!(err, ApiError::BadRequest(_)));
    std::env::remove_var("FLEETIFY_HOME");
}

#[test]
fn patch_install_persists_auto_update() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("FLEETIFY_HOME", dir.path());
    // default on
    assert!(crate::services::extensions::plugins::state::get("p").auto_update);
    crate::services::extensions::plugins::state::set_auto_update("p", false).unwrap();
    assert!(!crate::services::extensions::plugins::state::get("p").auto_update);
    std::env::remove_var("FLEETIFY_HOME");
}

#[test]
fn list_installed_emits_auto_update_and_commit_sha() {
    let _g = crate::test_support::home_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var("FLEETIFY_HOME", dir.path());
    write_install(dir.path(), "p", "[]");
    // Opt this install out of auto-update; the emitted JSON must reflect it.
    crate::services::extensions::plugins::state::set_auto_update("p", false).unwrap();

    // `list_installed` is async but does only synchronous fs work; drive it
    // on a current-thread runtime so we keep FLEETIFY_HOME isolated for the
    // whole read without holding the std Mutex guard across a `.await`.
    let Json(v) = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(list_installed());
    let arr = v.as_array().expect("list_installed returns a JSON array");
    let row = arr
        .iter()
        .find(|r| r["id"] == "p")
        .expect("installed plugin p present in list");
    assert_eq!(
        row["auto_update"], false,
        "auto_update opt-out must be emitted"
    );
    assert_eq!(row["commit_sha"], "", "commit_sha must be an empty string");

    std::env::remove_var("FLEETIFY_HOME");
}
