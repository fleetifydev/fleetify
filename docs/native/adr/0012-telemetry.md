# ADR-0012: Telemetry

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0002](0002-crate-boundaries.md), [0004](0004-state-and-threads.md)

> **2027-01-01:** the interface's own events went with the Tauri app, and the view models don't emit
> them yet. Only the backend's are sent ([ANALYTICS.md](../../ANALYTICS.md)).

## Context

Fleetify has two telemetry channels, and [ANALYTICS.md](../../ANALYTICS.md) is
their contract: every event, every property, what is never sent, and how to
turn each off.

- **Dashboard sync** (Fleetify cloud, WebSocket): on by default, can be turned
  off in Settings → General → Privacy. Already sent by the backend
  (`services/telemetry`, outbox `telemetry-outbox.sqlite`).
- **Product analytics** (PostHog, EU): off until the user turns it on. Sent two
  ways today:
  - by the backend (`services/telemetry/posthog/`, outbox
    `posthog-outbox.sqlite`), gated by a runtime switch that
    `telemetry_set_posthog_enabled` flips;
  - by the renderer through `posthog-js` (`ui/src/lib/posthog.ts`: identify,
    capture, pageview, opt-in and opt-out, a `before_send` that strips
    `$set`/`$set_once`) for product events (`ui/src/lib/product-events.ts`:
    navigation pageviews, model picks, how Fleet is steered; ids, categories and
    counts, never text).

A native UI has no `posthog-js`, and two UIs must not emit two different sets
of events.

## Options

1. **Each UI keeps its own analytics client** (a Swift SDK on macOS, a Rust
   client in GPUI): two event implementations to keep identical, and consent
   handled in two places.
2. **Product events move into the core** and go out through the backend's
   existing PostHog outbox, behind the same consent switch.

## Decision

- **Product events move into the core.** View models emit the events that
  `product-events.ts` and the renderer's `capture(...)` calls emit today, with
  the same names and properties, and hand them to an event sink, a trait the
  view model crate defines. `fleetify-host` implements it over the backend's
  PostHog outbox (the existing `services/telemetry/posthog` path): a view model
  can't depend on the backend ([ADR-0002](0002-crate-boundaries.md)), and the
  backend has no route for such events. The UIs emit nothing themselves.
- **Display-only sessions emit nothing.** A session of another backend (its ID
  holds a `~`) gets no product event, as `isDisplayOnlySession` in
  `ui/src/lib/session-backends.ts` ensures today.
- **Consent gates don't change:** product analytics stays off until the user
  turns it on; dashboard sync stays on by default with its opt-out; turning
  either off stops new sends as quickly as today. The switch lives in the core,
  so it holds for every UI at once.
- **Identity** (`distinct_id` = the persisted `device_id`, identify with the
  user id only while product analytics is on) is handled by the core, as the
  renderer and backend do between them today.
- **ANALYTICS.md stays the contract.** A native-only event, or a property a
  native UI adds (for example which UI sent it), is added to ANALYTICS.md and
  the PostHog mapper in the same change, like any other event.
- Properties `posthog-js` adds on its own today (`$os`, `$browser`,
  `$current_url`, …) are not recreated wholesale; the core sends only what
  ANALYTICS.md lists, plus `platform` and the app version, as the backend does.

## Consequences

- One event stream, whichever UI the user runs; funnels compare across UIs.
- The renderer keeps `posthog-js` while the legacy app lives; its events and
  the core's must stay identical in name and shape. The inventory marks
  `posthog.ts` and `product-events.ts` for this move.
- Tests for the core's events follow the phase's test rule: the TypeScript
  modules ported as pure logic get parity tests (M3 and later).
