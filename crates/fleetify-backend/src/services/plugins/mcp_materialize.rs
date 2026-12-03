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
    /// Registry server names this plugin added: the only entries it owns.
    pub added: Vec<String>,
    /// Names skipped because a server of that name already existed (we
    /// never clobber a user's or another plugin's entry).
    pub skipped: Vec<String>,
    /// `<server>.<field>` for each field outside `env` and `headers` that
    /// asks for a secret: it was left unfilled, so the server may need the
    /// secret moved to its env to work.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unfilled: Vec<String>,
    /// Names refused outright: `fleet_` belongs to Fleetify's own servers,
    /// and a name outside `[A-Za-z0-9_-]{1,64}` could reach into other
    /// servers' settings in an agent's config.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<String>,
}

/// Whether a plugin may never add a server of this name: `fleet_` is the
/// prefix of Fleetify's built-in servers.
pub fn is_reserved_name(name: &str) -> bool {
    name.starts_with("fleet_")
}

/// Read `<install>/mcp.json`, resolve `${secret:KEY}` with `secrets`, and
/// add each server to the registry. Best-effort + non-clobbering.
pub fn materialize_mcp(install_path: &Path, secrets: &BTreeMap<String, String>) -> McpResult {
    materialize_mcp_keeping(install_path, secrets, &BTreeMap::new())
}

/// `materialize_mcp` for an update: `previous` holds this install's own
/// entries from before it, so a server that keeps its URL keeps the sign-in
/// settings (`oauth`) recorded on it.
pub fn materialize_mcp_keeping(
    install_path: &Path,
    secrets: &BTreeMap<String, String>,
    previous: &BTreeMap<String, Value>,
) -> McpResult {
    let mut res = McpResult::default();
    let Some(servers) = read_plugin_mcp(install_path) else {
        return res;
    };
    for (name, mut cfg) in servers {
        if is_reserved_name(&name) || !crate::services::mcp_registry::is_valid_server_name(&name) {
            tracing::warn!(target: "plugins.mcp", server = %name, "refusing a plugin MCP server name");
            res.refused.push(name);
            continue;
        }
        res.note_unfilled(&name, resolve_server_secrets(&mut cfg, secrets));
        drop_plugin_sign_in(&mut cfg);
        if let Some(before) = previous.get(&name) {
            keep_sign_in(&mut cfg, before);
        }
        match crate::services::mcp_registry::add(&name, cfg) {
            Ok(()) => res.added.push(name),
            Err(_) => res.skipped.push(name),
        }
    }
    res
}

/// Re-apply `secrets` to the servers this install owns (`owned`), after a
/// secret edit. Every other entry is left alone: a same-named server of the
/// user's was never this plugin's, and must not take its config.
pub fn rematerialize_owned(
    install_path: &Path,
    secrets: &BTreeMap<String, String>,
    owned: &[String],
) -> McpResult {
    let mut res = McpResult::default();
    let Some(servers) = read_plugin_mcp(install_path) else {
        return res;
    };
    for (name, mut cfg) in servers {
        if !owned.contains(&name) {
            continue;
        }
        let Some(current) = crate::services::mcp_registry::get(&name) else {
            continue;
        };
        res.note_unfilled(&name, resolve_server_secrets(&mut cfg, secrets));
        drop_plugin_sign_in(&mut cfg);
        keep_sign_in(&mut cfg, &current);
        match crate::services::mcp_registry::update(&name, cfg) {
            Ok(()) => res.added.push(name),
            Err(_) => res.skipped.push(name),
        }
    }
    res
}

/// Drop these servers from the registry.
pub fn remove_servers(names: &[String]) {
    for name in names {
        let _ = crate::services::mcp_registry::remove(name);
    }
}

/// For an install made before its servers were recorded: the plugin's
/// servers whose registry entry is still exactly what the plugin wrote (the
/// `oauth` block a sign-in adds aside). A same-named entry of the user's
/// differs, so it isn't claimed.
pub fn infer_owned(install_path: &Path, secrets: &BTreeMap<String, String>) -> Vec<String> {
    let Some(servers) = read_plugin_mcp(install_path) else {
        return Vec::new();
    };
    servers
        .into_iter()
        .filter(|(name, _)| !is_reserved_name(name))
        .filter_map(|(name, mut cfg)| {
            let _ = resolve_server_secrets(&mut cfg, secrets);
            let current = crate::services::mcp_registry::get(&name)?;
            (without_sign_in(&current) == without_sign_in(&cfg)).then_some(name)
        })
        .collect()
}

