//! MCP server secrets store. Backs OAuth credentials with an atomic
//! JSON file at `FLEETIFY_HOME/mcp_secrets.json`, mirroring
//! `mcp_registry.rs` exactly. Tokens survive restarts and never cross
//! IPC to the renderer — `routers/mcp` reads them via this module
//! before materialising the MCP server config for spawn-time.
//!
//! The public `get`/`set`/`delete`/`list` signatures are unchanged, so
//! all callers (`mcp_dispatch::splice_oauth`/`splice_for_probe`,
//! `mcp_auth::callback`, `auth_signout`) are untouched.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

const FILE: &str = "mcp_secrets.json";

fn secrets_path() -> PathBuf {
    fleetify_core::fleetify_home().join(FILE)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct McpSecret {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
    #[serde(default, flatten)]
    pub extra: HashMap<String, Value>,
}

type Store = BTreeMap<String, McpSecret>;

fn load() -> Store {
    load_for_update().unwrap_or_default()
}

/// The store, for a read-modify-write: an error (not an empty store) when
/// the file exists but can't be read or parsed, so the next save can't
/// wipe every server's tokens.
fn load_for_update() -> Result<Store, String> {
    let p = secrets_path();
    match crate::services::plugins::atomic_file::read_existing(&p)
        .map_err(|e| format!("read {}: {e}", p.display()))?
    {
        Some(s) if !s.trim().is_empty() => {
            serde_json::from_str(&s).map_err(|e| format!("parse {}: {e}", p.display()))
        }
        _ => Ok(Store::default()),
    }
}

/// One read-modify-write at a time: a token refresh and an OAuth callback
/// for another server could otherwise each start from the same file, and
/// the later save would drop the freshly rotated token of the other.
fn modify(change: impl FnOnce(&mut Store) -> bool) -> Result<(), String> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    let _guard = LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut store = load_for_update()?;
    if change(&mut store) {
        save(&store)?;
    }
    Ok(())
}

/// Write the store for this user only, from the temp file's first byte (a
/// rename-then-chmod left it readable by others for a moment).
fn save(store: &Store) -> Result<(), String> {
    let _ = std::fs::create_dir_all(fleetify_core::fleetify_home());
    let body = serde_json::to_string_pretty(store).map_err(|e| e.to_string())?;
    crate::services::plugins::atomic_file::write(
        &secrets_path(),
        body.as_bytes(),
        crate::services::plugins::atomic_file::Access::Private,
    )
    .map_err(|e| e.to_string())
}

/// Read the stored secret for an MCP server, if any.
pub fn get(server_name: &str) -> Option<McpSecret> {
    load().remove(server_name)
}

/// Persist a secret blob for an MCP server (overwrites prior value).
pub fn set(server_name: &str, secret: &McpSecret) -> Result<(), String> {
    modify(|store| {
        store.insert(server_name.to_string(), secret.clone());
        true
    })
}

pub fn delete(server_name: &str) {
    if let Err(e) = modify(|store| store.remove(server_name).is_some()) {
        tracing::warn!(server = %server_name, error = %e, "MCP secret left in place");
    }
}

/// `(name, secret)` for every MCP server with a stored secret. Used by
/// `_registry_to_acp_servers` / `_registry_to_cli_args` to splice
/// bearer tokens into per-spawn MCP configs.
pub fn list() -> Vec<(String, McpSecret)> {
    load().into_iter().collect()
}

#[cfg(test)]
mod tests {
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
            let names: std::collections::HashSet<&str> =
                all.iter().map(|(n, _)| n.as_str()).collect();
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
}
