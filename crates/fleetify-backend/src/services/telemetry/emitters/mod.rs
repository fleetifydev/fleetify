//! Event extraction layer — the ONLY path from local agent loop to
//! cloud. Faithful subset of `services/telemetry/emitters.py`.
//!
//! Each `emit_*` function:
//!   1. Truncates user-supplied strings to wire-safe lengths.
//!   2. Generates a client-assigned UUID v4 to identify the event.
//!   3. While cloud sync is on (`cloud_gate`), persists the event's
//!      `cloud_view` via `outbox::enqueue`.
//!   4. Pulses `event_available` so the WS client flushes the new event
//!      immediately instead of waiting on its poll cadence.
//!
//! Privacy tier for the cloud: session titles and project folder names
//! allowed; never activity summaries, full paths, prompt / file content
//! or command stdio.

use std::path::Path;
use std::sync::OnceLock;

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use tokio::sync::Notify;

use super::outbox;
use crate::services::routing::traits::{AgentKind, TaskFlow};
use crate::session_backends::{refuses, Sink, Taken};

mod privacy;
mod provider;
mod routing;
mod session;

pub(crate) use privacy::*;
pub use provider::*;
pub use routing::*;
pub use session::*;

pub const TITLE_MAX: usize = 200;

pub const PATH_MAX: usize = 512;

pub const SUMMARY_MAX: usize = 256;

/// Truncation cap for routing rationale (privacy + outbox payload size).
pub const RATIONALE_MAX: usize = 200;

/// Truncation cap for router error messages.
pub const ERROR_MAX: usize = 500;

/// Signal the WS client (when it lands) that new events are ready. The
/// client awaits this and flushes whenever it fires.
pub fn event_available() -> &'static Notify {
    static N: OnceLock<Notify> = OnceLock::new();
    N.get_or_init(Notify::new)
}

fn trunc(s: Option<&str>, n: usize) -> Option<String> {
    s.map(|s| {
        if s.chars().count() <= n {
            s.to_string()
        } else {
            s.chars().take(n).collect()
        }
    })
}

fn iso_utc(dt: DateTime<Utc>) -> String {
    // Cloud's zod schema requires `z.iso.datetime({ offset: true })` —
    // chrono's `to_rfc3339()` already emits an offset (`Z` or `+00:00`).
    dt.to_rfc3339()
}

async fn enqueue_payload(payload: Value) -> Result<()> {
    // No-auth dev mode: never enqueue. The WS client and heartbeat loop
    // are also skipped at startup, so without this guard the outbox
    // would grow unbounded with no consumer.
    if crate::auth::is_no_auth() {
        return Ok(());
    }
    let cloud = if super::cloud_enabled() {
        enqueue_for_cloud(&payload).await
    } else {
        Ok(())
    };
    // Fan out to the PostHog sink whatever the cloud gate says: it has its
    // own consent gate, and its mapper hashes the full project path and
    // drops summaries, so it gets the original payload. No-op when its
    // gate is closed or POSTHOG_API_KEY is unset.
    super::posthog::enqueue_if_enabled(&payload).await;
    cloud
}

async fn enqueue_for_cloud(payload: &Value) -> Result<()> {
    // Nothing of a session another backend holds is synced.
    if refuses(Sink::DashboardSync, Taken::Json(payload)) {
        return Ok(());
    }
    let event_id = uuid::Uuid::new_v4().to_string();
    outbox::enqueue(&event_id, &cloud_view(payload)).await?;
    if !super::cloud_enabled() {
        // Sync was turned off while this row was being written, and the
        // purge may have run before it landed. Drop it so nothing stays
        // queued.
        outbox::mark_acked(&event_id).await?;
        return Ok(());
    }
    tracing::info!(
        target: "fleetify.telemetry.emit",
        "telemetry: enqueued kind={} id={} session={}",
        payload.get("kind").and_then(|v| v.as_str()).unwrap_or(""),
        event_id,
        payload
            .get("local_session_id")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    );
    // `notify_one`, not `notify_waiters`: the WS loop is the only consumer,
    // and `notify_waiters` stores nothing for a loop that is busy sending
    // when it fires. The events that end a turn (idle status, cost) come
    // milliseconds apart, so all but the first were missed and waited for
    // the next heartbeat, up to a minute, while the dashboard showed the
    // session as still running.
    event_available().notify_one();
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cloud_sync_tests;

#[cfg(test)]
mod routing_emitter_tests;
