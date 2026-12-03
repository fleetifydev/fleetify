//! Antigravity CLI (`agy`) helpers.
//!
//! Sessions run on the generic ACP bridge (`agy acp`, profile
//! `antigravity-cli` in [`super::acp_agent`]). That streams the reply, sends
//! every approval agy asks for to Fleet's permission dialog, and offers the
//! models agy lists. The earlier bridge drove `agy -p`, which can't ask: agy
//! refused the first command that needed an approval and cancelled the whole
//! turn, so Request review sessions answered nothing.
//!
//! What stays here is agy-specific: finding the binary, trusting a session's
//! folder before agy starts there, and undoing the MCP config changes the
//! `-p` bridge could leave behind.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::services::plugins::atomic_file;
use fleetify_core::user_home;

/// Resolve the `agy` binary: PATH first, then where the official installers
/// put it without updating a running GUI's PATH (`~/.local/bin/agy` from
/// install.sh, `%LOCALAPPDATA%\agy\bin\agy.exe` from install.ps1). Shared
/// with the Settings scan, so detection and spawn agree.
pub fn resolve_agy_bin() -> Option<String> {
    if let Ok(p) = which::which("agy") {
        return Some(p.to_string_lossy().into_owned());
    }
    let candidate = if cfg!(windows) {
        std::env::var("LOCALAPPDATA")
            .ok()
            .map(|d| PathBuf::from(d).join("agy").join("bin").join("agy.exe"))
    } else {
        Some(user_home().join(".local").join("bin").join("agy"))
    };
    candidate
        .filter(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// `path` in this OS's separators. agy compares its working directory with
/// its `trustedWorkspaces` entries as plain strings, always in native form,
/// while Fleetify's worktree paths can arrive mixed (`C:/proj\.fleetify-
/// worktrees\<sid>`) on Windows.
fn normalize_path(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_string()
    }
}

/// Add `cwd` to agy's `trustedWorkspaces`, in
/// `<home>/.gemini/antigravity-cli/settings.json`, before agy starts there:
/// agy won't work in a folder the user never trusted, and a new session
/// worktree is one. Idempotent. Failures are logged: agy may still run, if
/// the user trusted the folder in agy itself.
pub(crate) fn trust_workspace(home: &Path, cwd: &str) {
    let path = normalize_path(cwd);
    let settings_path = home
        .join(".gemini")
        .join("antigravity-cli")
        .join("settings.json");
    let Ok(raw) = std::fs::read_to_string(&settings_path) else {
        tracing::warn!(
            "agy settings.json unreadable at {:?}; can't auto-trust workspace",
            settings_path
        );
        return;
    };
    let mut cfg: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("agy settings.json invalid JSON: {e}; skipping trust update");
            return;
        }
    };
    let Some(obj) = cfg.as_object_mut() else {
        return;
    };
    let Some(arr) = obj
        .entry("trustedWorkspaces".to_string())
        .or_insert_with(|| Value::Array(vec![]))
        .as_array_mut()
    else {
        return;
    };
    // Case-insensitive on Windows, exact elsewhere.
    let already = arr.iter().any(|v| match v.as_str() {
        Some(s) if cfg!(windows) => s.eq_ignore_ascii_case(&path),
        Some(s) => s == path,
        None => false,
    });
    if already {
        return;
    }
    arr.push(Value::String(path.clone()));
    if let Ok(s) = serde_json::to_string_pretty(&cfg) {
        if let Err(e) = std::fs::write(&settings_path, s) {
            tracing::warn!("agy settings.json write failed: {e}");
        } else {
            tracing::info!(workspace = %path, "added workspace to agy trustedWorkspaces");
        }
    }
}

/// Delete the empty conversation a model-list probe's `session/new` saved:
/// agy keeps it on disk, and `session/close` leaves it there (agy 1.5.23,
/// checked 2026-12-03), so the user's agy history would fill with untitled
/// entries. Best effort.
pub(crate) async fn forget_probe_conversation(bin: &str, conversation_id: &str) {
    // An id agy itself returned; checked so it can't pass as a flag.
    if uuid::Uuid::parse_str(conversation_id).is_err() {
        return;
    }
    let mut cmd = fleetify_core::process::tokio_command(bin);
    cmd.args(["conversations", "clean", "--yes", conversation_id])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    super::apply_clean_path(&mut cmd);
    match tokio::time::timeout(std::time::Duration::from_secs(15), cmd.status()).await {
        Ok(Ok(status)) if status.success() => {}
        Ok(Ok(status)) => {
            tracing::debug!(%status, "agy: couldn't delete the model probe's conversation")
        }
        Ok(Err(e)) => tracing::debug!("agy: couldn't run `conversations clean`: {e}"),
        Err(_) => tracing::debug!("agy: `conversations clean` timed out"),
    }
}

/// What one turn of the earlier `agy -p` bridge changed in agy's global MCP
/// config: `added` keys it created, and `restored` values it overwrote. Each
/// turn recorded its change in a ledger and undid it at turn end. A turn that
/// never got there (the app crashed or was killed) left Fleet's entries,
/// which carry the internal secret, in the user's agy config.
#[derive(serde::Deserialize)]
struct McpInstall {
    /// The config file it changed.
    config: PathBuf,
    added: Vec<String>,
    restored: Vec<(String, Value)>,
}

/// The ledger the `-p` bridge kept its undone changes in.
fn pending_mcp_ledger() -> PathBuf {
    fleetify_core::fleetify_home().join("agy-mcp-pending.json")
}

fn read_ledger(ledger: &Path) -> Vec<McpInstall> {
    std::fs::read_to_string(ledger)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Put `install`'s config back the way it was: the keys it added removed,
/// the values it replaced restored. Written private, in one step.
fn undo_install(install: &McpInstall) {
    let Ok(raw) = std::fs::read_to_string(&install.config) else {
        return;
    };
    let Ok(mut doc) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    if let Some(servers) = doc.get_mut("mcpServers").and_then(|m| m.as_object_mut()) {
        for k in &install.added {
            servers.remove(k);
        }
        for (k, v) in &install.restored {
            servers.insert(k.clone(), v.clone());
        }
    }
    if let Ok(s) = serde_json::to_string_pretty(&doc) {
        if let Err(e) =
            atomic_file::write(&install.config, s.as_bytes(), atomic_file::Access::Private)
        {
            tracing::warn!("agy MCP: restore {:?} failed: {e}", install.config);
        }
    }
}

/// Undo what `-p` bridge turns wrote into agy's MCP config and never
/// removed. Run once at startup; a no-op once the ledger is gone.
pub fn sweep_stale_fleet_mcp() {
    let ledger = pending_mcp_ledger();
    let stale = read_ledger(&ledger);
    // Newest first: an install that took over a name an earlier one added
    // puts that earlier value back, which the earlier undo then removes.
    for install in stale.iter().rev() {
        undo_install(install);
    }
    if let Err(e) = std::fs::remove_file(&ledger) {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!("agy MCP: couldn't remove {:?}: {e}", ledger);
        }
    }
    if !stale.is_empty() {
        tracing::info!(
            count = stale.len(),
            "agy MCP: undid config changes from turns that never cleaned up"
        );
    }
}
