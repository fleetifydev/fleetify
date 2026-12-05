//! Faithful port of `app/routers/ssh.py`. SSH connection probe +
//! remote directory browse, used by the new-session toolbar's Remote
//! tab. Wraps the system `ssh` binary with BatchMode/ConnectTimeout/
//! StrictHostKeyChecking=accept-new so first contact registers a key
//! without an interactive prompt.

use std::path::{Path, PathBuf};

use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::routers::{ApiError, AppState};

// Field-validation regexes — pin out characters that could be
// interpreted as ssh option flags or shell metacharacters. None of the
// three may start with `-`: ssh would read `-J…@host` or `-F…` as an
// option, not as the user or the key it was meant to be.
fn host_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._:-]*$").expect("host_re"))
}
fn user_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9._][A-Za-z0-9._-]*$").expect("user_re"))
}
fn ident_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9/_.~][A-Za-z0-9/_.~-]*$").expect("ident_re"))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/ssh/known-hosts", get(known_hosts))
        .route("/ssh/test", post(test_target))
        .route("/ssh/list-dir", post(list_dir))
}

#[derive(Deserialize, Debug, Clone)]
struct SshTarget {
    host: String,
    user: String,
    #[serde(default = "default_port")]
    port: u16,
    #[serde(default)]
    identity_file: Option<String>,
}
fn default_port() -> u16 {
    22
}

#[derive(Deserialize, Debug)]
struct ListDirReq {
    #[serde(flatten)]
    target: SshTarget,
    #[serde(default = "default_path")]
    path: String,
}
fn default_path() -> String {
    ".".into()
}

fn validate(target: &SshTarget) -> Result<(), ApiError> {
    if target.host.is_empty() || target.host.len() > 253 || !host_re().is_match(&target.host) {
        return Err(ApiError::BadRequest("invalid host".into()));
    }
    if target.user.is_empty() || target.user.len() > 64 || !user_re().is_match(&target.user) {
        return Err(ApiError::BadRequest("invalid user".into()));
    }
    if target.port == 0 {
        return Err(ApiError::BadRequest("invalid port".into()));
    }
    if let Some(idf) = target.identity_file.as_deref() {
        if idf.len() > 512 || !ident_re().is_match(idf) {
            return Err(ApiError::BadRequest("invalid identity_file".into()));
        }
    }
    Ok(())
}

fn home() -> PathBuf {
    PathBuf::from(
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".into()),
    )
}

/// `home` is the directory a leading `~` in the identity file stands for;
/// callers pass `home()`.
fn build_ssh_args(t: &SshTarget, home: &Path) -> Vec<String> {
    let mut args = vec![
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        "ConnectTimeout=5".into(),
        "-o".into(),
        "StrictHostKeyChecking=accept-new".into(),
        "-p".into(),
        t.port.to_string(),
    ];
    if let Some(idf) = t.identity_file.as_deref().filter(|s| !s.is_empty()) {
        // Expand ~ so the user can paste "~/.ssh/id_ed25519" without
        // the shell interpreting it.
        let expanded = if let Some(rest) = idf.strip_prefix("~/") {
            home.join(rest).to_string_lossy().into_owned()
        } else if idf == "~" {
            home.to_string_lossy().into_owned()
        } else {
            idf.to_string()
        };
        args.push("-i".into());
        args.push(expanded);
    }
    // `--` ends ssh's options, so the destination is never read as one.
    // Callers append the remote command after it.
    args.push("--".into());
    args.push(format!("{}@{}", t.user, t.host));
    args
}

/// Run a subprocess capturing stdout/stderr. Returns `(rc, out, err)`.
/// `timeout_secs` defaults to 8s; on timeout returns 124, "",
/// "Timed out while contacting the host." (faithful with Python).
async fn run_ssh_cmd(cmd: &[String], timeout_secs: u64) -> (i32, String, String) {
    let child = match fleetify_core::process::tokio_command("ssh")
        .args(cmd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // Killed when the timeout drops it: left running, every timed-out
        // call (a poll against a hung daemon or host) stayed behind.
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return (-1, String::new(), format!("spawn ssh failed: {e}")),
    };
    let wait = tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs),
        child.wait_with_output(),
    )
    .await;
    match wait {
        Err(_) => (
            124,
            String::new(),
            "Timed out while contacting the host.".into(),
        ),
        Ok(Err(e)) => (-1, String::new(), e.to_string()),
        Ok(Ok(o)) => (
            o.status.code().unwrap_or(0),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
    }
}

async fn known_hosts() -> Json<Value> {
    let cfg = home().join(".ssh").join("config");
    if !cfg.is_file() {
        return Json(json!({ "hosts": [] }));
    }
    let text = match std::fs::read_to_string(&cfg) {
        Ok(t) => t,
        Err(_) => return Json(json!({ "hosts": [] })),
    };
    Json(json!({ "hosts": parse_ssh_config(&text) }))
}

