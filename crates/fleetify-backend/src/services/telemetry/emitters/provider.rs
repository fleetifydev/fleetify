//! Provider, agent and app-start events.

use super::*;

// ─── Provider / agent telemetry ───
//
// Wire surface: `emit_provider_test_connection` / `emit_provider_connected` /
// `emit_provider_disconnected` / `emit_agent_detected`. The Fleetify cloud
// telemetry ingest doesn't recognise these `kind`s yet, so we route via
// `tracing` (always available, no outbox retry loop) AND fan out directly
// to the PostHog sink — bypassing `enqueue_payload` / the Fleetify outbox
// because PostHog has no schema-side rejection, so it's safe to enqueue
// without risking a NACK loop on the cloud side.

/// Settings → Models "Test Connection" result. Captures latency + the
/// failure-mode bucket so we can spot patterns like "DeepSeek auth fails
/// the most" without sending the user's key anywhere.
pub async fn emit_provider_test_connection(
    provider_id: &str,
    ok: bool,
    code: Option<&str>,
    latency_ms: Option<u64>,
) {
    tracing::info!(
        target: "fleetify.providers",
        provider = %provider_id,
        ok = ok,
        code = ?code,
        latency_ms = ?latency_ms,
        "provider test connection"
    );
    super::super::posthog::enqueue_if_enabled(&json!({
        "kind": "provider_test_connection",
        "provider": provider_id,
        "ok": ok,
        "code": code,
        "latency_ms": latency_ms,
        "occurred_at": iso_utc(Utc::now()),
    }))
    .await;
}

/// User saved a key for a provider in Settings → Models. Fires AFTER
/// the keychain write + config update succeed.
pub async fn emit_provider_connected(provider_id: &str) {
    tracing::info!(
        target: "fleetify.providers",
        provider = %provider_id,
        "provider connected"
    );
    super::super::posthog::enqueue_if_enabled(&json!({
        "kind": "provider_connected",
        "provider": provider_id,
        "occurred_at": iso_utc(Utc::now()),
    }))
    .await;
}

/// User clicked Disconnect on a provider tile. Mirrors the connected
/// event so dashboards can pair them up by `provider`.
pub async fn emit_provider_disconnected(provider_id: &str) {
    tracing::info!(
        target: "fleetify.providers",
        provider = %provider_id,
        "provider disconnected"
    );
    super::super::posthog::enqueue_if_enabled(&json!({
        "kind": "provider_disconnected",
        "provider": provider_id,
        "occurred_at": iso_utc(Utc::now()),
    }))
    .await;
}

/// `/api/agents/scan` observation. Lets us see how often "installed
/// but not authenticated" shows up in the wild — likely an onboarding
/// friction point that wants a better login UX.
pub async fn emit_agent_detected(agent_id: &str, installed: bool, authenticated: bool) {
    tracing::info!(
        target: "fleetify.providers",
        agent = %agent_id,
        installed = installed,
        authenticated = authenticated,
        "agent detected"
    );
    super::super::posthog::enqueue_if_enabled(&json!({
        "kind": "agent_detected",
        "agent": agent_id,
        "installed": installed,
        "authenticated": authenticated,
        "occurred_at": iso_utc(Utc::now()),
    }))
    .await;
}

/// Backend lifecycle. Fired once at server boot AFTER posthog::init so
/// the very first event in a session captures version + OS. Routed
/// directly to PostHog (the Fleetify cloud schema doesn't know this
/// kind) so it doesn't NACK in the existing outbox.
pub async fn emit_app_started(version: &str, platform: &str) {
    tracing::info!(
        target: "fleetify.lifecycle",
        version = version,
        platform = platform,
        "app started"
    );
    super::super::posthog::enqueue_if_enabled(&json!({
        "kind": "app_started",
        "version": version,
        "platform": platform,
        "occurred_at": iso_utc(Utc::now()),
    }))
    .await;
}
