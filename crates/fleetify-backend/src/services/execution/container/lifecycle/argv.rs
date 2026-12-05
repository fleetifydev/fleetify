//! The `docker` command lines the lifecycle runs.

use super::*;

/// What to provision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpec {
    pub image: ContainerImage,
    /// Host directory to bind-mount as the workspace — the git worktree when
    /// the session has one, so the agent edits the user's real checkout.
    pub host_workdir: String,
    /// Workspace-relative paths (`/`-separated) mounted read-only on top of
    /// the workspace: what host git reads or runs from
    /// ([`super::super::git_paths::readonly_paths`]).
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
        v.push(format!(
            "{}:host-gateway",
            super::super::credentials::HOST_GATEWAY
        ));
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
