# Testing

How to test a change to Fleetify: the gates CI runs, an end-to-end run of the real app, and when a change needs a test. [CLAUDE.md](../CLAUDE.md)'s Testing section says when this applies: for now, testing is deferred unless it's asked for.

## Unit + integration (gates that run in CI)

The steps of `.github/workflows/ci.yml`, in its order; CONTRIBUTING.md's "The gates" explains them for contributors:

```bash
cargo fmt --all -- --check                              # format check
cargo clippy --workspace --exclude fleetify-gpui --all-targets -- -D warnings # compile + lint, deny-warnings
cargo run -p fleetify-tokens -- --check                 # the design files are current
cargo test --workspace --exclude fleetify-gpui --no-fail-fast   # rust unit + integration
npm ci                                                  # the npm lockfile fits package.json
python3 -c "import yaml"                                # PyYAML for the script tests
node --test "scripts/ci/*.test.mjs" "scripts/release/*.test.mjs"   # script tests
actionlint                                              # workflow lint (+ shellcheck)
```

Each is a hard gate. Run all of these locally **before pushing**. CI runs the same
set on every PR, plus `cargo audit` and `npm audit`, both advisory
(`continue-on-error: true`): a red one doesn't block a merge. The Rust steps run on
Windows in CI, and clippy runs on Linux and macOS as well, so code behind one OS's
`cfg`, such as `cfg(windows)`, is compiled and linted even when your machine skips it.
Tests behind `cfg(unix)` don't run in CI at all: run them on your machine.

The Rust steps leave out `fleetify-gpui`, the Windows and Linux app. It and the macOS
app each have a workflow of their own, `gpui-app.yml` and `macos-app.yml`, which build
and start them on each pull request that can change them. Neither is a required check,
so look at them before you merge. By hand, the GPUI app is linted with:

```bash
cargo clippy -p fleetify-gpui --all-targets --no-deps -- -D warnings
```

The script tests read YAML with Python 3 and PyYAML (`python3-yaml` on Debian and
Ubuntu, `pip install pyyaml` elsewhere). Without PyYAML those checks skip on your
machine; CI checks for it first, so they can't skip there.

**Node 22.** CI uses it, and `engines` / `.nvmrc` declare it. Newer majors are
untested.

### The recorded answers

Much of what the apps show (the session list, the chat's rules, Fleet's map, markdown)
was ported from the web UI that Fleetify had up to 0.4.0. What that UI's own code
answered is recorded in `crates/fleetify-viewmodel/tests/fixtures/` and
`crates/fleetify-content/tests/fixtures/`, and Rust tests hold the port to it. Nothing
records them again: when the behaviour changes on purpose, change the case by hand,
and say so in the pull request.

## E2E / smoke testing

Use `npm run dev`, which gives the test instance a port and a data folder of its own,
so it doesn't collide with an installed Fleetify. Then drive the real app window with a
desktop-automation tool for UI walkthroughs:

```
1. From the checkout being tested, run:    npm run dev
2. The first line it prints has the slot, the port and the data folder.
3. Drive the window with the automation tool.
   - Drive the golden-path scenario the PR claims to fix
   - Capture screenshots for the PR description
4. Tear down: quit the app, which ends its core too. Ended with Ctrl-C, it counts
   as crashed. Its folder is kept, and the next run in the same slot finds it
   again.
```

**On Linux,** what works: run the real window under Xvfb (inside `dbus-run-session` with a temporary `HOME`, so it touches neither your display nor your data), drive it with `xdotool`, and take screenshots of the virtual display. Keep `RUSTUP_HOME` and `CARGO_HOME` pointing at the real `~/.rustup` and `~/.cargo`: under a temporary `HOME`, rustup otherwise looks for its toolchains there and finds none. For setup the UI would make slow, such as creating sessions, call the backend's API on `127.0.0.1:<FLEETIFY_BACKEND_PORT>` directly. That needs a plain no-auth run, not `FLEETIFY_REQUIRE_API_TOKEN=1`, whose per-run API token a script can't get.

**On macOS,** `scripts/native/macos-pictures/pictures.sh` goes through the window of a running app and takes pictures of it. CI does so in `macos-app.yml` and keeps them as `macos-pictures` at the end of the run, so you can look at a change without a Mac. To have a new screen among them, add it there.

To test with the token check of a release build, start it as `FLEETIFY_REQUIRE_API_TOKEN=1 npm run dev`: the run is no-auth by default, which also turns off the per-run API token check, and this keeps the check on (see `docs/RUNNING.md`).

**Don't fake an E2E pass.** Type-checking + unit tests verify *code correctness*; only running the actual app verifies *feature correctness*. If you can't drive the UI (no display, no automation tool available), say so explicitly in the PR rather than claiming a green smoke test.

## Tests that change behavior

When you fix a bug, add the regression test first (TDD). When you change a contract (a view model's snapshot, the WebSocket protocol, a REST route), update the tests that exercise that contract in the same commit.
