//! MCP server secrets store. Backs OAuth credentials with an atomic
//! JSON file at `FLEETIFY_HOME/mcp_secrets.json`, mirroring
//! `mcp_registry.rs` exactly. Tokens survive restarts and never cross
//! IPC to the renderer — `routers/mcp` reads them via this module
//! before materialising the MCP server config for spawn-time.
//!
//! The public `get`/`set`/`delete`/`list` signatures are unchanged, so
//! all callers (`spawn_config::splice_oauth`/`splice_for_probe`,
//! `auth::callback`, `auth_signout`) are untouched.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

const FILE: &str = "mcp_secrets.json";

fn secrets_path() -> PathBuf {
    fleetify_core::fleetify_home().join(FILE)
}

/// Where a stored sign-in may be used: the server it was issued for and the
/// token endpoint that issued it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SecretBinding {
    /// The origin (`scheme://host[:port]`) of the server's URL.
    pub server_origin: String,
    /// The token endpoint the refresh token may be sent to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct McpSecret {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
    /// `None` for a secret stored before secrets were bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<SecretBinding>,
    #[serde(default, flatten)]
    pub extra: HashMap<String, Value>,
}

impl SecretBinding {
    /// The binding for a server config: its URL's origin and its
    /// `oauth.token_url`. `None` when it has no URL with an origin.
    pub fn for_config(cfg: &Value) -> Option<Self> {
        Some(Self {
            server_origin: origin_of(cfg.get("url")?.as_str()?)?,
            token_url: cfg
                .pointer("/oauth/token_url")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        })
    }
}

/// `scheme://host[:port]` of a URL, with the default port left out.
pub fn origin_of(url: &str) -> Option<String> {
    match url::Url::parse(url).ok()?.origin() {
        o @ url::Origin::Tuple(..) => Some(o.ascii_serialization()),
        url::Origin::Opaque(_) => None,
    }
}

impl McpSecret {
    /// Whether the access token may be sent to a server at `server_url`:
    /// only to the origin it was issued for. A secret without a binding is
    /// never sent.
    pub fn may_send_to(&self, server_url: Option<&str>) -> bool {
        let Some(b) = &self.binding else {
            return false;
        };
        server_url.and_then(origin_of).as_deref() == Some(b.server_origin.as_str())
    }

    /// Whether the refresh token may be sent to `token_url` for the server
    /// at `server_url`: only to the endpoint that issued it, for that server.
    pub fn may_refresh_at(&self, server_url: Option<&str>, token_url: &str) -> bool {
        self.may_send_to(server_url)
            && self.binding.as_ref().and_then(|b| b.token_url.as_deref()) == Some(token_url)
    }
}

/// Startup migration for secrets stored before secrets were bound: each is
/// bound once to the server its name points at now, so existing sign-ins
/// keep working. A secret whose server is gone stays unbound and is never
/// sent; signing in again stores a bound one. So does one under a name a
/// plugin owns (`plugin_owned`): that entry may be the plugin's version,
/// so the user signs in again, through the checked flow.
pub fn bind_unbound(
    registry: &BTreeMap<String, Value>,
    plugin_owned: &std::collections::BTreeSet<String>,
) {
    let res = modify(|store| {
        let mut changed = false;
        for (name, secret) in store.iter_mut() {
            if secret.binding.is_some() || plugin_owned.contains(name) {
                continue;
            }
            if let Some(b) = registry.get(name).and_then(SecretBinding::for_config) {
                secret.binding = Some(b);
                changed = true;
            }
        }
        changed
    });
    if let Err(e) = res {
        tracing::warn!(error = %e, "binding stored MCP sign-ins to their servers failed");
    }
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
    match crate::services::fs::atomic_file::read_existing(&p)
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
    crate::services::fs::atomic_file::write(
        &secrets_path(),
        body.as_bytes(),
        crate::services::fs::atomic_file::Access::Private,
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
mod tests;
