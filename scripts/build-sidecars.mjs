//! Compile every Fleet MCP sidecar crate AND stage each binary under the name
//! of its target, so the `fleet-*-mcp` servers are there wherever the app runs:
//!
//!   * in development: built into `target/debug/`, right next to the GPUI app's
//!     program, which is where the backend looks for them
//!     (`current_exe().parent()`, see
//!     `crates/fleetify-backend/src/services/mcp/registry.rs`);
//!   * on macOS: staged as `target/sidecars/<bin>-<triple>`, from where
//!     scripts/native/macos-core.mjs joins those of both kinds of Mac and puts
//!     them into the app.
//!
//! WHY THIS EXISTS: nothing else builds these crates. They are standalone
//! workspace binaries, NOT dependencies of an app, so `cargo run -p
//! fleetify-gpui` only ever compiles the app. When a sidecar is missing,
//! `builtin_resolves()` returns false and that MCP silently disappears from
//! the agent (no memory/recall, no dispatch, no reveng). `npm run dev` runs this
//! first; scripts/native/package.mjs takes the list from here and builds them
//! itself.
//! (The Claude permission gate used to be a sidecar too; it now runs
//! in-process over HTTP - see routers::internal::mcp_permission_*.)
//!
//! Usage:
//!   node scripts/build-sidecars.mjs                    # debug
//!   node scripts/build-sidecars.mjs --release          # release
//!   node scripts/build-sidecars.mjs --release --target <triple>
//!                                                      # release, for that target
//!
//! The target triple is `--target`, else the host's. Cargo gets `--target` when
//! it was given, and then writes to `target/<triple>/<profile>/` instead of
//! `target/<profile>/`. CARGO_TARGET_DIR moves `target/`, as it does for cargo.

import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, existsSync, realpathSync } from 'node:fs';
import { dirname, join, posix, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');

// One source of truth for the sidecar list. `pkg` is the cargo PACKAGE name
// (the `-p` arg); `bin` is the produced binary. Add new `fleet-*-mcp` crates
// here, which is what the packages are made from, and to
// apps/gpui/packaging/windows/fleetify.nsi, which names each program it replaces.
export const SIDECARS = [
  { pkg: 'memory-mcp', bin: 'fleet-memory-mcp' },
  { pkg: 'dispatch-mcp', bin: 'fleet-dispatch-mcp' },
  { pkg: 'reveng-mcp', bin: 'fleet-reveng-mcp' },
  { pkg: 'browser-mcp', bin: 'fleet-browser-mcp' },
];

// What a target triple may contain. It names the staged files, so it holds
// no path (a custom target spec) and no space.
const TRIPLE = /^[A-Za-z0-9_.-]+$/;

/**
 * What a run builds, and where cargo puts it. Pure: `argv` (the arguments
 * after the script), `env` and `hostTriple` (from `rustc -vV`) are all it
 * reads.
 *
 * - `triple`: `--target <triple>`, else `hostTriple`.
 * - `cargoTarget`: what cargo gets as `--target`: the triple when `--target`
 *   was given, otherwise null.
 * - `outDir`: the folder cargo writes the binaries to,
 *   `<CARGO_TARGET_DIR or target>[/<cargoTarget>]/<profile>`, relative to
 *   the repo root unless CARGO_TARGET_DIR is absolute.
 * - `exe`: ".exe" for a Windows triple.
 *
 * Throws when `--target` has no triple after it, when the triple comes as
 * `--target=<triple>`, or when it has anything but letters, digits, '_',
 * '.' and '-' in it.
 *
 * @param {{ argv: string[], env: Record<string, string | undefined>, hostTriple: string }} input
 * @returns {{ release: boolean, profile: "debug"|"release", triple: string, cargoTarget: string|null, outDir: string, exe: ""|".exe" }}
 */
export function planBuild({ argv, env, hostTriple }) {
  let release = false;
  let target = null;
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--release') {
      release = true;
    } else if (argv[i] === '--target') {
      const value = argv[i + 1];
      if (!value || value.startsWith('-')) throw new Error('--target needs a target triple');
      target = value;
      i += 1;
    } else if (argv[i].startsWith('--target=')) {
      throw new Error("--target=<triple> isn't supported: use --target <triple>");
    }
  }
  const profile = release ? 'release' : 'debug';
  const triple = target ?? hostTriple;
  if (typeof triple !== 'string' || !TRIPLE.test(triple)) {
    throw new Error(`not a target triple: ${JSON.stringify(triple)}`);
  }
  const cargoTarget = target;
  const targetDir = env.CARGO_TARGET_DIR || 'target';
  const outDir = cargoTarget
    ? posix.join(targetDir, cargoTarget, profile)
    : posix.join(targetDir, profile);
  const exe = triple.includes('windows') ? '.exe' : '';
  return { release, profile, triple, cargoTarget, outDir, exe };
}

