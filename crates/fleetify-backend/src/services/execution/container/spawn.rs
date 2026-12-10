//! The one spawn path every bridge uses.
//!
//! Before this module each bridge built its own
//! `Command::new(which(bin)).current_dir(cwd)`, which is why `claude-code`
//! was the only provider that ever worked in a container:
//!
//! * `current_dir("docker://abc/work")` fails with an opaque OS error, and
//! * a host-resolved binary path (or a Windows `.cmd` shim) does not exist on
//!   the other side of the boundary anyway.
//!
//! `argv_for` is deliberately pure so the whole container path stays
//! unit-testable with no Docker daemon in sight; `command` is the thin
//! wrapper that turns it into a configured process.

use crate::services::execution::container::providers::{spec_for, ContainerSupport};
use crate::services::execution::target::{build_argv, ExecTarget};

pub struct SpawnRequest<'a> {
    pub target: &'a ExecTarget,
    /// Canonical provider id (`codex-cli`, `claude-code`, …). Used to look up
    /// the in-container binary — ignored entirely for a `Local` target.
    pub provider_id: &'a str,
    /// Host-resolved program. Used verbatim for `Local`; never for a
    /// container, which uses the provider spec's bare binary name.
    pub host_program: &'a str,
    pub args: &'a [String],
    /// For `Local` these are set on the `Command`; for a container they
    /// become `-e` flags ahead of the container id. Either way they must be
    /// known before the argv exists.
    pub envs: &'a [(String, String)],
    /// Host working directory. Ignored for a container, whose working
    /// directory rides `docker exec -w`.
    pub cwd: &'a str,
    /// ACP bridges hold a long-lived JSON-RPC conversation over stdin, and
    /// `docker exec -i` carries it — but only if we actually pipe stdin.
    /// claude-code got away without it because it spawns one-shot.
    pub pipe_stdin: bool,
}

/// Resolve the program name to exec, refusing anything we cannot run.
fn program_for<'a>(req: &'a SpawnRequest<'a>) -> anyhow::Result<&'a str> {
    match req.target {
        ExecTarget::Local => Ok(req.host_program),
        ExecTarget::Unsupported(reason) => anyhow::bail!("{reason}"),
        // A server turn starts through its connection, never here.
        ExecTarget::Ssh { .. } => anyhow::bail!(
            "{}",
            crate::services::remote::profiles::unsupported_reason(req.provider_id)
        ),
        ExecTarget::Container { .. } => {
            let Some(spec) = spec_for(req.provider_id) else {
                // Refuse by name. Passing the host argv through `docker exec`
                // instead yields "executable file not found", which names
                // neither the provider nor the reason.
                anyhow::bail!(
                    "'{}' has no container profile yet, so Fleetify can't run it inside a \
                     container. Switch this session to a local folder.",
                    req.provider_id
                );
            };
            if let ContainerSupport::Unsupported(reason) = spec.support {
                anyhow::bail!("{reason}");
            }
            Ok(spec.binary)
        }
    }
}

/// Pure argv construction. `Local` → `[program, args…]`; `Container` →
/// `docker exec -i -w <dir> -e K=V … <id> <binary> args…`.
///
/// A Windows batch shim on the host (`codex.cmd`, `copilot.cmd`, …) is the
/// program itself, not `cmd /C <shim>`: Rust's `Command` runs a `.cmd` or
/// `.bat` through `cmd.exe` with the escaping batch files need, and refuses
/// an argument it can't pass safely. A hand-built `cmd /C` line got neither.
pub fn argv_for(req: &SpawnRequest) -> anyhow::Result<Vec<String>> {
    let program = program_for(req)?;
    build_argv(req.target, program, req.args, req.envs).map_err(|e| anyhow::anyhow!(e))
}

/// The working directory to hand to the **agent**, as opposed to the one we
/// hand to `docker exec`.
///
/// Several bridges tell the agent its own cwd a second time, over the
/// protocol rather than through the process — codex via `thread/start`,
/// other ACP agents via a session `cwd` field. Passing the host path there
/// points the agent at a directory that does not exist inside the container,
/// and the failure is a confusing "no such file" for the *project*, long
/// after the spawn appeared to succeed.
pub fn agent_workdir(target: &ExecTarget, host_cwd: &str) -> String {
    match target {
        ExecTarget::Container { workdir, .. } | ExecTarget::Ssh { workdir, .. } => workdir.clone(),
        _ => host_cwd.to_string(),
    }
}

/// The persistent not-installed refusal.
///
/// When auto-install already tried and failed, the WHY is folded in — the
/// setup step that carried it is transient, and "not installed. Install it
/// there" on an image that cannot host the agent sent the user in a circle.
fn missing_agent_message(binary: &str, container_id: &str, remembered: Option<&str>) -> String {
    match remembered {
        Some(reason) => format!(
            "The {binary} CLI is not installed in container '{container_id}', and installing it \
             automatically failed — {reason}"
        ),
        None => format!(
            "The {binary} CLI is not installed in container '{container_id}'. Install it there, \
             or switch this session to a local folder."
        ),
    }
}

/// What a container turn needs on top of what the bridge already built.
#[derive(Debug, Default, Clone)]
pub struct Preflight {
    /// Credential `-e` pairs to append before building the argv.
    pub envs: Vec<(String, String)>,
    /// Extra argv the CLI needs because the container replaced its sandbox.
    pub args: Vec<String>,
}

