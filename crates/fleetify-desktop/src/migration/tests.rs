use super::*;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Mutex;

/// Both halves of a pass, on one config in memory: the keychain writes,
/// then the change the migration makes to the file under the lock.
fn migrate_api_keys_pure(
    cfg: &mut Value,
    uid: &str,
    store_fn: impl FnMut(&str, &str, &str) -> Result<(), String>,
) -> MigrationOutcome {
    let writes = store_api_keys(cfg, uid, store_fn);
    let stripped = apply_migrated_keys(cfg, &writes);
    writes.outcome(stripped)
}

fn fake_store(
    sink: &Mutex<HashMap<String, String>>,
) -> impl FnMut(&str, &str, &str) -> Result<(), String> + '_ {
    move |id, _account, secret| {
        sink.lock()
            .unwrap()
            .insert(id.to_string(), secret.to_string());
        Ok(())
    }
}

#[test]
fn no_apikeys_block_is_a_noop() {
    let mut cfg = json!({ "theme": "dark" });
    let sink: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let out = migrate_api_keys_pure(&mut cfg, "uid", fake_store(&sink));
    assert_eq!(out.migrated, 0);
    assert!(out.failed.is_empty());
    assert!(!out.stripped_apikeys);
    assert_eq!(cfg, json!({ "theme": "dark" }));
    assert!(sink.lock().unwrap().is_empty());
}

#[test]
fn empty_apikeys_block_is_a_noop() {
    let mut cfg = json!({ "apiKeys": {} });
    let sink: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let out = migrate_api_keys_pure(&mut cfg, "uid", fake_store(&sink));
    assert_eq!(out.migrated, 0);
    assert!(!out.stripped_apikeys);
}

#[test]
fn full_success_writes_keys_marks_connected_strips_block() {
    let mut cfg = json!({
        "theme": "dark",
        "apiKeys": {
            "openai": "sk-openai-123",
            "perplexity": "pplx-456"
        }
    });
    let sink: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let out = migrate_api_keys_pure(&mut cfg, "uid", fake_store(&sink));

    assert_eq!(out.migrated, 2);
    assert!(out.failed.is_empty());
    assert!(out.stripped_apikeys);

    // apiKeys block is gone, theme survives.
    assert!(cfg.get("apiKeys").is_none());
    assert_eq!(cfg["theme"], "dark");
    // providers.connected populated.
    let providers = config::providers_from(&cfg);
    assert_eq!(providers.connected.get("openai"), Some(&true));
    assert_eq!(providers.connected.get("perplexity"), Some(&true));
    // Keychain (the fake) saw both writes.
    let written = sink.lock().unwrap();
    assert_eq!(
        written.get("openai").map(String::as_str),
        Some("sk-openai-123")
    );
    assert_eq!(
        written.get("perplexity").map(String::as_str),
        Some("pplx-456"),
    );
}

#[test]
fn partial_failure_keeps_apikeys_for_retry() {
    let mut cfg = json!({
        "apiKeys": {
            "openai": "sk-ok",
            "deepseek": "sk-fail"
        }
    });
    // Fake store fails only for "deepseek".
    let sink: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let store_fn = |id: &str, _: &str, secret: &str| {
        if id == "deepseek" {
            Err("backend unavailable".to_string())
        } else {
            sink.lock().unwrap().insert(id.into(), secret.into());
            Ok(())
        }
    };
    let out = migrate_api_keys_pure(&mut cfg, "uid", store_fn);

    assert_eq!(out.migrated, 1);
    assert_eq!(out.failed, vec!["deepseek".to_string()]);
    assert!(!out.stripped_apikeys);
    // Only the key that landed leaves the file; the failed one stays so
    // the next boot can retry it.
    assert_eq!(cfg["apiKeys"], json!({ "deepseek": "sk-fail" }));
    // The successful one IS marked connected even though we kept the block.
    let providers = config::providers_from(&cfg);
    assert_eq!(providers.connected.get("openai"), Some(&true));
    // The failed one is NOT marked connected.
    assert!(providers.connected.get("deepseek").is_none_or(|v| !v));
}

