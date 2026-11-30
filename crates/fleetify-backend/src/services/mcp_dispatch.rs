//! Shared MCP materialization for all bridges. Single source of truth
//! for "what MCPs does this spawn see" — built-in fleet servers
//! (memory/dispatch/reveng), the user's registry, and OAuth-token
//! splicing.
//!
//! Three output flavours:
//!   * `to_claude_json(...)` — JSON object for claude's `--mcp-config <file>`
//!   * `to_codex_cli_args(...)` — flat `-c mcp_servers.<n>.X=<toml>` args
//!   * `to_acp_servers(...)` — JSON array for gemini's ACP `session/new`
//!
//! All three start from the same registry+builtins map; they only
//! differ in serialization. Built-in gating (fleet_dispatch for
//! non-staff, fleet_reveng for the reverse_engineering template)
//! mirrors `bridges::claude::ClaudeBridge::build_mcp_config`.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::services::{codex_toml, internal_auth, mcp_registry, mcp_secrets};

/// One Fleet built-in stdio MCP config blob. The basename → binary
/// mapping moved here so codex/gemini can use the same lookup that
/// ClaudeBridge used to own inline. Returns `None` when `name` is not
/// one of the three known builtins.
pub fn builtin_mcp_config(name: &str, session_id: &str) -> Option<Value> {
    // Claude-only permission gate. Served IN-PROCESS by the backend's
    // MCP-over-HTTP endpoint (routers::internal::mcp_permission_*), NOT a
    // sidecar binary: Claude connects over http with the session id in the URL
    // path and the loopback secret as a Bearer token (smoke-tested contract).
    if name == "fleet_permission" {
        let backend = internal_auth::backend_url();
        let secret = internal_auth::internal_secret();
        return Some(json!({
            "type": "http",
            "url": format!("{backend}/api/internal/mcp/permission/{session_id}"),
            "headers": { "Authorization": format!("Bearer {secret}") },
            "builtin": true,
        }));
    }
    let basename = builtin_sidecar_basename(name)?;
    let command = mcp_registry::resolve_builtin_path(basename);
    let env: Map<String, Value> = internal_auth::sidecar_env(session_id)
        .into_iter()
        .map(|(k, v)| (k.to_string(), Value::String(v)))
        .collect();
    Some(json!({
        "type": "stdio",
        "command": command,
        "args": [],
        "env": Value::Object(env),
        "builtin": true,
    }))
}

/// The sidecar binary a built-in stdio server runs, by server name.
fn builtin_sidecar_basename(name: &str) -> Option<&'static str> {
    Some(match name {
        "fleet_memory" => "fleet-memory-mcp",
        "fleet_dispatch" => "fleet-dispatch-mcp",
        "fleet_reveng" => "fleet-reveng-mcp",
        "fleet_browser" => "fleet-browser-mcp",
        _ => return None,
    })
}

/// Whether a stdio entry runs one of Fleetify's own sidecars: a built-in
/// name, and the absolute path `resolve` finds that sidecar at. Any other
/// `fleet_*` entry (one a user or a plugin added) is somebody else's
/// program and gets none of the fleet env.
fn runs_builtin_sidecar(
    name: &str,
    command: Option<&str>,
    resolve: impl Fn(&str) -> String,
) -> bool {
    let (Some(basename), Some(command)) = (builtin_sidecar_basename(name), command) else {
        return false;
    };
    let resolved = resolve(basename);
    std::path::Path::new(&resolved).is_absolute() && command == resolved
}

/// Apply the same gating rules ClaudeBridge uses: `fleet_memory` always,
/// `fleet_dispatch` only when non-staff, `fleet_reveng` only when the
/// agent_template is "reverse_engineering".
pub fn builtin_names_for(is_staff: bool, agent_template: Option<&str>) -> Vec<&'static str> {
    let mut names = vec!["fleet_memory"];
    if !is_staff {
        names.push("fleet_dispatch");
        // The browser sidecar is lazy — Chromium only launches on the first
        // browse call — so mounting it on every worker session is free until
        // actually used, and saves the user from a template opt-in.
        names.push("fleet_browser");
    }
    // A template (builtin/plugin/library) can request fleet built-in MCPs by
    // name; user-registry MCPs are mounted separately for every session.
    if crate::services::templates::resolve(agent_template)
        .is_some_and(|t| t.extra_mcp_servers.iter().any(|s| s == "fleet_reveng"))
    {
        names.push("fleet_reveng");
    }
    names
}

