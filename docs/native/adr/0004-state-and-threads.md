# ADR-0004: State and thread model

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0002](0002-crate-boundaries.md), [0003](0003-process-model.md), [0005](0005-swift-bridge.md)

## Context

The core runs on a tokio runtime on background threads ([ADR-0003](0003-process-model.md)).
Two UIs with different threading rules sit on top of it: GPUI, whose views live
on its foreground executor and redraw after `cx.notify()`, and SwiftUI, whose
observable models must change on the main actor. The view models in
`fleetify-viewmodel` are shared by both ([ADR-0002](0002-crate-boundaries.md)).

Today the renderer accumulates WebSocket frames in Zustand stores
(`ui/src/stores/chat-store.ts`, `ui/src/services/ws/`), buffers `message_delta`
and `thinking` on `requestAnimationFrame`, and keeps a streaming turn on screen
for 30 seconds while it reconnects ([AGENT_BRIDGES.md](../../AGENT_BRIDGES.md#3-the-websocket-protocol)).

## Options

1. **The UI owns state; the core only streams raw events.** Each UI writes its
   own accumulation logic: the duplication ADR-0002 exists to avoid.
2. **The core owns state and pushes full snapshots on every change.** Simple,
   but a long transcript re-sent per token is too expensive.
3. **The core owns state and publishes immutable snapshots plus fine-grained
   changes, coalesced per frame.**

## Decision

Option 3. Every view model follows one pattern:

| Part | What it is |
|---|---|
| `State` | Private, mutable, owned by the view model's task in the core. Only the core changes it. |
| `Snapshot` | An immutable, cheap-to-clone view of the state (shared pointers inside), stamped with a revision `rev` that grows by one per published update. |
| `Change` | A fine-grained description of one update (for example: session inserted at index, session updated, text appended to message `id`, message finalized). Applying the changes of `rev` to the snapshot of `rev - 1` gives the snapshot of `rev`. |
| `Command` | An intent from the UI (send, stop, select, answer a prompt…). Async, returns a typed result, and is carried out by the core. |

### Publishing

- A subscriber first gets the current `Snapshot`, then a stream of
  `Update { rev, changes }`.
- **Coalescing:** streamed text (`message_delta`, `thinking`) is merged and
  flushed at most once per frame, **at most every 16 ms**; other changes are
  flushed with the next frame too.
- **Backpressure:** queues are bounded. A subscriber that falls behind doesn't
  slow the core: its pending updates are dropped and it gets a fresh
  `Snapshot` (a reset), the same idea as the runtime's `resync` frame.
- **Ordering:** updates arrive in `rev` order. A UI that sees a gap asks for a
  snapshot instead of guessing.

### Observing in each UI

- **GPUI:** a view model is wrapped in an `Entity` holding the latest snapshot.
  A foreground task awaits the update stream (an executor-agnostic channel fed
  from the tokio side), applies the changes and calls `cx.notify()`. Commands
  run on the host's tokio runtime and are awaited from the foreground through a
  oneshot channel. The GPUI build doesn't rely on a GPUI-provided tokio bridge;
  the host owns its runtime.
- **SwiftUI:** a `@MainActor` `@Observable` model per view model. UniFFI
  callback interfaces deliver updates from a Rust thread into an `AsyncStream`
  continuation; a main-actor task drains the stream and applies the changes.
  Commands are UniFFI async functions (`async throws` in Swift)
  ([ADR-0005](0005-swift-bridge.md)).

  Amended 2026-12-24: Swift asks for each update with `await next()`, without a
  callback or an `AsyncStream`
  ([ADR-0005](0005-swift-bridge.md#amendment-2026-12-24-what-m5-settled)). The
  rules below hold as they are, with `close()` for `onTermination`.

### Rules

- The UI thread never blocks on the core, and never mutates view model state:
  it holds snapshots and sends commands.
- Callbacks into Swift do no work beyond handing the update to the stream.
- **Cancellation:** dropping a subscription unsubscribes (GPUI: the entity's
  task is dropped; Swift: the stream's `onTermination` releases the Rust
  handle). Dropping a command's future cancels only work that is safe to
  cancel; stopping a turn is an explicit command, never a side effect of
  dropping a handle.
- Errors are values: commands return typed errors, and lasting failures appear
  in the snapshot (for example a session's `runtime_state`).

### What moves with every frame

The Fleet map's camera moves with the frames of its window, so a task of the core
is the wrong owner. `FleetMapVm` is a plain value that the window's thread owns:
the screen gives it the time, the sizes and the user's input, and reads where
everything is. The rest of the pattern doesn't apply to it. What it is built from
comes from the other view models' snapshots.

## Consequences

- Accumulation logic is written once, in Rust, and tested headless (M3 ports
  the renderer's logic with parity tests against the TypeScript).
- Each UI applies changes with its own diffing primitives: GPUI re-renders
  notified views; SwiftUI observes the changed properties.
- The runtime already merges streamed text before it logs it (every 50 ms, or at
  16 KiB: `RuntimeConfig` in `crates/fleetify-session-runtime`), so text reaches
  a view model about 20 times a second whatever the frame bound is. Text that
  flows more smoothly than today is the UI's work (revealing a chunk over the
  next frames) or a shorter tick in the runtime, not a finer bound here.
- The 16 ms frame bound matches 60 Hz. ProMotion and 120 Hz displays get the
  same update rate as today's renderer; a finer bound is a later tuning
  decision, not an API change.
