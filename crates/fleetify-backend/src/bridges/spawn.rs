//! The step a CLI bridge takes before it spawns its agent: where the turn
//! runs, what must hold before a container turn is worth starting, and the
//! context of a turn on a server.

use crate::services::container::spawn::Preflight;
use crate::services::exec_target::{self, ExecTarget};
use crate::services::remote::model::is_absolute_remote_path;
use crate::services::remote::run::RunContext;

/// Where a turn runs and what its container needs.
pub(crate) struct SpawnPlan {
    pub target: ExecTarget,
    /// The turn runs inside a container: host paths (the account's
    /// HOME/XDG overrides, the MCP sidecars) stop at its boundary.
    pub in_container: bool,
    /// Credential env and extra argv a container turn needs; empty on the
    /// host.
    pub preflight: Preflight,
}

/// Where a turn of `provider_id` for `project_path` runs. A target the
/// agent can't run in (an `ssh://` folder, an unknown scheme, a bad
/// container id) fails with its reason rather than falling through to a
/// host spawn. So does a server target: a bridge that runs on a server
/// takes it through [`place`] first, so one that reaches here can't, and
/// is refused, naming the agent.
pub(crate) fn locate(project_path: &str, provider_id: &str) -> anyhow::Result<(ExecTarget, bool)> {
    let target = exec_target::parse(project_path);
    match &target {
        ExecTarget::Unsupported(reason) => anyhow::bail!("{reason}"),
        ExecTarget::Ssh { .. } => anyhow::bail!(
            "{}",
            crate::services::remote::profiles::unsupported_reason(provider_id)
        ),
        ExecTarget::Local | ExecTarget::Container { .. } => {}
    }
    let in_container = matches!(target, ExecTarget::Container { .. });
    Ok((target, in_container))
}

/// The context of `provider_id`'s turn on a server, when `target` is one,
/// and the agent's binary there. The turn's check registered it
/// (`engine::remote_turn`), and it has to name the marker's server, folder
/// and agent: a marker alone runs nothing, and a context that doesn't
/// match fails with [`NOT_READY`](crate::services::remote::run::NOT_READY).
pub(crate) fn server_context(
    session_id: &str,
    target: &ExecTarget,
    provider_id: &str,
) -> anyhow::Result<Option<(std::sync::Arc<RunContext>, String)>> {
    let ExecTarget::Ssh {
        connection_id,
        workdir,
    } = target
    else {
        return Ok(None);
    };
    // The home is where the run's files are staged: a check that gave none
    // isn't one to start on.
    let ctx = crate::services::remote::run::current(session_id).filter(|ctx| {
        ctx.connection.id == *connection_id
            && ctx.workdir == *workdir
            && ctx.profile.is_some_and(|p| p.provider_id == provider_id)
            && is_absolute_remote_path(&ctx.home)
    });
    let Some(ctx) = ctx else {
        anyhow::bail!(crate::services::remote::run::NOT_READY);
    };
    let Some(program) = ctx.binary.clone().filter(|b| !b.is_empty()) else {
        anyhow::bail!(crate::services::remote::run::NOT_READY);
    };
    Ok(Some((ctx, program)))
}

/// Where a CLI bridge's turn runs, for a bridge that can run its agent on
/// a server too.
pub(crate) enum Place {
    /// On this machine or in a container, as [`prepare`] plans it.
    Here(SpawnPlan),
    /// On a server: the context the turn's check registered, and the
    /// agent's binary there ([`server_context`]).
    Server {
        run: std::sync::Arc<RunContext>,
        program: String,
    },
}

impl Place {
    /// The server context, when the turn runs on a server.
    pub(crate) fn server(&self) -> Option<&RunContext> {
        match self {
            Place::Server { run, .. } => Some(run),
            Place::Here(_) => None,
        }
    }

    /// Whether the turn runs on a server whose policy is read only: an ACP
    /// bridge then turns down every permission request that isn't a read
    /// (`AcpClient::deny_writes`).
    pub(crate) fn read_only(&self) -> bool {
        self.server().is_some_and(|run| {
            run.connection.policy == crate::services::remote::model::Policy::ReadOnly
        })
    }

    /// The project folder a bridge serves the agent's `fs/*` requests in:
    /// none on a server, whose files aren't on this machine, so the agent
    /// uses its own tools there (`acp::fs_capabilities` offers nothing).
    pub(crate) fn fs_root<'a>(&self, project_path: &'a str) -> &'a str {
        if self.server().is_some() {
            ""
        } else {
            project_path
        }
    }
}