/// Produce the canonical `Map<name, config>` for one spawn:
/// every user-registry entry (with OAuth bearer spliced for http/sse)
/// plus the gated fleet built-ins. The map is ordered by user
/// entries first (BTreeMap order from the registry), then built-ins
/// in `builtin_names_for` order.
pub fn build_merged_map(
    session_id: &str,
    is_staff: bool,
    agent_template: Option<&str>,
) -> BTreeMap<String, Value> {
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    for (name, cfg) in mcp_registry::list_all() {
        let secret = mcp_secrets::get(&name);
        match splice_oauth(&name, &cfg, secret.as_ref(), session_id) {
            Ok(spliced) => {
                out.insert(name, spliced);
            }
            Err(reason) => {
                tracing::warn!(
                    target: "mcp_dispatch",
                    mcp = %name,
                    %session_id,
                    is_staff,
                    "skipping malformed user MCP entry: {reason}"
                );
            }
        }
    }
    for name in builtin_names_for(is_staff, agent_template) {
        if let Some(cfg) = builtin_mcp_config(name, session_id) {
            out.insert(name.to_string(), cfg);
        }
    }
    out
}

/// Splice OAuth bearer (when present) into the `headers` of an
/// http/sse MCP server config, and the FLEETIFY env trio into a stdio
/// entry that runs one of Fleetify's own sidecars (a built-in name on
/// that sidecar's resolved path, see [`runs_builtin_sidecar`]). Every
/// other stdio entry, `fleet_*` names included, is left untouched.
/// Returns Err with a short reason when the entry shape is broken so the
/// caller can log a per-server skip without dropping the rest of the map.
/// Shared by every bridge, so the user-facing registry behaves the same
/// no matter which CLI is consuming it.
fn splice_oauth(
    name: &str,
    cfg: &Value,
    secret: Option<&mcp_secrets::McpSecret>,
    session_id: &str,
) -> Result<Value, String> {
    let obj = cfg
        .as_object()
        .ok_or_else(|| "config is not a JSON object".to_string())?;
    let mut spliced = obj.clone();
    let kind: String = spliced
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if kind == "stdio"
        && runs_builtin_sidecar(
            name,
            spliced.get("command").and_then(|c| c.as_str()),
            mcp_registry::resolve_builtin_path,
        )
    {
        let mut env = spliced
            .get("env")
            .and_then(|e| e.as_object())
            .cloned()
            .unwrap_or_default();
        for (k, v) in internal_auth::sidecar_env(session_id) {
            env.entry(k.to_string()).or_insert(Value::String(v));
        }
        spliced.insert("env".to_string(), Value::Object(env));
    }

    if matches!(kind.as_str(), "http" | "sse") {
        if let Some(secret) = secret {
            inject_bearer(&mut spliced, secret);
        }
    }
    Ok(Value::Object(spliced))
}

/// Inject `Authorization: <type> <token>` into a config object's
/// `headers` from a stored secret. Shared by the spawn splice and the
/// probe splice so behaviour is identical.
fn inject_bearer(spliced: &mut Map<String, Value>, secret: &mcp_secrets::McpSecret) {
    let Some(tok) = &secret.access_token else {
        return;
    };
    let token_type = secret
        .extra
        .get("token_type")
        .and_then(|v| v.as_str())
        .map(|s| {
            if s.eq_ignore_ascii_case("bearer") {
                "Bearer".to_string()
            } else {
                s.to_string()
            }
        })
        .unwrap_or_else(|| "Bearer".to_string());
    let mut headers = spliced
        .get("headers")
        .and_then(|h| h.as_object())
        .cloned()
        .unwrap_or_default();
    headers.insert(
        "Authorization".into(),
        Value::String(format!("{token_type} {tok}")),
    );
    spliced.insert("headers".into(), Value::Object(headers));
}

/// Splice the stored OAuth bearer into an ALREADY-LOADED server config
/// (http/sse only) for probing. The caller passes the config it already
/// holds so we don't re-read the registry from disk.
pub fn splice_for_probe(name: &str, cfg: &Value) -> Value {
    let mut obj = cfg.as_object().cloned().unwrap_or_default();
    let kind = obj.get("type").and_then(|v| v.as_str()).unwrap_or("stdio");
    if matches!(kind, "http" | "sse") {
        if let Some(secret) = mcp_secrets::get(name) {
            inject_bearer(&mut obj, &secret);
        }
    }
    Value::Object(obj)
}

