//! Copying the agent's credential files into a container.

use super::*;

/// Largest sign-in file copied in. Sign-in files are a few kilobytes; a file
/// far larger than that is not one.
const MAX_CREDENTIAL_BYTES: u64 = 1024 * 1024;

/// Read one sign-in file to copy. `Ok(None)` when this machine doesn't have
/// it, which is a normal answer: a provider may list a file per sign-in kind.
async fn read_credential_file(path: &std::path::Path) -> Result<Option<Vec<u8>>, String> {
    let meta = match tokio::fs::metadata(path).await {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !meta.is_file() {
        return Err("it isn't a file".into());
    }
    if meta.len() > MAX_CREDENTIAL_BYTES {
        return Err(format!(
            "it's larger than {} KiB",
            MAX_CREDENTIAL_BYTES / 1024
        ));
    }
    tokio::fs::read(path)
        .await
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Copy Tier B's sign-in files into a container Fleetify just started.
///
/// Once, at provisioning: a copy on every turn would overwrite a token the
/// container has refreshed since. Best-effort, like the auto-install: a file
/// this machine doesn't have, or a copy that fails, is reported as a setup
/// step and provisioning goes on; the agent then says it isn't signed in, and
/// the step said why.
pub(super) async fn copy_credentials(
    container_id: &str,
    copies: &[super::super::credentials::CredentialCopy],
    tx: Option<&SetupTx>,
) {
    if copies.is_empty() || !container_id_re().is_match(container_id) {
        return;
    }
    let mut copied = 0usize;
    let mut not_found: Vec<String> = Vec::new();
    for c in copies {
        let bytes = match read_credential_file(&c.source).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                not_found.push(c.source.display().to_string());
                continue;
            }
            Err(why) => {
                tracing::warn!(
                    target: "fleetify::container",
                    container = container_id,
                    file = %c.source.display(),
                    "couldn't read a sign-in file to copy in: {why}"
                );
                report(
                    tx,
                    "start",
                    format!("Couldn't copy {} in: {why}", c.source.display()),
                    None,
                );
                continue;
            }
        };
        let argv = credential_copy_argv(container_id, c.target);
        let refs: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
        let (rc, _, err) = run_docker_with_input(&refs, &bytes, 20).await;
        if rc == 0 {
            copied += 1;
        } else {
            let why = last_line(&err).unwrap_or_else(|| format!("exit code {rc}"));
            tracing::warn!(
                target: "fleetify::container",
                container = container_id,
                target_file = c.target,
                rc,
                "couldn't copy a sign-in file in: {why}"
            );
            report(
                tx,
                "start",
                format!("Couldn't copy your sign-in into the container: {why}"),
                None,
            );
        }
    }
    if copied > 0 {
        report(tx, "start", "Copied your sign-in into the container", None);
    } else if !not_found.is_empty() {
        report(
            tx,
            "start",
            format!(
                "No sign-in to copy in: {} isn't on this machine. Sign the agent in inside the \
                 container, or set its API key in Fleetify.",
                not_found.join(", ")
            ),
            None,
        );
    }
}
