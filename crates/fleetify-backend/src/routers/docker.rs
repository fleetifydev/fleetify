//! Faithful port of `app/routers/docker.py`. Wraps the local `docker`
//! CLI so the Docker tab in the new-session toolbar can probe daemon
//! health, list running containers, and browse a container's
//! filesystem — same shape as the SSH router.
//!
//! Agent execution inside the container is no longer a follow-up: see
//! `services::exec_target` for the `docker exec` argv and
//! `bridges::claude` for the spawn path. `probe_agent` here is what tells
//! the picker whether the CLI is actually installed in the target.

use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::routers::{ApiError, AppState};
use crate::services::execution::container::docker_cli::{
    agent_name_ok, container_id_re, docker_path, probe_script, run_docker, sh_quote,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/docker/status", get(status))
        .route("/docker/containers", get(containers))
        .route("/docker/images", get(images))
        .route("/docker/compose-scaffold", post(compose_scaffold))
        .route("/docker/list-dir", post(list_dir))
        .route("/docker/probe-agent", post(probe_agent))
}

#[derive(Deserialize)]
struct ListDirReq {
    container_id: String,
    #[serde(default = "default_path")]
    path: String,
}
fn default_path() -> String {
    "/".into()
}

async fn status() -> Json<Value> {
    if docker_path().is_none() {
        return Json(json!({ "installed": false, "running": false, "error": null }));
    }
    let (rc, _out, err) = run_docker(&["info"], 4).await;
    if rc != 0 {
        let short = last_line(&err).unwrap_or_else(|| "Docker daemon is not reachable".into());
        return Json(json!({ "installed": true, "running": false, "error": short }));
    }
    Json(json!({ "installed": true, "running": true, "error": null }))
}

async fn containers() -> Result<Json<Value>, ApiError> {
    if docker_path().is_none() {
        return Err(ApiError::BadRequest("Docker is not installed.".into()));
    }
    let (rc, out, err) = run_docker(&["ps", "--format", "{{json .}}"], 6).await;
    if rc != 0 {
        let short = last_line(&err).unwrap_or_else(|| format!("docker ps exited with code {rc}"));
        return Err(ApiError::BadRequest(short));
    }
    let mut items: Vec<Value> = Vec::new();
    for raw in out.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        items.push(json!({
            "id":     row.get("ID").and_then(|x| x.as_str()).unwrap_or(""),
            "name":   row.get("Names").and_then(|x| x.as_str()).unwrap_or(""),
            "image":  row.get("Image").and_then(|x| x.as_str()).unwrap_or(""),
            "status": row.get("Status").and_then(|x| x.as_str()).unwrap_or(""),
            "state":  row.get("State").and_then(|x| x.as_str()).unwrap_or("running"),
        }));
    }
    Ok(Json(json!({ "containers": items })))
}

/// Local images, for the run-from-image picker. Untagged build layers
/// (`<none>`) are noise there and are dropped.
async fn images() -> Result<Json<Value>, ApiError> {
    if docker_path().is_none() {
        return Err(ApiError::BadRequest("Docker is not installed.".into()));
    }
    let (rc, out, err) = run_docker(&["image", "ls", "--format", "{{json .}}"], 10).await;
    if rc != 0 {
        let short =
            last_line(&err).unwrap_or_else(|| format!("docker image ls exited with code {rc}"));
        return Err(ApiError::BadRequest(short));
    }
    let mut items: Vec<Value> = Vec::new();
    for raw in out.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let repo = row.get("Repository").and_then(|x| x.as_str()).unwrap_or("");
        let tag = row.get("Tag").and_then(|x| x.as_str()).unwrap_or("");
        if repo.is_empty() || repo == "<none>" || tag == "<none>" {
            continue;
        }
        items.push(json!({
            "name": format!("{repo}:{tag}"),
            "size": row.get("Size").and_then(|x| x.as_str()).unwrap_or(""),
            "id":   row.get("ID").and_then(|x| x.as_str()).unwrap_or(""),
        }));
    }
    Ok(Json(json!({ "images": items })))
}

async fn list_dir(Json(req): Json<ListDirReq>) -> Result<Json<Value>, ApiError> {
    if req.container_id.is_empty()
        || req.container_id.len() > 128
        || !container_id_re().is_match(&req.container_id)
    {
        return Err(ApiError::BadRequest("invalid container_id".into()));
    }
    if req.path.len() > 2048 {
        return Err(ApiError::BadRequest("path too long".into()));
    }
    if docker_path().is_none() {
        return Err(ApiError::BadRequest("Docker is not installed.".into()));
    }
    let quoted = sh_quote(&req.path);
    let script = super::list_dir_script(&quoted);
    let (rc, out, err) = run_docker(&["exec", &req.container_id, "sh", "-c", &script], 8).await;
    if rc != 0 {
        let short = last_line(&err).unwrap_or_else(|| format!("docker exec exited with code {rc}"));
        return Err(ApiError::BadRequest(short));
    }
    let entries = super::parse_dir_listing(&out);
    Ok(Json(json!({ "path": req.path, "entries": entries })))
}

