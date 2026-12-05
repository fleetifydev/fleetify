//! Getting a session's container ready to run a turn.

use super::*;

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

pub(super) fn report(
    tx: Option<&SetupTx>,
    step: &'static str,
    detail: impl Into<String>,
    pct: Option<f32>,
) {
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

    if host_workdir.trim().is_empty()
        || !crate::services::execution::target::is_host_path(host_workdir)
    {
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
    let creds = super::super::credentials::resolve(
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
    let facts = super::super::git_paths::read_config_facts(workdir_path).await;
    super::super::git_paths::prepare(workdir_path, &facts);
    let readonly = super::super::git_paths::readonly_paths(workdir_path, &facts);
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