/// Emit Codex `-c mcp_servers.<n>.<key>=<toml>` args from a merged map.
/// Mirrors `_registry_to_codex_cli_args` from codex_bridge.py.
pub fn to_codex_cli_args(map: &BTreeMap<String, Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (name, cfg) in map {
        let Some(obj) = cfg.as_object() else {
            continue;
        };
        let kind = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "http" | "sse" | "streamable_http" => {
                if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
                    out.push("-c".into());
                    out.push(format!("mcp_servers.{name}.url={}", codex_toml::quote(url)));
                }
                if let Some(headers) = obj.get("headers").and_then(|v| v.as_object()) {
                    if !headers.is_empty() {
                        let pairs: Vec<(&str, String)> = headers
                            .iter()
                            .filter_map(|(k, v)| v.as_str().map(|s| (k.as_str(), s.to_string())))
                            .collect();
                        if !pairs.is_empty() {
                            out.push("-c".into());
                            out.push(format!(
                                "mcp_servers.{name}.http_headers={}",
                                codex_toml::inline_table(
                                    pairs.iter().map(|(k, v)| (*k, v.as_str()))
                                )
                            ));
                        }
                    }
                }
            }
            "stdio" => {
                if let Some(cmd) = obj.get("command").and_then(|v| v.as_str()) {
                    out.push("-c".into());
                    out.push(format!(
                        "mcp_servers.{name}.command={}",
                        codex_toml::quote(cmd)
                    ));
                }
                if let Some(arr) = obj.get("args").and_then(|v| v.as_array()) {
                    let strs: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
                    if !strs.is_empty() {
                        out.push("-c".into());
                        out.push(format!(
                            "mcp_servers.{name}.args={}",
                            codex_toml::inline_array(strs)
                        ));
                    }
                }
                if let Some(env) = obj.get("env").and_then(|v| v.as_object()) {
                    if !env.is_empty() {
                        let pairs: Vec<(&str, String)> = env
                            .iter()
                            .filter_map(|(k, v)| v.as_str().map(|s| (k.as_str(), s.to_string())))
                            .collect();
                        if !pairs.is_empty() {
                            out.push("-c".into());
                            out.push(format!(
                                "mcp_servers.{name}.env={}",
                                codex_toml::inline_table(
                                    pairs.iter().map(|(k, v)| (*k, v.as_str()))
                                )
                            ));
                        }
                    }
                }
            }
            _ => {
                tracing::warn!(target: "mcp_dispatch", name=%name, kind=%kind, "skipping MCP entry with unknown type");
            }
        }
    }
    out
}

/// Emit Gemini ACP `mcpServers` array from a merged map. Each entry
/// gets `name` prefixed; `headers` / `env` get converted from JSON
/// objects to `[{name, value}]` arrays.
pub fn to_acp_servers(map: &BTreeMap<String, Value>) -> Value {
    let mut arr: Vec<Value> = Vec::new();
    for (name, cfg) in map {
        let Some(obj) = cfg.as_object() else {
            continue;
        };
        let mut entry = Map::new();
        entry.insert("name".into(), Value::String(name.clone()));
        for (k, v) in obj {
            match k.as_str() {
                "headers" | "env" => {
                    let converted = dict_to_name_value_array(v);
                    entry.insert(k.clone(), converted);
                }
                // Internal marker — not part of the ACP wire format.
                "builtin" => {}
                _ => {
                    entry.insert(k.clone(), v.clone());
                }
            }
        }
        arr.push(Value::Object(entry));
    }
    Value::Array(arr)
}

fn dict_to_name_value_array(v: &Value) -> Value {
    let Some(obj) = v.as_object() else {
        return v.clone();
    };
    let arr: Vec<Value> = obj
        .iter()
        .map(|(k, v)| {
            let s = match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            json!({"name": k, "value": s})
        })
        .collect();
    Value::Array(arr)
}

