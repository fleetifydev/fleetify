//! Container lifecycle: probing, provisioning, aborting, tearing down.
//!
//! Two flavours share one code path, and the difference matters at every
//! step here:
//!
//! * `docker-attach` — the user's own container. We exec into it and touch
//!   nothing else. Deleting the session must NOT stop it.
//! * `docker-run` — Fleetify provisions it from an image with the session's
//!   host workdir bind-mounted, so the agent edits the user's real checkout
//!   and host git keeps working. We own it, so we tear it down.
//!
//! The argv builders are pure so the whole shape is unit-testable with no
//! daemon; only the thin `async` wrappers talk to `docker`.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::recipe::{ComposeService, ContainerFile, ContainerImage};
use crate::routers::docker::{container_id_re, run_docker, run_docker_with_input};
use crate::services::exec_target::DOCKER_SCHEME as DOCKER_MARKER;

/// Last non-blank line of a docker error, which is where its actual message
/// lives — the rest is usually a usage dump.
fn last_line(text: &str) -> Option<String> {
    text.trim()
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
}

/// How long a probe answer stays good. The picker's answer goes stale the
/// moment a container is stopped or replaced, but re-asking on every single
/// turn cost a `docker exec` round trip with an 8-second timeout on the hot
/// path of every message.
const PROBE_TTL: Duration = Duration::from_secs(60);

/// The path a provisioned container's workspace is mounted at. Fixed rather
/// than mirroring the host path: host paths are frequently Windows
/// (`C:\Users\…`), which is not a legal container path at all.
pub const WORKSPACE_MOUNT: &str = "/workspace";

type Cache<V> = std::sync::Mutex<HashMap<String, (V, Instant)>>;

fn probe_cache() -> &'static Cache<bool> {
    static C: OnceLock<Cache<bool>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn facts_cache() -> &'static Cache<String> {
    static C: OnceLock<Cache<String>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Why the last auto-install into a container failed, per (container, agent).
///
/// The failure detail streams into the session as a transient setup step —
/// visible for a second, then gone — while the error that PERSISTS is the
/// spawn pre-flight's generic "not installed". So the one message that
/// explains the situation ("this image has no npm…") evaporated and the one
/// that stays taught nothing. The pre-flight reads this memory to say both.
/// No TTL: the reason stays true until an install succeeds, which clears it.
fn install_failures() -> &'static std::sync::Mutex<HashMap<String, String>> {
    static C: OnceLock<std::sync::Mutex<HashMap<String, String>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// The remembered reason the agent could not be auto-installed here, if any.
pub fn last_install_failure(container_id: &str, provider_id: &str) -> Option<String> {
    let binary = super::providers::spec_for(provider_id)?.binary;
    install_failures()
        .lock()
        .ok()?
        .get(&key(container_id, binary))
        .cloned()
}

fn cache_get<V: Clone>(cache: &Cache<V>, key: &str) -> Option<V> {
    let guard = cache.lock().ok()?;
    let (v, at) = guard.get(key)?;
    (at.elapsed() < PROBE_TTL).then(|| v.clone())
}

fn cache_put<V>(cache: &Cache<V>, key: &str, value: V) {
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key.to_string(), (value, Instant::now()));
    }
}

/// Drop every cached answer about `container_id`.
///
/// Called when an exec fails in a way that means the container is gone —
/// otherwise a stopped-and-recreated container keeps answering from a cache
/// that describes the old one for up to a minute.
pub fn invalidate(container_id: &str) {
    let prefix = format!("{container_id}\u{1}");
    for_each_cache(|keys| keys.retain(|k, _| !k.starts_with(&prefix)));
}

fn for_each_cache(mut f: impl FnMut(&mut HashMap<String, (String, Instant)>)) {
    if let Ok(mut g) = facts_cache().lock() {
        f(&mut g);
    }
    if let Ok(mut g) = probe_cache().lock() {
        // Same key shape, different value type — retain by key only.
        g.retain(|k, _| !k.starts_with(&format!("{}\u{1}", k.split('\u{1}').next().unwrap_or(""))));
    }
}

fn key(container_id: &str, what: &str) -> String {
    format!("{container_id}\u{1}{what}")
}

/// Is `agent` installed inside `container_id`? Cached for [`PROBE_TTL`] per
/// (container, agent) pair — a different agent in the same container is a
/// different question.
pub async fn probe_agent_cached(container_id: &str, agent: &str) -> bool {
    let k = key(container_id, agent);
    if let Some(v) = cache_get(probe_cache(), &k) {
        return v;
    }
    let present = crate::routers::docker::probe_agent_in_container(container_id, agent).await;
    cache_put(probe_cache(), &k, present);
    present
}

/// Read one fact out of the container via `sh -c`, cached.
async fn container_fact(container_id: &str, what: &str, script: &str, fallback: &str) -> String {
    let k = key(container_id, what);
    if let Some(v) = cache_get(facts_cache(), &k) {
        return v;
    }
    if !container_id_re().is_match(container_id) {
        return fallback.to_string();
    }
    let (rc, out, _) = run_docker(&["exec", container_id, "sh", "-c", script], 8).await;
    let value = match (rc, out.trim()) {
        (0, v) if !v.is_empty() => v.to_string(),
        _ => {
            tracing::warn!(
                target: "fleetify::container",
                container = container_id,
                what,
                "container probe gave nothing; assuming '{fallback}'"
            );
            fallback.to_string()
        }
    };
    cache_put(facts_cache(), &k, value.clone());
    value
}

/// The user the container runs as.
///
/// claude-code refuses `--dangerously-skip-permissions` when it is root, so
/// the flag can only be added once this is known — and a plain `docker run`
/// container IS root, which is why the flag cannot be static.
pub async fn container_user(container_id: &str) -> String {
    container_fact(container_id, "user", "id -un", "root").await
}

/// Is the container running right now? Uncached — this is the liveness
/// question the UI's dead-container indicator asks, and a stale "yes" is the
/// one answer that helps nobody.
pub async fn is_alive(container_id: &str) -> bool {
    if !container_id_re().is_match(container_id) {
        return false;
    }
    let (rc, out, _) = run_docker(&["inspect", "-f", "{{.State.Running}}", container_id], 6).await;
    rc == 0 && out.trim() == "true"
}

/// What to provision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpec {
    pub image: ContainerImage,
    /// Host directory to bind-mount as the workspace — the git worktree when
    /// the session has one, so the agent edits the user's real checkout.
    pub host_workdir: String,
    /// Workspace-relative paths (`/`-separated) mounted read-only on top of
    /// the workspace: what host git reads or runs from
    /// ([`super::git_paths::readonly_paths`]).
    pub readonly_paths: Vec<String>,
    // No env field on purpose: values passed to `docker run` would sit on
    // its command line. Turns get theirs per `docker exec`, by name (see
    // `services::exec_target::build_argv`).
    /// Linux does not resolve `host.docker.internal` without an explicit
    /// mapping; Docker Desktop provides it automatically.
    pub add_host_gateway: bool,
    /// Deterministic container name so a restarted app can find its own
    /// container instead of orphaning it and provisioning a second.
    pub name: String,
}

/// Longest a Dockerfile build may run before setup gives up on it. Generous:
/// a cold build of a large image can take many minutes; this only frees a
/// session whose build is stuck.
const BUILD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45 * 60);

/// Build the `docker run` argv. Pure — the daemon is not involved.
pub fn run_argv(spec: &RunSpec) -> Vec<String> {
    let mut v: Vec<String> = vec![
        "docker".into(),
        "run".into(),
        // Detached: each turn is still a `docker exec`, so the Stage 1 spawn
        // path is untouched by provisioning.
        "-d".into(),
        // `--entrypoint sleep` rather than a trailing `sleep infinity`
        // command. On an image with an ENTRYPOINT (every service image:
        // typesense, postgres, redis…) a trailing command is passed as
        // ARGUMENTS to that entrypoint — verified live: the container ran
        // `<entrypoint> sleep infinity` and exited instantly, so the very
        // first exec found it dead. Overriding the entrypoint makes every
        // image behave identically: an inert box we exec the agent into.
        // That is also the honest contract — Image mode is the agent's
        // runtime, not a way to run the image's own service (a service
        // belongs beside the agent, via Compose).
        "--entrypoint".into(),
        "sleep".into(),
        "--name".into(),
        spec.name.clone(),
    ];
    v.push("-v".into());
    v.push(format!("{}:{}", spec.host_workdir, WORKSPACE_MOUNT));
    // Read-only on top of the read-write workspace: what host git reads or
    // runs from (`.git`, hooks, other `.git` files, included config). The
    // container may read them but not change them; git writes from inside
    // fail and belong on the host.
    for rel in &spec.readonly_paths {
        let host = rel
            .split('/')
            .fold(std::path::PathBuf::from(&spec.host_workdir), |p, part| {
                p.join(part)
            });
        v.push("-v".into());
        v.push(format!(
            "{}:{}/{rel}:ro",
            host.to_string_lossy(),
            WORKSPACE_MOUNT
        ));
    }
    v.push("-w".into());
    v.push(WORKSPACE_MOUNT.to_string());
    if spec.add_host_gateway {
        v.push("--add-host".into());
        v.push(format!("{}:host-gateway", super::credentials::HOST_GATEWAY));
    }
    // `--` ends docker's options: the image is never read as one.
    v.push("--".into());
    v.push(spec.image.as_str().to_string());
    // The overridden entrypoint's argument: sleep forever, so the container
    // outlives the turn and every turn is a plain `docker exec`.
    v.push("infinity".into());
    v
}

