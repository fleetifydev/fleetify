//! Materialize a plugin's MCP servers into the shared user registry
//! (`~/.fleetify/mcp_servers.json`). This is the ONLY write needed for MCP:
//! the per-bridge emitters in `mcp_dispatch` fan the registry out to every
//! agent at spawn (Claude `--mcp-config`, ACP `session/new`, Codex `-c`
//! flags, agy's `mcp_config.json`, the SDK list), so a plugin's servers
//! reach all MCP-capable providers without any per-provider work.
//!
//! `${secret:KEY}` placeholders in the plugin's `mcp.json` are resolved
//! from the install-time secret map (a missing key is left literal so the
//! gap is visible, never silently blanked), in a server's `env` and
//! `headers` only. Anywhere else (`args`, `command`, `url`) the placeholder
//! is left unfilled: those values end up on command lines and in logs. The
//! install result names such fields in `unfilled`.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

#[derive(Debug, Default, Clone, serde::Serialize)]
pub struct McpResult {
    /// Registry server names this plugin added (for cleanup on uninstall).
    pub added: Vec<String>,
    /// Names skipped because a server of that name already existed (we
    /// never clobber a user's or another plugin's entry).
    pub skipped: Vec<String>,
    /// `<server>.<field>` for each field outside `env` and `headers` that
    /// asks for a secret: it was left unfilled, so the server may need the
    /// secret moved to its env to work.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unfilled: Vec<String>,
}

/// Read `<install>/mcp.json`, resolve `${secret:KEY}` with `secrets`, and
/// add each server to the registry. Best-effort + non-clobbering.
pub fn materialize_mcp(install_path: &Path, secrets: &BTreeMap<String, String>) -> McpResult {
    let mut res = McpResult::default();
    let Some(servers) = read_plugin_mcp(install_path) else {
        return res;
    };
    for (name, mut cfg) in servers {
        res.note_unfilled(&name, resolve_server_secrets(&mut cfg, secrets));
        match crate::services::mcp_registry::add(&name, cfg) {
            Ok(()) => res.added.push(name),
            Err(_) => res.skipped.push(name),
        }
    }
    res
}

/// Like `materialize_mcp`, but OVERWRITES an existing registry entry of the
/// same name instead of skipping it. Used when a plugin's secrets are edited
/// post-install: re-read `mcp.json`, re-substitute `${secret:KEY}` from the
/// (now-updated) secret map, and update the live registry config.
pub fn rematerialize_mcp(install_path: &Path, secrets: &BTreeMap<String, String>) -> McpResult {
    let mut res = McpResult::default();
    let Some(servers) = read_plugin_mcp(install_path) else {
        return res;
    };
    for (name, mut cfg) in servers {
        res.note_unfilled(&name, resolve_server_secrets(&mut cfg, secrets));
        let r = if crate::services::mcp_registry::get(&name).is_some() {
            crate::services::mcp_registry::update(&name, cfg)
        } else {
            crate::services::mcp_registry::add(&name, cfg)
        };
        match r {
            Ok(()) => res.added.push(name),
            Err(_) => res.skipped.push(name),
        }
    }
    res
}

/// Remove the MCP servers a plugin declared. Re-reads the plugin's
/// `mcp.json` (still on disk at uninstall time) to know which names to drop.
pub fn unmaterialize_mcp(install_path: &Path) {
    if let Some(servers) = read_plugin_mcp(install_path) {
        for (name, _) in servers {
            let _ = crate::services::mcp_registry::remove(&name);
        }
    }
}

fn read_plugin_mcp(install_path: &Path) -> Option<Vec<(String, Value)>> {
    let raw = std::fs::read_to_string(install_path.join("mcp.json")).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let obj = v.get("mcpServers")?.as_object()?;
    Some(
        obj.iter()
            .map(|(k, val)| (k.clone(), val.clone()))
            .collect(),
    )
}

impl McpResult {
    /// Record, and log without any value, the fields of server `name` that
    /// kept a secret placeholder.
    fn note_unfilled(&mut self, name: &str, fields: Vec<String>) {
        for field in fields {
            tracing::warn!(
                target: "plugins.mcp",
                server = %name,
                field = %field,
                "a secret placeholder outside env and headers was left unfilled"
            );
            self.unfilled.push(format!("{name}.{field}"));
        }
    }
}

/// Fill `${secret:KEY}` in one server config, in its `env` and `headers`
/// only. Returns the other fields that ask for a secret, left unfilled.
fn resolve_server_secrets(cfg: &mut Value, secrets: &BTreeMap<String, String>) -> Vec<String> {
    let Some(obj) = cfg.as_object_mut() else {
        return Vec::new();
    };
    let mut unfilled = Vec::new();
    for (field, value) in obj.iter_mut() {
        match field.as_str() {
            "env" | "headers" => resolve_secrets(value, secrets),
            _ if asks_for_secret(value) => unfilled.push(field.clone()),
            _ => {}
        }
    }
    unfilled
}

/// Whether any string in `v` holds a `${secret:` placeholder.
fn asks_for_secret(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains("${secret:"),
        Value::Array(a) => a.iter().any(asks_for_secret),
        Value::Object(o) => o.values().any(asks_for_secret),
        _ => false,
    }
}

