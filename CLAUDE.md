# Fleetify — Working notes for Claude Code

Concise context for any coding-agent session in this repo. The project overview lives in `README.md`, and `docs/ARCHITECTURE.md` maps the code; this file is for *how to work*, not *what the code does*. The contributor rules (setup, gates, DCO sign-off, review) are in `CONTRIBUTING.md`: read it too.

---

## Workflow: a branch per feature

**Every feature lands on its own branch.** No work happens directly on `main`. Creating the branch in the main checkout is fine:

```bash
# 1. From an up-to-date main, create the feature branch (name: type/scope-short-summary)
git switch -c feat/your-feature main

# 2. Work. Commit with a sign-off (git commit -s). Push.
git push -u origin feat/your-feature

# 3. Open a draft PR — `gh pr create --base main --draft`
```

**Worktrees are optional.** A git worktree gives a feature its own checkout, so parallel features don't fight for `target/`, `node_modules`, or the working tree, and `npm run dev:tauri:wt` (below) gives each worktree its own app instance. Each worktree has its own checkout but shares `.git` with the main repo:

```bash
# Add a worktree for the branch under .claude/worktrees/ (.claude/ is gitignored)
git branch feat/your-feature main
git worktree add .claude/worktrees/your-feature feat/your-feature
cd .claude/worktrees/your-feature   # or use EnterWorktree if you have the tool

# When the PR merges, remove it:
git worktree remove .claude/worktrees/your-feature
git branch -d feat/your-feature
```

**Branch naming:** match the conventional-commit prefix the PR uses.

| PR title prefix | Branch prefix | Example |
|---|---|---|
| `feat(scope):` | `feat/` | `feat/sidecar-discovery` |
| `fix(scope):` | `fix/` | `fix/outbox-flake` |
| `ci:` | `ci/` | `ci/stage-1-foundations` |
| `docs:` | `docs/` | `docs/release-runbook` |
| `chore:` / `refactor:` / `test:` | matching prefix | `test/branch-strip-mocks` |

CI enforces conventional-commit PR titles with `amannn/action-semantic-pull-request` (`.github/workflows/pr-title.yml`); editing a PR's title reruns the check.

---

## Running the app

Two boot modes; pick based on what you're doing.

```bash
# Worktree-isolated instance — auto-detects you're in a linked worktree,
# hashes the worktree name to a deterministic slot (1-99), picks unique
# VITE_PORT / FLEETIFY_BACKEND_PORT / FLEETIFY_HOME so you can run it
# alongside another instance from a sibling worktree. No-auth by default.
# The main checkout gets slot 0: default ports, but its own FLEETIFY_HOME.
npm run dev:tauri:wt

# Single instance, default ports, talks to your real ~/.fleetify session,
# with real sign-in against an identity provider on http://localhost:3001
# (FLEETIFY_ISSUER). Without one running, sign-in fails: use dev:tauri:wt.
npm run dev:tauri
```

`dev:tauri:wt` env layout (computed at runtime by `scripts/dev-tauri-wt.mjs`):

```
slot                  = sha256(worktree-name) % 99 + 1   (0 in the main checkout)
VITE_PORT             = 3000 + slot
FLEETIFY_BACKEND_PORT = 8765 + slot
FLEETIFY_HOME         = ~/.fleetify-wt-<slot, 2-digit>
FLEETIFY_NOAUTH       = 1     (override: FLEETIFY_NOAUTH=0 npm run dev:tauri:wt)
```

Override the slot explicitly when needed: `npm run dev:tauri:wt -- 17`.

---

## Testing

The current priority is feature delivery. Testing is intentionally deferred unless explicitly requested.
- Preserve all existing tests. Never delete, modify, weaken, skip, or rewrite existing tests unless explicitly instructed.
- Do not create new tests, test cases or test files unless explicitly requested by the user.
- Do not enter automatic test-fix-rerun loops.
- If existing tests appear incompatible with the changes, report the issue instead of modifying them.
- CI's hard gates (`cargo fmt`, clippy, eslint, `tsc`, the script tests) are checks, not tests, and still block a merge. Before you push, run `cargo fmt -p <crate>` and a compile check (`cargo check -p <crate>`, `npx tsc -b ui/tsconfig.build.json --noEmit`) on what you changed, and fix what CI reports from its output.

When tests are requested, or this policy is lifted, follow [docs/TESTING.md](docs/TESTING.md): the gates CI runs, in its order, an end-to-end run of the real app, and the regression-test rule.

---

## Workspace layout (quick reference; `docs/ARCHITECTURE.md` has the full map)

