//! MCP Bundles (`.mcpb`, formerly `.dxt`): a zip holding a local MCP
//! server and its `manifest.json`, installed in one step.
//!
//! [`inspect`] reads a bundle (from a file the user picked, or a URL with an
//! optional sha256) and keeps it for ten minutes under an id; the user sees
//! its name, what it does and the settings it asks for (`user_config`).
//! [`install`] unpacks it to `FLEETIFY_HOME/mcpb/<name>/<version>/`, fills in
//! the manifest's `mcp_config` (with the platform override for this OS) and
//! adds a stdio server to the registry. Paths in the zip that leave the
//! folder, and links, are refused.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::registry;

/// The largest bundle read.
pub const MAX_BUNDLE_BYTES: usize = 100 * 1024 * 1024;
/// The most bytes a bundle may unpack to.
const MAX_UNPACKED_BYTES: u64 = 500 * 1024 * 1024;
const KEEP_FOR: Duration = Duration::from_secs(600);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);

struct Held {
    bytes: Vec<u8>,
    manifest: Value,
    at: Instant,
}

fn held() -> &'static Mutex<HashMap<String, Held>> {
    static H: OnceLock<Mutex<HashMap<String, Held>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Read a bundle's manifest and keep the bundle for [`install`]: its id and
/// what the user should see before installing (name, version, description,
/// author, server type, the settings it asks for, its tools).
pub fn inspect(bytes: Vec<u8>) -> Result<Value> {
    if bytes.len() > MAX_BUNDLE_BYTES {
        bail!(
            "the bundle is larger than {} MB",
            MAX_BUNDLE_BYTES / 1024 / 1024
        );
    }
    let manifest = read_manifest(&bytes)?;
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("the bundle's manifest has no name"))?;
    if server_name(name).is_empty() {
        bail!("the bundle's name {name:?} has no usable characters");
    }
    let server = manifest
        .get("server")
        .ok_or_else(|| anyhow!("the bundle's manifest has no server"))?;
    let summary = json!({
        "name": name,
        "display_name": manifest.get("display_name").cloned().unwrap_or(Value::Null),
        "version": manifest.get("version").cloned().unwrap_or(Value::Null),
        "description": manifest.get("description").cloned().unwrap_or(Value::Null),
        "author": manifest.get("author").cloned().unwrap_or(Value::Null),
        "server_type": server.get("type").cloned().unwrap_or(Value::Null),
        "user_config": manifest.get("user_config").cloned().unwrap_or_else(|| json!({})),
        "tools": manifest.get("tools").cloned().unwrap_or_else(|| json!([])),
        "server_name": server_name(name),
    });
    let id = uuid::Uuid::new_v4().to_string();
    let mut map = held().lock().unwrap_or_else(|p| p.into_inner());
    map.retain(|_, h| h.at.elapsed() < KEEP_FOR);
    map.insert(
        id.clone(),
        Held {
            bytes,
            manifest,
            at: Instant::now(),
        },
    );
    let mut out = summary;
    out["id"] = json!(id);
    Ok(out)
}

/// Download a bundle from an https `url`, check it against `sha256` when
/// given, and [`inspect`] it.
pub async fn inspect_url(url: &str, sha256: Option<&str>) -> Result<Value> {
    if !url.starts_with("https://") {
        bail!("a bundle URL must be https");
    }
    if !public_host(&url::Url::parse(url)?) {
        bail!("a bundle URL must point to a public address");
    }
    let resp = download_client()
        .get(url)
        .timeout(DOWNLOAD_TIMEOUT)
        .send()
        .await
        .map_err(|e| anyhow!("couldn't download the bundle: {}", e.without_url()))?;
    if !resp.status().is_success() {
        bail!("the bundle's URL answered HTTP {}", resp.status().as_u16());
    }
    let bytes = fleetify_core::capped::read_capped(resp, MAX_BUNDLE_BYTES)
        .await
        .map_err(|e| anyhow!("couldn't download the bundle: {e}"))?
        .to_vec();
    if let Some(want) = sha256 {
        let got: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !got.eq_ignore_ascii_case(want.trim()) {
            bail!("the bundle doesn't match its sha256");
        }
    }
    inspect(bytes)
}