/// Recursively replace `${secret:KEY}` inside every string value.
fn resolve_secrets(v: &mut Value, secrets: &BTreeMap<String, String>) {
    match v {
        Value::String(s) => *s = expand_secret_str(s, secrets),
        Value::Array(a) => a.iter_mut().for_each(|x| resolve_secrets(x, secrets)),
        Value::Object(o) => o.values_mut().for_each(|x| resolve_secrets(x, secrets)),
        _ => {}
    }
}

/// Expand every `${secret:KEY}` in `s`. Unknown keys are left verbatim.
fn expand_secret_str(s: &str, secrets: &BTreeMap<String, String>) -> String {
    const OPEN: &str = "${secret:";
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find(OPEN) {
        out.push_str(&rest[..start]);
        let after = &rest[start + OPEN.len()..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match secrets.get(key) {
                    Some(val) => out.push_str(val),
                    None => {
                        out.push_str(OPEN);
                        out.push_str(key);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                // Unterminated placeholder — emit literally and stop.
                out.push_str(OPEN);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_resolves_known_keys_and_keeps_unknown() {
        let mut secrets = BTreeMap::new();
        secrets.insert("GITHUB_TOKEN".to_string(), "ghp_abc".to_string());
        assert_eq!(
            expand_secret_str("Bearer ${secret:GITHUB_TOKEN}", &secrets),
            "Bearer ghp_abc"
        );
        // Unknown key left literal (visible gap, not blanked).
        assert_eq!(
            expand_secret_str("${secret:MISSING}", &secrets),
            "${secret:MISSING}"
        );
        // No placeholder → unchanged.
        assert_eq!(expand_secret_str("plain", &secrets), "plain");
    }

    #[test]
    fn secrets_fill_env_and_headers_only() {
        let mut secrets = BTreeMap::new();
        secrets.insert("K".to_string(), "v".to_string());
        let mut cfg = serde_json::json!({
            "command": "npx",
            "env": { "TOKEN": "${secret:K}", "OTHER": "x" },
            "headers": { "Authorization": "Bearer ${secret:K}" },
            "args": ["--token", "${secret:K}"],
            "url": "https://x.example/mcp?key=${secret:K}"
        });
        let unfilled = resolve_server_secrets(&mut cfg, &secrets);
        assert_eq!(cfg["env"]["TOKEN"], "v");
        assert_eq!(cfg["env"]["OTHER"], "x");
        assert_eq!(cfg["headers"]["Authorization"], "Bearer v");
        assert_eq!(cfg["args"][1], "${secret:K}");
        assert_eq!(cfg["url"], "https://x.example/mcp?key=${secret:K}");
        assert_eq!(unfilled, ["args", "url"]);
    }

    #[test]
    fn a_secret_is_never_filled_into_args() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("FLEETIFY_HOME", dir.path());
        let install = dir.path().join("plugins").join("q");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(
            install.join("mcp.json"),
            r#"{ "mcpServers": { "q_srv": { "type": "stdio", "command": "npx",
                "args": ["q-server", "--token", "${secret:TOK}"],
                "env": { "TOK": "${secret:TOK}" } } } }"#,
        )
        .unwrap();
        let mut secrets = std::collections::BTreeMap::new();
        secrets.insert("TOK".to_string(), "tok-value-123".to_string());

        let res = materialize_mcp(&install, &secrets);

        // The server is still added, its env filled, its args left alone.
        assert_eq!(res.added, ["q_srv"]);
        let got = crate::services::mcp_registry::get("q_srv").unwrap();
        assert_eq!(got["env"]["TOK"], "tok-value-123");
        assert_eq!(
            got["args"],
            serde_json::json!(["q-server", "--token", "${secret:TOK}"])
        );
        assert!(!got["args"].to_string().contains("tok-value-123"));
        // …and the install result says so.
        assert_eq!(res.unfilled, ["q_srv.args"]);

        std::env::remove_var("FLEETIFY_HOME");
    }

    #[test]
    fn rematerialize_overwrites_existing_server_value() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("FLEETIFY_HOME", dir.path());

        // A fake install dir whose mcp.json has a ${secret:TOK} placeholder.
        let install = dir.path().join("plugins").join("p");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(
            install.join("mcp.json"),
            r#"{ "mcpServers": { "p_srv": { "type": "stdio", "command": "x",
                "env": { "TOK": "${secret:TOK}" } } } }"#,
        )
        .unwrap();

        let mut s1 = std::collections::BTreeMap::new();
        s1.insert("TOK".to_string(), "old".to_string());
        materialize_mcp(&install, &s1);
        let got = crate::services::mcp_registry::get("p_srv").unwrap();
        assert_eq!(got["env"]["TOK"], "old");

        let mut s2 = std::collections::BTreeMap::new();
        s2.insert("TOK".to_string(), "new".to_string());
        let res = rematerialize_mcp(&install, &s2);
        assert!(res.added.contains(&"p_srv".to_string()));
        let got = crate::services::mcp_registry::get("p_srv").unwrap();
        assert_eq!(got["env"]["TOK"], "new");

        std::env::remove_var("FLEETIFY_HOME");
    }
}