#[test]
fn non_string_entries_skipped_silently() {
    let mut cfg = json!({
        "apiKeys": {
            "openai": "sk-real",
            "weird":  null,
            "weird2": 42
        }
    });
    let sink: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let out = migrate_api_keys_pure(&mut cfg, "uid", fake_store(&sink));
    // Only the valid string entry counts toward migrated.
    assert_eq!(out.migrated, 1);
    assert!(out.failed.is_empty());
    assert!(out.stripped_apikeys);
    let written = sink.lock().unwrap();
    assert_eq!(written.len(), 1);
    assert!(written.contains_key("openai"));
}

#[test]
fn empty_string_value_skipped() {
    let mut cfg = json!({ "apiKeys": { "openai": "" } });
    let sink: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let out = migrate_api_keys_pure(&mut cfg, "uid", fake_store(&sink));
    assert_eq!(out.migrated, 0);
    // No writes → block is NOT stripped (stripped_apikeys requires
    // at least one successful write).
    assert!(!out.stripped_apikeys);
}

#[tokio::test]
async fn an_opt_out_saved_while_the_migration_waits_survives_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    config::save_config_to(
        dir,
        &json!({ "theme": "dark", "apiKeys": { "openai": "sk-openai-123" } }),
    )
    .unwrap();

    // The user turns cloud sync off while the migration waits for the
    // signed-in user.
    let user_id = async {
        config::persist_cloud_choice(dir, false).unwrap();
        Some("uid".to_string())
    };
    let sink: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let out = migrate_api_keys_in(dir, user_id, fake_store(&sink))
        .await
        .expect("there were keys to migrate");

    assert!(out.stripped_apikeys);
    let cfg = config::load_config_from(dir);
    assert_eq!(
        cfg["telemetry"]["cloud_sync_enabled"],
        json!(false),
        "{cfg}"
    );
    assert_eq!(
        cfg["providers"]["connected"]["openai"],
        json!(true),
        "{cfg}"
    );
    assert_eq!(cfg.get("apiKeys"), None, "{cfg}");
    assert_eq!(cfg["theme"], json!("dark"), "{cfg}");
}

#[tokio::test]
async fn keys_saved_while_the_migration_runs_stay_for_the_next_launch() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    config::save_config_to(
        dir,
        &json!({ "apiKeys": { "openai": "sk-old", "deepseek": "sk-ds" } }),
    )
    .unwrap();

    // During the first keychain write, the setup screen saves a new key
    // for openai and a first one for perplexity.
    let sink: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
    let mut first = true;
    let store = |id: &str, _: &str, secret: &str| -> Result<(), String> {
        if std::mem::take(&mut first) {
            config::update_config(dir, |cfg| {
                cfg["apiKeys"]["openai"] = json!("sk-new");
                cfg["apiKeys"]["perplexity"] = json!("pplx-456");
            })
            .unwrap();
        }
        sink.lock()
            .unwrap()
            .insert(id.to_string(), secret.to_string());
        Ok(())
    };
    let out = migrate_api_keys_in(dir, async { Some("uid".to_string()) }, store)
        .await
        .expect("there were keys to migrate");

    assert_eq!(out.migrated, 2);
    assert!(!out.stripped_apikeys, "keys are left for the next launch");
    let cfg = config::load_config_from(dir);
    // deepseek's entry still holds the key written, so it goes. openai's
    // changed after its old key was written, and perplexity's is new:
    // both stay, for the next launch to migrate.
    assert_eq!(
        cfg["apiKeys"],
        json!({ "openai": "sk-new", "perplexity": "pplx-456" }),
        "{cfg}"
    );
    assert_eq!(
        cfg["providers"]["connected"]["openai"],
        json!(true),
        "{cfg}"
    );
    assert_eq!(
        cfg["providers"]["connected"]["deepseek"],
        json!(true),
        "{cfg}"
    );
}