#[derive(Deserialize)]
struct ScaffoldReq {
    /// Host project directory the file is written into.
    dir: String,
    /// The service image the user picked (e.g. `typesense/typesense:30.2`).
    image: String,
}

/// A service name docker compose will accept, derived from the image:
/// the repo leaf without registry/tag, squashed to `[a-z0-9-]`. `dev` is
/// reserved for the agent's own service.
fn scaffold_service_name(image: &str) -> String {
    let leaf = image.rsplit('/').next().unwrap_or(image);
    let base = leaf.split(':').next().unwrap_or(leaf);
    let mut name: String = base
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    name = name.trim_matches('-').to_string();
    if name.is_empty() || name == "dev" {
        "service".to_string()
    } else {
        name
    }
}

/// Write a starter compose file: the picked image as a service, plus a
/// `dev` service the agent runs in.
///
/// This is the answer to "I picked typesense as the image and claude can't
/// install there": the agent's runtime and the service are two different
/// containers, and Compose is how they sit side by side. Generating the
/// file — rather than layering node onto an arbitrary base image — is
/// deterministic: no distro detection, no package-manager roulette, no
/// distroless dead ends, and the result is a plain file in the repo the
/// user can read and edit. Never overwrites: an existing compose file is
/// the user's, whatever its content.
async fn compose_scaffold(Json(req): Json<ScaffoldReq>) -> Result<Json<Value>, ApiError> {
    let dir = req.dir.trim();
    let image = req.image.trim();
    if dir.is_empty() || image.is_empty() {
        return Err(ApiError::BadRequest("dir and image are required".into()));
    }
    // The image is written into the YAML below, so only a real reference
    // gets there: no line break can add lines of its own to the file.
    let image = crate::services::execution::container::recipe::ContainerImage::parse(image)
        .map_err(ApiError::BadRequest)?;
    if !crate::services::execution::target::is_host_path(dir) {
        return Err(ApiError::BadRequest(
            "The compose file has to live in a local project folder.".into(),
        ));
    }
    let root = std::path::Path::new(dir);
    if !root.is_dir() {
        return Err(ApiError::BadRequest(format!(
            "Project folder does not exist: {dir}"
        )));
    }
    for existing in [
        "docker-compose.yml",
        "docker-compose.yaml",
        "compose.yml",
        "compose.yaml",
    ] {
        if root.join(existing).exists() {
            return Err(ApiError::BadRequest(format!(
                "{existing} already exists in this folder — pick it in Compose mode instead \
                 of generating a new one."
            )));
        }
    }
    let service = scaffold_service_name(image.as_str());
    // Built line-by-line: YAML is indentation-sensitive, and a multi-line
    // Rust string literal would smuggle the source code's own indentation
    // into the file.
    let content = [
        format!("# Generated by Fleetify: the agent runs in `dev`; `{service}` runs beside it."),
        format!("# The agent reaches it over the compose network, e.g. http://{service}:<port>."),
        "# Edit freely — Fleetify only ever starts this stack, it never tears it down.".to_string(),
        "services:".to_string(),
        "  dev:".to_string(),
        "    image: node:22".to_string(),
        "    command: sleep infinity".to_string(),
        "    working_dir: /workspace".to_string(),
        "    volumes:".to_string(),
        "      - .:/workspace".to_string(),
        format!("  {service}:"),
        format!("    image: {image}"),
        "    # TODO: add the service's own command/ports/volumes here, e.g.".to_string(),
        "    # command: \"--data-dir /data --api-key=xyz\"".to_string(),
        "    # ports: [\"8108:8108\"]".to_string(),
        String::new(),
    ]
    .join("\n");
    let path = root.join("docker-compose.yml");
    std::fs::write(&path, content)
        .map_err(|e| ApiError::BadRequest(format!("couldn't write {}: {e}", path.display())))?;
    Ok(Json(json!({
        "ok": true,
        "file": "docker-compose.yml",
        "agent_service": "dev",
        "service": service,
    })))
}

#[derive(Deserialize)]
struct ProbeReq {
    container_id: String,
    #[serde(default = "default_agent")]
    agent: String,
}
fn default_agent() -> String {
    "claude".into()
}

