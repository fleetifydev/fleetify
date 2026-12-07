//! Shared MCP materialization for all bridges. Single source of truth
//! for "what MCPs does this spawn see" — built-in fleet servers
//! (memory/dispatch/reveng), the user's registry, and OAuth-token
//! splicing.
//!
//! Three output flavours:
//!   * `to_claude_json(...)` — JSON object for claude's `--mcp-config <file>`
//!   * `to_codex_config(...)` — `thread/start` config overrides
//!     (`mcp_servers.<n>.X` dotted keys), sent over codex's stdin
//!   * `to_acp_servers(...)` — JSON array for gemini's ACP `session/new`
//!
//! All three start from the same registry+builtins map; they only
//! differ in serialization. Built-in gating (fleet_dispatch for
//! non-staff, fleet_reveng for the reverse_engineering template)
//! mirrors `bridges::claude::ClaudeBridge::build_mcp_config`.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use super::{registry, secrets};
use crate::services::internal_auth;

/// One Fleet built-in MCP config blob. The basename → binary mapping
/// moved here so codex/gemini can use the same lookup that ClaudeBridge
/// used to own inline. Returns `None` when `name` is not one of the known
/// builtins, or when its sidecar doesn't resolve to a file.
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
    builtin_sidecar_config(name, session_id, registry::resolve_builtin_path)
}

