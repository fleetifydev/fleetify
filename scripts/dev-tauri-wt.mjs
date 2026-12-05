#!/usr/bin/env node
//! Boot `tauri dev` with worktree-aware ports + an isolated FLEETIFY_HOME,
//! so multiple worktrees of this repo can run the app side-by-side
//! without colliding on:
//!
//!   - the embedded backend port (FLEETIFY_BACKEND_PORT, default 8765)
//!   - the Vite dev server port (VITE_PORT, default 3000)
//!   - `~/.fleetify/` shared user data (telemetry-outbox.sqlite,
//!     mcp_servers.json, plugins/, plugin_state.json, clones/, device.json)
//!
//! Slot resolution order (lowest → highest priority):
//!
//!   1. Main checkout (NOT a linked worktree): slot = 0 (default ports).
//!   2. Linked worktree: slot derived from the worktree's `.git/worktrees/<name>`
//!      basename via sha256 → 1..=99. Deterministic, so the same worktree
//!      always gets the same slot (and thus the same data dir on next boot).
//!   3. CLI argv override: `npm run dev:tauri:wt -- 17` forces slot 17.
//!
//! Per-slot env:
//!   VITE_PORT             = 3000 + slot
//!   FLEETIFY_BACKEND_PORT = 8765 + slot
//!   FLEETIFY_HOME         = ~/.fleetify-wt-<slot, 2-digit>  (slot 0 → ~/.fleetify-wt-00)
//!   FLEETIFY_RESOURCE     = http://127.0.0.1:<backend port>
//!   FLEETIFY_AUDIENCE     = http://127.0.0.1:<backend port>
//!
//! NOTE: slot 0 still gets its own FLEETIFY_HOME — running this from main
//! does NOT touch your stock `~/.fleetify`. If you want the historical
//! single-data-dir behaviour, run `npm run dev:tauri` instead.

// The setup itself lives in dev-tauri-env.mjs, which other entry points share.
import { runTauriDev } from './dev-tauri-env.mjs';

runTauriDev({ label: 'dev:tauri:wt', argv: process.argv.slice(2) });