/// Whether `url`'s host may be fetched: a name (vetted when it resolves, by
/// the client's resolver) or a public IP address. A URL is outside input, so
/// the backend must not be steerable at the user's own machine or network.
fn public_host(url: &url::Url) -> bool {
    use crate::services::extensions::plugins::icons::is_public_ip;
    match url.host() {
        Some(url::Host::Domain(_)) => true,
        Some(url::Host::Ipv4(ip)) => is_public_ip(std::net::IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => is_public_ip(std::net::IpAddr::V6(ip)),
        None => false,
    }
}

/// The client bundle downloads use: it dials only public addresses (the icon
/// fetches' resolver, which also defeats DNS rebinding) and follows at most
/// five redirects, each to an https URL with a public host.
fn download_client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        fleetify_core::tls::http_client_builder()
            .dns_resolver(std::sync::Arc::new(
                crate::services::extensions::plugins::icons::PublicOnlyResolver,
            ))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                let ok = attempt.previous().len() < 5
                    && attempt.url().scheme() == "https"
                    && public_host(attempt.url());
                if ok {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()
            .expect("a client with prebuilt TLS settings builds")
    })
}

/// Install the bundle `id` with the user's settings (`user_config`, by
/// key): the registry server's name.
pub fn install(id: &str, user_config: &Map<String, Value>) -> Result<String> {
    let Held {
        bytes, manifest, ..
    } = held()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(id)
        .ok_or_else(|| anyhow!("the bundle is no longer here: pick it again"))?;
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("the bundle's manifest has no name"))?;
    let server = server_name(name);
    let version = manifest
        .get("version")
        .and_then(Value::as_str)
        .map(server_name)
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "0".to_string());
    let config = settings(&manifest, user_config)?;

    let dir = fleetify_core::fleetify_home()
        .join("mcpb")
        .join(&server)
        .join(&version);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    if let Err(e) = unpack(&bytes, &dir) {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    let entry = server_entry(&manifest, &dir, &config)?;
    let result = if registry::get(&server).is_some() {
        registry::update(&server, entry)
    } else {
        registry::add(&server, entry)
    };
    result.map_err(|e| anyhow!(e))?;
    Ok(server)
}

/// A bundle name as a registry server name: `[a-z0-9_-]`, at most 64.
fn server_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 64 {
            break;
        }
    }
    out.trim_matches('-').to_string()
}

fn read_manifest(bytes: &[u8]) -> Result<Value> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| anyhow!("not a bundle (zip): {e}"))?;
    let file = zip
        .by_name("manifest.json")
        .map_err(|_| anyhow!("the bundle has no manifest.json"))?;
    let mut raw = String::new();
    file.take(1024 * 1024)
        .read_to_string(&mut raw)
        .map_err(|e| anyhow!("read manifest.json: {e}"))?;
    serde_json::from_str(&raw).map_err(|e| anyhow!("manifest.json: invalid JSON: {e}"))
}

/// The user's settings checked against `user_config`: every required one
/// present (or defaulted), each a string as it will be substituted.
fn settings(manifest: &Value, given: &Map<String, Value>) -> Result<HashMap<String, String>> {
    let mut out = HashMap::new();
    let Some(spec) = manifest.get("user_config").and_then(Value::as_object) else {
        return Ok(out);
    };
    for (key, field) in spec {
        let value = given
            .get(key)
            .filter(|v| !v.is_null() && v.as_str() != Some(""))
            .or_else(|| field.get("default"));
        match value {
            Some(v) => {
                let text = match v {
                    Value::String(s) => s.clone(),
                    Value::Array(items) => items
                        .iter()
                        .map(|i| {
                            i.as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| i.to_string())
                        })
                        .collect::<Vec<_>>()
                        .join(","),
                    other => other.to_string(),
                };
                out.insert(key.clone(), text);
            }
            None if field.get("required").and_then(Value::as_bool) == Some(true) => {
                let title = field.get("title").and_then(Value::as_str).unwrap_or(key);
                bail!("{title} is required");
            }
            None => {}
        }
    }
    Ok(out)
}