/// Is the agent CLI actually installed inside this container? Answers the
/// picker so the user finds out at selection time rather than one failed
/// turn later.
async fn probe_agent(Json(req): Json<ProbeReq>) -> Result<Json<Value>, ApiError> {
    if req.container_id.is_empty()
        || req.container_id.len() > 128
        || !container_id_re().is_match(&req.container_id)
    {
        return Err(ApiError::BadRequest("invalid container_id".into()));
    }
    if !agent_name_ok(&req.agent) {
        return Err(ApiError::BadRequest("invalid agent name".into()));
    }
    if docker_path().is_none() {
        return Err(ApiError::BadRequest("Docker is not installed.".into()));
    }
    let script = probe_script(&req.agent);
    let (rc, out, _err) = run_docker(&["exec", &req.container_id, "sh", "-c", &script], 8).await;
    Ok(Json(json!({
        "present": rc == 0,
        "path": out.trim(),
    })))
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
    use crate::services::execution::container::docker_cli::{
        is_expected_miss, sanitize_docker_argv,
    };

    #[test]
    fn container_id_charset_rejects_shell_chars_and_leading_dash() {
        assert!(container_id_re().is_match("abc123"));
        assert!(container_id_re().is_match("name_with-stuff.1"));
        assert!(!container_id_re().is_match("-malicious-flag"));
        assert!(!container_id_re().is_match(";rm -rf /"));
        assert!(!container_id_re().is_match(""));
    }

    #[test]
    fn sh_quote_escapes_single_quotes_and_handles_empty() {
        assert_eq!(sh_quote(""), "''");
        assert_eq!(sh_quote("abc"), "'abc'");
        assert_eq!(sh_quote("/path/with spaces"), "'/path/with spaces'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn agent_name_charset_rejects_shell_metacharacters() {
        // The name is interpolated into `sh -c`, so it is quoted — the
        // charset is the belt to that suspenders.
        assert!(agent_name_ok("claude"));
        assert!(agent_name_ok("cursor-agent"));
        assert!(!agent_name_ok("claude; rm -rf /"));
        assert!(!agent_name_ok("$(whoami)"));
        assert!(!agent_name_ok(""));
    }

    /// `command` is a shell builtin, so the probe needs a shell. A bare
    /// `docker exec <id> command -v claude` fails with "executable file
    /// not found" whether or not the CLI is installed — a probe that
    /// always reports missing.
    #[test]
    fn probe_script_quotes_the_agent_name() {
        assert_eq!(probe_script("claude"), "command -v 'claude'");
    }

    /// A probe answering "absent" is a data point, not a failure — it must
    /// not warn. A command that actually broke says why on stderr and must.
    #[test]
    fn probe_misses_are_not_failures() {
        assert!(is_expected_miss(127, ""));
        assert!(is_expected_miss(
            1, "  
"
        ));
        // Same codes WITH a reason are real failures.
        assert!(!is_expected_miss(127, "sh: 1: npm: not found"));
        // Other codes are failures regardless.
        assert!(!is_expected_miss(125, ""));
        assert!(!is_expected_miss(-1, ""));
    }

    /// Secrets must never reach the terminal. `-e KEY=VALUE` pairs are the
    /// one place the docker argv carries them.
    #[test]
    fn env_values_are_masked_in_logged_argv() {
        let logged = sanitize_docker_argv(&[
            "exec",
            "-i",
            "-e",
            "XAI_API_KEY=xai-supersecret",
            "-e",
            "OPENAI_BASE_URL=http://host.docker.internal:4000",
            "abc123",
            "grok",
        ]);
        assert!(!logged.contains("supersecret"), "{logged}");
        assert!(logged.contains("XAI_API_KEY=***"), "{logged}");
        assert!(logged.contains("OPENAI_BASE_URL=***"), "{logged}");
        // Everything that is not an env value stays legible.
        assert!(logged.starts_with("docker exec -i"), "{logged}");
        assert!(logged.ends_with("abc123 grok"), "{logged}");
    }

    /// Only the argument AFTER -e is a secret; a later positional that
    /// happens to contain '=' (sh -c scripts do) must stay readable.
    #[test]
    fn non_env_arguments_keep_their_equals_signs() {
        let logged = sanitize_docker_argv(&["exec", "c1", "sh", "-c", "export FOO=bar; echo done"]);
        assert!(logged.contains("FOO=bar"), "{logged}");
    }

    /// The generated service name must be compose-legal and never collide
    /// with the agent's own `dev` service.
    #[test]
    fn scaffold_service_names_are_compose_legal() {
        assert_eq!(
            scaffold_service_name("typesense/typesense:30.2"),
            "typesense"
        );
        assert_eq!(scaffold_service_name("postgres"), "postgres");
        assert_eq!(scaffold_service_name("ghcr.io/acme/My_App:1.0"), "my-app");
        assert_eq!(scaffold_service_name("dev:1"), "service");
        assert_eq!(scaffold_service_name(":::"), "service");
    }

    #[test]
    fn last_line_drops_blank_trailing_lines() {
        assert_eq!(last_line("a\nb\n\n").as_deref(), Some("b"));
        assert!(last_line("\n\n").is_none());
        assert!(last_line("").is_none());
    }
}