/// [`prepare`] for a bridge that runs its agent on a server too: a server
/// target gives the context the turn's check registered
/// ([`server_context`], [`NOT_READY`](crate::services::remote::run::NOT_READY)
/// without one), anything else what [`prepare`] gives.
pub(crate) async fn place(
    session_id: &str,
    project_path: &str,
    provider_id: &str,
    mount_credentials: bool,
) -> anyhow::Result<Place> {
    let target = exec_target::parse(project_path);
    if let Some((run, program)) = server_context(session_id, &target, provider_id)? {
        return Ok(Place::Server { run, program });
    }
    Ok(Place::Here(
        prepare(project_path, provider_id, mount_credentials).await?,
    ))
}

/// The ssh that starts `program` with `args` in the folder of `run`, on
/// its server: `envs` and the key the turn forwards (§9.4) travel only in
/// the run's 0600 files (`agent_run`), stdin, stdout and stderr are piped,
/// and the run stops with the turn (`run::stop_runs`). Nothing of this
/// machine's account goes with it: the caller passes no `account_env`.
pub(crate) async fn server_command(
    session_id: &str,
    run: &RunContext,
    program: &str,
    args: &[String],
    envs: &[(String, String)],
) -> anyhow::Result<tokio::process::Command> {
    let run_id = crate::services::remote::agent_run::new_run_id();
    server_command_with(session_id, run, &run_id, program, args, envs, Vec::new()).await
}

/// [`server_command`] under run id `run_id` (`agent_run::new_run_id`),
/// staging `files` (`(name, bytes)`) next to the run first: each lands at
/// `agent_run::staged_path(&run.home, run_id, name)`, which `args` may
/// name (Pi's permission extension).
pub(crate) async fn server_command_with(
    session_id: &str,
    run: &RunContext,
    run_id: &str,
    program: &str,
    args: &[String],
    envs: &[(String, String)],
    files: Vec<(&'static str, Vec<u8>)>,
) -> anyhow::Result<tokio::process::Command> {
    let mut all = envs.to_vec();
    all.extend(run.forwarded_env.iter().cloned());
    crate::services::remote::run::spawn_agent(
        session_id,
        crate::services::remote::agent_run::AgentLaunch {
            run_id,
            program,
            args,
            envs: &all,
            workdir: &run.workdir,
            path: Some(&run.path),
            files,
        },
    )
    .await
}

/// [`locate`], then everything that must hold before a container turn is
/// worth spawning: the CLI is actually installed inside (cached: the
/// picker's answer goes stale the moment the container is stopped or
/// replaced, but re-asking uncached cost a docker round trip on every
/// message), and a credential can reach it. Refusing here names the fix;
/// the alternative is the CLI's own opaque failure mid-stream.
pub(crate) async fn prepare(
    project_path: &str,
    provider_id: &str,
    mount_credentials: bool,
) -> anyhow::Result<SpawnPlan> {
    let (target, in_container) = locate(project_path, provider_id)?;
    let preflight =
        crate::services::container::spawn::preflight(&target, provider_id, mount_credentials)
            .await?;
    Ok(SpawnPlan {
        target,
        in_container,
        preflight,
    })
}

/// Refuse a non-host execution target for a bridge that cannot run anywhere
/// but the host, surfacing the provider's own reason.
///
/// Used by the Antigravity SDK bridge, which does substantial host-side work
/// around the spawn (a sidecar, config written next to the agent), so it
/// cannot simply be wrapped in `docker exec`.
/// Failing here names the reason and the fix; failing at the spawn produces
/// an opaque OS error instead.
pub(crate) fn refuse_non_host_target(project_path: &str) -> anyhow::Result<()> {
    use crate::services::exec_target::{parse, ExecTarget};
    match parse(project_path) {
        ExecTarget::Local => Ok(()),
        ExecTarget::Unsupported(reason) => anyhow::bail!("{reason}"),
        ExecTarget::Ssh { .. } => anyhow::bail!(
            "{}",
            crate::services::remote::profiles::unsupported_reason("antigravity-sdk")
        ),
        ExecTarget::Container { .. } => {
            // Provider id is not threaded down here, and the caller is the
            // Antigravity SDK, so read the reason off the CLI entry: the
            // SDK's is equivalent and the CLI's is the stricter of the two.
            let reason = match crate::services::container::spec_for("antigravity-cli")
                .map(|s| s.support)
            {
                Some(crate::services::container::ContainerSupport::Unsupported(r)) => r,
                _ => {
                    "This agent can't run inside a container. Switch the session to a local folder."
                }
            };
            anyhow::bail!("{reason}")
        }
    }
}
