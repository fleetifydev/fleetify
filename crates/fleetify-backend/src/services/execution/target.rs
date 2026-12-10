//! Where a session's agent process actually runs.
//!
//! The session's `project_path` carries the target. A plain filesystem
//! path means the host. A `docker://` marker means inside an already
//! running container — the marker is produced by the Container tab of
//! the source picker (`docker-container-panel.tsx`).
//!
//! A server session reads its target from its row's columns (see
//! `Session::exec_target`); its `project_path` holds only a display marker,
//! `ssh://<name><workdir>`. The bridge of a server turn gets the internal
//! `sshrun://<connection id><workdir>` marker as its cwd instead, which
//! parses as [`ExecTarget::Ssh`].
//!
//! Anything we cannot execute (an `ssh://` marker on its own, a malformed
//! marker) becomes `Unsupported` carrying a user-facing reason. It deliberately
//! does NOT fall back to `Local`: treating `docker://x/srv` as a local
//! directory is how a session silently runs in the wrong place, which is
//! the bug this module exists to remove.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecTarget {
    /// Spawn on the host, in `project_path`.
    Local,
    /// Spawn via `docker exec` inside `id`, working in `workdir`.
    Container { id: String, workdir: String },
    /// Run on the saved server `connection_id`, in `workdir` there. Only
    /// the server path starts it (`services::remote`); every spawn helper
    /// here refuses it.
    Ssh {
        connection_id: String,
        workdir: String,
    },
    /// Recognised but not executable. The string is shown to the user.
    Unsupported(String),
}

pub const DOCKER_SCHEME: &str = "docker://";
pub const SSH_SCHEME: &str = "ssh://";
/// The internal marker a server turn's bridge gets as its cwd:
/// `sshrun://<connection id><workdir>` ([`run_marker`]). Fleetify sets it;
/// a session's `project_path` never holds it.
pub const RUN_SCHEME: &str = "sshrun://";

/// What an `ssh://` folder that no saved server backs is told.
pub const SSH_UNTIED: &str = "This ssh:// folder isn't tied to a saved server. \
     Pick the server again from the source menu.";

/// What a `sshrun://` marker given as a session's folder is told.
const RUN_SET_BY_FLEETIFY: &str =
    "That folder is set by Fleetify. Pick the server from the source menu.";

/// The marker for a turn on the server `connection_id`, in `workdir`.
pub fn run_marker(connection_id: &str, workdir: &str) -> String {
    format!("{RUN_SCHEME}{connection_id}{workdir}")
}

/// `sshrun://<uuid></abs/path>` as a target. The id is a hyphenated uuid
/// (36 characters), so it ends where the path starts; the path must be
/// absolute on the server and hold no NUL.
fn parse_run_marker(rest: &str) -> ExecTarget {
    let parsed = rest.get(..36).zip(rest.get(36..)).filter(|(id, workdir)| {
        uuid::Uuid::parse_str(id).is_ok()
            && crate::services::remote::model::is_absolute_remote_path(workdir)
            && !workdir.contains('\0')
    });
    match parsed {
        Some((id, workdir)) => ExecTarget::Ssh {
            connection_id: id.to_string(),
            workdir: workdir.to_string(),
        },
        None => ExecTarget::Unsupported(RUN_SET_BY_FLEETIFY.into()),
    }
}

