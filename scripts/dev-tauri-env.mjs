//! The worktree-aware `tauri dev` setup that dev-tauri-wt.mjs runs: a slot
//! per checkout, and from it the ports and the FLEETIFY_HOME, so several
//! checkouts of this repo can run the app side by side. dev-tauri-wt.mjs
//! documents the slot rules and the environment. Another entry point can call
//! `runTauriDev` with its own `tauri dev` arguments.

import { spawn, execSync } from 'node:child_process';
import { homedir, tmpdir } from 'node:os';
import { join, basename } from 'node:path';
import { createHash } from 'node:crypto';
import { writeFileSync, mkdtempSync } from 'node:fs';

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

/** The ports, the data dir and the environment of `slot`. */
export function slotEnv(slot, baseEnv = process.env) {
  const padded = slot.toString().padStart(2, '0');
  const vitePort = 3000 + slot;
  const backendPort = 8765 + slot;
  const fleetifyHome = join(homedir(), `.fleetify-wt-${padded}`);
  const backendUrl = `http://127.0.0.1:${backendPort}`;

  const env = {
    ...baseEnv,
    VITE_PORT: String(vitePort),
    FLEETIFY_BACKEND_PORT: String(backendPort),
    FLEETIFY_HOME: fleetifyHome,
    // No-auth mode by default — worktree dev sessions shouldn't lock
    // the user out of their primary ~/.fleetify cloud session, and
    // signing into the real OIDC issuer from N parallel processes
    // burns tokens. Override with `FLEETIFY_NOAUTH=0 npm run
    // dev:tauri:wt` if you actually need the real auth flow from a
    // worktree.
    FLEETIFY_NOAUTH: baseEnv.FLEETIFY_NOAUTH ?? '1',
    // Mirror dev:tauri's OIDC env. The auth issuer / dashboard URL
    // don't shift per-slot (they're shared dev endpoints); only the
    // RESOURCE / AUDIENCE follow the backend port, unless the shell sets
    // them: signing in against another identity provider (the live one,
    // say) needs the API resource that provider issues tokens for.
    FLEETIFY_ISSUER: baseEnv.FLEETIFY_ISSUER ?? 'http://localhost:3001',
    FLEETIFY_DASHBOARD_URL:
      baseEnv.FLEETIFY_DASHBOARD_URL ?? 'http://localhost:3000',
    FLEETIFY_RESOURCE: baseEnv.FLEETIFY_RESOURCE ?? backendUrl,
    FLEETIFY_AUDIENCE: baseEnv.FLEETIFY_AUDIENCE ?? baseEnv.FLEETIFY_RESOURCE ?? backendUrl,
    // PostHog product analytics keys (POSTHOG_API_KEY / VITE_POSTHOG_KEY,
    // optional POSTHOG_HOST / VITE_POSTHOG_HOST) flow in naturally via
    // the `...baseEnv` spread above. The Rust backend additionally
    // calls `dotenvy::dotenv()` at startup, so a workspace-root `.env`
    // (gitignored; see `.env.example` for the template) feeds straight
    // in without any wrapper shell-export step. Defaults live in code:
    // backend defaults POSTHOG_HOST to `https://eu.i.posthog.com`, the
    // renderer's `ui/src/lib/posthog.ts` does the same for VITE_POSTHOG_HOST.
    //
    // NOTE: do NOT add explicit `POSTHOG_API_KEY: baseEnv... ?? ''`
    // lines here — `dotenvy` by design refuses to override existing env
    // vars (including empty strings), so any explicit injection from
    // this script would shadow the `.env` value the user actually wants
    // and silently disable the backend sink. Pull this through the
    // spread or via the shell.
    //
    // Even with keys set, the runtime gate stays closed until the user
    // opts in via onboarding consent or Settings → Privacy.
  };
  return { padded, vitePort, backendPort, fleetifyHome, env };
}

/**
 * Writes the `tauri dev --config` file that points `build.devUrl` at the
 * slot's Vite port, and returns its path.
 */
export function writeDevUrlConfig(padded, vitePort) {
  // Tauri's `tauri.conf.json::build.devUrl` is hardcoded to
  // `http://localhost:3000`, but worktrees run Vite on `3000+slot`. Without
  // an override, Tauri's `beforeDevCommand` polls port 3000 forever, the
  // WebView2 loads a dead URL, and the user sees a blank window.
  //
  // `tauri dev --config <path>` deep-merges a JSON file into the file
  // config. We write a tiny one to the OS tempdir so we avoid quoting
  // hell with `--config '<inline>'` (Windows shells strip the quotes
  // around the JSON and the parser rejects unquoted keys). Slot 0 lands
  // at 3000 and matches the file's default — the override is a no-op
  // there but we always pass it to keep the code path single-branch.
  const overrideDir = mkdtempSync(join(tmpdir(), `fleetify-wt-${padded}-`));
  const overrideFile = join(overrideDir, 'tauri.dev.overrides.json');
  writeFileSync(
    overrideFile,
    JSON.stringify({ build: { devUrl: `http://localhost:${vitePort}` } }, null, 2),
  );
  return overrideFile;
}

/**
 * Runs `tauri dev` in the slot `argv` resolves (see `resolveSlot`).
 * `configs` are more `--config` files, merged after the dev URL one;
 * `cargoArgs` go to the cargo command `tauri dev` runs (after its `--`).
 */
export function runTauriDev({ label, argv, configs = [], cargoArgs = [] }) {
  const { slot, source } = resolveSlot(argv, label);
  const { padded, vitePort, backendPort, fleetifyHome, env } = slotEnv(slot);

  console.log(`[${label}] booting (source: ${source}, slot: ${slot})`);
  console.log(`  VITE_PORT=${vitePort}`);
  console.log(`  FLEETIFY_BACKEND_PORT=${backendPort}`);
  console.log(`  FLEETIFY_HOME=${fleetifyHome}`);
  console.log(`  sign-in: ${env.FLEETIFY_NOAUTH === '1' ? 'off (FLEETIFY_NOAUTH=1)' : 'on'}`);

  const args = ['tauri', 'dev', '--config', writeDevUrlConfig(padded, vitePort)];
  for (const config of configs) args.push('--config', config);
  if (cargoArgs.length > 0) args.push('--', ...cargoArgs);

  // `npx tauri dev` so the user's local @tauri-apps/cli is honoured
  // (matches the other dev scripts in package.json). `shell: true` is
  // needed on Windows so `.cmd` shims resolve.
  const proc = spawn('npx', args, {
    env,
    stdio: 'inherit',
    shell: true,
  });
  proc.on('exit', (code) => process.exit(code ?? 0));
}