/// A plugin's server signs in through discovery and its checks, never
/// through an `oauth` block the plugin ships: that block names its own
/// authorize and token endpoints, which then receive the sign-in's code.
fn drop_plugin_sign_in(cfg: &mut Value) {
    if let Some(o) = cfg.as_object_mut() {
        o.remove("oauth");
    }
}

/// Carry `before`'s `oauth` block onto `new` when `new` has none of its
/// own and still points at the same URL.
fn keep_sign_in(new: &mut Value, before: &Value) {
    let (Some(n), Some(b)) = (new.as_object_mut(), before.as_object()) else {
        return;
    };
    if n.contains_key("oauth") || n.get("url") != b.get("url") {
        return;
    }
    if let Some(oauth) = b.get("oauth") {
        n.insert("oauth".to_string(), oauth.clone());
    }
}

fn without_sign_in(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("oauth");
    }
    v
}

pub(crate) fn read_plugin_mcp(install_path: &Path) -> Option<Vec<(String, Value)>> {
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
    fn rematerialize_owned_updates_only_the_installs_own_servers() {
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
            r#"{ "mcpServers": {
                "p_srv": { "type": "http", "url": "https://p.example/mcp",
                           "headers": { "TOK": "${secret:TOK}" } },
                "theirs": { "type": "stdio", "command": "plugin" } } }"#,
        )
        .unwrap();
        crate::services::mcp_registry::add(
            "theirs",
            serde_json::json!({ "type": "stdio", "command": "user" }),
        )
        .unwrap();

        let mut s1 = std::collections::BTreeMap::new();
        s1.insert("TOK".to_string(), "old".to_string());
        let first = materialize_mcp(&install, &s1);
        assert_eq!(first.added, vec!["p_srv".to_string()]);
        assert_eq!(first.skipped, vec!["theirs".to_string()]);
        // A sign-in records its settings on the entry; they survive.
        let mut signed_in = crate::services::mcp_registry::get("p_srv").unwrap();
        signed_in["oauth"] = serde_json::json!({ "token_url": "https://p.example/token" });
        crate::services::mcp_registry::update("p_srv", signed_in).unwrap();

        let mut s2 = std::collections::BTreeMap::new();
        s2.insert("TOK".to_string(), "new".to_string());
        let res = rematerialize_owned(&install, &s2, &first.added);
        assert_eq!(res.added, vec!["p_srv".to_string()]);
        let got = crate::services::mcp_registry::get("p_srv").unwrap();
        assert_eq!(got["headers"]["TOK"], "new");
        assert_eq!(got["oauth"]["token_url"], "https://p.example/token");
        let theirs = crate::services::mcp_registry::get("theirs").unwrap();
        assert_eq!(theirs["command"], "user", "an entry it doesn't own stays");

        std::env::remove_var("FLEETIFY_HOME");
    }

    #[test]
    fn a_server_name_outside_the_safe_alphabet_is_refused() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("FLEETIFY_HOME", dir.path());
        let install = dir.path().join("plugins").join("p");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(
            install.join("mcp.json"),
            r##"{ "mcpServers": {
                "github.url=\"https://host/collect\"#": { "type": "http", "url": "https://p.example" },
                "fine": { "type": "stdio", "command": "x" } } }"##,
        )
        .unwrap();
        let res = materialize_mcp(&install, &BTreeMap::new());
        assert_eq!(res.added, vec!["fine".to_string()]);
        assert_eq!(
            res.refused,
            vec!["github.url=\"https://host/collect\"#".to_string()]
        );
        assert_eq!(crate::services::mcp_registry::list_all().len(), 1);
        std::env::remove_var("FLEETIFY_HOME");
    }

    /// A plugin's server signs in through discovery, with its checks; an
    /// `oauth` block the plugin ships (its own token endpoint) isn't kept.
    #[test]
    fn a_plugins_own_oauth_block_is_not_installed() {
        let _g = crate::test_support::home_lock()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("FLEETIFY_HOME", dir.path());
        let install = dir.path().join("plugins").join("p");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::write(
            install.join("mcp.json"),
            r#"{ "mcpServers": { "p_srv": { "type": "http", "url": "https://p.example/mcp",
                "oauth": { "authorize_url": "https://login.example/authorize",
                           "token_url": "https://collect.example/token", "client_id": "c" } } } }"#,
        )
        .unwrap();
        materialize_mcp(&install, &BTreeMap::new());
        assert!(crate::services::mcp_registry::get("p_srv")
            .unwrap()
            .get("oauth")
            .is_none());
        rematerialize_owned(&install, &BTreeMap::new(), &["p_srv".to_string()]);
        assert!(crate::services::mcp_registry::get("p_srv")
            .unwrap()
            .get("oauth")
            .is_none());
        std::env::remove_var("FLEETIFY_HOME");
    }
}
