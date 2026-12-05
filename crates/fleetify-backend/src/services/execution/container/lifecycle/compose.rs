//! Containers from the project's compose file.

use super::*;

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

/// The compose flavour of [`ensure_ready`].
///
/// The stack belongs to the user: `docker compose up -d` is idempotent (a
/// running stack is a fast no-op), Fleetify only ever *starts* it, and
/// session delete leaves it alone entirely. The one container Fleetify
/// touches beyond that is the chosen service's — to exec the agent, and to
/// install the CLI into it when missing (which the user opted into by
/// picking compose as the source).
pub(super) async fn ensure_compose(
    pool: &sqlx::SqlitePool,
    session: &crate::models::session::Session,
    host_workdir: &str,
    tx: Option<&SetupTx>,
) -> anyhow::Result<String> {
    if host_workdir.trim().is_empty()
        || !crate::services::execution::target::is_host_path(host_workdir)
    {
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
    if let Some(spec) = super::super::providers::spec_for(&session.tool) {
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
