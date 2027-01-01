//! Development slots. An app that is started from a checkout of this
//! repository runs in a slot, a number from 0 to 99 that gives it a port and a
//! data folder of its own, so that several run side by side, and next to an
//! installed Fleetify (docs/native/adr/0003-process-model.md).
//!
//! Which slot, the first of these that applies:
//!
//!   1. the one given: `npm run dev -- 17`
//!   2. in a linked git worktree, one made from the worktree's name: the same
//!      worktree always gets the same slot, and so the same data
//!   3. 0, in a main checkout
//!
//! What it sets:
//!
//!   FLEETIFY_BACKEND_PORT = 8865 + slot
//!   FLEETIFY_HOME         = ~/.fleetify-native-<slot>
//!   FLEETIFY_NOAUTH       = 1, unless it is set already

import { execSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { homedir } from 'node:os';
import { basename, join } from 'node:path';

/** Return the linked-worktree name, or null when in a main checkout. */
export function detectWorktreeName() {
  let gitDir, gitCommonDir;
  try {
    gitDir = execSync('git rev-parse --absolute-git-dir', {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    }).trim();
    gitCommonDir = execSync('git rev-parse --path-format=absolute --git-common-dir', {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    }).trim();
  } catch {
    // Not a git repo at all — treat as main checkout.
    return null;
  }
  if (gitDir === gitCommonDir) return null; // main checkout
  // Linked worktree: gitDir is `<repo>/.git/worktrees/<name>`. The
  // basename is the worktree directory name as known to git, which
  // is stable across reboots and across `git worktree move`.
  return basename(gitDir);
}

/** Deterministic 1..=99 slot from an arbitrary string. */
export function slotFromName(name) {
  const hex = createHash('sha256').update(name).digest('hex').slice(0, 8);
  // 32-bit unsigned → mod 99 + 1 keeps slot in [1, 99]. Slot 0 is
  // reserved for "main checkout" so worktree-derived slots never
  // collide with that.
  return (parseInt(hex, 16) % 99) + 1;
}

/**
 * The slot to run in. `argv` is the script's own arguments: a first one
 * forces the slot; `label` names the script in the usage message.
 */
export function resolveSlot(argv, label) {
  // Explicit argv override wins. Accept 0..=99; reject anything else
  // with a usage message so a typo doesn't silently fall through to
  // worktree auto-detection.
  if (argv.length > 0) {
    const n = Number(argv[0]);
    if (!Number.isInteger(n) || n < 0 || n > 99) {
      console.error(`[${label}] usage: npm run ${label} -- <slot 0-99>`);
      process.exit(2);
    }
    return { slot: n, source: `explicit (${n})` };
  }
  const wt = detectWorktreeName();
  if (wt) {
    return { slot: slotFromName(wt), source: `worktree "${wt}"` };
  }
  return { slot: 0, source: 'main checkout' };
}

/** The port, the data folder and the environment of `slot`. */
export function slotEnv(slot, baseEnv = process.env) {
  const backendPort = 8865 + slot;
  const fleetifyHome = join(homedir(), `.fleetify-native-${slot}`);
  const env = {
    ...baseEnv,
    FLEETIFY_BACKEND_PORT: String(backendPort),
    FLEETIFY_HOME: fleetifyHome,
    // Without a sign-in by default: the sign-in is in the system's keychain
    // under one name, so a development run would share it with an installed
    // Fleetify.
    FLEETIFY_NOAUTH: baseEnv.FLEETIFY_NOAUTH ?? '1',
    // Nothing is set for the PostHog keys: the backend reads them from a
    // `.env` too, and `dotenvy` doesn't override what is in the environment,
    // not even an empty value.
  };
  return { backendPort, fleetifyHome, env };
}
