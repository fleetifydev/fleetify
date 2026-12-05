//! The step a CLI bridge takes before it spawns its agent: where the turn
//! runs, and what must hold before a container turn is worth starting.

use crate::services::container::spawn::Preflight;
use crate::services::exec_target::{self, ExecTarget};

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
/// host spawn. So does a server target: the bridges that run on a server
/// start their agent through the connection, and every other one is
/// refused here, naming the agent.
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
