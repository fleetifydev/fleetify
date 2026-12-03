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

use crate::services::{internal_auth, mcp_registry, mcp_secrets};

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
    builtin_sidecar_config(name, session_id, mcp_registry::resolve_builtin_path)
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
    let ok = mcp_registry::is_valid_server_name(name);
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
    if mcp_registry::is_valid_server_name(name) {
        return None;
    }
    Some(if crate::services::plugins::state::is_plugin_owned(name) {
        "Its name uses characters other than letters, digits, _ and -, so no session gets this plugin server."
    } else {
        "Its name uses characters other than letters, digits, _ and -, so Codex sessions don't get it. To use it there, remove it and add it again under a name of letters, digits, _ and -."
    })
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
    if crate::services::templates::resolve(agent_template)
        .is_some_and(|t| t.extra_mcp_servers.iter().any(|s| s == "fleet_reveng"))
    {
        names.push("fleet_reveng");
    }
    names
}

/// Produce the canonical `Map<name, config>` for one spawn:
/// every user-registry entry (with OAuth bearer spliced for http/sse)
/// plus the gated fleet built-ins, then one `server_<slug>` entry per
/// attached server in `servers` ([`ServerEntry::config`]). The map is
/// ordered by user entries first (BTreeMap order from the registry), then
/// built-ins in `builtin_names_for` order.
pub fn build_merged_map(
    session_id: &str,
    is_staff: bool,
    agent_template: Option<&str>,
    servers: &[ServerEntry],
) -> BTreeMap<String, Value> {
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    // A plugin that is turned off contributes no servers.
    let off = crate::services::plugins::state::disabled_mcp_names();
    for (name, cfg) in mcp_registry::list_all() {
        if off.contains(&name) {
            continue;
        }
        // A plugin's server whose name isn't [A-Za-z0-9_-]{1,64} is left out
        // everywhere (new ones are refused at install); a user's added before
        // names were checked stays in the JSON configs, out of Codex's only.
        if !mcp_registry::is_valid_server_name(&name)
            && crate::services::plugins::state::is_plugin_owned(&name)
        {
            tracing::warn!(target: "mcp_dispatch", "leaving out a plugin MCP server whose name isn't [A-Za-z0-9_-]{{1,64}}");
            continue;
        }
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
    for server in servers {
        out.insert(server.name(), server.config());
    }
    out
}

/// How long an agent waits on one of an attached server's tools, in
/// seconds: a day. A tool under the `ask` policy waits on the user inside
/// its call, and a command may run for minutes.
pub const SERVER_TOOL_TIMEOUT_SECS: u64 = 86_400;

/// The prefix of an attached server's MCP entry: `server_<slug>`.
pub const SERVER_ENTRY_PREFIX: &str = "server_";

/// One attached server's MCP entry: the backend endpoint serving its tools
/// to this session (`routers::remote_mcp`), and the bearer token for that
/// session and connection alone. No `Debug`: the token is a secret.
#[derive(Clone)]
pub struct ServerEntry {
    pub slug: String,
    pub url: String,
    pub token: String,
}

impl ServerEntry {
    /// `server_<slug>`, the MCP server name its tools are listed under.
    pub fn name(&self) -> String {
        format!("{SERVER_ENTRY_PREFIX}{}", self.slug)
    }

    /// The entry as an http MCP server, with the long tool timeout Codex
    /// reads ([`to_codex_config`]); the ACP list leaves that key out.
    fn config(&self) -> Value {
        json!({
            "type": "http",
            "url": self.url,
            "headers": { "Authorization": format!("Bearer {}", self.token) },
            "tool_timeout_sec": SERVER_TOOL_TIMEOUT_SECS,
        })
    }
}

/// The MCP entries of the servers attached to session `session_id`: each
/// one's endpoint on this backend and its token
/// ([`attachments::server_token`](crate::services::remote::attachments::server_token)),
/// never the process-wide internal secret.
pub fn server_entries(
    session_id: &str,
    servers: &[crate::services::remote::attachments::AttachedServer],
) -> Vec<ServerEntry> {
    let backend = internal_auth::backend_url();
    let secret = internal_auth::internal_secret();
    servers
        .iter()
        .map(|s| ServerEntry {
            slug: s.slug.clone(),
            url: format!(
                "{backend}/api/internal/mcp/server/{session_id}/{}",
                s.connection.id
            ),
            token: crate::services::remote::attachments::server_token(
                secret,
                session_id,
                &s.connection.id,
            ),
        })
        .collect()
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
    splice_with(
        name,
        cfg,
        secret,
        session_id,
        mcp_registry::resolve_builtin_path,
    )
}

/// [`splice_oauth`], with the built-in sidecars found by `resolve`.
fn splice_with(
    name: &str,
    cfg: &Value,
    secret: Option<&mcp_secrets::McpSecret>,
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
fn inject_bearer(spliced: &mut Map<String, Value>, secret: &mcp_secrets::McpSecret) {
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
        if let Some(secret) = mcp_secrets::get(name) {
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
                if let Some(secs) = obj.get("tool_timeout_sec").filter(|v| v.is_number()) {
                    out.insert(key("tool_timeout_sec"), secs.clone());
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
                // Internal marker and Codex's timeout — not part of the
                // ACP wire format.
                "builtin" | "tool_timeout_sec" => {}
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

/// The `mcpCapabilities` an ACP agent advertised in its `initialize`
/// result (`agentCapabilities.mcpCapabilities`); null when it gave none.
pub fn acp_mcp_caps(init: &Value) -> Value {
    init.get("agentCapabilities")
        .and_then(|c| c.get("mcpCapabilities"))
        .cloned()
        .unwrap_or(Value::Null)
}

/// Whether `mcp_caps` advertise MCP over `transport` (`http`, `sse`).
fn acp_takes(mcp_caps: &Value, transport: &str) -> bool {
    mcp_caps
        .get(transport)
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// The `mcpServers` list an ACP agent may be given: `servers` (from
/// [`to_acp_servers`]) filtered to the transports the agent advertised in
/// `initialize` (`mcpCapabilities.http` / `.sse`; stdio is the baseline
/// every agent takes — Goose, for one, refuses a session with an sse
/// entry), every stdio entry carrying the `env` field strict agents
/// require. None at all when the agent takes no servers.
pub fn acp_servers_for(takes_servers: bool, mcp_caps: &Value, servers: Value) -> Value {
    let Value::Array(entries) = servers else {
        return json!([]);
    };
    if !takes_servers {
        return json!([]);
    }
    Value::Array(
        entries
            .into_iter()
            .filter(|e| match e.get("type").and_then(|v| v.as_str()) {
                Some("http") => acp_takes(mcp_caps, "http"),
                Some("sse") => acp_takes(mcp_caps, "sse"),
                _ => true,
            })
            .map(|mut e| {
                if let Value::Object(ref mut m) = e {
                    if m.contains_key("command") && !m.contains_key("env") {
                        m.insert("env".to_string(), json!([]));
                    }
                }
                e
            })
            .collect(),
    )
}

/// `servers` (an ACP list) without the attached servers' entries
/// ([`ServerEntry`], http) unless the agent advertised http MCP in
/// `initialize`: the turn then runs without server tools. The other
/// entries are left as they are.
pub fn acp_server_entries_for(mcp_caps: &Value, servers: Value) -> Value {
    let Value::Array(entries) = servers else {
        return servers;
    };
    if acp_takes(mcp_caps, "http") {
        return Value::Array(entries);
    }
    Value::Array(
        entries
            .into_iter()
            .filter(|e| {
                let is_http = e.get("type").and_then(|v| v.as_str()) == Some("http");
                let is_server = e
                    .get("name")
                    .and_then(|v| v.as_str())
                    .is_some_and(|n| n.starts_with(SERVER_ENTRY_PREFIX));
                !(is_http && is_server)
            })
            .collect(),
    )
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
                    mcp_registry::resolve_builtin_path,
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
                binding: Some(mcp_secrets::SecretBinding {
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
        mcp_secrets::set(
            "remote",
            &mcp_secrets::McpSecret {
                access_token: Some("tok123".into()),
                binding: Some(mcp_secrets::SecretBinding {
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
        let bound = |origin: &str| mcp_secrets::McpSecret {
            access_token: Some("tok".into()),
            binding: Some(mcp_secrets::SecretBinding {
                server_origin: origin.into(),
                token_url: None,
            }),
            ..Default::default()
        };
        let header = |cfg: &Value| splice_for_probe("svc", cfg)["headers"]["Authorization"].clone();

        mcp_secrets::set("svc", &bound("https://mcp.example")).unwrap();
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

        mcp_registry::add(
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

        mcp_secrets::set(
            "svc",
            &mcp_secrets::McpSecret {
                access_token: Some("tok".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            header(&json!({"type": "http", "url": "https://elsewhere.example/mcp"})),
            Value::Null
        );
        mcp_secrets::delete("svc");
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
        let _ = std::fs::create_dir_all(mcp_registry::fleetify_dir());
        // Written by an older build, before names were checked.
        std::fs::write(
            mcp_registry::registry_path(),
            serde_json::to_string(&json!({"mcpServers": {
                "my.server": {"type": "stdio", "command": "my-mcp"},
                "plug.srv": {"type": "stdio", "command": "plugin-mcp"},
            }}))
            .unwrap(),
        )
        .unwrap();
        crate::services::plugins::state::set_mcp_servers("plug", vec!["plug.srv".into()]).unwrap();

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
        assert!(to_antigravity_cli_json(&merged)["mcpServers"]
            .get("my.server")
            .is_some());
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
}
