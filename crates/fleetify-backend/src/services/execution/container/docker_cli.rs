//! The local `docker` CLI: running it, the container-id check, and the
//! agent-presence probe. The Docker router and the container lifecycle
//! both call it.

pub(crate) fn container_id_re() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]*$").expect("container_id_re"))
}

pub(crate) fn docker_path() -> Option<std::path::PathBuf> {
    which::which("docker").ok()
}

/// Run a docker subprocess and return `(rc, stdout, stderr)`. Times
/// out at `timeout_secs`; on timeout returns 124 + the same
/// "Timed out talking to the Docker daemon." message Python emits.
pub(crate) async fn run_docker(cmd: &[&str], timeout_secs: u64) -> (i32, String, String) {
    run_docker_inner(cmd, None, timeout_secs).await
}

/// [`run_docker`] with `input` written to the command's stdin, for content
/// that must not ride the argv, such as a sign-in file.
pub(crate) async fn run_docker_with_input(
    cmd: &[&str],
    input: &[u8],
    timeout_secs: u64,
) -> (i32, String, String) {
    run_docker_inner(cmd, Some(input), timeout_secs).await
}

pub(crate) async fn run_docker_inner(
    cmd: &[&str],
    input: Option<&[u8]>,
    timeout_secs: u64,
) -> (i32, String, String) {
    let started = std::time::Instant::now();
    let logged = sanitize_docker_argv(cmd);
    let stdin = if input.is_some() {
        std::process::Stdio::piped()
    } else {
        std::process::Stdio::null()
    };
    let mut child = match fleetify_core::process::tokio_command("docker")
        .args(cmd)
        .stdin(stdin)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // Killed when the timeout drops it: left running, every timed-out
        // call (a poll against a hung daemon or host) stayed behind.
        .kill_on_drop(true)
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return (-1, String::new(), format!("spawn docker failed: {e}")),
    };
    // Feed stdin while the output is read, so neither side waits on a full
    // pipe. Dropping the handle closes stdin, which ends the input.
    let pipe = child.stdin.take();
    let feed = async move {
        if let (Some(mut pipe), Some(data)) = (pipe, input) {
            use tokio::io::AsyncWriteExt;
            // A failed write shows up as the command's own exit code.
            let _ = pipe.write_all(data).await;
        }
    };
    let wait = tokio::time::timeout(std::time::Duration::from_secs(timeout_secs), async {
        let ((), out) = tokio::join!(feed, child.wait_with_output());
        out
    })
    .await;
    let out = match wait {
        Err(_) => (
            124,
            String::new(),
            "Timed out talking to the Docker daemon.".into(),
        ),
        Ok(Err(e)) => (-1, String::new(), e.to_string()),
        Ok(Ok(o)) => (
            o.status.code().unwrap_or(0),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
    };
    // Every docker CLI call the app makes, one greppable line each
    // (`fleetify::docker`) — argv, exit code, duration. Failures at warn so
    // a broken flow stands out of a default info-level terminal; successes
    // at debug to keep the hot path quiet. Env VALUES are redacted before
    // logging: exec/run argv carries -e API_KEY=… pairs.
    //
    // An expected miss is not a failure: `command -v claude` answering
    // "absent" exits 1/127 with NOTHING on stderr, and every provisioning
    // pass probes like that on purpose — logging those as `docker FAILED`
    // filled the terminal with warnings for a flow that was working
    // exactly as designed. Real failures say why on stderr and stay warn.
    if out.0 == 0 || is_expected_miss(out.0, &out.2) {
        tracing::debug!(
            target: "fleetify::docker",
            argv = %logged,
            rc = out.0,
            ms = started.elapsed().as_millis() as u64,
            "docker"
        );
    } else {
        tracing::warn!(
            target: "fleetify::docker",
            argv = %logged,
            rc = out.0,
            ms = started.elapsed().as_millis() as u64,
            stderr = %out.2.trim().lines().last().unwrap_or(""),
            "docker FAILED"
        );
    }
    out
}

/// A non-zero exit that answers a question rather than reporting a
/// failure: probe-style commands (`command -v`, `test -f`) exit 1/127 with
/// an empty stderr when the answer is simply "no".
pub(crate) fn is_expected_miss(rc: i32, stderr: &str) -> bool {
    matches!(rc, 1 | 127) && stderr.trim().is_empty()
}

/// The argv as one loggable string, with env VALUES masked.
///
/// `docker exec -e XAI_API_KEY=xai-… id claude` must never reach the log
/// with the key intact — names are enough to debug ("was the key passed at
/// all?"), matching the header-names-only precedent in the claude bridge.
pub(crate) fn sanitize_docker_argv(cmd: &[&str]) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(cmd.len() + 1);
    parts.push("docker".to_string());
    let mut mask_next = false;
    for a in cmd {
        if mask_next {
            mask_next = false;
            match a.split_once('=') {
                Some((k, _)) => parts.push(format!("{k}=***")),
                None => parts.push("***".to_string()),
            }
            continue;
        }
        if *a == "-e" || *a == "--env" {
            mask_next = true;
        }
        parts.push((*a).to_string());
    }
    parts.join(" ")
}

pub(crate) fn agent_name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// `command` is a POSIX shell builtin and `docker exec` does not start a
/// shell, so the probe has to go through `sh -c`. A bare
/// `docker exec <id> command -v claude` fails with "executable file not
/// found" regardless of whether the CLI is installed.
pub(crate) fn probe_script(agent: &str) -> String {
    format!("command -v {}", sh_quote(agent))
}

/// Run the agent-presence probe inside a container. Exposed to the
/// bridges so the spawn path can re-check just before a turn — the
/// picker's answer goes stale the moment the container is stopped or
/// replaced. The argv shape stays owned by this module.
pub(crate) async fn probe_agent_in_container(container_id: &str, agent: &str) -> bool {
    if !container_id_re().is_match(container_id) || !agent_name_ok(agent) {
        return false;
    }
    if docker_path().is_none() {
        return false;
    }
    let script = probe_script(agent);
    let (rc, _out, _err) = run_docker(&["exec", container_id, "sh", "-c", &script], 8).await;
    rc == 0
}

pub(crate) fn sh_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".into();
    }
    let escaped = value.replace('\'', r"'\''");
    format!("'{escaped}'")
}