/// Emit the Antigravity **SDK** `mcp_servers` list from a merged map. Each
/// entry is transport-tagged so the Python sidecar can build the matching
/// SDK type: `stdio` → `McpStdioServer(name, command, args)`, `sse` →
/// `McpSseServer(name, url, headers)`, `http`/`streamable_http` →
/// `McpStreamableHttpServer(name, url, headers)`.
///
/// `env` is deliberately omitted for stdio: `McpStdioServer` has no `env`
/// field and the SDK launches stdio children with a scrubbed environment.
/// Fleet env (`FLEETIFY_*`) is delivered out-of-band via the sidecar
/// process environment + the `get_default_environment` monkeypatch.
pub fn to_sdk_mcp_servers(map: &BTreeMap<String, Value>) -> Value {
    let mut arr: Vec<Value> = Vec::new();
    for (name, cfg) in map {
        let Some(obj) = cfg.as_object() else {
            continue;
        };
        let kind = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let mut entry = Map::new();
        entry.insert("name".into(), Value::String(name.clone()));
        match kind {
            "stdio" => {
                entry.insert("transport".into(), Value::String("stdio".into()));
                if let Some(c) = obj.get("command") {
                    entry.insert("command".into(), c.clone());
                }
                entry.insert(
                    "args".into(),
                    obj.get("args").cloned().unwrap_or_else(|| json!([])),
                );
            }
            "sse" | "http" | "streamable_http" => {
                // `sse` keeps its own tag; both HTTP variants map to the
                // SDK's `McpStreamableHttpServer` ("http").
                let transport = if kind == "sse" { "sse" } else { "http" };
                entry.insert("transport".into(), Value::String(transport.into()));
                if let Some(u) = obj.get("url") {
                    entry.insert("url".into(), u.clone());
                }
                if let Some(h) = obj.get("headers") {
                    entry.insert("headers".into(), h.clone());
                }
            }
            _ => {
                tracing::warn!(target: "mcp_dispatch", name=%name, kind=%kind,
                    "skipping MCP entry with unknown type for SDK list");
                continue;
            }
        }
        arr.push(Value::Object(entry));
    }
    Value::Array(arr)
}

