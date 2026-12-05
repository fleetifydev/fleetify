//! Pulling an image, or building one from the project's Dockerfile.

use super::*;

/// Longest a Dockerfile build may run before setup gives up on it. Generous:
/// a cold build of a large image can take many minutes; this only frees a
/// session whose build is stuck.
const BUILD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45 * 60);

/// Is the image already on this machine?
pub(super) async fn image_present(image: &ContainerImage) -> bool {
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
pub(super) async fn pull_image(image: &ContainerImage, tx: Option<&SetupTx>) -> anyhow::Result<()> {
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
pub(super) fn is_layer_id(s: &str) -> bool {
    s.len() == 12
        && s.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Resolve a Dockerfile / compose path against the session's host workdir.
/// Relative paths are the normal case ("Dockerfile", "docker-compose.yml");
/// absolute ones are accepted as-is.
pub(super) fn resolve_project_file(host_workdir: &str, file: &str) -> std::path::PathBuf {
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
pub(super) async fn build_image(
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
pub(super) fn pull_error_hint(image: &str, err: &str) -> Option<String> {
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
pub(super) fn build_step_header(line: &str) -> Option<String> {
    let rest = line.strip_prefix('#')?;
    let (num, rest) = rest.split_once(' ')?;
    if num.is_empty() || !num.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let rest = rest.trim();
    rest.starts_with('[').then(|| rest.to_string())
}
