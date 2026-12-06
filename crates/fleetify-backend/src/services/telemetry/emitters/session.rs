//! Session lifecycle, cost, status, activity and heartbeat events.

use super::*;

#[allow(clippy::too_many_arguments)]
pub async fn emit_session_start(
    session_id: &str,
    tool: &str,
    model: Option<&str>,
    status: &str,
    title: Option<&str>,
    project_path: Option<&str>,
    started_at: DateTime<Utc>,
) -> Result<()> {
    enqueue_payload(json!({
        "kind": "session_start",
        "local_session_id": session_id,
        "tool": tool,
        "model": model,
        "status": status,
        "session_title": trunc(title, TITLE_MAX),
        "project_path": trunc(project_path, PATH_MAX),
        "occurred_at": iso_utc(started_at),
    }))
    .await
}

pub async fn emit_session_stop(
    session_id: &str,
    tool: &str,
    stopped_at: DateTime<Utc>,
) -> Result<()> {
    enqueue_payload(json!({
        "kind": "session_stop",
        "local_session_id": session_id,
        "tool": tool,
        "status": "stopped",
        "occurred_at": iso_utc(stopped_at),
    }))
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn emit_cost(
    session_id: &str,
    model: &str,
    input_tokens: i64,
    output_tokens: i64,
    cache_read: i64,
    cache_write: i64,
    cost_usd: f64,
    timestamp: DateTime<Utc>,
    routing_decision_id: Option<&str>,
) -> Result<()> {
    let mut payload = json!({
        "kind": "cost",
        "local_session_id": session_id,
        "model": model,
        "input_tokens": input_tokens,
        "output_tokens": output_tokens,
        "cache_read": cache_read,
        "cache_write": cache_write,
        // String for numeric precision — backend stores as NUMERIC(20,8).
        "cost_usd": format!("{cost_usd:.6}"),
        "occurred_at": iso_utc(timestamp),
    });
    if let Some(id) = routing_decision_id {
        payload
            .as_object_mut()
            .expect("payload constructed via json!({...}) is always an object")
            .insert("routing_decision_id".into(), json!(id));
    }
    enqueue_payload(payload).await
}

pub async fn emit_status_change(session_id: &str, status: &str, when: DateTime<Utc>) -> Result<()> {
    enqueue_payload(json!({
        "kind": "status_change",
        "local_session_id": session_id,
        "status": status,
        "occurred_at": iso_utc(when),
    }))
    .await
}

pub async fn emit_activity(
    session_id: &str,
    activity_kind: &str,
    summary: Option<&str>,
    ts: DateTime<Utc>,
) -> Result<()> {
    enqueue_payload(json!({
        "kind": "activity",
        "local_session_id": session_id,
        "activity_kind": activity_kind,
        "activity_summary": trunc(summary, SUMMARY_MAX),
        "occurred_at": iso_utc(ts),
    }))
    .await
}

/// A session open in the app, as the heartbeat lists it: its random id
/// and its status, nothing else.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct OpenSession {
    pub local_session_id: String,
    pub status: String,
}

/// `open_sessions`, when known, lists every session open in the app right
/// now. The cloud keeps the dashboard's sessions for this device to exactly
/// these, so a session archived or deleted leaves the dashboard within a
/// heartbeat, with no `session_stop` needed, and one a crash cut off shows
/// the status the next start set (`idle`) instead of running. `None`
/// (the list couldn't be read) leaves the field out, and the cloud keeps
/// what it has; an empty list means no session is open.
pub async fn emit_heartbeat(
    occurred_at: DateTime<Utc>,
    open_sessions: Option<&[OpenSession]>,
) -> Result<()> {
    // The model catalog this device is actually serving. A staged rollout can't
    // be operated blind — without a version distribution across the fleet you
    // can't tell a release that reached 5% of devices from one that reached
    // everybody, and you can't spot a slice stuck on an old snapshot. Both
    // fields are absent until the first successful pointer probe (offline
    // first-run), which is itself the signal "this device has never reached the
    // catalog". Carries no content — just an identity the cloud published.
    let catalog = crate::services::model_catalog::active_catalog_version().await;
    let mut payload = json!({
        "kind": "device_heartbeat",
        "occurred_at": iso_utc(occurred_at),
        "catalog_commit": catalog.commit,
        "catalog_tag": catalog.tag,
        // Our staged-rollout slice, so the cloud can tell which catalog we
        // SHOULD be on without re-deriving the hash server-side — two
        // implementations of it in two languages would eventually disagree and
        // push devices into the wrong slice.
        "catalog_bucket": crate::services::model_catalog::device_rollout_bucket(),
        // The app version and OS, for the device list on the user's own
        // dashboard and, as totals only, fleetify.dev's usage statistics.
        // Never the hostname: it often carries the owner's name.
        "app_version": env!("CARGO_PKG_VERSION"),
        "platform": platform_tag(),
    });
    if let Some(open) = open_sessions {
        payload
            .as_object_mut()
            .expect("payload constructed via json!({...}) is always an object")
            .insert("open_sessions".into(), json!(open));
    }
    enqueue_payload(payload).await
}

/// The OS as dashboard sync reports it, with the same tags `app_started`
/// and `device.json` use.
fn platform_tag() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}
