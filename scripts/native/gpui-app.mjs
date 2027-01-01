#!/usr/bin/env node
// Builds the GPUI app, the app for Windows and Linux, and runs it
// (docs/native/README.md#running-the-gpui-app).
//
//   npm run dev                     # build it and run it
//   npm run dev -- 17               # the same, in development slot 17
//
// Each slot has a port and a folder of its own (scripts/dev-slot.mjs). Without a
// sign-in, unless FLEETIFY_NOAUTH=0 is set.

import { resolveSlot, slotEnv } from "../dev-slot.mjs";
import { run } from "./macos-core.mjs";

try {
  const { slot, source } = resolveSlot(process.argv.slice(2), "dev");
  const { backendPort, fleetifyHome, env } = slotEnv(slot);
  console.log(`[gpui-app] slot ${slot} (${source}): port ${backendPort}, ${fleetifyHome}`);
  // The MCP servers, next to the app's program, where the backend looks for them.
  run("node", ["scripts/build-sidecars.mjs"], { env });
  run("cargo", ["run", "-p", "fleetify-gpui"], { env });
} catch (error) {
  console.error(`[gpui-app] ${error.message}`);
  process.exitCode = 1;
}
