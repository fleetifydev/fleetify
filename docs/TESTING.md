# Testing

How to test a change to Fleetify: the gates CI runs, an end-to-end run of the real app, and when a change needs a test. [CLAUDE.md](../CLAUDE.md)'s Testing section says when this applies: for now, testing is deferred unless it's asked for.

## Unit + integration (gates that run in CI)

The steps of `.github/workflows/ci.yml`, in its order; CONTRIBUTING.md's "The gates" explains them for contributors:

```bash
npm run check:sidecars                                  # sidecar drift guard           (HARD gate)
npm run build:sidecars                                  # stage the MCP sidecars        (HARD gate; clippy + tests need them)
cargo fmt --all -- --check                              # format check                  (HARD gate)
cargo clippy --workspace --exclude fleetify-gpui --all-targets -- -D warnings # compile + lint, deny-warnings (HARD gate)
cargo run -p fleetify-tokens -- --check                 # the design files are current     (HARD gate)
cargo test --workspace --exclude fleetify-gpui --exclude fleetify-app --no-fail-fast   # rust unit + integration (HARD gate)
npm run lint                                            # eslint                        (HARD gate)
npx tsc -b ui/tsconfig.build.json --noEmit                 # type-check                    (HARD gate)
npm test                                                # vitest (renderer)             (advisory)
python3 -c "import yaml"                                # PyYAML for the script tests   (HARD gate)
node --test "scripts/ci/*.test.mjs" "scripts/release/*.test.mjs"   # script tests (HARD gate)
actionlint                                              # workflow lint (+ shellcheck)  (HARD gate)
```

Run all of these locally **before pushing**. CI runs the same set on every PR,
plus `cargo audit` and `npm audit --omit=dev`, both advisory. The Rust steps run
on Windows in CI, and clippy runs on Linux and macOS as well, so code behind one
OS's `cfg`, such as `cfg(windows)`, is compiled and linted even when your machine
skips it.

The Rust tests leave out `fleetify-gpui`, which has a workflow of its own, and
the Tauri app's own tests, `fleetify-app`: their program doesn't start on CI's
Windows. `cargo test -p fleetify-app` runs them on Linux and macOS. Tests behind
`cfg(unix)` don't run in CI at all: run them on your machine.

The script tests read YAML with Python 3 and PyYAML (`python3-yaml` on Debian and
Ubuntu, `pip install pyyaml` elsewhere). Without PyYAML those checks skip on your
machine; CI checks for it first, so they can't skip there.

**"Advisory" means `continue-on-error: true` in CI — a red test does not block
a merge.** That is a deliberate choice, not an invitation: failures accumulate
silently, so treat a red test as red. Check whether it is red on `main` too
before assuming your branch caused it, and do not leave a new one behind.

**Node 22.** CI pins it and `engines` / `.nvmrc` declare it. Newer majors are
not merely untested — Node 25 exposes a `localStorage` global whose `clear` is
`undefined`, which shadows happy-dom inside vitest and turns the renderer suite
into ~140 phantom failures that have nothing to do with the code.

## E2E / smoke testing

Always use `npm run dev:tauri:wt` (not `npm run dev:tauri`) so the test instance doesn't collide with whatever you have running for normal dev. Then drive the real app window with a browser- or desktop-automation tool for UI walkthroughs:

```
1. From the checkout being tested, run:    npm run dev:tauri:wt
2. The boot banner prints the slot + ports.
3. The Tauri window opens against the slot's VITE_PORT.
4. Drive that window with the automation tool. A plain browser tab on
   VITE_PORT is no substitute: it doesn't get past sign-in, because the UI
   needs the Tauri bridge.
   - Drive the golden-path scenario the PR claims to fix
   - Capture screenshots for the PR description
5. Tear down: Ctrl-C in the terminal kills the Tauri process; the
   worktree's FLEETIFY_HOME is preserved across re-runs (deterministic slot).
```

**On Linux,** what works: run the real window under Xvfb (inside `dbus-run-session` with a temporary `HOME`, so it touches neither your display nor your data), drive it with `xdotool`, and take screenshots of the virtual display. Keep `RUSTUP_HOME` and `CARGO_HOME` pointing at the real `~/.rustup` and `~/.cargo`: under a temporary `HOME`, rustup otherwise looks for its toolchains there and finds none. For setup the UI would make slow, such as creating sessions, call the backend's API on `127.0.0.1:<FLEETIFY_BACKEND_PORT>` directly. That needs a plain no-auth run, not `FLEETIFY_REQUIRE_API_TOKEN=1`: the per-run API token is reachable only through the webview's IPC, so a script can't get it.

For a webview-driven smoke run, start it as `FLEETIFY_REQUIRE_API_TOKEN=1 npm run dev:tauri:wt`: the run is no-auth by default, which also turns off the per-run API token check, and this keeps the check on (see `docs/RUNNING.md`).

**Don't fake an E2E pass.** Type-checking + unit tests verify *code correctness*; only running the actual app verifies *feature correctness*. If you can't drive the UI (no display, no automation tool available), say so explicitly in the PR rather than claiming a green smoke test.

## Tests that change behavior

When you fix a bug, add the regression test first (TDD). When you change a contract (component props, IPC schema), update the tests that exercise that contract in the same commit — don't let mock drift accumulate.
