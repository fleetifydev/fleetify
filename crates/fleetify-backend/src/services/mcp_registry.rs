//! Minimal faithful port of `services/mcp_registry.py` — read/write
//! `~/.fleetify/mcp_servers.json` with shape `{"mcpServers": {<name>:
//! <cfg>}}` (Stdio/Http/Sse cfgs are stored as opaque JSON so any future
//! field added in the renderer round-trips through). OAuth-header splice +
//! materialize_for_spawn + scope filtering land in Phase 4 alongside the
//! MCP prober/auth services.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

const FILE: &str = "mcp_servers.json";

pub fn fleetify_dir() -> PathBuf {
    fleetify_core::fleetify_home()
}

pub fn registry_path() -> PathBuf {
    fleetify_dir().join(FILE)
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct RegistryDoc {
    #[serde(rename = "mcpServers", default)]
    pub mcp_servers: BTreeMap<String, Value>,
}

pub fn load() -> RegistryDoc {
    load_for_update().unwrap_or_default()
}

/// The registry, for a read-modify-write: an error (not an empty registry)
/// when the file exists but can't be read or parsed. A hand-edited file with
/// a trailing comma otherwise loaded as empty, and the next add or edit
/// saved that, losing every server.
fn load_for_update() -> Result<RegistryDoc, String> {
    let p = registry_path();
    match crate::services::plugins::atomic_file::read_existing(&p)
        .map_err(|e| format!("read {}: {e}", p.display()))?
    {
        Some(s) if !s.trim().is_empty() => serde_json::from_str(&s).map_err(|e| {
            format!(
                "{} doesn't parse ({e}); fix or remove it first",
                p.display()
            )
        }),
        _ => Ok(RegistryDoc::default()),
    }
}

/// Run one read-modify-write of the registry at a time, so two writers
/// (a probe refreshing a server, the user editing another) can't each start
/// from the same file and drop the other's change.
fn modify<T>(change: impl FnOnce(&mut RegistryDoc) -> Result<T, String>) -> Result<T, String> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    let _guard = LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let mut doc = load_for_update()?;
    let out = change(&mut doc)?;
    save(&doc).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Write the registry. It can hold servers' `headers` and `env` values
/// (API keys), so it is written for this user only.
pub fn save(doc: &RegistryDoc) -> std::io::Result<()> {
    let _ = std::fs::create_dir_all(fleetify_dir());
    let body = serde_json::to_string_pretty(doc).map_err(std::io::Error::other)?;
    crate::services::plugins::atomic_file::write(
        &registry_path(),
        body.as_bytes(),
        crate::services::plugins::atomic_file::Access::Private,
    )
}

/// Whether `name` may name an MCP server: `[A-Za-z0-9_-]{1,64}`. Agents'
/// configs splice the name into keys (Codex `mcp_servers.<name>.url=…`),
/// where a `.`, `=`, quote or space would reach into other settings.
pub fn is_valid_server_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn check_name(name: &str) -> Result<(), String> {
    if is_valid_server_name(name) {
        Ok(())
    } else {
        Err(format!(
            "MCP server name {name:?} may use only letters, digits, _ and -, up to 64 characters"
        ))
    }
}

pub fn add(name: &str, config: Value) -> Result<(), String> {
    check_name(name)?;
    modify(|doc| {
        if doc.mcp_servers.contains_key(name) {
            return Err(format!("MCP server {name:?} already exists"));
        }
        doc.mcp_servers.insert(name.to_string(), config);
        Ok(())
    })
}

/// Replace an existing entry's config. The name isn't checked: it isn't new,
/// and an entry an older build stored under a name outside the rule must
/// still save its sign-in settings.
pub fn update(name: &str, config: Value) -> Result<(), String> {
    modify(|doc| {
        if !doc.mcp_servers.contains_key(name) {
            return Err(format!("MCP server {name:?} not found"));
        }
        doc.mcp_servers.insert(name.to_string(), config);
        Ok(())
    })
}

pub fn remove(name: &str) -> Result<(), String> {
    modify(|doc| {
        if doc.mcp_servers.remove(name).is_none() {
            return Err(format!("MCP server {name:?} not found"));
        }
        Ok(())
    })
}

pub fn list_all() -> BTreeMap<String, Value> {
    load().mcp_servers
}

/// Lookup one server by name. None if absent.
pub fn get(name: &str) -> Option<Value> {
    load().mcp_servers.remove(name)
}

/// Fleet's 3 stdio MCP servers. Names match what
/// `app.services.{memory,dispatch,reveng}_mcp.py` registered in the
/// Python build — `mcp__fleet_memory__<tool>` namespaces stay
/// identical on the renderer side.
pub const FLEET_BUILTIN_NAMES: &[&str] = &[
    "fleet_memory",
    "fleet_dispatch",
    "fleet_reveng",
    "fleet_browser",
];

// `services::mcp_dispatch::builtin_mcp_config` now owns the basename→binary
// mapping. Older versions exposed `builtin_basename` here for
// `ensure_fleet_builtins` to seed the registry; both have been
// retired (builtins are spawn-time-only) but the constant + the
// resolve_builtin_path helper below stay because integration tests +
// the bridges still rely on them.

/// Resolve a builtin MCP binary to an absolute path so claude/gemini/
/// codex CLIs can spawn it without depending on PATH: what
/// [`resolve_builtin_sidecar`] finds, else the bare basename.
pub fn resolve_builtin_path(basename: &str) -> String {
    resolve_builtin_sidecar(basename).unwrap_or_else(|| basename.to_string())
}

/// Where a builtin MCP sidecar's binary is:
///
///   1. In the same directory as the running executable: the bundled
///      layout (`fleetify-app.exe` + `fleet-*-mcp.exe` side by side), and
///      `target/<profile>`, where Cargo puts every workspace binary.
///   2. A debug build only: `which::which()`, for `cargo install`
///      placements, then the bare basename, which `builtin_sidecar_config`
///      refuses as not absolute: the server is left out, as in a release.
///
/// A release build looks next to its executable and nowhere else: `None`
/// there, and the caller leaves the server out. A bare name would be looked
/// up by the agent CLI on its own PATH, and on Windows in the project folder
/// before it.
pub fn resolve_builtin_sidecar(basename: &str) -> Option<String> {
    // Unit tests run from `target/*/deps`, where no sidecar sits next to
    // the exe: they get stand-in files that resolve like installed ones.
    #[cfg(test)]
    if let Some(dir) = test_sidecar_dir() {
        let exe_name = if cfg!(windows) {
            format!("{basename}.exe")
        } else {
            basename.to_string()
        };
        return Some(dir.join(exe_name).to_string_lossy().into_owned());
    }
    let exe = std::env::current_exe().ok();
    sidecar_path(
        basename,
        exe.as_deref().and_then(std::path::Path::parent),
        !cfg!(debug_assertions),
    )
}

/// [`resolve_builtin_sidecar`] with the running executable's directory
/// (`exe_dir`) and the build kind (`release`) given.
fn sidecar_path(
    basename: &str,
    exe_dir: Option<&std::path::Path>,
    release: bool,
) -> Option<String> {
    let exe_name = if cfg!(windows) {
        format!("{basename}.exe")
    } else {
        basename.to_string()
    };
    if let Some(candidate) = exe_dir.map(|dir| dir.join(&exe_name)) {
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    if release {
        return None;
    }
    if let Ok(path) = which::which(basename) {
        return Some(path.to_string_lossy().into_owned());
    }
    Some(basename.to_string())
}

/// A directory with an empty stand-in file for each built-in sidecar,
/// made once per unit-test process.
#[cfg(test)]
fn test_sidecar_dir() -> Option<&'static std::path::Path> {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let dir = tempfile::tempdir().expect("a temp dir for the stand-in sidecars");
        for basename in [
            "fleet-memory-mcp",
            "fleet-dispatch-mcp",
            "fleet-reveng-mcp",
            "fleet-browser-mcp",
        ] {
            let name = if cfg!(windows) {
                format!("{basename}.exe")
            } else {
                basename.to_string()
            };
            std::fs::write(dir.path().join(name), b"").expect("a stand-in sidecar");
        }
        dir
    });
    Some(dir.path())
}

