//! Installing the agent inside a container that lacks it.

use super::*;

/// Install the provider's CLI into a container Fleetify started, when it is
/// missing. Never runs against an attached container — that one belongs to
/// the user, and installing software into it uninvited is not ours to do.
///
/// Best-effort by design: a failure is reported as a setup step (naming the
/// real blocker, e.g. "npm: not found") and the turn's own pre-flight then
/// refuses with the standard not-installed message. The alternative —
/// failing provisioning outright — would brick the session for something
/// the user can fix by hand inside the container.
pub(super) async fn auto_install_agent(
    container_id: &str,
    provider_id: &str,
    tx: Option<&SetupTx>,
) {
    let Some(spec) = super::super::providers::spec_for(provider_id) else {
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
pub(super) fn install_failure_detail(binary: &str, install_cmd: &str, why: &str) -> String {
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