```
crates/
├── fleetify-core/         # shared I/O-free helpers: user_home() + fleetify_home(),
│                          # process constructors, loopback/TLS clients, git calls
├── fleetify-backend/      # embedded axum server (library, no main.rs)
├── fleetify-session-runtime/ # one actor per session, the event log, commands (SQLite)
├── fleetify-agents/       # agent drivers (Claude Code, Codex), BridgeEvent, the
│                          # launch/transport and prompt seams; no axum, no backend
├── fleetify-desktop/      # desktop services with no UI framework: config, keychain,
│                          # sign-in, account devices, feedback, git + GitHub,
│                          # terminals, voice, the log, providers + routers
├── fleetify-host/         # starts the backend and the services around it; used by
│                          # src-tauri's setup() and, as Host, by the native apps
├── fleetify-client/       # typed client of the backend's REST + WebSocket protocol
│                          # for the native apps (features: live, loopback)
├── fleetify-content/      # markdown and the chat's text rules as a tree, for the native apps
├── fleetify-viewmodel/    # what the native apps show, with no UI framework: session
│                          # list, chats, Fleet map; held to the React UI's answers by
│                          # scripts/native/parity-fixtures.mjs
├── fleetify-tokens/       # the design's colours, type, sizes and motion for the native
│                          # apps: change tokens/*.json, then `cargo run -p fleetify-tokens`
├── fleetify-ffi/          # the core as Swift sees it (UniFFI), for apps/macos
├── fleetify-bindgen/      # writes fleetify-ffi's Swift side while apps/macos is built
├── memory-mcp/            # stdio MCP: remember + recall
├── dispatch-mcp/          # stdio MCP: dispatch_to_agent
├── reveng-mcp/            # stdio MCP: fetch_url + save_asset + …
├── browser-mcp/           # stdio MCP: headless Chromium browsing (lazy launch)
├── mcp-stdio/             # the stdio JSON-RPC loop the MCP sidecars share
└── fleet-wipe/            # uninstall / reset helper

apps/gpui/                 # fleetify-gpui: the native Windows and Linux app in the making (GPUI);
                           # CI's Rust steps leave it out, see docs/native/README.md
apps/macos/                # the native macOS app in the making (SwiftUI, XcodeGen): `npm run dev:macos`
                           # on a Mac; core/ is the crate it links, see docs/native/README.md
src-tauri/                 # Tauri v2 shell, embeds fleetify-backend in setup()
ui/                        # React + Vite renderer (src/, public/, index.html, the Vite/Vitest/ESLint/tsconfig configs); builds to dist/
scripts/                   # build-sidecars.mjs, dev-tauri-wt.mjs, wipe.mjs, ci/ + release/ checks
docs/                      # ARCHITECTURE.md, RUNNING.md, INSTALL.md, ANALYTICS.md, etc.
```

### Fleet's features and the open build

Fleet's orchestration, personas, prompt enhancer and auto routing are not part of this repository. The backend reaches them only through the `FleetIntelligence` trait (`crates/fleetify-backend/src/intelligence.rs`); this repository's build runs `BasicIntelligence` (`intelligence/basic.rs`), which offers none of them, and `fleetify_app_lib::run(intelligence)` lets another build pass its own.

- A new capability the backend asks of Fleet is a trait method with a `BasicIntelligence` fallback that does nothing or answers "not available".
- `GET /api/features` (`services/features.rs`) says what the running build offers, and the UI hides the rest with `useServerFeature("<key>")` (`ui/src/lib/features/server-features.ts`): a new Fleet surface gets a feature key and a gate. The gate hides a surface only on an explicit `false`: until the answer comes, when the request fails, and for a key the answer leaves out, the feature counts as present.
- Code and comments here describe Fleet neutrally and never depend on a particular implementation.

---

## Gotchas

- **`~/.fleetify/` is shared between instances unless you use `FLEETIFY_HOME`.** That includes the sessions DB, `fleet.db` (a no-auth run without `FLEETIFY_HOME` uses `fleet-noauth.db` there). `dev:tauri:wt` sets it per-slot; `dev:tauri` doesn't. Two `dev:tauri` instances writing to the same `fleet.db` or `telemetry-outbox.sqlite` *will* corrupt each other.

- **Backend hard-codes `127.0.0.1:8765` only if `FLEETIFY_BACKEND_PORT` is unset.** Same for the Vite proxy targets. Don't add a new hardcoded port — read the env.