/// One-shot migration: strip any `"builtin": true` rows from a
/// pre-existing `~/.fleetify/mcp_servers.json`. Older builds
/// auto-seeded the 3 Fleet MCPs into the user registry, which
/// polluted the renderer's MCP list with entries the user can't
/// remove. The current bridge splices builtins in-process per spawn
/// (matching sdk_bridge.py), so any persisted builtin row is stale.
/// Idempotent + no-op on a clean registry.
pub fn purge_legacy_builtin_seeds() {
    let Ok(mut doc) = load_for_update() else {
        return;
    };
    let before = doc.mcp_servers.len();
    doc.mcp_servers.retain(|name, cfg| {
        // Drop rows that look like our old auto-seed AND match a known
        // builtin name. A user manually adding a stdio entry with the
        // same name (custom binary path) shouldn't get nuked — we
        // require both the `builtin: true` marker AND the name match.
        let is_builtin_seed = cfg
            .get("builtin")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        !(is_builtin_seed && FLEET_BUILTIN_NAMES.contains(&name.as_str()))
    });
    if doc.mcp_servers.len() != before {
        tracing::info!(
            target: "fleetify-backend",
            removed = before - doc.mcp_servers.len(),
            "purging legacy builtin MCP seed rows from user registry",
        );
        let _ = save(&doc);
    }
}

#[cfg(test)]
mod tests {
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
}