/// Mirrors `services::container::docker_cli::container_id_re`. Kept in sync on purpose:
/// an unvalidated id reaching `docker exec` could inject CLI flags
/// (`-v`, `--privileged`, …) into the argv we build.
fn valid_container_id(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// The schemes this module recognises. Anything else shaped like a URL
/// scheme is refused rather than treated as a host path — see `scheme_of`.
const KNOWN_SCHEMES: &[&str] = &[DOCKER_SCHEME, SSH_SCHEME, RUN_SCHEME];

/// The `<scheme>://` prefix of `s`, when it has one.
///
/// Deliberately strict: the head must be non-empty and pure ASCII
/// alphanumeric. That keeps every real filesystem path out — a Windows drive
/// (`C:\…`), a verbatim prefix (`\\?\C:\…`) and a POSIX filename containing a
/// colon all lack the `://`, and a path that somehow contained one would
/// still need an alphanumeric-only head to be mistaken for a scheme.
fn scheme_of(s: &str) -> Option<&str> {
    let i = s.find("://")?;
    let head = &s[..i];
    (!head.is_empty() && head.chars().all(|c| c.is_ascii_alphanumeric())).then(|| &s[..i + 3])
}

pub fn parse(project_path: &str) -> ExecTarget {
    if project_path.starts_with(SSH_SCHEME) {
        return ExecTarget::Unsupported(SSH_UNTIED.into());
    }
    if let Some(rest) = project_path.strip_prefix(RUN_SCHEME) {
        return parse_run_marker(rest);
    }
    let Some(rest) = project_path.strip_prefix(DOCKER_SCHEME) else {
        // An unrecognised scheme must NOT fall through to `Local`. Before
        // this guard a `podman://c1/work` silently became a host path, which
        // is the exact bug class the module exists to prevent — and the
        // reason the doc comment above promises it never degrades.
        return match scheme_of(project_path) {
            Some(other) if !KNOWN_SCHEMES.contains(&other) => ExecTarget::Unsupported(format!(
                "'{other}' targets aren't supported yet. Pick a local folder or a Docker container."
            )),
            _ => ExecTarget::Local,
        };
    };
    // `docker://<id>/<abs path>` — no colon, despite what the picker's
    // doc comment used to claim. Container ids cannot contain `/` (see
    // `valid_container_id`), so the first slash is an unambiguous split.
    let (id, workdir) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if !valid_container_id(id) {
        return ExecTarget::Unsupported(format!(
            "'{id}' is not a valid container id. Re-pick the container from the source menu."
        ));
    }
    ExecTarget::Container {
        id: id.to_string(),
        workdir: workdir.to_string(),
    }
}

/// True when host-side filesystem work — git, worktree carving — makes
/// sense for this path. False for a container (the files live inside it,
/// and the host git knows nothing about them), for a server, and for
/// anything we cannot execute at all.
pub fn is_host_path(project_path: &str) -> bool {
    matches!(parse(project_path), ExecTarget::Local)
}

/// Validate a session's `project_path` at create/patch time and return the
/// exact string to persist.
///
/// This replaces the raw `is_dir()` guard the session router used to inline.
/// `Path::new("docker://abc123/work").is_dir()` is always `false`, so that
/// guard made a container session impossible to create — the only way in was
/// a PATCH, which validated nothing at all.
///
/// Host paths are still canonicalised, and still stripped of the Windows
/// verbatim (`\\?\`) prefix, which several ACP agents reject. Container
/// markers are stored verbatim. Anything we cannot execute is refused with
/// the parser's own user-facing reason instead of a misleading "not a
/// directory". Neither server marker is taken: a server session's
/// `project_path` is written by the server path, never typed in.
pub fn validate_project_path(raw: &str) -> Result<String, String> {
    match parse(raw) {
        ExecTarget::Ssh { .. } => Err(RUN_SET_BY_FLEETIFY.into()),
        ExecTarget::Unsupported(reason) => Err(reason),
        ExecTarget::Container { .. } => Ok(raw.to_string()),
        ExecTarget::Local => {
            let resolved = fleetify_core::canonicalize_or_keep(std::path::Path::new(raw));
            if !resolved.is_dir() {
                return Err(format!(
                    "Project path does not exist or is not a directory: {raw}"
                ));
            }
            Ok(resolved.to_string_lossy().to_string())
        }
    }
}

/// Build the full argv for a spawn.
///
/// Local returns `[program, args…]` and ignores `envs` — the caller sets
/// those on the `Command` directly. Container wraps everything in
/// `docker exec`, where env vars must become `-e` flags positioned
/// **before** the container id; anything after the id is an argument to
/// the in-container program instead of to docker.
///
/// Returning a plain `Vec<String>` rather than a configured `Command`
/// keeps this pure, so the whole container path is unit-testable with no
/// Docker daemon anywhere in sight.
pub fn build_argv(
    target: &ExecTarget,
    program: &str,
    args: &[String],
    envs: &[(String, String)],
) -> Result<Vec<String>, String> {
    match target {
        ExecTarget::Local => {
            let mut v = Vec::with_capacity(args.len() + 1);
            v.push(program.to_string());
            v.extend(args.iter().cloned());
            Ok(v)
        }
        ExecTarget::Container { id, workdir } => {
            let mut v = vec![
                "docker".to_string(),
                "exec".to_string(),
                "-i".to_string(),
                "-w".to_string(),
                workdir.clone(),
            ];
            // Names only. The values are often credentials, and anything on
            // a command line is readable by every local user while the turn
            // runs. `docker exec -e NAME` copies NAME from the docker
            // client's environment, where `spawn::command` puts the values.
            for (k, _) in envs {
                v.push("-e".to_string());
                v.push(k.clone());
            }
            v.push(id.clone());
            v.push(program.to_string());
            v.extend(args.iter().cloned());
            Ok(v)
        }
        ExecTarget::Ssh { .. } => Err("A server session starts through its connection.".into()),
        ExecTarget::Unsupported(reason) => Err(reason.clone()),
    }
}

#[cfg(test)]
mod tests;