- **Windows line endings.** Git's `core.autocrlf` flips LF→CRLF on checkout on Windows. `git status` may show files as modified that you didn't touch. Don't try to "fix" them; the warning is just git surfacing the normalization. Don't commit `\r\n` files explicitly.

- **`git add -A` will stage worktree gitlinks as submodules.** `.claude/` is in `.gitignore` precisely to block this, but `git add -A` from a parent directory can still get tricky. Prefer `git add -u` (tracked-only) or explicit file paths.

- **MCP sidecar binaries are resolved relative to the running exe.** Each worktree has its own `target/`, so its own copy of `fleet-memory-mcp` / `fleet-dispatch-mcp` / `fleet-reveng-mcp` / `fleet-browser-mcp`. No conflict between instances.

- **Tauri identifier is shared across instances** (`com.fleetify.app`). Webview profile dir (cookies, localStorage) is therefore shared too. Auth tokens live in OS keyring, not the webview, so this is mostly harmless — but expect localStorage state (theme, last-opened panel) to leak across worktrees.

- **Don't run `cargo fmt --all` and another dev command in parallel** — fmt rewrites files, the other command may read stale content.

---

## Commit etiquette — release-please contract

**The PR title is the changelog entry.** From the first public release (v0.2.0) on, [release-please](https://github.com/googleapis/release-please) parses every merge to `main` to derive the next semver bump and write `CHANGELOG.md`. The squashed commit subject is what release-please reads, and that subject is whatever the PR title was at merge time. **The PR title is the only thing that matters — individual commit subjects on the feature branch are advisory.**

### Prefix → version-bump + changelog effect

| Prefix | Version bump (pre-1.0) | Changelog section |
|---|---|---|
| `feat:` / `feat(scope):` | **minor** (0.2.0 → 0.3.0) | Features |
| `fix:` / `fix(scope):` | **patch** (0.2.0 → 0.2.1) | Bug Fixes |
| `perf:` | **patch** | Performance Improvements |
| `deps:` | **patch** | Dependencies |
| `revert:` | **patch** | Reverts |
| `feat!:` / footer `BREAKING CHANGE:` | **minor** pre-1.0 / **major** post-1.0 | Features (with `!`) |
| `docs:` | none | hidden |
| `chore:` | none | hidden |
| `refactor:` | none | hidden |
| `test:` | none | hidden |
| `ci:` | none | hidden |
| `build:` | none | hidden |
| `style:` | none | hidden (release-please doesn't define it; `amannn/action-semantic-pull-request` accepts it) |

**Before 1.0:** release-please runs with `bump-minor-pre-major: true` and `bump-patch-for-minor-pre-major: false`. So `feat:` bumps the minor, `fix:` bumps the patch, and a breaking change bumps the **minor**, not the major. From 1.0 on, a breaking change bumps the major. The first public release is 0.2.0.

### How to pick the right prefix

- Did this change ship a user-visible capability that wasn't there before? → `feat:`
- Did this change correct user-visible broken behaviour? → `fix:`
- Did this change improve speed / memory / latency with no behaviour delta? → `perf:`
- Did this change bump a dependency or generated lockfile? → `deps:`
- Did this change roll back a prior commit? → `revert:`
- Did this change touch only tests / CI / docs / formatting / internal cleanup / build scripts? → pick the corresponding hidden prefix (`test:` / `ci:` / `docs:` / `style:` / `chore:` / `refactor:` / `build:`). **These do not trigger a release.**

When unsure between `feat:` and `chore:`, ask: *"would I want this line to show up in the public changelog?"* If yes, `feat:` (or `fix:`); if no, a hidden prefix.

### Breaking changes

Use the `!` marker AND a `BREAKING CHANGE:` footer when you ship one:

```
feat(api)!: drop /v1/sessions in favour of /v2/sessions

<body explaining the migration>

BREAKING CHANGE: /v1/sessions has been removed. Callers must migrate
to /v2/sessions which returns a paginated envelope instead of a
bare array.
```

Pre-1.0 this still triggers only a minor bump (we're 0.x — semver lets us break things). Post-1.0 it forces a major bump.

### Body + sign-off

- Body: explain *why*, not *what*. The diff shows what.
- One logical change per commit on a feature branch. The PR can squash them, but reviewers read individual commits.
- Every commit needs a DCO sign-off: commit with `git commit -s`. A check fails a pull request that has a commit without one. For AI-assisted work, see CONTRIBUTING.md → "AI-assisted contributions".

---

## What NOT to do

- **Don't push directly to `main`.** Even for trivial-looking changes. Use a feature branch + PR.
- **Don't `--force-push` to `main`** under any circumstance.
- **Don't `cargo fmt --all` mid-PR** without committing it as its own `style: cargo fmt` commit. Mixed fmt + logic commits are unreviewable.
- **Don't add new hardcoded ports / paths.** Read from env with a sensible default. The worktree-isolation work was a 13-file refactor specifically because of this; let's not repeat it.
- **Don't disable CI gates to make a PR green.** Fix the underlying issue, or split the fix into a separate prerequisite PR.
- **Don't commit `.claude/` contents.** It's in `.gitignore`; it's local working state (worktrees, agent settings), not a shipped artifact.

## Telemetry & analytics

Fleetify ships two independent telemetry channels. Dashboard sync is on by
default and can be turned off in Settings → General → Privacy; product
analytics is off until the user turns it on. `docs/ANALYTICS.md` lists what
each one sends.

| Channel | Vendor | Default | Toggle | Outbox |
|---|---|---|---|---|
| Dashboard sync | Fleetify cloud (`fleetify.dev`, WebSocket) | **ON** | Settings → General → Privacy → "Dashboard sync" | `~/.fleetify/telemetry-outbox.sqlite` |
| Product analytics | PostHog Cloud (EU, Frankfurt, HTTP `/batch`) | **OFF** | Settings → General → Privacy → "Product analytics" | `~/.fleetify/posthog-outbox.sqlite` |

### PostHog integration

- **Code:** backend module at `crates/fleetify-backend/src/services/telemetry/posthog/`; frontend wrapper at `ui/src/lib/posthog.ts`.
- **Fan-out:** the existing `services/telemetry/emitters.rs::enqueue_payload` writes to both the Fleetify cloud outbox AND the PostHog outbox (the latter via `posthog::enqueue_if_enabled`, gated on a runtime `AtomicBool`).
- **distinct_id:** the persisted `device_id` from `device.json` is reused on both sides. Frontend `posthog.identify(user_id)` runs at sign-in, at each launch while signed in, and at opt-in, and only while product analytics is on; it merges the anonymous person into the authenticated one via `$anon_distinct_id`, with the id only (`before_send` strips `$set` / `$set_once`).
- **Env keys:** `POSTHOG_API_KEY` / `POSTHOG_HOST` (Rust: runtime `std::env::var`, else the value compiled in with `option_env!`) and `VITE_POSTHOG_KEY` / `VITE_POSTHOG_HOST` (Vite, `import.meta.env`, inlined at build time). CI release builds compile all four in from the repository variables, so they carry the public, write-only `phc_` project key (the backend build fails on any other kind of key); product analytics still stays off until the user turns it on. A local build carries a key only if its environment (or, for the renderer, `.env`) sets one while it builds. No key → backend `init` short-circuits and the renderer wrapper no-ops. Both hosts default to `https://eu.i.posthog.com`.
- **Runtime gate:** `telemetry_set_posthog_enabled` Tauri command persists the flag in `fleet.config.json::telemetry.posthog_enabled` AND flips the backend's `ENABLED` atomic live. Live opt-out stops new sends within ~10 s; the renderer's `optOut()` opts posthog-js out at once and drops every request it would still make, queued events and retries included.

### Local dev

Single source of truth is a `.env` file in the workspace root (gitignored — `.env.example` is the committed template). In debug builds, `dotenvy::dotenv()` runs at the top of `serve` so the Rust backend picks up the keys via `std::env::var`; release builds never read `.env`. Vite reads the same `.env` natively for the renderer.

```
# .env (gitignored)
POSTHOG_API_KEY=phc_yourtestprojectkey
VITE_POSTHOG_KEY=phc_yourtestprojectkey
POSTHOG_HOST=https://eu.i.posthog.com
VITE_POSTHOG_HOST=https://eu.i.posthog.com
```

Then just run `npm run dev:tauri:wt` — no shell env juggling, no `cargo clean` needed because the backend reads the keys at runtime first (a value compiled in with `option_env!` is only the fallback). Shell-set env vars still win over `.env`. Release builds never load `.env`. CI release builds carry the key and host compiled in from the repository variables (`option_env!` in the backend, Vite's inlining in the renderer), and a `POSTHOG_API_KEY` / `POSTHOG_HOST` set in the environment Fleetify starts in wins over the backend's compiled-in pair. Either way, nothing is sent until the user turns product analytics on.

### Full event list

`docs/ANALYTICS.md` lists every event we emit, every property we drop, and the exact opt-out steps. Keep it in sync with the mapper (`crates/fleetify-backend/src/services/telemetry/posthog/mapper.rs`) and the `capture(...)` callers in `ui/src/`.