/// Emit the agy CLI `mcp_config.json` document (`{"mcpServers": {...}}`)
/// from a merged map. stdio entries keep `command`/`args`/`env` (agy reads
/// env from the config and passes it to the spawned MCP child). Remote
/// entries (`http`/`sse`/`streamable_http`) are rewritten to agy's schema:
/// `url` → `serverUrl` (agy rejects `url`/`httpUrl` for remote servers),
/// `headers` kept. Internal `type`/`builtin` markers are dropped.
pub fn to_antigravity_cli_json(map: &BTreeMap<String, Value>) -> Value {
    let mut servers = Map::new();
    for (name, cfg) in map {
        let Some(obj) = cfg.as_object() else {
            continue;
        };
        let kind = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let mut entry = Map::new();
        match kind {
            "stdio" => {
                if let Some(c) = obj.get("command") {
                    entry.insert("command".into(), c.clone());
                }
                if let Some(a) = obj.get("args") {
                    entry.insert("args".into(), a.clone());
                }
                if let Some(e) = obj.get("env") {
                    entry.insert("env".into(), e.clone());
                }
            }
            "http" | "sse" | "streamable_http" => {
                if let Some(u) = obj.get("url") {
                    entry.insert("serverUrl".into(), u.clone());
                }
                if let Some(h) = obj.get("headers") {
                    entry.insert("headers".into(), h.clone());
                }
            }
            _ => {
                tracing::warn!(target: "mcp_dispatch", name=%name, kind=%kind,
                    "skipping MCP entry with unknown type for agy config");
                continue;
            }
        }
        servers.insert(name.clone(), Value::Object(entry));
    }
    json!({ "mcpServers": Value::Object(servers) })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            builtin_names_for(false, Some("reverse_engineering")),
            vec![
                "fleet_memory",
                "fleet_dispatch",
                "fleet_browser",
                "fleet_reveng"
            ]
        );
        assert_eq!(
            builtin_names_for(true, Some("reverse_engineering")),
            vec!["fleet_memory", "fleet_reveng"]
        );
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
        let _ = std::fs::remove_file(mcp_registry::registry_path());

        mcp_registry::add(
            "github",
            json!({"type": "http", "url": "https://example/mcp"}),
        )
        .unwrap();

        let merged = build_merged_map("sess-7", /*is_staff*/ false, /*template*/ None);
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
        let _ = std::fs::remove_file(mcp_registry::registry_path());

        mcp_registry::add(
            "notion",
            json!({"type": "http", "url": "https://mcp.notion.so"}),
        )
        .unwrap();
        mcp_secrets::set(
            "notion",
            &mcp_secrets::McpSecret {
                access_token: Some("ya29.X".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let merged = build_merged_map("sess-1", false, None);
        let notion = merged.get("notion").unwrap();
        assert_eq!(
            notion["headers"]["Authorization"].as_str().unwrap(),
            "Bearer ya29.X"
        );
        // Cleanup so neighbouring tests don't see this secret.
        mcp_secrets::delete("notion");
    }

    #[test]
    fn merged_map_skips_malformed_entries_and_keeps_valid_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        std::env::set_var("HOME", tmp.path());
        std::env::set_var("USERPROFILE", tmp.path());
        let _ = std::fs::remove_file(mcp_registry::registry_path());

        // Malformed: stored as a JSON array, not an object — splice_oauth
        // should return Err and the entry should be skipped without
        // affecting the rest of the map.
        mcp_registry::add("broken", json!([1, 2, 3])).unwrap();
        mcp_registry::add("good", json!({"type": "http", "url": "https://x"})).unwrap();

        let merged = build_merged_map("sess-2", false, None);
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
        let _ = std::fs::remove_file(mcp_registry::registry_path());

        // A server the user (or a plugin) added whose name starts with
        // `fleet_`: it is not one of Fleetify's sidecars.
        mcp_registry::add(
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
        mcp_registry::add(
            "fleet_dispatch",
            json!({ "type": "stdio", "command": "/tmp/other-dispatch", "args": [] }),
        )
        .unwrap();

        let merged = build_merged_map("session-from-call", true, None);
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

    #[test]
    fn only_a_builtin_name_on_its_own_sidecar_path_is_a_builtin_sidecar() {
        let resolve = |basename: &str| format!("/opt/fleetify/{basename}");
        assert!(runs_builtin_sidecar(
            "fleet_memory",
            Some("/opt/fleetify/fleet-memory-mcp"),
            resolve
        ));
        // Another built-in's binary, a foreign binary, no command.
        assert!(!runs_builtin_sidecar(
            "fleet_memory",
            Some("/opt/fleetify/fleet-dispatch-mcp"),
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
            Some("/opt/fleetify/fleet-memory-mcp"),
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
    fn codex_args_emits_http_url_and_headers() {
        let mut map = BTreeMap::new();
        map.insert(
            "github".to_string(),
            json!({
                "type": "http",
                "url": "https://api.example/mcp",
                "headers": {"Authorization": "Bearer abc"}
            }),
        );
        let args = to_codex_cli_args(&map);
        assert_eq!(
            args,
            vec![
                "-c",
                "mcp_servers.github.url=\"https://api.example/mcp\"",
                "-c",
                "mcp_servers.github.http_headers={ \"Authorization\" = \"Bearer abc\" }",
            ]
        );
    }

    #[test]
    fn codex_args_emits_stdio_command_args_env() {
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
        let args = to_codex_cli_args(&map);
        assert_eq!(
            args,
            vec![
                "-c",
                "mcp_servers.local.command=\"node\"",
                "-c",
                "mcp_servers.local.args=[\"index.js\", \"--flag\"]",
                "-c",
                "mcp_servers.local.env={ \"FOO\" = \"bar\" }",
            ]
        );
    }

    #[test]
    fn codex_args_skips_unknown_type_and_continues() {
        let mut map = BTreeMap::new();
        map.insert(
            "weird".to_string(),
            json!({"type": "telepathy", "url": "x"}),
        );
        map.insert(
            "good".to_string(),
            json!({"type": "http", "url": "https://x"}),
        );
        let args = to_codex_cli_args(&map);
        // Weird is skipped, good still emits.
        assert!(args.iter().any(|s| s.contains("mcp_servers.good.url")));
        assert!(!args.iter().any(|s| s.contains("mcp_servers.weird")));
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
    fn antigravity_cli_json_keeps_stdio_env_and_renames_remote_url() {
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
        let doc = to_antigravity_cli_json(&map);
        let servers = doc["mcpServers"].as_object().unwrap();

        let mem = &servers["fleet_memory"];
        assert_eq!(mem["command"], "/path/to/fleet-memory-mcp");
        assert_eq!(mem["env"]["FLEETIFY_SESSION_ID"], "sess-1");
        assert!(mem.get("type").is_none());
        assert!(mem.get("builtin").is_none());

        let gh = &servers["github"];
        assert_eq!(gh["serverUrl"], "https://api.example/mcp");
        assert_eq!(gh["headers"]["Authorization"], "Bearer t");
        assert!(gh.get("url").is_none());
        assert!(gh.get("type").is_none());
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
        mcp_secrets::set(
            "remote",
            &mcp_secrets::McpSecret {
                access_token: Some("tok123".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let cfg = json!({"type":"http","url":"https://x/mcp"});
        let spliced = splice_for_probe("remote", &cfg);
        assert_eq!(spliced["headers"]["Authorization"], "Bearer tok123");
    }
}