/**
 * Where a run stages the binary of sidecar `bin` for `triple`:
 * `<CARGO_TARGET_DIR or target>/sidecars/<bin>-<triple>[.exe]`, relative to the
 * repo root unless CARGO_TARGET_DIR is absolute.
 *
 * @param {{ bin: string, triple: string, env: Record<string, string | undefined> }} input
 * @returns {string}
 */
export function stagedPath({ bin, triple, env }) {
  const exe = triple.includes('windows') ? '.exe' : '';
  return posix.join(env.CARGO_TARGET_DIR || 'target', 'sidecars', `${bin}-${triple}${exe}`);
}

/** Run the script with `argv` (the arguments after it). Returns the exit code. */
function main(argv, env) {
  const hostTriple = rustcHostTriple();
  if (!hostTriple) {
    console.error('[build-sidecars] could not determine host triple from `rustc -vV`');
    return 1;
  }
  let plan;
  try {
    plan = planBuild({ argv, env, hostTriple });
  } catch (err) {
    console.error(`[build-sidecars] ${err.message}`);
    return 2;
  }
  return buildAndStage(plan, env);
}

/**
 * The `cargo` arguments that compile every sidecar crate as `plan` says. A
 * release build is `--locked`: it builds exactly the dependency versions
 * Cargo.lock names, and fails rather than pick others.
 *
 * @param {{ release: boolean, cargoTarget: string|null }} plan
 * @returns {string[]}
 */
export function cargoArgsFor(plan) {
  const cargoArgs = ['build', ...SIDECARS.flatMap((s) => ['-p', s.pkg])];
  if (plan.release) cargoArgs.push('--release', '--locked');
  if (plan.cargoTarget) cargoArgs.push('--target', plan.cargoTarget);
  return cargoArgs;
}

/** Compile the sidecars as `plan` says, then stage them. Returns the exit code. */
function buildAndStage(plan, env) {
  // 1) Compile every sidecar crate into plan.outDir.
  const cargoArgs = cargoArgsFor(plan);
  console.log(`[build-sidecars] ${plan.profile} for ${plan.triple}: cargo ${cargoArgs.join(' ')}`);

  // No shell: rustup's cargo is a real executable on every OS, which Node
  // finds on PATH itself (on Windows it also tries the name with .com and
  // .exe appended), so the arguments reach cargo exactly as given. From the
  // repo root, so that a relative CARGO_TARGET_DIR means the same folder to
  // cargo as to outDir.
  const built = spawnSync('cargo', cargoArgs, { stdio: 'inherit', cwd: ROOT });
  if (built.error) {
    console.error(`[build-sidecars] failed to spawn cargo: ${built.error.message}`);
    return 1;
  }
  if (built.status !== 0) {
    console.error(`[build-sidecars] cargo exited with code ${built.status}`);
    return built.status ?? 1;
  }

  // 2) Stage each binary under its target's name.
  const fromDir = resolve(ROOT, plan.outDir);
  for (const s of SIDECARS) {
    const from = join(fromDir, `${s.bin}${plan.exe}`);
    const staged = stagedPath({ bin: s.bin, triple: plan.triple, env });
    if (!existsSync(from)) {
      console.error(`[build-sidecars] expected build output missing: ${from}`);
      return 1;
    }
    const to = resolve(ROOT, staged);
    mkdirSync(dirname(to), { recursive: true });
    copyFileSync(from, to);
    console.log(`[build-sidecars] staged -> ${staged}`);
  }
  return 0;
}

/** Host target triple from `rustc -vV` (the `host:` line), or null. No shell, as for cargo. */
function rustcHostTriple() {
  const r = spawnSync('rustc', ['-vV'], { encoding: 'utf8', cwd: ROOT });
  const m = (r.stdout || '').match(/^host:\s*(.+)$/m);
  return m ? m[1].trim() : null;
}

function invokedDirectly() {
  try {
    return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
}

// Last, so SIDECARS and TRIPLE are initialised. Only when run as a script:
// the tests import planBuild without building anything.
if (invokedDirectly()) process.exitCode = main(process.argv.slice(2), process.env);
