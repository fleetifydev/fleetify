//! Options of an MCP server's config beyond how to reach it:
//!
//! - `disabled: true` keeps the server out of every session without
//!   removing it.
//! - `autoApprove: ["tool", …]` runs those tools of the server without
//!   asking the user.
//! - `${VAR}` in a `headers` or `env` value is replaced with the
//!   environment variable `VAR` (left as written when it isn't set).
//! - `headersHelper: "<command>"` runs a command whose output, a JSON
//!   object of strings, is added to the server's headers (short-lived
//!   tokens). The gateway runs it when it sends a request, and keeps the
//!   answer for five minutes.
//!
//! The last two read the user's environment or run a command, so only a
//! server the user added gets them; a plugin's server never does.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use super::registry;

const HELPER_TIMEOUT: Duration = Duration::from_secs(10);
const HELPER_TTL: Duration = Duration::from_secs(300);

/// Whether the server is turned off.
pub fn is_disabled(cfg: &Value) -> bool {
    cfg.get("disabled").and_then(Value::as_bool) == Some(true)
}

/// Whether the user added the server (no plugin owns it).
fn user_added(name: &str) -> bool {
    !crate::services::extensions::plugins::state::is_plugin_owned(name)
}

/// Whether the user set the server `server`'s tool `tool` to run without
/// asking.
pub fn auto_approves(server: &str, tool: &str) -> bool {
    registry::get(server)
        .and_then(|c| c.get("autoApprove").and_then(Value::as_array).cloned())
        .is_some_and(|tools| tools.iter().any(|t| t.as_str() == Some(tool)))
}

/// Replace `${VAR}` in the string values of `cfg`'s `headers` and `env`
/// with the environment, for a server the user added.
pub fn expand_env(name: &str, cfg: &mut Value) {
    if !user_added(name) {
        return;
    }
    for field in ["headers", "env"] {
        let Some(obj) = cfg.get_mut(field).and_then(Value::as_object_mut) else {
            continue;
        };
        for value in obj.values_mut() {
            if let Some(s) = value.as_str() {
                let expanded = expand(s, |var| std::env::var(var).ok());
                if expanded != s {
                    *value = Value::String(expanded);
                }
            }
        }
    }
}

/// `s` with each `${NAME}` (`NAME` = `[A-Za-z_][A-Za-z0-9_]*`) replaced by
/// `lookup(NAME)`; anything else, and a name `lookup` doesn't know, stays as
/// written (so `${secret:KEY}` is untouched).
fn expand(s: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        let valid = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        match valid.then(|| lookup(name)).flatten() {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[start..start + 2 + end + 1]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

type HelperCache = Mutex<HashMap<(String, String), (Instant, Map<String, Value>)>>;

fn helper_cache() -> &'static HelperCache {
    static C: OnceLock<HelperCache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The headers the server's `headersHelper` gives, for a server the user
/// added: from the cache while fresh, else from running the command. `None`
/// when there is no helper or it failed (logged, without its output).
pub async fn helper_headers(name: &str, cfg: &Value) -> Option<Map<String, Value>> {
    if !user_added(name) {
        return None;
    }
    let command = cfg.get("headersHelper")?.as_str()?.trim().to_string();
    if command.is_empty() {
        return None;
    }
    let key = (name.to_string(), command.clone());
    if let Some((at, headers)) = helper_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&key)
    {
        if at.elapsed() < HELPER_TTL {
            return Some(headers.clone());
        }
    }
    let mut cmd = if cfg!(windows) {
        let mut c = fleetify_core::process::tokio_command("cmd");
        c.args(["/C", &command]);
        c
    } else {
        let mut c = fleetify_core::process::tokio_command("sh");
        c.args(["-c", &command]);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    cmd.current_dir(fleetify_core::user_home());
    let output = match tokio::time::timeout(HELPER_TIMEOUT, cmd.output()).await {
        Ok(Ok(out)) if out.status.success() => out,
        Ok(Ok(out)) => {
            tracing::warn!(target: "mcp_options", server = name, code = ?out.status.code(), "headersHelper failed");
            return None;
        }
        Ok(Err(e)) => {
            tracing::warn!(target: "mcp_options", server = name, error = %e, "headersHelper didn't start");
            return None;
        }
        Err(_) => {
            tracing::warn!(target: "mcp_options", server = name, "headersHelper took too long");
            return None;
        }
    };
    let headers: Map<String, Value> = match serde_json::from_slice::<Value>(&output.stdout) {
        Ok(Value::Object(obj)) => obj.into_iter().filter(|(_, v)| v.is_string()).collect(),
        _ => {
            tracing::warn!(target: "mcp_options", server = name, "headersHelper's output isn't a JSON object");
            return None;
        }
    };
    helper_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(key, (Instant::now(), headers.clone()));
    Some(headers)
}
