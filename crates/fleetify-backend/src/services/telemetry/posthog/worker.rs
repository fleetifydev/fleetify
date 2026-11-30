//! Background drain loop for the PostHog outbox.
//!
//! Driven by either:
//!   - A pulse on `event_available()` (fires when an event is enqueued
//!     or the runtime gate flips on)
//!   - A 10-second tick (catches missed pulses + retries failed batches)
//!
//! On each iteration:
//!   1. If the runtime gate is closed → idle.
//!   2. Drop poison-pill rows (attempt_count >= POISON_THRESHOLD; only tries
//!      PostHog answered count, so an outage never drops events).
//!   3. Drain up to MAX_PER_BATCH events from the outbox.
//!   4. POST to PostHog /batch and translate the outcome into outbox ops.
//!
//! The notify is its own static (not shared with the WS client) so a
//! Fleetify cloud event doesn't wake the PostHog worker for no reason
//! and vice versa.

use std::sync::OnceLock;
use std::time::Duration;

use tokio::sync::Notify;

use super::client::BatchOutcome;
use super::{client_handle, is_enabled, outbox};

const TICK: Duration = Duration::from_secs(10);
const MAX_PER_BATCH: i64 = 100;
const POISON_THRESHOLD: i64 = 10;

/// Pulse this when a new PostHog event is ready to send (or the runtime
/// gate is opened). Independent of `emitters::event_available` so the
/// two pipelines don't cross-wake.
pub fn event_available() -> &'static Notify {
    static N: OnceLock<Notify> = OnceLock::new();
    N.get_or_init(Notify::new)
}

/// Longest wait between tries while PostHog can't be reached.
const MAX_BACKOFF: Duration = Duration::from_secs(10 * 60);

/// Spacing of tries while PostHog can't be reached: every enqueued event
/// wakes the worker, and without this each one re-sent the whole batch.
#[derive(Default)]
struct Backoff {
    delay: Duration,
    until: Option<tokio::time::Instant>,
}

impl Backoff {
    fn ready(&self, now: tokio::time::Instant) -> bool {
        self.until.is_none_or(|until| now >= until)
    }

    fn unreachable(&mut self, now: tokio::time::Instant) {
        self.delay = (self.delay * 2).clamp(TICK, MAX_BACKOFF);
        self.until = Some(now + self.delay);
    }

    fn reached(&mut self) {
        *self = Self::default();
    }
}

pub async fn run_worker_loop() {
    let mut backoff = Backoff::default();
    loop {
        tokio::select! {
            _ = event_available().notified() => {}
            _ = tokio::time::sleep(TICK) => {}
        }
        if !is_enabled() || !backoff.ready(tokio::time::Instant::now()) {
            continue;
        }
        match drain_once().await {
            Ok(true) => backoff.reached(),
            Ok(false) => backoff.unreachable(tokio::time::Instant::now()),
            Err(e) => tracing::warn!(target: "fleetify.posthog", "drain failed: {e}"),
        }
    }
}

/// One drain pass. `Ok(false)` when PostHog couldn't be reached at all.
async fn drain_once() -> anyhow::Result<bool> {
    let Some(client) = client_handle() else {
        return Ok(true);
    };
    let dropped = outbox::drop_poison(POISON_THRESHOLD).await.unwrap_or(0);
    if dropped > 0 {
        tracing::warn!(
            target: "fleetify.posthog",
            "dropped {dropped} poison events (attempt_count >= {POISON_THRESHOLD})"
        );
    }
    let pending = outbox::peek_pending(MAX_PER_BATCH).await?;
    if pending.is_empty() {
        return Ok(true);
    }
    let (ids, events): (Vec<String>, Vec<serde_json::Value>) = pending.into_iter().unzip();
    let count = ids.len();
    match client.send_batch(events).await {
        BatchOutcome::Acked => {
            outbox::mark_acked(&ids).await?;
            tracing::debug!(target: "fleetify.posthog", "acked {count} events");
        }
        BatchOutcome::Poison(msg) => {
            tracing::warn!(
                target: "fleetify.posthog",
                count,
                "posthog rejected batch (4xx): {msg}; dropping"
            );
            outbox::mark_acked(&ids).await?;
        }
        BatchOutcome::Retry(msg) => {
            tracing::warn!(
                target: "fleetify.posthog",
                count,
                "posthog transient failure: {msg}; will retry"
            );
            outbox::bump_attempts(&ids).await?;
        }
        BatchOutcome::Unreachable(msg) => {
            // Not the events' fault: ten of these (a Wi-Fi blip, a minute
            // and a half offline) used to delete everything queued.
            tracing::debug!(
                target: "fleetify.posthog",
                count,
                "posthog unreachable: {msg}; backing off"
            );
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod backoff_tests {
    use super::*;

    #[test]
    fn tries_spread_out_while_posthog_is_unreachable_and_reset_once_it_answers() {
        let now = tokio::time::Instant::now();
        let mut b = Backoff::default();
        assert!(b.ready(now));
        b.unreachable(now);
        assert!(!b.ready(now + TICK - Duration::from_millis(1)));
        assert!(b.ready(now + TICK));
        b.unreachable(now);
        assert_eq!(b.delay, TICK * 2);
        for _ in 0..20 {
            b.unreachable(now);
        }
        assert_eq!(b.delay, MAX_BACKOFF);
        b.reached();
        assert!(b.ready(now));
    }
}
