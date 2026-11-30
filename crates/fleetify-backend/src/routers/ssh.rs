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
// Field-validation regexes, shared with saved remote connections.
use crate::services::remote::model::{host_re, ident_re, user_re};
use crate::services::remote::ssh_cmd::sh_quote;
use crate::services::remote::ssh_config::parse_ssh_config;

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
    Json(json!({ "hosts": known_hosts_json(&text) }))
}

/// The hosts of an ssh config in this tab's shape: blocks with a `User`,
/// the alias standing in for a missing `HostName`, port 22 when unset.
fn known_hosts_json(text: &str) -> Vec<Value> {
    parse_ssh_config(text)
        .into_iter()
        .filter_map(|h| {
            let user = h.user?;
            let host = h.host.unwrap_or_else(|| h.alias.clone());
            Some(json!({
                "label": h.alias,
                "host": host,
                "user": user,
                "port": h.port.unwrap_or(22),
                "identity_file": h.identity_file,
            }))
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

fn last_line(text: &str) -> Option<String> {
    text.trim()
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_hosts_fall_back_to_the_alias_and_skip_blocks_without_a_user() {
        let cfg = "Host my-prod-box\n    User loseu\n    Port 2222\nHost bare\n";
        let parsed = known_hosts_json(cfg);
        assert_eq!(parsed.len(), 1);
        // No HostName declared → host falls back to the alias.
        assert_eq!(parsed[0]["host"], "my-prod-box");
        assert_eq!(parsed[0]["user"], "loseu");
        assert_eq!(parsed[0]["port"], 2222);
    }

    #[test]
    fn validate_rejects_leading_dash_host_and_shell_chars() {
        let bad = SshTarget {
            host: "-oProxyCommand=bad".into(),
            user: "u".into(),
            port: 22,
            identity_file: None,
        };
        assert!(validate(&bad).is_err());
        let bad2 = SshTarget {
            host: "good".into(),
            user: "u".into(),
            port: 22,
            identity_file: Some("/etc/key; rm -rf /".into()),
        };
        assert!(validate(&bad2).is_err());
    }

    #[test]
    fn build_ssh_args_expands_tilde_in_identity_file() {
        // The home is passed in, not read from USERPROFILE / HOME, which
        // other tests point at temp dirs. It has a `~` of its own, like a
        // Windows 8.3 short name (the CI runner's is `RUNNER~1`): only a
        // leading `~` stands for the home.
        let home = if cfg!(windows) {
            PathBuf::from(r"C:\Users\RUNNER~1")
        } else {
            PathBuf::from("/home/RUNNER~1")
        };
        let identity_arg = |identity_file: &str| {
            let t = SshTarget {
                host: "h".into(),
                user: "u".into(),
                port: 22,
                identity_file: Some(identity_file.into()),
            };
            let args = build_ssh_args(&t, &home);
            let idx = args.iter().position(|a| a == "-i").unwrap();
            args[idx + 1].clone()
        };
        // -i argument is the home-expanded path, not the literal "~".
        assert_eq!(
            identity_arg("~/.ssh/id_ed25519"),
            home.join(".ssh/id_ed25519").to_string_lossy()
        );
        assert_eq!(identity_arg("~"), home.to_string_lossy());
        // A `~` anywhere else is part of the path and stays as written.
        assert_eq!(identity_arg("keys/RUNNER~1/id"), "keys/RUNNER~1/id");
    }

    /// Runs the command the way the remote login shell would, from
    /// another folder, against a folder with awkward names.
    #[cfg(unix)]
    #[test]
    fn the_remote_listing_lists_the_asked_folder_with_whole_names() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("my project");
        std::fs::create_dir_all(target.join("sub dir")).unwrap();
        std::fs::write(target.join("a b.txt"), "hi").unwrap();
        std::fs::write(target.join(".hidden"), "").unwrap();
        std::fs::write(target.join("it's.md"), "").unwrap();
        let cmd = remote_list_command(&sh_quote(&target.to_string_lossy()));
        let out = fleetify_core::process::command("sh")
            .arg("-c")
            .arg(&cmd)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let entries = super::super::parse_dir_listing(&String::from_utf8_lossy(&out.stdout));
        let names: Vec<&str> = entries
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["sub dir", ".hidden", "a b.txt", "it's.md"]);
        assert_eq!(entries[0]["type"], "folder");
        assert_eq!(entries[2]["type"], "file");
        assert_eq!(entries[2]["size"], 2);

        let missing = remote_list_command(&sh_quote("/no/such/folder"));
        let status = fleetify_core::process::command("sh")
            .arg("-c")
            .arg(&missing)
            .status()
            .unwrap();
        assert!(
            !status.success(),
            "a missing folder is an error, not an empty list"
        );
    }

    #[test]
    fn last_line_returns_last_nonempty_trimmed() {
        let txt = "first\nsecond\n\n  \n";
        assert_eq!(last_line(txt).as_deref(), Some("second"));
        assert!(last_line("").is_none());
    }
}
