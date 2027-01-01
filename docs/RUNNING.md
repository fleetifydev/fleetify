# Running Fleetify from source

How to run, test and build Fleetify from a checkout, and how to configure a
development build. [CONTRIBUTING.md](../CONTRIBUTING.md) covers the setup and
the checks every pull request must pass; [INSTALL.md](INSTALL.md) covers
installing a release.

## Architecture in one paragraph

`crates/fleetify-backend` is a **library** crate (no `main.rs`). Its
`serve(addr, ServeOptions)` entry point binds an `axum` router on
`127.0.0.1:8765` and returns a `ServerHandle`. An app boots
`fleetify_host::Host`, which starts that backend with everything around it on a
tokio runtime of its own, in the app's process. The app draws its own window: in
GPUI on Windows and Linux (`apps/gpui`), in SwiftUI on macOS (`apps/macos`). What the
window shows comes from view models (`crates/fleetify-viewmodel`), which talk to the
backend over loopback through `crates/fleetify-client`.

```
Fleetify (one process)
  ├─ the window: apps/gpui (Windows, Linux) or apps/macos (macOS)
  │   └─ view models ── fleetify-client ──▶ 127.0.0.1:8765, with the run's API token
  ├─ embedded axum @ 127.0.0.1:8765 (background task)
  │   ├─ /api/*      ← every router
  │   ├─ /ws/*       ← chat WebSocket
  │   ├─ /events/*   ← SSE
  │   └─ /healthz
  ├─ desktop services (crates/fleetify-desktop)
  │   ├─ sign-in, the OS keychain, settings, updates
  │   ├─ git, GitHub, terminals, dictation
  │   └─ AI git (commit msg / PR summary / review / diagnose / apply)
  └─ telemetry pipeline (background tasks, see ANALYTICS.md)
      ├─ outbox (SQLite WAL at ~/.fleetify/telemetry-outbox.sqlite)
      ├─ heartbeat loop (every 60 s)
      └─ ws_client loop → wss://fleetify.dev/api/realtime/connect
```

## Dev loop

### Prereqs