/// Parse a subset of `~/.ssh/config` into Fleet's host shape.
/// Only Host/HostName/User/Port/IdentityFile keys are surfaced;
/// wildcards / pattern lists / Match blocks are ignored.
fn parse_ssh_config(text: &str) -> Vec<Value> {
    #[derive(Default)]
    struct Block {
        alias: String,
        host: String,
        user: String,
        port: u16,
        identity_file: Option<String>,
    }
    let mut blocks: Vec<Block> = Vec::new();
    let mut current: Option<Block> = None;
    let flush = |out: &mut Vec<Block>, b: Option<Block>| {
        if let Some(mut b) = b {
            if !b.user.is_empty() {
                // No HostName declared → fall back to alias so the
                // user's saved alias still resolves via their own ssh.
                if b.host.is_empty() {
                    b.host = b.alias.clone();
                }
                if !b.host.is_empty() {
                    out.push(b);
                }
            }
        }
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // `Key value` or `Key=value` (ssh_config allows either).
        let Some((key, value)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        let key = key.to_lowercase();
        let value = value.trim_start();
        let value = value.strip_prefix('=').unwrap_or(value).trim();
        if key == "match" {
            // A Match block ends the Host block before it. Not treated as
            // one, its settings (often `User root` for some pattern)
            // overwrote the preceding host's.
            flush(&mut blocks, current.take());
            continue;
        }
        if key == "host" {
            flush(&mut blocks, current.take());
            // Skip wildcards / pattern lists.
            if value.chars().any(|c| c == '*' || c == '?') || value.contains(' ') {
                current = None;
                continue;
            }
            current = Some(Block {
                alias: value.to_string(),
                port: 22,
                ..Default::default()
            });
            continue;
        }
        let Some(b) = current.as_mut() else { continue };
        match key.as_str() {
            "hostname" => b.host = value.to_string(),
            "user" => b.user = value.to_string(),
            "port" => {
                if let Ok(p) = value.parse::<u16>() {
                    b.port = p;
                }
            }
            "identityfile" => {
                let v = value.trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    b.identity_file = Some(v.to_string());
                }
            }
            _ => {}
        }
    }
    flush(&mut blocks, current.take());
    blocks
        .into_iter()
        .map(|b| {
            json!({
                "label": if b.alias.is_empty() { &b.host } else { &b.alias },
                "host": b.host,
                "user": b.user,
                "port": b.port,
                "identity_file": b.identity_file,
            })
        })
        .collect()
}

async fn test_target(Json(t): Json<SshTarget>) -> Result<Json<Value>, ApiError> {
    validate(&t)?;
    let mut cmd = build_ssh_args(&t, &home());
    cmd.push("echo".into());
    cmd.push("ok".into());
    let (rc, out, err) = run_ssh_cmd(&cmd, 8).await;
    if rc == 0 && out.trim() == "ok" {
        return Ok(Json(json!({ "ok": true })));
    }
    let short = last_line(&err).unwrap_or_else(|| format!("ssh exited with code {rc}"));
    Ok(Json(json!({ "ok": false, "error": short })))
}

async fn list_dir(Json(req): Json<ListDirReq>) -> Result<Json<Value>, ApiError> {
    validate(&req.target)?;
    let remote_path = if req.path.is_empty() {
        ".".to_string()
    } else {
        req.path.clone()
    };
    // Tilde expansion is shell-side (the remote shell needs to do it).
    // Quote any user-supplied suffix so spaces / weird chars don't
    // break the round-trip.
    let cd_target = if remote_path == "~" {
        "$HOME".to_string()
    } else if let Some(rest) = remote_path.strip_prefix("~/") {
        format!("$HOME/{}", sh_quote(rest))
    } else {
        sh_quote(&remote_path)
    };
    let mut cmd = build_ssh_args(&req.target, &home());
    cmd.push(remote_list_command(&cd_target));
    let (rc, out, err) = run_ssh_cmd(&cmd, 10).await;
    if rc != 0 {
        let short = last_line(&err).unwrap_or_else(|| format!("ssh exited with code {rc}"));
        return Err(ApiError::BadRequest(short));
    }
    let entries = super::parse_dir_listing(&out);
    Ok(Json(json!({ "path": remote_path, "entries": entries })))
}

/// The remote command that lists `cd_target` (already shell-quoted). ssh
/// joins the remote argv with spaces and the remote login shell parses
/// the result again, so `sh`, `-c`, script as three arguments ran just
/// `sh -c cd` and then the loop in the login folder: every path listed
/// the home directory. This is one string, quoted for that second parse.
fn remote_list_command(cd_target: &str) -> String {
    format!("sh -c {}", sh_quote(&super::list_dir_script(cd_target)))
}

/// POSIX-style single-quote shell quoter. Wraps `value` in `'…'` and
/// escapes embedded single quotes via the classic `'\''` trick.
fn sh_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".into();
    }
    let escaped = value.replace('\'', r"'\''");
    format!("'{escaped}'")
}

fn last_line(text: &str) -> Option<String> {
    text.trim()
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
}

#[cfg(test)]
mod tests;