/// Everything that must be true before a container turn is worth spawning.
///
/// Runs three checks the bridges used to skip, duplicate, or discover the
/// hard way:
///
/// 1. **Is the CLI installed there?** The picker probed it at selection time,
///    but that answer goes stale the moment the container is stopped or
///    replaced. Cached for a minute per (container, agent) so this is not a
///    `docker exec` round trip on every message.
/// 2. **Can it authenticate?** Resolve the credential tiers and refuse HERE,
///    naming the fix, rather than letting the CLI fail mid-stream with its
///    own opaque auth error.
/// 3. **Does it need container-specific flags?** claude's
///    `--dangerously-skip-permissions` is the interesting one: the CLI
///    rejects it as root, and a plain `docker run` container is root, so the
///    flag depends on a probe rather than being static.
///
/// A `Local` target returns an empty `Preflight` without touching Docker;
/// a server target is refused (a server turn starts through its connection).
pub async fn preflight(
    target: &ExecTarget,
    provider_id: &str,
    mount_credentials: bool,
) -> anyhow::Result<Preflight> {
    if let ExecTarget::Ssh { .. } = target {
        anyhow::bail!(
            "{}",
            crate::services::remote::profiles::unsupported_reason(provider_id)
        );
    }
    let ExecTarget::Container { id, .. } = target else {
        return Ok(Preflight::default());
    };
    let Some(spec) = spec_for(provider_id) else {
        anyhow::bail!(
            "'{provider_id}' has no container profile yet, so Fleetify can't run it inside a \
             container. Switch this session to a local folder."
        );
    };
    if let ContainerSupport::Unsupported(reason) = spec.support {
        anyhow::bail!("{reason}");
    }

    if !super::lifecycle::probe_agent_cached(id, spec.binary).await {
        super::lifecycle::invalidate(id);
        anyhow::bail!(
            "{}",
            missing_agent_message(
                spec.binary,
                id,
                super::lifecycle::last_install_failure(id, provider_id).as_deref(),
            )
        );
    }

    let host_home = fleetify_core::user_home();
    let creds =
        super::credentials::resolve(provider_id, mount_credentials, Some(host_home.as_path()));
    if let Some(reason) = creds.missing_credential {
        anyhow::bail!("{reason}");
    }
    // Tier B's sign-in files were copied in when Fleetify provisioned the
    // container (`lifecycle::ensure_ready`), so nothing to do with them on
    // the exec path. An attached container is the user's own and gets no
    // copy.

    let mut args: Vec<String> = spec.sandbox_args.iter().map(|s| s.to_string()).collect();
    if provider_id == "claude-code" {
        // claude-code refuses --dangerously-skip-permissions when it runs as
        // root, and a plain `docker run` container IS root. Adding it blindly
        // would break the common case with an error that reads like a CLI
        // bug, so it waits on the probe.
        let user = super::lifecycle::container_user(id).await;
        if user != "root" {
            args.push("--dangerously-skip-permissions".to_string());
        } else {
            tracing::info!(
                target: "fleetify::container",
                container = %id,
                "container runs as root — withholding --dangerously-skip-permissions (the CLI rejects it as root)"
            );
        }
    }

    Ok(Preflight {
        envs: creds.envs,
        args,
    })
}

/// Build the configured `Command`.
///
/// `Local` keeps every host-only behaviour — working directory, env on the
/// `Command`, and the canonical-PATH fix that stops cmd.exe's 8191-character
/// truncation from stripping `node`/`git` out of a `.cmd` shim. A container
/// keeps only the env: the working directory rides `-w`, each env name rides
/// `-e NAME`, and its value sits on the docker client's own environment,
/// where `docker exec` copies it from, so no value appears on a command line.
/// The host's PATH is irrelevant to a process on the other side.
pub fn command(req: &SpawnRequest) -> anyhow::Result<tokio::process::Command> {
    let argv = argv_for(req)?;
    let mut cmd = fleetify_core::process::tokio_command(&argv[0]);
    cmd.args(&argv[1..])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if req.pipe_stdin {
        cmd.stdin(std::process::Stdio::piped());
    }
    for (k, v) in req.envs {
        cmd.env(k, v);
    }
    if matches!(req.target, ExecTarget::Local) {
        if !req.cwd.is_empty() {
            cmd.current_dir(req.cwd);
        }
        crate::bridges::apply_clean_path(&mut cmd);
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod missing_agent_tests {
    use super::missing_agent_message;

    /// With a remembered install failure the error must explain, not
    /// circle: "install it there" on an image with no npm is a dead end.
    #[test]
    fn a_remembered_failure_replaces_the_circular_advice() {
        let m = missing_agent_message(
            "claude",
            "abc",
            Some("Couldn't install claude: this image has no `npm`, so it can't host the agent."),
        );
        assert!(m.contains("no `npm`"), "{m}");
        assert!(
            !m.contains("Install it there"),
            "circular advice must be gone: {m}"
        );
    }

    #[test]
    fn no_memory_keeps_the_plain_refusal() {
        let m = missing_agent_message("codex", "abc", None);
        assert!(m.contains("Install it there"), "{m}");
    }
}