- **Git**, **Node 22** and **Rust** (through [rustup](https://rustup.rs)),
  plus the system packages for your OS: [CONTRIBUTING.md](../CONTRIBUTING.md#development-setup)
  lists them.
- Optional: agent CLIs such as **claude**, **codex** or **opencode** on `PATH`
  for the CLI agents, and **gh** for the pull-request flow.

### Run

```bash
npm run dev          # your system's app, in a debug build
npm run dev -- 17    # the same, in development slot 17
```

It builds the MCP sidecars and the app, and opens its window. The build skips
sign-in (`FLEETIFY_NOAUTH=1`), and has a port and a data folder of its own,
`8865 + slot` and `~/.fleetify-native-<slot>`, rather than those of an installed
Fleetify. In a git worktree it also picks its own slot; the first line it prints
has all three. [CONTRIBUTING.md](../CONTRIBUTING.md#running-fleetify) explains the
slots, and [native/README.md](native/README.md) each app: what to run after a
change, and how to run it from Xcode.

**With a sign-in,** against an identity provider on `http://localhost:3001`:

```bash
FLEETIFY_NOAUTH=0 npm run dev
```

and against the live one:

```bash
FLEETIFY_NOAUTH=0 FLEETIFY_ISSUER=https://fleetify.dev FLEETIFY_RESOURCE=https://fleetify.dev/api \
  FLEETIFY_DASHBOARD_URL=https://app.fleetify.dev npm run dev
```

The sign-in is in the system's keychain under one name, so an installed Fleetify
shares it: signing out of one signs out of both.

### Test

[CONTRIBUTING.md](../CONTRIBUTING.md#the-gates) lists the checks CI runs. To
run one part of the Rust suite:

```bash
cargo test -p fleetify-backend --lib   # backend unit tests (sqlx + bridges + services)
cargo test -p fleetify-desktop --lib --features local-whisper  # desktop services (auth, config, git, git_ai, voice, …)
cargo test -p fleetify-viewmodel       # what the apps show
```

The suite is in-memory sqlx + duplex-pipe mocks for the bridges, so it
runs without any external CLIs or network access. No fixtures to set
up.

### Build a package

```bash
node scripts/native/package.mjs deb        # Linux; or rpm, or appimage with --runtime <file>
node scripts/native/package.mjs nsis       # Windows
node scripts/native/package.mjs dmg        # macOS
```

It builds the sidecars and the app as a release, and writes the package to
`target/native-packages/`. It downloads and installs nothing, and says which tool is
missing; the top of the script lists what each package needs. The package is
unsigned, or on macOS signed for your Mac only. A release build pins the production
endpoints, ignores the debug-only variables below, and asks for a Fleetify account.

Only a packaged app uses the system's folders and `~/.fleetify`. Any other build
refuses to start without `FLEETIFY_HOME`, so that it can't open an installed
Fleetify's data.

The `[profile.release]` table in the workspace `Cargo.toml` optimizes for
size: `opt-level = "s"`, fat LTO, one codegen unit, and stripped symbols. What draws
the GPUI app is compiled for speed.

## Configuration

### Environment

Variables marked *debug only* have no effect in a release build.

| Variable                 | Default                       | Effect |
|--------------------------|-------------------------------|--------|
| `FLEETIFY_NOAUTH`        | (unset)                       | *Debug only.* `=1` ⇒ skip OAuth, sign in as a stub "John Doe", disable cloud telemetry. `npm run dev` sets it unless you set it yourself. |
| `FLEETIFY_REQUIRE_API_TOKEN` | (unset)                   | *Debug only.* `=1` ⇒ the backend asks for the per-run API token even under `FLEETIFY_NOAUTH=1`. Release builds always ask for it. |
| `FLEETIFY_ISSUER`        | `http://localhost:3001`       | *Debug only.* Identity provider for sign-in and dashboard sync. Release builds use `https://fleetify.dev`. |
| `FLEETIFY_RESOURCE` (or `FLEETIFY_AUDIENCE`) | `http://127.0.0.1:8765` | *Debug only.* RFC 8707 resource indicator, the audience of the access token. Release builds use `https://fleetify.dev/api`. |
| `FLEETIFY_DASHBOARD_URL` | `http://localhost:5174`       | *Debug only.* "Open dashboard" link target. Release builds use `https://app.fleetify.dev`. |
| `FLEETIFY_FLEET_PREVIEW` | (unset)                       | *Debug only, macOS.* `=1` ⇒ show Fleet's surfaces with nothing behind them, to work on how they look. |
| `FLEETIFY_HOME`          | `~/.fleetify`                 | Fleetify's data folder. Any build but a packaged one needs it, and keeps its settings and log there too. |
| `FLEETIFY_BACKEND_PORT`  | `8765`                        | Port of the embedded backend. |
| `FLEET_DB_URL`           | (unset)                       | Override the sessions DB; tests set `sqlite::memory:`. Set, it also keeps the session runtime's event log in memory. Unset, it is `fleet.db` in `FLEETIFY_HOME`, with the event log in `fleet-runtime.db` beside it. A no-auth run that doesn't set `FLEETIFY_HOME` uses `fleet-noauth.db` (and `fleet-noauth-runtime.db`) there instead, which keeps the stub user's sessions out of the signed-in user's database. |
| `FLEETIFY_MODELS_API`, `FLEETIFY_MODELS_TAG` | `https://fleetify.dev/api`, `main` | The model catalog's serving API and CDN tag; see [REMOTE_MODEL_CATALOG.md](REMOTE_MODEL_CATALOG.md). |
| `GEMINI_API_KEY`         | (none)                        | Antigravity SDK: the API key to use when none is saved in Settings. |

Debug builds also load a `.env` file from the working directory or one of its
parents; release builds never read one. `CLAUDE.md` shows the PostHog keys a
`.env` can hold.

#### `FLEETIFY_NOAUTH=1` — offline dev mode

`npm run dev` boots the app without contacting the Fleetify identity provider.
Everybody is the same synthetic "John Doe" (`sub: noauth-john-doe`): the app's
sign-in, the backend's `AuthUser` extractor and the WS token resolver
short-circuit to that user, and the cloud telemetry WebSocket +
heartbeat loop are skipped entirely. Use this to work
on the app without a Fleetify account or a network round-trip — release
builds ignore the flag and pin the production endpoints.

The backend also stops asking API requests for the per-run token that the
app gives its own client, so scripts can call the API directly. Add
`FLEETIFY_REQUIRE_API_TOKEN=1` to keep the token check on in a no-auth run.

In every mode, the backend refuses a request whose `Origin` header isn't one
of its own: `http://127.0.0.1:<port>` or `http://localhost:<port>`. So a
web page open in a browser can't call it, WebSockets included.
The app and scripts send no `Origin` and aren't affected. The internal routes
(`/api/internal/*`) take any `Origin`: they need the internal secret, in a
header a web page can't send to another origin, and the agents' own HTTP
clients may send an `Origin`.

### Where things live

| Path                                       | Contents |
|--------------------------------------------|----------|
| `~/.fleetify/` (or `$FLEETIFY_HOME`)       | `fleet.db` (the sessions database; a no-auth run on `~/.fleetify/` uses `fleet-noauth.db`), `fleet-runtime.db` (the session runtime's event log, kept so a window can resume a turn; `fleet-noauth-runtime.db` beside `fleet-noauth.db`), `device.json` (stable per-machine UUID + name + platform), the telemetry queues (`telemetry-outbox.sqlite`, `posthog-outbox.sqlite`), `mcp_servers.json`, `plugins/`, `library/`, `models-cache/`, … |
| `~/.fleetify-native-<slot>/`               | The same, for an `npm run dev` instance, with its settings in `app-data/` and its log in `logs/`. A folder `~/.fleetify-wt-<slot>` is from a development run before 0.5.0: nothing reads it any more. |
| `fleet.config.json`, `ui-state.json`       | Settings, and how the user left the window, in the OS's app data folder for `com.fleetify.app` |
| `<project>/.fleetify-worktrees/`           | Session-scoped git worktrees |
| OS keychain `Fleetify`                     | OIDC refresh token |
| OS keychain `Fleetify-GitHub` / `Fleetify-Voice` / `Fleetify-Provider-<id>` / `Fleetify-Router-<id>` | GitHub link tokens, the voice key, provider and router API keys |

[INSTALL.md](INSTALL.md#remove-your-data) gives the exact folders on each OS,
logs included.

On macOS and Linux the data folder, its `clones/` and `accounts/` folders and
the log folder are private to your user (mode 0700), and the databases and
their `-wal`/`-shm` files are 0600. Startup tightens a folder or database an
older version created with wider permissions. The data folder and the sessions
database are tightened where they are when you keep them elsewhere behind a
symlink; any other symlink inside the data folder is left as it is. A
filesystem that refuses the change keeps its modes, and a folder owned by
another user isn't used for logs.

## Troubleshooting

**`npm ci` fails with `ERR_SSL_CIPHER_OPERATION_FAILED` on Windows**.
This is OpenSSL 3.x's AES-NI bug in certain VMs. Prefix:

```powershell
$env:OPENSSL_ia32cap = '~0x200000200000000'; npm ci --maxsockets 1 --fetch-retries 5
```

**A build fails with `LNK1104 fleetify_backend-…exe`** on Windows. A previous
test run left a process holding the binary. Close it with
`Stop-Process -Name "fleetify_backend-*" -Force` and rebuild.

**WS client refuses to connect ("not signed in")**. Expected when no
Fleetify account is signed in. The loop pauses 30s between attempts
and picks up the token automatically once you sign in.