/// [`builtin_mcp_config`] for a stdio sidecar, found with `resolve`.
fn builtin_sidecar_config(
    name: &str,
    session_id: &str,
    resolve: impl Fn(&str) -> String,
) -> Option<Value> {
    let basename = builtin_sidecar_basename(name)?;
    let command = resolve(basename);
    // A sidecar that isn't there resolves to its bare name, which the CLI
    // would look up on PATH: whatever answers there would get the secret.
    let path = std::path::Path::new(&command);
    if !(path.is_absolute() && path.is_file()) {
        tracing::warn!(
            target: "mcp_dispatch",
            server = name,
            "built-in MCP server left out: its sidecar `{basename}` isn't installed next to the app"
        );
        return None;
    }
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

/// Whether Codex's config can carry `name`. It's spliced into dotted keys
/// (`mcp_servers.<name>.url=…`), where a `.`, `=` or quote would reach into
/// another server's settings. The JSON configs (Claude, ACP, the SDK, agy)
/// carry any name as a plain key or string.
fn codex_can_carry(name: &str) -> bool {
    let ok = registry::is_valid_server_name(name);
    if !ok {
        tracing::warn!(
            target: "mcp_dispatch",
            "leaving an MCP server out of Codex's config: its name isn't [A-Za-z0-9_-]{{1,64}}"
        );
    }
    ok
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
/// Why a server whose name isn't `[A-Za-z0-9_-]{1,64}` is left out, for
/// the user to see in the MCP list: a user's is left out of Codex only, a
/// plugin's everywhere. `None` for a name every config carries.
pub fn name_warning(name: &str) -> Option<&'static str> {
    if registry::is_valid_server_name(name) {
        return None;
    }
    Some(
        if crate::services::extensions::plugins::state::is_plugin_owned(name) {
            "Its name uses characters other than letters, digits, _ and -, so no session gets this plugin server."
        } else {
            "Its name uses characters other than letters, digits, _ and -, so Codex sessions don't get it. To use it there, remove it and add it again under a name of letters, digits, _ and -."
        },
    )
}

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
    if crate::services::extensions::templates::resolve(agent_template)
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
    // A plugin that is turned off contributes no servers.
    let off = crate::services::extensions::plugins::state::disabled_mcp_names();
    for (name, cfg) in registry::list_all() {
        if off.contains(&name) || super::options::is_disabled(&cfg) {
            continue;
        }
        // A server on a built-in provider that isn't connected (GitHub's,
        // installed before the user connects) would only fail: no session
        // gets it until its Connect.
        if super::providers::is_provider_server(&cfg) && !super::providers::server_connected(&cfg) {
            continue;
        }
        // A plugin's server whose name isn't [A-Za-z0-9_-]{1,64} is left out
        // everywhere (new ones are refused at install); a user's added before
        // names were checked stays in the JSON configs, out of Codex's only.
        if !registry::is_valid_server_name(&name)
            && crate::services::extensions::plugins::state::is_plugin_owned(&name)
        {
            tracing::warn!(target: "mcp_dispatch", "leaving out a plugin MCP server whose name isn't [A-Za-z0-9_-]{{1,64}}");
            continue;
        }
        let secret = secrets::get(&name);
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

/// The server map a spawning session gets: [`build_merged_map`] with every
/// remote server that goes through the MCP gateway pointed at it (see
/// [`super::gateway`]). `build_merged_map` stays the direct map, which the
/// probes and its own tests read.
pub fn build_session_map(
    session_id: &str,
    is_staff: bool,
    agent_template: Option<&str>,
) -> BTreeMap<String, Value> {
    super::gateway::reroute(
        build_merged_map(session_id, is_staff, agent_template),
        session_id,
    )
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
    secret: Option<&secrets::McpSecret>,
    session_id: &str,
) -> Result<Value, String> {
    splice_with(
        name,
        cfg,
        secret,
        session_id,
        registry::resolve_builtin_path,
    )
}

/// [`splice_oauth`], with the built-in sidecars found by `resolve`.
fn splice_with(
    name: &str,
    cfg: &Value,
    secret: Option<&secrets::McpSecret>,
    session_id: &str,
    resolve: impl Fn(&str) -> String,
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
            resolve,
        )
    {
        let mut env = spliced
            .get("env")
            .and_then(|e| e.as_object())
            .cloned()
            .unwrap_or_default();
        // Always the live values: an entry that set its own backend URL
        // would otherwise have the sidecar send the secret there.
        for (k, v) in internal_auth::sidecar_env(session_id) {
            env.insert(k.to_string(), Value::String(v));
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
/// probe splice so behaviour is identical. The token goes only to the
/// origin it was issued for: a stored secret is keyed by server name, and
/// the entry under that name may since point somewhere else.
fn inject_bearer(spliced: &mut Map<String, Value>, secret: &secrets::McpSecret) {
    let Some(tok) = &secret.access_token else {
        return;
    };
    if !secret.may_send_to(spliced.get("url").and_then(|v| v.as_str())) {
        tracing::warn!(
            target: "mcp_dispatch",
            "not sending a stored MCP sign-in to a server it wasn't issued for"
        );
        return;
    }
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
        if let Some(secret) = secrets::get(name) {
            inject_bearer(&mut obj, &secret);
        }
    }
    Value::Object(obj)
}

/// Codex's MCP servers from a merged map, as `thread/start` config
/// overrides: the dotted keys `-c` takes (`mcp_servers.<n>.url`,
/// `mcp_servers.<n>.env`, …) with JSON values. They ride the app-server's
/// stdin, never its command line, which every local user can read: the map
/// carries the internal secret, OAuth bearers, and whatever env or args a
/// user's server needs.
pub fn to_codex_config(map: &BTreeMap<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, cfg) in map {
        if !codex_can_carry(name) {
            continue;
        }
        let Some(obj) = cfg.as_object() else {
            continue;
        };
        let key = |field: &str| format!("mcp_servers.{name}.{field}");
        let kind = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match kind {
            "http" | "sse" | "streamable_http" => {
                if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
                    out.insert(key("url"), Value::String(url.to_string()));
                }
                if let Some(headers) = string_table(obj.get("headers")) {
                    out.insert(key("http_headers"), headers);
                }
            }
            "stdio" => {
                if let Some(cmd) = obj.get("command").and_then(|v| v.as_str()) {
                    out.insert(key("command"), Value::String(cmd.to_string()));
                }
                if let Some(arr) = obj.get("args").and_then(|v| v.as_array()) {
                    let strs: Vec<Value> = arr.iter().filter(|v| v.is_string()).cloned().collect();
                    if !strs.is_empty() {
                        out.insert(key("args"), Value::Array(strs));
                    }
                }
                if let Some(env) = string_table(obj.get("env")) {
                    out.insert(key("env"), env);
                }
            }
            _ => {
                tracing::warn!(target: "mcp_dispatch", name=%name, kind=%kind, "skipping MCP entry with unknown type");
            }
        }
    }
    out
}

/// The string entries of a JSON object, or `None` when there are none.
fn string_table(v: Option<&Value>) -> Option<Value> {
    let table: Map<String, Value> = v?
        .as_object()?
        .iter()
        .filter(|(_, v)| v.is_string())
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    (!table.is_empty()).then_some(Value::Object(table))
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
/// A stdio entry that runs one of Fleetify's own sidecars (see
/// [`runs_builtin_sidecar`]) is marked `"fleet": true`: the Python script
/// gives the fleet env (`FLEETIFY_*`, sent in the request's `fleet_env`)
/// to those servers only.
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
                if runs_builtin_sidecar(
                    name,
                    obj.get("command").and_then(|c| c.as_str()),
                    registry::resolve_builtin_path,
                ) {
                    entry.insert("fleet".into(), Value::Bool(true));
                }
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

#[cfg(test)]
mod tests;
