//! Stopping a turn inside a container and removing what Fleetify made.

use super::*;

/// A session id safe to place in the kill script: Fleetify's ids are UUIDs.
pub(super) fn is_plain_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Stop one session's agent inside a container, best-effort.
pub async fn kill_in_container(container_id: &str, session_id: &str) {
    if !container_id_re().is_match(container_id) || !is_plain_session_id(session_id) {
        return;
    }
    let argv = kill_in_container_argv(container_id, session_id);
    let refs: Vec<&str> = argv[1..].iter().map(|s| s.as_str()).collect();
    let (rc, _, err) = run_docker(&refs, 6).await;
    if rc != 0 {
        tracing::warn!(
            target: "fleetify::container",
            container = container_id,
            rc,
            "in-container kill failed: {}",
            err.trim()
        );
        invalidate(container_id);
    }
}

/// Remove the image a session's Dockerfile build produced. Best-effort —
/// a shared layer being in use is not an error worth surfacing.
pub async fn remove_built_image(session_id: &str) {
    let tag = image_name_for(session_id);
    let _ = run_docker(&["image", "rm", "-f", &tag], 30).await;
}

/// Tear down a container Fleetify provisioned.
///
/// Only ever called for `docker-run`. An attached container belongs to the
/// user and is deliberately left alone — deleting a Fleetify session must not
/// stop something they started themselves.
pub async fn teardown_provisioned(container_id: &str) {
    if !container_id_re().is_match(container_id) {
        return;
    }
    let (_rc, _, _) = run_docker(&["rm", "-f", container_id], 20).await;
    invalidate(container_id);
}