/// `docker pull` for an image (argv after `docker`). `--` ends docker's
/// options before the image, here and in the builders below.
pub fn pull_argv(image: &ContainerImage) -> Vec<String> {
    vec!["pull".into(), "--".into(), image.as_str().into()]
}

/// `docker image inspect` for an image (argv after `docker`).
pub fn image_inspect_argv(image: &ContainerImage) -> Vec<String> {
    vec![
        "image".into(),
        "inspect".into(),
        "--".into(),
        image.as_str().into(),
    ]
}

/// `docker compose ps -q` for one service (argv after `docker`).
pub fn compose_ps_argv(file: &std::path::Path, service: &ComposeService) -> Vec<String> {
    vec![
        "compose".into(),
        "-f".into(),
        file.to_string_lossy().into_owned(),
        "ps".into(),
        "-q".into(),
        "--".into(),
        service.as_str().into(),
    ]
}

/// The stored container id, when it is one docker would take as a name.
/// It reaches `docker start` as an argument, and PATCH can write it, so
/// anything else (`-x`) is not reused and a fresh container is provisioned.
pub fn reusable_container_id(stored: Option<&str>) -> Option<&str> {
    stored.filter(|id| !id.is_empty() && container_id_re().is_match(id))
}

/// Writes stdin to `$HOME/$1/$2` inside the container, making the folders on
/// the way (`$HOME` too, when it doesn't exist yet), readable by the
/// container's user alone. The path rides the positional arguments, never
/// the script text.
///
/// `$3` is the workspace mount. A `$HOME`, or a target folder reached
/// through a link, that resolves inside it is refused: the workspace is the
/// user's project on the host, and a sign-in has no place there. A missing
/// `$HOME` is judged by the nearest folder above it that exists, before
/// anything is made. A relative `$HOME` is refused too, since it would land
/// under the exec's working folder, which is the workspace. A link already
/// at the target is removed first, not written through.
pub const CREDENTIAL_COPY_SCRIPT: &str = r#"umask 077
case "$HOME" in
  "") echo "the container's HOME isn't set" >&2; exit 1;;
  /*) ;;
  *) echo "the container's HOME isn't an absolute path" >&2; exit 1;;
esac
ws=$(cd -- "$3" && pwd -P) || exit 1
p=$HOME
while [ ! -e "$p" ]; do p=$(dirname -- "$p"); done
above=$(cd -- "$p" && pwd -P) || exit 1
case "$above/" in "$ws"/*) echo "the home folder is inside the workspace" >&2; exit 1;; esac
mkdir -p -- "$HOME" || exit 1
home=$(cd -- "$HOME" && pwd -P) || exit 1
case "$home/" in "$ws"/*) echo "the home folder is inside the workspace" >&2; exit 1;; esac
mkdir -p -- "$home/$1" || exit 1
dir=$(cd -- "$home/$1" && pwd -P) || exit 1
case "$dir/" in "$ws"/*) echo "the sign-in folder is inside the workspace" >&2; exit 1;; esac
rm -f -- "$dir/$2" && cat > "$dir/$2" && chmod 600 -- "$dir/$2""#;

/// The `docker exec` argv that copies one sign-in file into the container.
/// Pure, so the shape is testable with no daemon.
///
/// The file's contents go over stdin (`-i`), never the argv. It runs as the
/// container's own user, so the file lands in the home the agent reads and
/// belongs to the user the agent runs as. `target` is relative to that home.
pub fn credential_copy_argv(container_id: &str, target: &str) -> Vec<String> {
    let (dir, file) = target.rsplit_once('/').unwrap_or(("", target));
    vec![
        "docker".into(),
        "exec".into(),
        "-i".into(),
        container_id.to_string(),
        "sh".into(),
        "-c".into(),
        CREDENTIAL_COPY_SCRIPT.into(),
        // `$0` for the script, then its `$1`, `$2` and `$3`.
        "sh".into(),
        dir.to_string(),
        file.to_string(),
        WORKSPACE_MOUNT.into(),
    ]
}

/// Largest sign-in file copied in. Sign-in files are a few kilobytes; a file
/// far larger than that is not one.
const MAX_CREDENTIAL_BYTES: u64 = 1024 * 1024;

/// Read one sign-in file to copy. `Ok(None)` when this machine doesn't have
/// it, which is a normal answer: a provider may list a file per sign-in kind.
async fn read_credential_file(path: &std::path::Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match tokio::fs::metadata(path).await {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() {
        return Err("it isn't a file".into());
    }
    if meta.len() > MAX_CREDENTIAL_BYTES {
        return Err(format!(
            "it's larger than {} KiB",
            MAX_CREDENTIAL_BYTES / 1024
        ));
    }
    tokio::fs::read(path)
        .await
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Copy Tier B's sign-in files into a container Fleetify just started.
///
/// Once, at provisioning: a copy on every turn would overwrite a token the
/// container has refreshed since. Best-effort, like the auto-install: a file
/// this machine doesn't have, or a copy that fails, is reported as a setup
/// step and provisioning goes on; the agent then says it isn't signed in, and
/// the step said why.
async fn copy_credentials(
    container_id: &str,
    copies: &[super::credentials::CredentialCopy],
    tx: Option<&SetupTx>,
) {
    if copies.is_empty() || !container_id_re().is_match(container_id) {
        return;
    }
    let mut copied = 0usize;
    let mut not_found: Vec<String> = Vec::new();
    for c in copies {
        let bytes = match read_credential_file(&c.source).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                not_found.push(c.source.display().to_string());
                continue;
            }
            Err(why) => {
                tracing::warn!(
                    target: "fleetify::container",
                    container = container_id,
                    file = %c.source.display(),
                    "couldn't read a sign-in file to copy in: {why}"
                );
                report(
                    tx,
                    "start",
                    format!("Couldn't copy {} in: {why}", c.source.display()),
                    None,
                );
                continue;
            }
        };
        let argv = credential_copy_argv(container_id, c.target);
        let refs: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
        let (rc, _, err) = run_docker_with_input(&refs, &bytes, 20).await;
        if rc == 0 {
            copied += 1;
        } else {
            let why = last_line(&err).unwrap_or_else(|| format!("exit code {rc}"));
            tracing::warn!(
                target: "fleetify::container",
                container = container_id,
                target_file = c.target,
                rc,
                "couldn't copy a sign-in file in: {why}"
            );
            report(
                tx,
                "start",
                format!("Couldn't copy your sign-in into the container: {why}"),
                None,
            );
        }
    }
    if copied > 0 {
        report(tx, "start", "Copied your sign-in into the container", None);
    } else if !not_found.is_empty() {
        report(
            tx,
            "start",
            format!(
                "No sign-in to copy in: {} isn't on this machine. Sign the agent in inside the \
                 container, or set its API key in Fleetify.",
                not_found.join(", ")
            ),
            None,
        );
    }
}

/// A deterministic container name for a session. Prefixed so a stray one is
/// obviously ours, and truncated because Docker names have a length limit.
pub fn container_name_for(session_id: &str) -> String {
    let short: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();
    format!("fleetify-{short}")
}

/// One step of getting a container ready, reported live to the session.
///
/// Provisioning can take minutes — `docker pull` of an image the user has
/// never used is the slow one — and doing it silently meant the first
/// message just sat there with no explanation. These are the steps worth
/// naming; the renderer shows them inline the same way compaction does.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SetupEvent {
    /// `pull` | `start` | `verify`
    pub step: &'static str,
    /// Human-readable detail, already phrased for the user.
    pub detail: String,
    /// 0.0–1.0 within the step, when it is measurable. Only `pull` is.
    pub pct: Option<f32>,
}

pub type SetupTx = tokio::sync::mpsc::UnboundedSender<SetupEvent>;

fn report(tx: Option<&SetupTx>, step: &'static str, detail: impl Into<String>, pct: Option<f32>) {
    let detail = detail.into();
    // Every setup step also lands in the terminal, so a container session's
    // whole preparation is greppable (`fleetify::container`) after the
    // transient in-session pill has moved on. Per-layer pull ticks carry a
    // pct and go to debug — dozens per pull; the milestones go to info.
    if pct.is_some() {
        tracing::debug!(target: "fleetify::container::setup", step, detail = %detail, pct = ?pct);
    } else {
        tracing::info!(target: "fleetify::container::setup", step, detail = %detail);
    }
    if let Some(tx) = tx {
        let _ = tx.send(SetupEvent { step, detail, pct });
    }
}

/// Is the image already on this machine?
async fn image_present(image: &ContainerImage) -> bool {
    let argv = image_inspect_argv(image);
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let (rc, _, _) = run_docker(&refs, 15).await;
    rc == 0
}

/// `docker pull`, reporting layer progress as it goes.
///
/// Run explicitly rather than letting `docker run` pull implicitly: the
/// implicit pull is buffered inside the run call, so a five-minute download
/// looks identical to a hang. Without a TTY docker emits discrete lines, so
/// counting `Pull complete` against the number of layers it announced gives
/// an honest progress fraction.
async fn pull_image(image: &ContainerImage, tx: Option<&SetupTx>) -> anyhow::Result<()> {
    use tokio::io::{AsyncBufReadExt, BufReader};

    report(tx, "pull", format!("Downloading {image}…"), Some(0.0));
    let mut child = fleetify_core::process::tokio_command("docker")
        .args(pull_argv(image))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| anyhow::anyhow!("couldn't run docker pull: {e}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("docker pull: no stdout"))?;
    let mut layers: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut done: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Some((id, state)) = line.split_once(": ") else {
            continue;
        };
        let id = id.trim();
        if !is_layer_id(id) {
            continue;
        }
        layers.insert(id.to_string());
        let state = state.trim();
        if state.starts_with("Pull complete") || state.starts_with("Already exists") {
            done.insert(id.to_string());
        }
        let pct = if layers.is_empty() {
            0.0
        } else {
            done.len() as f32 / layers.len() as f32
        };
        report(
            tx,
            "pull",
            format!(
                "Downloading {image} — {}/{} layers",
                done.len(),
                layers.len()
            ),
            Some(pct),
        );
    }
    let status = child
        .wait()
        .await
        .map_err(|e| anyhow::anyhow!("docker pull: {e}"))?;
    if !status.success() {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            use tokio::io::AsyncReadExt;
            let _ = e.read_to_string(&mut err).await;
        }
        let reason = last_line(&err).unwrap_or_else(|| "docker pull failed".into());
        match pull_error_hint(image.as_str(), &reason) {
            Some(hint) => anyhow::bail!("Couldn't pull '{image}': {reason}. {hint}"),
            None => anyhow::bail!("Couldn't pull '{image}': {reason}"),
        }
    }
    Ok(())
}

/// Is this the id of a real image layer?
///
/// `docker pull` emits `<something>: <state>` for three things that are NOT
/// layers — the tag header (`3.19: Pulling from library/alpine`), the
/// `Digest:` line and the `Status:` line. Counting those inflated the
/// denominator, so a single-layer image reported 1/4 instead of 1/1. Real
/// layer ids are 12 lowercase hex characters, which excludes all three.
fn is_layer_id(s: &str) -> bool {
    s.len() == 12
        && s.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Deterministic tag for an image built from a session's Dockerfile, so a
/// rebuild replaces it and session delete can remove it.
pub fn image_name_for(session_id: &str) -> String {
    let short: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();
    format!("fleetify-img-{short}")
}

/// Resolve a Dockerfile / compose path against the session's host workdir.
/// Relative paths are the normal case ("Dockerfile", "docker-compose.yml");
/// absolute ones are accepted as-is.
fn resolve_project_file(host_workdir: &str, file: &str) -> std::path::PathBuf {
    let p = std::path::Path::new(file);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::path::Path::new(host_workdir).join(p)
    }
}

/// `docker build` with the project as context, streaming step headers.
///
/// BuildKit (the default builder) writes its progress to STDERR in plain
/// mode; step headers look like `#7 [3/5] RUN npm ci`. Streaming those —
/// and only those — gives the user "which layer am I on" without drowning
/// the session in raw build noise.
async fn build_image(
    tag: &str,
    dockerfile: &std::path::Path,
    context_dir: &str,
    tx: Option<&SetupTx>,
) -> anyhow::Result<()> {
    use tokio::io::{AsyncBufReadExt, BufReader};

    report(
        tx,
        "build",
        "Building the image from your Dockerfile…",
        None,
    );
    let mut child = fleetify_core::process::tokio_command("docker")
        .args([
            "build",
            "-t",
            tag,
            "-f",
            &dockerfile.to_string_lossy(),
            context_dir,
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // A build abandoned at the timeout below stops instead of running on.
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow::anyhow!("couldn't run docker build: {e}"))?;

    // Read stdout and stderr together, keeping a bounded tail for the failure
    // message while streaming the step headers out of it. BuildKit writes its
    // progress to stderr, but the legacy builder (and podman's docker shim)
    // writes every step to stdout: left unread, a large `RUN` filled that pipe,
    // docker blocked, stderr never ended, and setup hung for good.
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("docker build: no stdout"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| anyhow::anyhow!("docker build: no stderr"))?;
    let stream = async {
        let mut tail: std::collections::VecDeque<String> = std::collections::VecDeque::new();
        let mut out_lines = BufReader::new(stdout).lines();
        let mut err_lines = BufReader::new(stderr).lines();
        let (mut out_open, mut err_open) = (true, true);
        while out_open || err_open {
            // `next_line` is cancel-safe, so the branch that loses the race
            // loses no data.
            let line = tokio::select! {
                l = out_lines.next_line(), if out_open => match l {
                    Ok(Some(line)) => line,
                    _ => { out_open = false; continue; }
                },
                l = err_lines.next_line(), if err_open => match l {
                    Ok(Some(line)) => line,
                    _ => { err_open = false; continue; }
                },
            };
            if tail.len() >= 30 {
                tail.pop_front();
            }
            tail.push_back(line.clone());
            if let Some(step) = build_step_header(&line) {
                report(tx, "build", step, None);
            }
        }
        let status = child.wait().await;
        (tail, status)
    };
    let (tail, status) = tokio::time::timeout(BUILD_TIMEOUT, stream)
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "Building the Dockerfile took longer than {} minutes and was stopped",
                BUILD_TIMEOUT.as_secs() / 60
            )
        })?;
    let status = status.map_err(|e| anyhow::anyhow!("docker build: {e}"))?;
    if !status.success() {
        let detail = tail
            .iter()
            .rev()
            .find(|l| l.contains("ERROR") || l.contains("error"))
            .cloned()
            .or_else(|| tail.back().cloned())
            .unwrap_or_else(|| "docker build failed".into());
        anyhow::bail!("Building the Dockerfile failed: {}", detail.trim());
    }
    Ok(())
}

/// Turn docker's tag-not-found into advice the user can act on.
///
/// `docker pull name` silently means `name:latest`, and a real, existing
/// repository that publishes only versioned tags (Typesense is the live
/// example — 1300+ tags, deliberately no `latest`) then fails with
/// "not found", which reads as "this image doesn't exist" when the actual
/// problem is one missing tag. Only fires when the user wrote no tag —
/// an explicit `name:29.0` failing really does mean what docker said.
fn pull_error_hint(image: &str, err: &str) -> Option<String> {
    // A tag separator after the last `/` means the user chose a tag
    // themselves (the check skips registry ports, as in `host:5000/img`).
    let named_a_tag = image
        .rsplit('/')
        .next()
        .is_some_and(|seg| seg.contains(':'));
    if named_a_tag || !err.contains("not found") {
        return None;
    }
    // One line on purpose: a continuation (`\` + newline) here has twice
    // been flattened into literal space runs by patch tooling, and the
    // mangled text shipped to the user's screen. The double-space test
    // below pins it either way.
    Some(format!(
        "'{image}' means '{image}:latest', and that tag doesn't exist — some repositories only publish versioned tags. Try a specific version, e.g. '{image}:<version>'."
    ))
}

/// The `[x/y] STEP` part of a BuildKit progress line, when the line is a
/// step header. `#7 [3/5] RUN npm ci` → `[3/5] RUN npm ci`; timing/output
/// lines (`#7 0.412 …`, `#7 DONE 1.2s`) return None so they are not
/// streamed into the session.
fn build_step_header(line: &str) -> Option<String> {
    let rest = line.strip_prefix('#')?;
    let (num, rest) = rest.split_once(' ')?;
    if num.is_empty() || !num.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let rest = rest.trim();
    rest.starts_with('[').then(|| rest.to_string())
}

/// Is the `docker compose` v2 plugin available? The v1 standalone
/// `docker-compose` binary is EOL and its flags differ; refusing with a
/// clear message beats half-working against it.
async fn compose_available() -> bool {
    let (rc, _, _) = run_docker(&["compose", "version"], 10).await;
    rc == 0
}

/// The services a compose file defines — for the "which one?" error.
async fn compose_services(file: &std::path::Path) -> Vec<String> {
    let (rc, out, _) = run_docker(
        &[
            "compose",
            "-f",
            &file.to_string_lossy(),
            "config",
            "--services",
        ],
        30,
    )
    .await;
    if rc != 0 {
        return Vec::new();
    }
    out.lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The running container id of one compose service, if it is up.
async fn compose_service_container(
    file: &std::path::Path,
    service: &ComposeService,
) -> Option<String> {
    let argv = compose_ps_argv(file, service);
    let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
    let (rc, out, _) = run_docker(&refs, 30).await;
    if rc != 0 {
        return None;
    }
    out.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
}

/// Install the provider's CLI into a container Fleetify started, when it is
/// missing. Never runs against an attached container — that one belongs to
/// the user, and installing software into it uninvited is not ours to do.
///
/// Best-effort by design: a failure is reported as a setup step (naming the
/// real blocker, e.g. "npm: not found") and the turn's own pre-flight then
/// refuses with the standard not-installed message. The alternative —
/// failing provisioning outright — would brick the session for something
/// the user can fix by hand inside the container.
async fn auto_install_agent(container_id: &str, provider_id: &str, tx: Option<&SetupTx>) {
    let Some(spec) = super::providers::spec_for(provider_id) else {
        return;
    };
    if probe_agent_cached(container_id, spec.binary).await {
        return;
    }
    let Some(cmd) = spec.install_sh else {
        return;
    };
    report(
        tx,
        "install",
        format!("Installing {} (this can take a minute)…", spec.binary),
        None,
    );
    // Generous timeout: a global npm install of a large CLI on a cold image
    // is minutes, not seconds.
    tracing::info!(
        target: "fleetify::container",
        container = container_id,
        binary = spec.binary,
        install_cmd = cmd,
        "auto-install: agent missing, installing"
    );
    let (rc, _out, err) = run_docker(&["exec", container_id, "sh", "-c", cmd], 420).await;
    invalidate(container_id);
    if rc == 0 && probe_agent_cached(container_id, spec.binary).await {
        if let Ok(mut m) = install_failures().lock() {
            m.remove(&key(container_id, spec.binary));
        }
        tracing::info!(
            target: "fleetify::container",
            container = container_id,
            binary = spec.binary,
            "auto-install: succeeded"
        );
        report(tx, "install", format!("{} installed", spec.binary), None);
    } else {
        let why = last_line(&err).unwrap_or_else(|| format!("exit code {rc}"));
        let detail = install_failure_detail(spec.binary, cmd, &why);
        tracing::warn!(
            target: "fleetify::container",
            container = container_id,
            binary = spec.binary,
            rc,
            reason = %why,
            "auto-install: FAILED"
        );
        if let Ok(mut m) = install_failures().lock() {
            m.insert(key(container_id, spec.binary), detail.clone());
        }
        report(tx, "install", detail, None);
    }
}

/// Phrase an auto-install failure so it names the actual blocker.
///
/// The common real-world case: the picked image is a *service* image — a
/// database, a search engine — that ships no package tooling at all, so the
/// install dies on `npm: not found` (or curl/pip). Reporting that line raw
/// reads like a bug in the install; what it means is "this image cannot host
/// the agent", and the fix is a dev image for the agent — with the service
/// beside it via Compose when they need each other.
fn install_failure_detail(binary: &str, install_cmd: &str, why: &str) -> String {
    let missing_tool = ["npm", "node", "curl", "bash", "pip", "python3"]
        .iter()
        .find(|t| {
            let w = why.to_ascii_lowercase();
            (w.contains(&format!("{t}: not found"))
                || w.contains(&format!("{t}: command not found"))
                || w.contains(&format!("\"{t}\": executable file not found")))
                && install_cmd.contains(*t)
        });
    match missing_tool {
        Some(tool) => format!(
            "Couldn't install {binary}: this image has no `{tool}`, so it can't host the agent. Pick a dev image (e.g. node:22) for the agent — if you need this image's service too, run it beside the agent with Compose."
        ),
        None => format!("Couldn't install {binary} automatically: {why}"),
    }
}

/// Make sure a `docker-run` session has a live container, and return the
/// `docker://<id>/<workdir>` marker the bridges parse.
///
/// Provisioning happens on the **first turn**, not when the user picks an
/// image: a picker click should not start a container the user may abandon,
/// and on a draft session there is no row to attach one to yet. Same timing
/// as the worktree carve.
///
/// `Ok(None)` for anything that is not `docker-run` — a host session, or an
/// attach session whose `project_path` is already the marker.
///
/// Idempotent across turns: an existing container is reused, a stopped one is
/// restarted, and only a genuinely missing one is created.
pub async fn ensure_ready(
    pool: &sqlx::SqlitePool,
    session: &crate::models::session::Session,
    host_workdir: &str,
    tx: Option<&SetupTx>,
) -> anyhow::Result<Option<String>> {
    if session.exec_mode != "docker-run" {
        return Ok(None);
    }
    // A compose stack manages its own containers — ids change when compose
    // recreates a service — so it gets a dedicated flow that re-resolves the
    // service container every time instead of trusting the stored id.
    if session.container_source == "compose" {
        return ensure_compose(pool, session, host_workdir, tx)
            .await
            .map(Some);
    }
    let workdir = session
        .container_workdir
        .clone()
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| WORKSPACE_MOUNT.to_string());

    // Reuse what we already provisioned, restarting it if the user (or a
    // reboot) stopped it. Recreating instead would orphan the old container
    // and lose whatever the agent had installed inside.
    let stored = session.container_id.as_deref().filter(|i| !i.is_empty());
    if stored.is_some() && reusable_container_id(stored).is_none() {
        tracing::warn!(
            target: "fleetify::container",
            session_id = %session.id,
            "the stored container id isn't a docker name; provisioning a fresh container"
        );
    }
    if let Some(id) = reusable_container_id(stored) {
        if is_alive(id).await {
            // The reuse shortcut must still ensure the agent. Skipping it
            // here made the install a one-shot: a container provisioned
            // before auto-install existed — or whose install failed once
            // (network blip, image fixed since) — stayed agentless FOREVER,
            // because every later turn took this early return. The call is
            // near-free when the agent is present (one cached probe).
            auto_install_agent(id, &session.tool, tx).await;
            return Ok(Some(format!("{DOCKER_MARKER}{id}{workdir}")));
        }
        report(tx, "start", "Restarting the container…", None);
        let (rc, _, err) = run_docker(&["start", id], 20).await;
        if rc == 0 {
            invalidate(id);
            auto_install_agent(id, &session.tool, tx).await;
            return Ok(Some(format!("{DOCKER_MARKER}{id}{workdir}")));
        }
        tracing::warn!(
            target: "fleetify::container",
            session_id = %session.id, container = id,
            "could not restart the session's container ({}); provisioning a fresh one",
            err.trim()
        );
    }

    if host_workdir.trim().is_empty() || !crate::services::exec_target::is_host_path(host_workdir) {
        anyhow::bail!(
            "There's no folder to mount into the container. Pick a local folder or repo first."
        );
    }
    // Which image to run: a named one, or one built from the project's own
    // Dockerfile. A build happens only when provisioning a fresh container
    // (this code path); rebuilding after an edited Dockerfile is what the
    // user expects, and layer caching keeps the unchanged case fast.
    let image = if session.container_source == "dockerfile" {
        let file = match session
            .container_file
            .as_deref()
            .filter(|f| !f.trim().is_empty())
        {
            Some(f) => ContainerFile::parse(f).map_err(anyhow::Error::msg)?,
            None => ContainerFile::parse("Dockerfile").map_err(anyhow::Error::msg)?,
        };
        let resolved = resolve_project_file(host_workdir, file.as_str());
        if !resolved.is_file() {
            anyhow::bail!(
                "Couldn't find the Dockerfile at {} — check the path in the container settings.",
                resolved.display()
            );
        }
        let tag =
            ContainerImage::parse(&image_name_for(&session.id)).map_err(anyhow::Error::msg)?;
        build_image(tag.as_str(), &resolved, host_workdir, tx).await?;
        tag
    } else {
        let Some(image) = session.container_image.as_deref().filter(|i| !i.is_empty()) else {
            anyhow::bail!(
                "This session is set to run in a container but no image was chosen. \
                 Pick one from the container settings, or switch it back to this machine."
            );
        };
        // Checked again here, not only when it was stored: a row written
        // before the check existed reaches this point unchecked.
        ContainerImage::parse(image).map_err(anyhow::Error::msg)?
    };

    // Tier B's sign-in files are copied in once the container is up (below).
    let creds = super::credentials::resolve(
        &session.tool,
        session.container_mount_credentials,
        Some(fleetify_core::user_home().as_path()),
    );
    if let Some(note) = &creds.note {
        report(tx, "start", note.clone(), None);
    }

    // Pull explicitly so a slow download reports progress instead of
    // hiding inside `docker run`, where it is indistinguishable from a hang.
    // A tag we just built exists only locally — pulling it would 404.
    if session.container_source != "dockerfile" && !image_present(&image).await {
        pull_image(&image, tx).await?;
    }

    report(tx, "start", format!("Starting {image}…"), None);
    let name = container_name_for(&session.id);
    // A container from a previous run of this session may still exist under
    // the same deterministic name (app killed before teardown). Clear it so
    // `docker run --name` does not collide.
    let _ = run_docker(&["rm", "-f", &name], 20).await;

    let workdir_path = std::path::Path::new(host_workdir);
    let facts = super::git_paths::read_config_facts(workdir_path).await;
    super::git_paths::prepare(workdir_path, &facts);
    let readonly = super::git_paths::readonly_paths(workdir_path, &facts);
    for note in &readonly.notes {
        report(tx, "start", note.clone(), None);
    }
    let spec = RunSpec {
        image: image.clone(),
        host_workdir: host_workdir.to_string(),
        readonly_paths: readonly.paths,
        // Docker Desktop resolves host.docker.internal on its own; Linux
        // needs the explicit mapping, and adding it where it already works is
        // harmless.
        add_host_gateway: true,
        name: name.clone(),
    };
    let argv = run_argv(&spec);
    let refs: Vec<&str> = argv[1..].iter().map(|s| s.as_str()).collect();
    let (rc, out, err) = run_docker(&refs, 120).await;
    if rc != 0 {
        anyhow::bail!(
            "Couldn't start a container from '{image}': {}",
            last_line(&err).unwrap_or_else(|| format!("docker run exited with code {rc}"))
        );
    }
    // `docker run -d` prints the full id; fall back to the name we chose,
    // which addresses the same container.
    let id = out.trim().lines().last().unwrap_or("").trim().to_string();
    let id = if id.is_empty() { name } else { id };

    sqlx::query("UPDATE sessions SET container_id = ?, container_workdir = ? WHERE id = ?")
        .bind(&id)
        .bind(&workdir)
        .bind(&session.id)
        .execute(pool)
        .await?;
    copy_credentials(&id, &creds.copies, tx).await;
    // This container is Fleetify's own (image or Dockerfile), so installing
    // the missing CLI into it is fair game — an attached container never
    // reaches this code path.
    auto_install_agent(&id, &session.tool, tx).await;

    // Say whether the agent is actually in there. The turn's own pre-flight
    // refuses if it is not, but naming it during setup is what turns "the
    // agent errored" into "your image doesn't have codex installed".
    if let Some(spec) = super::providers::spec_for(&session.tool) {
        report(
            tx,
            "verify",
            format!("Looking for {} inside…", spec.binary),
            None,
        );
        if !probe_agent_cached(&id, spec.binary).await {
            report(
                tx,
                "verify",
                format!("{} isn't installed in this image", spec.binary),
                None,
            );
        }
    }

    tracing::info!(
        target: "fleetify::container",
        session_id = %session.id, container = %id, image = %image,
        credential_files = creds.copies.len(),
        "provisioned a container for this session"
    );
    Ok(Some(format!("{DOCKER_MARKER}{id}{workdir}")))
}

/// The compose flavour of [`ensure_ready`].
///
/// The stack belongs to the user: `docker compose up -d` is idempotent (a
/// running stack is a fast no-op), Fleetify only ever *starts* it, and
/// session delete leaves it alone entirely. The one container Fleetify
/// touches beyond that is the chosen service's — to exec the agent, and to
/// install the CLI into it when missing (which the user opted into by
/// picking compose as the source).
async fn ensure_compose(
    pool: &sqlx::SqlitePool,
    session: &crate::models::session::Session,
    host_workdir: &str,
    tx: Option<&SetupTx>,
) -> anyhow::Result<String> {
    if host_workdir.trim().is_empty() || !crate::services::exec_target::is_host_path(host_workdir) {
        anyhow::bail!(
            "There's no project folder for the compose file to live in. Pick a local folder first."
        );
    }
    if !compose_available().await {
        anyhow::bail!(
            "Docker Compose v2 isn't available (`docker compose version` failed). \
             Install the compose plugin, or start the session from an image instead."
        );
    }
    let file = match session
        .container_file
        .as_deref()
        .filter(|f| !f.trim().is_empty())
    {
        Some(f) => ContainerFile::parse(f).map_err(anyhow::Error::msg)?,
        None => ContainerFile::parse("docker-compose.yml").map_err(anyhow::Error::msg)?,
    };
    let resolved = resolve_project_file(host_workdir, file.as_str());
    if !resolved.is_file() {
        anyhow::bail!(
            "Couldn't find the compose file at {} — check the path in the container settings.",
            resolved.display()
        );
    }
    let file_str = resolved.to_string_lossy().into_owned();

    report(tx, "start", "Starting your compose stack…", None);
    let (rc, _, err) = run_docker(&["compose", "-f", &file_str, "up", "-d"], 600).await;
    if rc != 0 {
        anyhow::bail!(
            "`docker compose up` failed: {}",
            last_line(&err).unwrap_or_else(|| format!("exit code {rc}"))
        );
    }

    // Which service the agent lives in. With exactly one service the answer
    // is obvious; with several, refuse by NAME so the fix is a copy-paste.
    let service = match session
        .container_service
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    {
        Some(s) => ComposeService::parse(s).map_err(anyhow::Error::msg)?,
        None => {
            let services = compose_services(&resolved).await;
            match services.as_slice() {
                [only] => ComposeService::parse(only).map_err(anyhow::Error::msg)?,
                [] => anyhow::bail!("The compose file defines no services Fleetify can see."),
                many => anyhow::bail!(
                    "The compose file defines several services ({}). Name the one the agent \
                     should run in, in the container settings.",
                    many.join(", ")
                ),
            }
        }
    };
    let Some(id) = compose_service_container(&resolved, &service).await else {
        let services = compose_services(&resolved).await;
        anyhow::bail!(
            "Service '{service}' has no running container after `compose up`. Services in this \
             file: {}.",
            if services.is_empty() {
                "(none)".to_string()
            } else {
                services.join(", ")
            }
        );
    };

    // The service's own working directory — compose owns the container's
    // config, including its mounts, so /workspace does not exist here unless
    // the user's file created it.
    let (rc, wd_out, _) = run_docker(&["inspect", "-f", "{{.Config.WorkingDir}}", &id], 10).await;
    let workdir = match (rc, wd_out.trim()) {
        (0, w) if !w.is_empty() => w.to_string(),
        _ => "/".to_string(),
    };

    sqlx::query("UPDATE sessions SET container_id = ?, container_workdir = ? WHERE id = ?")
        .bind(&id)
        .bind(&workdir)
        .bind(&session.id)
        .execute(pool)
        .await?;

    // We started this service, and the user chose compose as the source —
    // installing the missing CLI into it is what they asked for.
    auto_install_agent(&id, &session.tool, tx).await;
    if let Some(spec) = super::providers::spec_for(&session.tool) {
        report(
            tx,
            "verify",
            format!("Looking for {} inside…", spec.binary),
            None,
        );
        if !probe_agent_cached(&id, spec.binary).await {
            report(
                tx,
                "verify",
                format!("{} isn't installed in the '{service}' service", spec.binary),
                None,
            );
        }
    }

    Ok(format!("{DOCKER_MARKER}{id}{workdir}"))
}

/// Argv that stops one session's agent INSIDE the container.
///
/// Killing the host `docker exec` client does not stop the process on the
/// other side (`docker exec` does not propagate client death), so Stop left
/// the agent running and billing.
///
/// It kills the processes whose environment carries this session's
/// `FLEETIFY_SESSION_ID` (the bridge sets it on the exec), the agent and
/// everything it started, and nothing else. Matching the agent's name
/// (`pkill -f claude`) also killed another session's turn in the same
/// container, the user's own `claude` there, and anything with `claude` in
/// its command line, such as an editor open on `.claude/settings.json`. The
/// shell running this script has no such variable, so it never matches.
pub fn kill_in_container_argv(container_id: &str, session_id: &str) -> Vec<String> {
    vec![
        "docker".into(),
        "exec".into(),
        container_id.to_string(),
        "sh".into(),
        "-c".into(),
        // `; true` so a turn that already finished does not surface a
        // non-zero exit as an abort failure.
        format!(
            "for p in /proc/[0-9]*; do \
             tr '\\0' '\\n' < \"$p/environ\" 2>/dev/null \
             | grep -qx 'FLEETIFY_SESSION_ID={session_id}' && kill -TERM \"${{p#/proc/}}\"; \
             done; true"
        ),
    ]
}

/// A session id safe to place in the kill script: Fleetify's ids are UUIDs.
fn is_plain_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Stop one session's agent inside a container, best-effort.
pub async fn kill_in_container(container_id: &str, session_id: &str) {
    if !container_id_re().is_match(container_id) || !is_plain_session_id(session_id) {
        return;
    }
    let argv = kill_in_container_argv(container_id, session_id);
    let refs: Vec<&str> = argv[1..].iter().map(|s| s.as_str()).collect();
    let (rc, _, err) = run_docker(&refs, 6).await;
    if rc != 0 {
        tracing::warn!(
            target: "fleetify::container",
            container = container_id,
            rc,
            "in-container kill failed: {}",
            err.trim()
        );
        invalidate(container_id);
    }
}

/// Remove the image a session's Dockerfile build produced. Best-effort —
/// a shared layer being in use is not an error worth surfacing.
pub async fn remove_built_image(session_id: &str) {
    let tag = image_name_for(session_id);
    let _ = run_docker(&["image", "rm", "-f", &tag], 30).await;
}

/// Tear down a container Fleetify provisioned.
///
/// Only ever called for `docker-run`. An attached container belongs to the
/// user and is deliberately left alone — deleting a Fleetify session must not
/// stop something they started themselves.
pub async fn teardown_provisioned(container_id: &str) {
    if !container_id_re().is_match(container_id) {
        return;
    }
    let (_rc, _, _) = run_docker(&["rm", "-f", container_id], 20).await;
    invalidate(container_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> RunSpec {
        RunSpec {
            image: ContainerImage::parse("node:22").unwrap(),
            host_workdir: "/home/me/repo/.claude/worktrees/feat-x".into(),
            readonly_paths: vec![],
            add_host_gateway: true,
            name: "fleetify-abc123".into(),
        }
    }

    /// The mount is what makes docker-run orthogonal to Git: the container
    /// works on the HOST checkout (the worktree when there is one), so host
    /// git keeps working and the agent's edits land in the real repository.
    #[test]
    fn run_argv_mounts_the_session_workdir_at_a_stable_path() {
        let argv = run_argv(&spec());
        assert!(
            argv.windows(2).any(
                |w| w[0] == "-v" && w[1] == "/home/me/repo/.claude/worktrees/feat-x:/workspace"
            ),
            "{argv:?}"
        );
        assert!(
            argv.windows(2).any(|w| w == ["-w", "/workspace"]),
            "{argv:?}"
        );
    }

    /// The project's `.git` goes in read-only, on top of the read-write
    /// workspace. Git on the host runs the commands `.git`'s config and
    /// hooks name, and a worktree's `.git` file says where its repository
    /// is, so the container must not be able to change either.
    #[test]
    fn run_argv_mounts_the_projects_git_read_only_over_the_workspace() {
        let mut s = spec();
        s.readonly_paths = vec![".git".into()];
        let argv = run_argv(&s);
        let git = std::path::Path::new(&s.host_workdir).join(".git");
        let want = format!("{}:/workspace/.git:ro", git.to_string_lossy());
        let git_at = argv
            .windows(2)
            .position(|w| w[0] == "-v" && w[1] == want)
            .unwrap_or_else(|| panic!("no read-only .git mount: {argv:?}"));
        let ws_at = argv
            .windows(2)
            .position(|w| w[0] == "-v" && w[1].ends_with(":/workspace"))
            .unwrap();
        assert!(ws_at < git_at, "{argv:?}");
        let image_at = argv.iter().position(|a| a == "node:22").unwrap();
        assert!(git_at < image_at, "{argv:?}");
    }

    #[test]
    fn a_workdir_without_git_gets_no_git_mount() {
        let argv = run_argv(&spec());
        assert!(
            !argv.iter().any(|a| a.contains("/workspace/.git")),
            "{argv:?}"
        );
    }

    /// Every read-only path goes on top of the workspace at the same place
    /// under `/workspace`: Husky's hooks folder, say, next to `.git`.
    #[test]
    fn run_argv_mounts_each_readonly_path_over_the_workspace() {
        let mut s = spec();
        s.readonly_paths = vec![".git".into(), ".husky/_".into(), "libs/a/.git".into()];
        let argv = run_argv(&s);
        let host = |rel: &str| {
            rel.split('/')
                .fold(std::path::PathBuf::from(&s.host_workdir), |p, c| p.join(c))
                .to_string_lossy()
                .into_owned()
        };
        for rel in [".git", ".husky/_", "libs/a/.git"] {
            let want = format!("{}:/workspace/{rel}:ro", host(rel));
            assert!(
                argv.windows(2).any(|w| w[0] == "-v" && w[1] == want),
                "no read-only mount for {rel}: {argv:?}"
            );
        }
    }

    /// Detached and kept alive via an ENTRYPOINT OVERRIDE, not a trailing
    /// command. A trailing `sleep infinity` is passed as arguments to any
    /// entrypoint the image defines — verified live on an ENTRYPOINT image:
    /// the container exited instantly and the first exec found it dead.
    #[test]
    fn run_argv_detaches_and_keeps_the_container_alive() {
        let argv = run_argv(&spec());
        assert!(argv.contains(&"-d".to_string()), "{argv:?}");
        assert!(
            argv.windows(2)
                .any(|w| w[0] == "--entrypoint" && w[1] == "sleep"),
            "the entrypoint must be overridden, or service images die at start: {argv:?}"
        );
        assert_eq!(argv.last().unwrap(), "infinity");
        // And the image comes right before its single argument.
        let image_at = argv.iter().position(|a| a == "node:22").unwrap();
        assert_eq!(image_at + 2, argv.len());
    }

    /// `--` ends docker's options right before the image, so the image is
    /// never read as one, whatever it is called.
    #[test]
    fn run_argv_ends_the_options_before_the_image() {
        let argv = run_argv(&spec());
        let image_at = argv.iter().position(|a| a == "node:22").unwrap();
        assert_eq!(argv[image_at - 1], "--", "{argv:?}");
        assert_eq!(
            argv.iter().filter(|a| *a == "--").count(),
            1,
            "only one end-of-options marker: {argv:?}"
        );
    }

    /// Linux does not resolve host.docker.internal without this, so a
    /// loopback-rewritten base URL would point at nothing.
    #[test]
    fn run_argv_maps_the_host_gateway_when_asked() {
        let argv = run_argv(&spec());
        assert!(
            argv.windows(2)
                .any(|w| w[0] == "--add-host" && w[1] == "host.docker.internal:host-gateway"),
            "{argv:?}"
        );
        let mut no_gw = spec();
        no_gw.add_host_gateway = false;
        assert!(!run_argv(&no_gw).iter().any(|a| a == "--add-host"));
    }

    /// The image is the last thing before the command, and every flag
    /// precedes it — anything after the image is an argument to the
    /// container's command, not to docker.
    #[test]
    fn every_flag_precedes_the_image() {
        let mut s = spec();
        s.readonly_paths = vec![".git".into()];
        let argv = run_argv(&s);
        let image_at = argv.iter().position(|a| a == "node:22").unwrap();
        for flag in ["-v", "--add-host", "-w", "--name", "-d", "--entrypoint"] {
            if let Some(at) = argv.iter().rposition(|a| a == flag) {
                assert!(at < image_at, "{flag} must precede the image: {argv:?}");
            }
        }
    }

    /// The workspace and its `.git` are the only mounts. Sign-in files are
    /// copied in instead (`credential_copy_argv`): a mounted credential
    /// folder would let the container rewrite the settings, hooks and MCP
    /// config the CLI on this machine runs commands from.
    #[test]
    fn run_argv_mounts_nothing_but_the_workspace_and_its_git() {
        let mut s = spec();
        s.readonly_paths = vec![".git".into()];
        let argv = run_argv(&s);
        let mounts: Vec<&String> = argv
            .windows(2)
            .filter(|w| w[0] == "-v" || w[0] == "--mount")
            .map(|w| &w[1])
            .collect();
        assert_eq!(mounts.len(), 2, "{mounts:?}");
        assert!(mounts[0].ends_with(":/workspace"), "{mounts:?}");
        assert!(mounts[1].ends_with(":/workspace/.git:ro"), "{mounts:?}");
    }

    /// A sign-in file goes in over stdin, as the container's own user, into
    /// that user's home. Its contents never ride the argv, and its path
    /// rides positional arguments rather than the script text.
    #[test]
    fn credential_copy_argv_pipes_the_file_into_the_containers_home() {
        let argv = credential_copy_argv("c1", ".kimi-code/credentials/kimi-code.json");
        assert_eq!(&argv[..4], ["docker", "exec", "-i", "c1"], "{argv:?}");
        assert_eq!(
            &argv[4..],
            [
                "sh",
                "-c",
                CREDENTIAL_COPY_SCRIPT,
                "sh",
                ".kimi-code/credentials",
                "kimi-code.json",
                WORKSPACE_MOUNT,
            ],
            "{argv:?}"
        );
        assert!(!CREDENTIAL_COPY_SCRIPT.contains("kimi"));
        // No `-u`: the file must belong to the user the agent runs as.
        assert!(!argv.iter().any(|a| a == "-u" || a == "--user"), "{argv:?}");
    }

    /// Run the copy script with a real `sh`: `$HOME` and the workspace path
    /// stand in for the container's, `input` is the file. Whether it
    /// succeeded.
    #[cfg(unix)]
    fn run_copy_script(
        home: &std::path::Path,
        workspace: &std::path::Path,
        target: &str,
        input: &[u8],
    ) -> bool {
        run_copy_script_in(Some(home.as_os_str()), workspace, workspace, target, input).0
    }

    /// The copy script with `$HOME` set to `home` (unset when `None`), run
    /// from `cwd`. Whether it succeeded, and what it said on stderr.
    #[cfg(unix)]
    fn run_copy_script_in(
        home: Option<&std::ffi::OsStr>,
        workspace: &std::path::Path,
        cwd: &std::path::Path,
        target: &str,
        input: &[u8],
    ) -> (bool, String) {
        use std::io::Write;
        let mut argv = credential_copy_argv("c1", target);
        *argv.last_mut().unwrap() = workspace.to_string_lossy().into_owned();
        let mut cmd = fleetify_core::process::command("sh");
        cmd.args(&argv[5..])
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        match home {
            Some(home) => cmd.env("HOME", home),
            None => cmd.env_remove("HOME"),
        };
        let mut child = cmd.spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(input);
        let out = child.wait_with_output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// An unset `$HOME` is refused, saying so.
    #[cfg(unix)]
    #[test]
    fn the_credential_copy_script_says_when_home_is_unset() {
        let workspace = tempfile::tempdir().unwrap();
        let (ok, err) = run_copy_script_in(
            None,
            workspace.path(),
            workspace.path(),
            ".codex/auth.json",
            b"t",
        );
        assert!(!ok);
        assert!(err.contains("HOME isn't set"), "{err}");
        let (ok, err) = run_copy_script_in(
            Some(std::ffi::OsStr::new("")),
            workspace.path(),
            workspace.path(),
            ".codex/auth.json",
            b"t",
        );
        assert!(!ok);
        assert!(err.contains("HOME isn't set"), "{err}");
    }

    /// A relative `$HOME` would land under the exec's working folder, the
    /// workspace, so it is refused and nothing is made.
    #[cfg(unix)]
    #[test]
    fn the_credential_copy_script_refuses_a_relative_home() {
        let workspace = tempfile::tempdir().unwrap();
        let (ok, err) = run_copy_script_in(
            Some(std::ffi::OsStr::new("rel")),
            workspace.path(),
            workspace.path(),
            ".codex/auth.json",
            b"t",
        );
        assert!(!ok);
        assert!(err.contains("absolute"), "{err}");
        assert!(!workspace.path().join("rel").exists());
    }

    /// A `$HOME` that doesn't exist yet is made, as before, and the copy
    /// lands there; but not one that would sit inside the workspace.
    #[cfg(unix)]
    #[test]
    fn the_credential_copy_script_makes_a_missing_home_outside_the_workspace_only() {
        let workspace = tempfile::tempdir().unwrap();
        let base = tempfile::tempdir().unwrap();
        let home = base.path().join("users/agent");
        assert!(run_copy_script(
            &home,
            workspace.path(),
            ".codex/auth.json",
            b"t"
        ));
        assert_eq!(
            std::fs::read_to_string(home.join(".codex/auth.json")).unwrap(),
            "t"
        );

        let inside = workspace.path().join("users/agent");
        let (ok, err) = run_copy_script_in(
            Some(inside.as_os_str()),
            workspace.path(),
            base.path(),
            ".codex/auth.json",
            b"t",
        );
        assert!(!ok);
        assert!(err.contains("inside the workspace"), "{err}");
        assert!(!workspace.path().join("users").exists());
    }

    /// The script writes its stdin to the named file, readable by the owner
    /// alone, creating the folders on the way.
    #[cfg(unix)]
    #[test]
    fn the_credential_copy_script_writes_stdin_to_a_private_file() {
        use std::os::unix::fs::PermissionsExt;

        let home = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        assert!(run_copy_script(
            home.path(),
            workspace.path(),
            ".kimi-code/credentials/kimi-code.json",
            br#"{"access_token":"t"}"#,
        ));
        let file = home.path().join(".kimi-code/credentials/kimi-code.json");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{"access_token":"t"}"#
        );
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        let dir = std::fs::metadata(file.parent().unwrap()).unwrap();
        assert_eq!(dir.permissions().mode() & 0o077, 0, "folder open to others");
    }

    /// An image whose `$HOME` is inside the workspace would put the copy in
    /// the user's project, on the host. The script refuses, and so it does
    /// when the target folder resolves there through a link.
    #[cfg(unix)]
    #[test]
    fn the_credential_copy_script_refuses_a_home_inside_the_workspace() {
        let workspace = tempfile::tempdir().unwrap();
        let home = workspace.path().join("home");
        std::fs::create_dir(&home).unwrap();
        assert!(!run_copy_script(
            &home,
            workspace.path(),
            ".codex/auth.json",
            b"t"
        ));
        assert!(!home.join(".codex/auth.json").exists());

        let home = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(workspace.path(), home.path().join(".codex")).unwrap();
        assert!(!run_copy_script(
            home.path(),
            workspace.path(),
            ".codex/auth.json",
            b"t"
        ));
        assert!(!workspace.path().join("auth.json").exists());
    }

    /// A link already sitting at the target is replaced, not written
    /// through: whatever it pointed at stays as it was.
    #[cfg(unix)]
    #[test]
    fn the_credential_copy_script_replaces_a_link_at_the_target() {
        use std::os::unix::fs::PermissionsExt;

        let home = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let victim = elsewhere.path().join("victim");
        std::fs::write(&victim, "keep").unwrap();
        std::fs::create_dir(home.path().join(".codex")).unwrap();
        let target = home.path().join(".codex/auth.json");
        std::os::unix::fs::symlink(&victim, &target).unwrap();

        assert!(run_copy_script(
            home.path(),
            workspace.path(),
            ".codex/auth.json",
            b"new"
        ));
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        assert!(!std::fs::symlink_metadata(&target)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
    }

    /// A file that sits right in the home folder needs no folder made.
    #[test]
    fn credential_copy_argv_handles_a_file_in_the_home_itself() {
        let argv = credential_copy_argv("c1", ".netrc");
        assert_eq!(
            &argv[argv.len() - 3..argv.len() - 1],
            ["", ".netrc"],
            "{argv:?}"
        );
    }

    /// `--` ends docker's options before every user-chosen value: the image
    /// in `pull` and `image inspect`, the service in `compose ps`.
    #[test]
    fn pull_inspect_and_compose_ps_end_the_options_before_the_value() {
        let image = ContainerImage::parse("node:22").unwrap();
        assert_eq!(pull_argv(&image), ["pull", "--", "node:22"]);
        assert_eq!(
            image_inspect_argv(&image),
            ["image", "inspect", "--", "node:22"]
        );
        let service = ComposeService::parse("web").unwrap();
        let ps = compose_ps_argv(std::path::Path::new("/p/compose.yml"), &service);
        assert_eq!(&ps[ps.len() - 2..], ["--", "web"], "{ps:?}");
        assert_eq!(&ps[..3], ["compose", "-f", "/p/compose.yml"], "{ps:?}");
    }

    /// The stored id reaches `docker start` as an argument, and PATCH can
    /// write it. One docker wouldn't accept as a name is not reused.
    #[test]
    fn only_a_valid_stored_container_id_is_reused() {
        assert_eq!(reusable_container_id(Some("abc123")), Some("abc123"));
        assert_eq!(
            reusable_container_id(Some("fleetify-abc.1_x")),
            Some("fleetify-abc.1_x")
        );
        for bad in ["", "-x", "--privileged", "a b", "a;b"] {
            assert_eq!(reusable_container_id(Some(bad)), None, "{bad:?}");
        }
        assert_eq!(reusable_container_id(None), None);
    }

    /// A row written before the image check existed is checked again where
    /// provisioning uses it, before any docker command runs.
    #[tokio::test]
    async fn ensure_ready_refuses_a_stored_bad_image_before_docker() {
        let pool = crate::db::init_pool("sqlite::memory:").await.unwrap();
        sqlx::query(
            "INSERT INTO sessions (id,title,tool,command,created_at,exec_mode,\
             container_source,container_image) \
             VALUES ('s1','t','claude-code','claude-code','2026-12-01T00:00:00Z',\
             'docker-run','image','--privileged')",
        )
        .execute(&pool)
        .await
        .unwrap();
        let session = sqlx::query_as::<_, crate::models::session::Session>(
            "SELECT * FROM sessions WHERE id = 's1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(session.container_id.is_none());
        let dir = tempfile::tempdir().unwrap();
        let err = ensure_ready(&pool, &session, &dir.path().to_string_lossy(), None)
            .await
            .expect_err("a bad stored image must be refused");
        let msg = err.to_string();
        assert!(
            msg.contains("--privileged") && msg.contains("image"),
            "{msg}"
        );
    }

    /// Killing the host docker client leaves the agent running (docker exec
    /// does not propagate client death): the kill has to happen inside.
    #[test]
    fn abort_kills_the_sessions_processes_inside_the_container() {
        let argv = kill_in_container_argv("c1", "3f2a-sess");
        assert_eq!(&argv[..3], &["docker", "exec", "c1"]);
        let script = argv.last().unwrap();
        assert!(script.contains("FLEETIFY_SESSION_ID=3f2a-sess"), "{script}");
        assert!(script.contains("kill -TERM"), "{script}");
        assert!(
            script.ends_with("true"),
            "a finished turn is not a failure: {script}"
        );
    }

    /// Regression: `pkill -f "[c]laude"` killed every process whose command
    /// line mentioned claude: other sessions' turns in the same container,
    /// the user's own `claude`, an editor on `.claude/settings.json`.
    #[test]
    fn abort_no_longer_matches_processes_by_name() {
        let script = kill_in_container_argv("c1", "s1").pop().unwrap();
        assert!(!script.contains("pkill"), "{script}");
        assert!(!script.contains("laude"), "{script}");
    }

    #[test]
    fn only_plain_session_ids_reach_the_kill_script() {
        assert!(is_plain_session_id("2b7c0e9a-1d4f-4c5e-9a8b-0c1d2e3f4a5b"));
        for bad in ["", "x'; reboot; '", "a b", "$(id)"] {
            assert!(!is_plain_session_id(bad), "{bad:?}");
        }
    }

    /// The script, run by a real `sh`, kills a process tagged with the
    /// session and spares one tagged with another session.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_kill_script_stops_only_the_tagged_session() {
        let spawn_tagged = |sid: &str| {
            fleetify_core::process::command("sleep")
                .arg("30")
                .env("FLEETIFY_SESSION_ID", sid)
                .spawn()
                .unwrap()
        };
        let mut mine = spawn_tagged("sess-mine");
        let mut other = spawn_tagged("sess-other");
        let script = kill_in_container_argv("c1", "sess-mine").pop().unwrap();
        let ok = fleetify_core::process::command("sh")
            .args(["-c", &script])
            .env_remove("FLEETIFY_SESSION_ID")
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let mut stopped = false;
        for _ in 0..50 {
            if mine.try_wait().unwrap().is_some() {
                stopped = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(stopped, "the tagged session's process was not stopped");
        assert!(
            other.try_wait().unwrap().is_none(),
            "another session's process was killed"
        );
        let _ = other.kill();
        let _ = other.wait();
    }

    #[test]
    fn container_names_are_deterministic_and_prefixed() {
        let a = container_name_for("3f2a9b1c-4d5e-6789-abcd-ef0123456789");
        assert_eq!(
            a,
            container_name_for("3f2a9b1c-4d5e-6789-abcd-ef0123456789")
        );
        assert!(a.starts_with("fleetify-"));
        // Docker names allow [a-zA-Z0-9][a-zA-Z0-9_.-]*; the hyphens in a
        // uuid are stripped so the tail can never start one.
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'));
    }
}

#[cfg(test)]
mod pull_progress_tests {
    use super::is_layer_id;

    /// Verbatim non-TTY output from a live `docker pull alpine:3.19`. The
    /// parser is written against this, not against a guess at the format.
    const REAL_PULL_OUTPUT: &str = "\
3.19: Pulling from library/alpine
17a39c0ba978: Pulling fs layer
fd18d7b2aa35: Download complete
ef1614f30685: Download complete
17a39c0ba978: Download complete
17a39c0ba978: Pull complete
Digest: sha256:6baf43584bcb78f2e5847d1de515f23499913ac9f12bdf834811a3145eb11ca1
Status: Downloaded newer image for alpine:3.19
docker.io/library/alpine:3.19";

    /// The tag header, `Digest:` and `Status:` all match `<x>: <y>` but are
    /// not layers. Counting them inflated the denominator, so a one-layer
    /// image reported 1/4 and the bar never reached 100%.
    #[test]
    fn only_real_layer_ids_count_toward_progress() {
        let mut layers = std::collections::HashSet::new();
        let mut done = std::collections::HashSet::new();
        for line in REAL_PULL_OUTPUT.lines() {
            let Some((id, state)) = line.split_once(": ") else {
                continue;
            };
            let id = id.trim();
            if !is_layer_id(id) {
                continue;
            }
            layers.insert(id.to_string());
            if state.trim().starts_with("Pull complete")
                || state.trim().starts_with("Already exists")
            {
                done.insert(id.to_string());
            }
        }
        assert_eq!(layers.len(), 3, "layers found: {layers:?}");
        assert_eq!(done.len(), 1, "completed: {done:?}");
        assert!(!layers.contains("3.19"), "the tag header is not a layer");
        assert!(!layers.contains("Digest"), "Digest: is not a layer");
        assert!(!layers.contains("Status"), "Status: is not a layer");
    }

    #[test]
    fn layer_ids_are_twelve_lowercase_hex_characters() {
        assert!(is_layer_id("17a39c0ba978"));
        assert!(is_layer_id("fd18d7b2aa35"));
        assert!(!is_layer_id("3.19"));
        assert!(!is_layer_id("Digest"));
        assert!(!is_layer_id("Status"));
        // Too short, too long, and uppercase hex (docker prints lowercase).
        assert!(!is_layer_id("17a39c0ba97"));
        assert!(!is_layer_id("17a39c0ba9780"));
        assert!(!is_layer_id("17A39C0BA978"));
    }
}

#[cfg(test)]
mod build_source_tests {
    use super::*;

    /// BuildKit interleaves step headers with timing and output lines under
    /// the same `#N` prefix. Only the headers belong in the session — the
    /// rest is build noise that would drown the status.
    #[test]
    fn only_step_headers_stream_into_the_session() {
        assert_eq!(
            build_step_header("#7 [3/5] RUN npm ci").as_deref(),
            Some("[3/5] RUN npm ci")
        );
        assert_eq!(
            build_step_header("#2 [internal] load build definition from Dockerfile").as_deref(),
            Some("[internal] load build definition from Dockerfile")
        );
        for noise in [
            "#7 0.412 added 231 packages",
            "#7 DONE 1.2s",
            "#7 CACHED",
            "Sending build context to Docker daemon",
            "Step 3/5 : RUN npm ci",
            "#abc [x] not a number",
        ] {
            assert!(
                build_step_header(noise).is_none(),
                "streamed noise: {noise}"
            );
        }
    }

    #[test]
    fn built_image_tags_are_deterministic_and_session_scoped() {
        let a = image_name_for("3f2a9b1c-4d5e-6789-abcd-ef0123456789");
        assert_eq!(a, image_name_for("3f2a9b1c-4d5e-6789-abcd-ef0123456789"));
        assert!(a.starts_with("fleetify-img-"));
        assert_ne!(a, image_name_for("00000000-1111-2222-3333-444444444444"));
    }

    /// Relative is the normal case ("Dockerfile", "docker-compose.yml");
    /// an absolute path must pass through untouched rather than being
    /// glued onto the project dir.
    #[test]
    fn project_files_resolve_relative_to_the_workdir() {
        let rel = resolve_project_file("/home/me/proj", "docker/Dockerfile.dev");
        assert_eq!(
            rel,
            std::path::Path::new("/home/me/proj/docker/Dockerfile.dev")
        );
        let abs = if cfg!(windows) {
            r"C:\x\Dockerfile"
        } else {
            "/x/Dockerfile"
        };
        assert_eq!(
            resolve_project_file("/home/me/proj", abs),
            std::path::Path::new(abs)
        );
    }
}

#[cfg(test)]
mod pull_hint_tests {
    use super::pull_error_hint;

    /// The live case: typesense/typesense exists with 1300+ tags and no
    /// `latest`. Docker's "not found" reads as "no such image"; the hint
    /// names the actual problem — the implied tag.
    #[test]
    fn a_tagless_not_found_gets_the_latest_tag_hint() {
        let hint = pull_error_hint(
            "typesense/typesense",
            "docker.io/typesense/typesense:latest: not found",
        )
        .expect("should hint");
        assert!(hint.contains("typesense/typesense:latest"), "{hint}");
        assert!(hint.contains("versioned tags"), "{hint}");
        assert!(!hint.contains("  "), "double spaces leaked into: {hint}");
    }

    /// An explicit tag failing really does mean what docker said.
    #[test]
    fn an_explicit_tag_gets_no_hint() {
        assert!(pull_error_hint(
            "typesense/typesense:99.9",
            "typesense/typesense:99.9: not found"
        )
        .is_none());
    }

    /// A registry PORT is not a tag: `host:5000/img` still implies latest.
    #[test]
    fn a_registry_port_is_not_mistaken_for_a_tag() {
        assert!(pull_error_hint(
            "registry.local:5000/team/img",
            "registry.local:5000/team/img:latest: not found"
        )
        .is_some());
    }

    /// Other failures (auth, network) keep their own message unpolluted.
    #[test]
    fn non_not_found_errors_get_no_hint() {
        assert!(pull_error_hint("busybox", "unauthorized: authentication required").is_none());
    }
}

#[cfg(test)]
mod install_failure_tests {
    use super::install_failure_detail;

    /// The real-world shape: a service image (database, search engine) with
    /// no package tooling. The raw `npm: not found` reads like an installer
    /// bug; the message must say the image cannot host the agent and point
    /// at the two actual fixes.
    #[test]
    fn a_missing_tool_names_the_image_as_the_problem() {
        let d = install_failure_detail(
            "claude",
            "npm install -g @anthropic-ai/claude-code",
            "sh: npm: not found",
        );
        assert!(d.contains("no `npm`"), "{d}");
        assert!(d.contains("node:22"), "{d}");
        assert!(d.contains("Compose"), "{d}");
        // The python patch tooling once collapsed Rust line-continuations
        // into literal space runs, and the mangled text shipped to the
        // user's screen ("host the              agent"). Never again.
        assert!(!d.contains("  "), "double spaces leaked into: {d}");
    }

    /// docker's own phrasing for a missing exec target must match too.
    #[test]
    fn dockers_executable_not_found_phrasing_matches() {
        let d = install_failure_detail(
            "cursor",
            "curl https://cursor.com/install -fsS | bash",
            r#"OCI runtime exec failed: "curl": executable file not found in $PATH"#,
        );
        assert!(d.contains("no `curl`"), "{d}");
    }

    /// A tool the command never uses must not be blamed for the failure.
    #[test]
    fn only_tools_the_command_uses_are_considered() {
        let d = install_failure_detail(
            "codex",
            "npm install -g @openai/codex",
            "sh: curl: not found",
        );
        assert!(!d.contains("no `curl`"), "{d}");
        assert!(d.contains("automatically"), "{d}");
    }

    /// Network/auth failures keep the raw reason — they are not the image's
    /// fault and the dev-image advice would be wrong.
    #[test]
    fn other_failures_keep_the_raw_reason() {
        let d = install_failure_detail(
            "codex",
            "npm install -g @openai/codex",
            "npm ERR! network request failed",
        );
        assert!(d.contains("network request failed"), "{d}");
        assert!(!d.contains("Compose"), "{d}");
    }
}

#[cfg(test)]
mod install_memory_tests {
    use super::*;

    /// The pre-flight's generic "not installed" persists while the setup
    /// step that EXPLAINS it is transient — so the reason has to be
    /// rememberable after the pill is gone.
    #[test]
    fn a_recorded_failure_is_readable_until_cleared() {
        let k = key("memtest-c1", "claude");
        install_failures()
            .lock()
            .unwrap()
            .insert(k.clone(), "this image has no `npm`".into());
        assert_eq!(
            last_install_failure("memtest-c1", "claude-code").as_deref(),
            Some("this image has no `npm`")
        );
        // Success clears it — the reason stops being true.
        install_failures().lock().unwrap().remove(&k);
        assert!(last_install_failure("memtest-c1", "claude-code").is_none());
    }

    /// Keyed per agent: codex failing must not explain a claude refusal.
    #[test]
    fn failures_are_scoped_to_the_agent_that_failed() {
        install_failures()
            .lock()
            .unwrap()
            .insert(key("memtest-c2", "codex"), "no npm".into());
        assert!(last_install_failure("memtest-c2", "claude-code").is_none());
        assert!(last_install_failure("memtest-c2", "codex-cli").is_some());
        install_failures()
            .lock()
            .unwrap()
            .remove(&key("memtest-c2", "codex"));
    }
}