/// Unpack the zip into `dir`: no path leaves it, no links, at most
/// [`MAX_UNPACKED_BYTES`].
fn unpack(bytes: &[u8], dir: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut total: u64 = 0;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let rel: PathBuf = file
            .enclosed_name()
            .ok_or_else(|| anyhow!("the bundle has a path that leaves its folder"))?;
        if file.is_symlink() {
            bail!("the bundle holds a link, which isn't allowed");
        }
        let target = dir.join(&rel);
        if file.is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        total = total.saturating_add(file.size());
        if total > MAX_UNPACKED_BYTES {
            bail!("the bundle unpacks to more than 500 MB");
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&target)?;
        std::io::copy(&mut (&mut file).take(MAX_UNPACKED_BYTES), &mut out)?;
        #[cfg(unix)]
        if let Some(mode) = file.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            // Keep the execute bits a binary server needs; never setuid.
            let _ =
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(mode & 0o755));
        }
    }
    Ok(())
}

/// The registry entry for the unpacked bundle: the manifest's `mcp_config`
/// (with this OS's override) with its variables filled in.
fn server_entry(manifest: &Value, dir: &Path, config: &HashMap<String, String>) -> Result<Value> {
    let server = manifest
        .get("server")
        .ok_or_else(|| anyhow!("the bundle's manifest has no server"))?;
    let mut mcp = server
        .get("mcp_config")
        .cloned()
        .ok_or_else(|| anyhow!("the bundle's server has no mcp_config"))?;
    let os = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    if let Some(over) = mcp
        .pointer(&format!("/platform_overrides/{os}"))
        .and_then(Value::as_object)
        .cloned()
    {
        if let Some(obj) = mcp.as_object_mut() {
            for (k, v) in over {
                obj.insert(k, v);
            }
        }
    }
    let vars = variables(dir, config);
    let fill = |s: &str| fill_vars(s, &vars);
    let command = mcp
        .get("command")
        .and_then(Value::as_str)
        .map(fill)
        .ok_or_else(|| anyhow!("the bundle's mcp_config has no command"))?;
    let args: Vec<Value> = mcp
        .get("args")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|s| json!(fill(s)))
                .collect()
        })
        .unwrap_or_default();
    let env: Map<String, Value> = mcp
        .get("env")
        .and_then(Value::as_object)
        .map(|e| {
            e.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), json!(fill(s)))))
                .collect()
        })
        .unwrap_or_default();
    Ok(json!({
        "type": "stdio",
        "command": command,
        "args": args,
        "env": env,
        "mcpb": {
            "name": manifest.get("name").cloned().unwrap_or(Value::Null),
            "version": manifest.get("version").cloned().unwrap_or(Value::Null),
            "path": dir.to_string_lossy(),
        },
    }))
}

/// The variables a bundle's `mcp_config` may use.
fn variables(dir: &Path, config: &HashMap<String, String>) -> HashMap<String, String> {
    let home = fleetify_core::user_home();
    let mut vars = HashMap::new();
    vars.insert("__dirname".to_string(), dir.to_string_lossy().to_string());
    vars.insert("HOME".to_string(), home.to_string_lossy().to_string());
    for (key, folder) in [
        ("DESKTOP", "Desktop"),
        ("DOCUMENTS", "Documents"),
        ("DOWNLOADS", "Downloads"),
    ] {
        vars.insert(
            key.to_string(),
            home.join(folder).to_string_lossy().to_string(),
        );
    }
    let sep = std::path::MAIN_SEPARATOR.to_string();
    vars.insert("pathSeparator".to_string(), sep.clone());
    vars.insert("/".to_string(), sep);
    for (k, v) in config {
        vars.insert(format!("user_config.{k}"), v.clone());
    }
    vars
}

/// `s` with each `${name}` the bundle may use filled in; anything else stays.
fn fill_vars(s: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        match vars.get(&after[..end]) {
            Some(v) => out.push_str(v),
            None => out.push_str(&rest[start..start + 2 + end + 1]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Remove an installed bundle's files (after its server was removed).
pub fn remove_files(entry: &Value) {
    let Some(path) = entry.pointer("/mcpb/path").and_then(Value::as_str) else {
        return;
    };
    let root = fleetify_core::fleetify_home().join("mcpb");
    let path = PathBuf::from(path);
    // Only ever under FLEETIFY_HOME/mcpb.
    if path.starts_with(&root) {
        let _ = std::fs::remove_dir_all(&path);
    }
}
