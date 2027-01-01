# Container mode

Run a session's agent inside a Docker container instead of on your machine.

Container mode is an **execution target**, not a source. It composes with
whichever source the session uses: a Git worktree can be executed inside a
container that mounts it, and host `git` keeps working on the same checkout.

---

## The two modes

| | **Attach** | **Run** |
|---|---|---|
| What it does | `docker exec` into a container you already started | Fleetify starts one from an image and bind-mounts your project |
| Where the files live | Inside your container | On your machine, mounted at `/workspace` |
| Git / worktrees | Not available — the host cannot see those files | Work normally on your machine; read-only inside the container (see [below](#what-the-container-can-change)) |
| Lifecycle | Yours. Deleting the session never stops it | Fleetify's. Deleting the session removes it |
| Fleet MCP tools | Unavailable (see [Known gaps](#known-gaps)) | Unavailable (see [Known gaps](#known-gaps)) |

Pick one in the source picker's **Container** tab (Local / Git / Remote /
Container). Once a session runs in a container, a status chip appears in the
toolbar — the container's name and a live/dead dot — and clicking it jumps
back to the tab.

`ssh://` targets cannot be combined with either mode; remote execution is
not implemented.

### What the container can change

In Run mode your project folder is mounted read-write at `/workspace`, so the
agent edits your real files. What git on your machine reads or runs from is
mounted **read-only** on top of it, wherever it sits inside the folder:

- `.git`: the folder, or a worktree's `.git` file, plus the folder that file
  points at when that is inside the project;
- the folder `core.hooksPath` names, made empty first when it doesn't exist
  yet. That keeps the hooks folder itself fixed, but it doesn't keep hooks
  from running code from the project: see the hook managers below;
- every file an `include.path` or `includeIf` setting names inside the
  project, whether or not its condition holds today. One that doesn't exist
  yet gets an empty placeholder, hidden from `git status`;
- the folders other sessions' worktrees live in, `.fleetify-worktrees/` and
  `.claude/worktrees/`, and any other worktree of the repository inside the
  project. On a repository's main checkout Fleetify creates
  `.fleetify-worktrees/` before the container starts, so worktrees that later
  sessions add there are covered too;
- each submodule's `.git` file.

Git on your machine reads these, so the container gets no way to change
them. Commits, checkouts and other git writes fail inside the container:
make them on your machine.

A path that is a link is judged by where it leads. If it leads somewhere
inside the project, that place is mounted read-only, though the link itself
can still be changed. If it leads outside the project, or nowhere, it isn't
mounted, and a setup step says so without naming where the link points. A
path with a `:` in its name can't be mounted either, and gets the same kind
of note.

Reading history inside the container (`git status`, `git log`, `git diff`)
works only where git itself works there. It doesn't in a worktree session,
whose `.git` file points at a folder on your machine the container can't
see. In a container that runs as root, git refuses a repository your user
owns ("dubious ownership") unless the container marks it safe
(`git config --global --add safe.directory /workspace`).

**What stays writable.** Everything else in the project, by design. Code
the container writes into the project can run on your machine later:
through git hooks, package scripts, build files, or anything else a tool on
your machine runs from the project. Review what the agent changed before you
commit, build or run it there. In particular:

- what hook managers run at commit time, which lives in the project, not in
  the hooks folder: Husky's `.husky/` scripts (its `.husky/_` hooks call
  them), Husky v4's `husky` section in `package.json`, `lefthook.yml`,
  `.pre-commit-config.yaml`, and the tools in `node_modules/.bin` they call;
- a script a git setting names other than a hook, such as a `filter`,
  `textconv` or `fsmonitor` command that points at a file in the project;
- a `.git` the container creates in a subfolder, a submodule's own
  submodules, and a nested repository not listed in `.gitmodules`;
- in a plain-folder session, with no repository yet, a `.git` the container
  creates at the project root, which git on your machine then takes as the
  repository. What keeps your machine safe from it is the hardening of
  Fleetify's own git calls, which don't run commands a repository's config
  names; git you run yourself in that folder has no such guard;
- a worktree added after the container started anywhere other than
  `.fleetify-worktrees/`, including `.claude/worktrees/` when that folder
  didn't exist yet;
- the project's own agent settings, such as `.claude/settings.json` or
  `.codex/`, which an agent you run on your machine in the same folder reads.

### Run recipes

Run mode provisions from one of three recipes, all operating around the
**host** folder you pick right there in the tab:

- **Image** — a named image (`node:22`). Pulled with live progress, then run
  with your folder mounted at `/workspace`.
- **Dockerfile** — the project's own Dockerfile, **chosen with the OS file
  dialog** (stored relative to the project when it lives inside it; nothing
  chosen means `./Dockerfile`), built with the project as
  context (BuildKit step headers stream into the session), then run exactly
  like an image. Rebuilt when the container is re-provisioned, so Dockerfile
  edits take effect; layer caching keeps unchanged builds fast. The built
  image is session-scoped and removed when the session is deleted.
- **Compose** — pick the compose file with the OS dialog; **its directory
  becomes the project folder** (that is docker compose's own default), so
  there is no separate folder control to contradict it. Then
  `docker compose up -d`, and the agent runs inside the service you name (a
  single-service file picks itself).
  **The stack is yours**: Fleetify starts it idempotently, never tears it
  down — deleting the session leaves it running — and does not copy your
  sign-in into it (compose starts the service itself), so use an API key or
  sign in inside the service.

### Agent auto-install

If the agent's CLI is missing from a container Fleetify started (image,
Dockerfile build, or a compose service it brought up), Fleetify installs it
automatically using the provider's own documented command — the same one the
error message would have told you to run — and streams the step into the
session. If the image lacks the tooling (`npm`, `curl`, `pip`), the step
reports the real blocker and the turn is refused with the standard
not-installed message; add the tool to your image instead.

Attached containers are **never** auto-installed into — they belong to you.
The picker's probe just tells you the CLI is missing there.

### When the container starts

For **Run** mode, on the **first turn** — not when you pick the image.
Choosing an image records the intent; the container is created when you
actually send a message, the same moment a worktree gets carved. That way
configuring a session you then abandon never leaves a container behind.

You see it happen: while the image downloads and the container starts, the
session shows an inline status — which step is running, and how far the image
pull has got. A cold pull can take minutes, so reporting nothing would be
indistinguishable from a hang.

Afterwards the same container is reused across turns. If it has stopped,
Fleetify restarts it rather than creating a second one; only a genuinely
missing container is recreated. If provisioning fails, the turn fails with
the reason — Fleetify never quietly falls back to running on the host while
you believe the work is contained.

---

## Provider support

Every value below is from the vendor's own documentation. None of it is
guessable from Fleetify's host code, which is why the same table lives in
`crates/fleetify-backend/src/services/execution/container/providers.rs` with the reasons
inline.

| Agent | Binary inside the container | Non-interactive credential | Notes |
|---|---|---|---|
| Claude Code | `claude` | `CLAUDE_CODE_OAUTH_TOKEN` (from `claude setup-token`), else `ANTHROPIC_API_KEY` | `--dangerously-skip-permissions` is added only when the container does **not** run as root — the CLI refuses it as root |
| Codex CLI | `codex` | `OPENAI_API_KEY` | Forced to the `danger-full-access` sandbox tier — see below |
| Kimi Code | `kimi` | `MOONSHOT_API_KEY` | |
| Grok Build | `grok` | `XAI_API_KEY` | `GROK_API_KEY` is a non-standard name and is never emitted |
| OpenCode | `opencode` | `ANTHROPIC_API_KEY` / `OPENAI_API_KEY` | Credentials live in `~/.local/share/opencode/auth.json` — the XDG **data** dir, not the config home. That is OpenCode 1's file, which OpenCode 2 imports on its first run in the container; a sign-in made on the host with OpenCode 2 is kept in its database, beside every session's history, and stays on the host |
| GitHub Copilot | `copilot` | `COPILOT_GITHUB_TOKEN`, else `GH_TOKEN` / `GITHUB_TOKEN` | Must be a user-scoped fine-grained PAT with the "Copilot Requests" permission. An Actions installation token (`ghs_…`) is refused with an explanation rather than forwarded |
| Hermes | `hermes` | `ANTHROPIC_API_KEY` / `OPENAI_API_KEY` | Official image `nousresearch/hermes-agent`, state dir at `/opt/data` |
| Antigravity CLI | — | — | **Not supported yet** |
| Antigravity SDK | — | — | **Not supported** |

### Why Codex is forced to `danger-full-access`

Codex builds its own sandbox from Landlock + seccomp on Linux and Seatbelt on
macOS. An ordinary container exposes neither, so `read-only` and
`workspace-write` do not degrade — they **fail to start**. Inside a container
the container *is* the boundary, which is the arrangement Codex's own
documentation recommends for its bypass modes.

The tier rides the app-server protocol (`thread/start`), not the command line;
a `--sandbox` flag on `codex app-server` is silently ignored.

### Why the two Antigravity agents are refused

- **Antigravity CLI** drives `agy` through a terminal, writes its
  workspace-trust entry and MCP config next to the agent before every turn
  (without the trust entry `agy` silently refuses — exit 0, empty output), and
  reads the turn back out of a transcript file. All three are host-side, and
  `agy` documents no environment-variable login, so there is nothing to inject
  either.
- **Antigravity SDK** runs a host Python SDK that provisions its own remote
  Google-managed sandbox. Nesting that inside your container is meaningless.

Both are refused in the picker with the reason, before any turn runs.

---

## Credentials

Three tiers, tried in order.

**Tier A — environment injection (always on).** Fleetify forwards the
provider's own documented key or token, and nothing else. Loopback base URLs
are rewritten to `host.docker.internal`, because inside a container
`127.0.0.1` is *the container* — without the rewrite a proxy-backed session
silently reaches nothing and the agent runs unauthenticated.

**Tier B — use a copy of my login (opt-in, per session).** When Fleetify
starts the container, it copies **only** the file that holds that agent's
sign-in (`~/.claude/.credentials.json`, `~/.codex/auth.json`,
`~/.local/share/opencode/auth.json`, …) into the container's own home.
Nothing is mounted: the agent's folder on your machine also holds its
settings, hooks and MCP config, which the agent on your machine runs
commands from, so the container gets no way to change it.

Hermes gets three files from `~/.hermes`: `auth.json`, `.env` and
`config.yaml`. Only files your machine has are copied. Claude Code keeps its
login in the macOS keychain, and GitHub Copilot in the OS keychain
wherever one is available, so there may be no file. Then nothing is copied,
a setup step says where Fleetify looked, and the agent runs with whatever
sign-in the container has, such as one you made inside it. With none, the
agent reports its own sign-in error: set its API key, or sign in inside.

The copy is the container's own. A token the agent refreshes inside stays
inside, and a sign-in you redo on your machine reaches a container only when
Fleetify starts a new one. With a provider that rotates refresh tokens, a
refresh on one side can sign the other side out; sign in again there.

> Anything running in the container can read the copy, including the
> repository's own code. Fleetify never copies your whole home directory or
> `~/.ssh`. Use this with repositories you trust; prefer signing the agent in
> inside the container for anything else.

**Tier C — sign in inside the container.** Nothing crosses. If Tier A found no
credential and Tier B is off, Fleetify refuses the turn *before* spawning and
tells you which variable to set or which login command to run — rather than
letting the CLI fail mid-stream with its own error.

---

## What you need in the container

The agent's CLI has to be installed there. Fleetify probes for it when you
pick the container and again before each turn (cached for a minute), and names
the container if it is missing.

A minimal attach-mode setup:

```bash
docker run -d --name my-workspace -v "$PWD:/work" -w /work node:22 sleep infinity
docker exec my-workspace npm i -g @anthropic-ai/claude-code @openai/codex
```

Then pick `my-workspace` in **Run in container → Attach**.

---

## Known gaps

- **Fleet MCP tools do not work in a container.** The four sidecars
  (`fleet_memory`, `fleet_dispatch`, `fleet_reveng`, `fleet_browser`) resolve
  to host executables next to the running app, and their callback URL points
  at the host loopback. Fleetify drops them from the session rather than
  advertising tools that cannot answer — the agent will not offer them. The
  servers you added in Settings stay out too: a container turn gets no MCP
  servers at all, so neither the backend's internal secret nor your MCP
  tokens enter the container.
- **Antigravity CLI and SDK** are unsupported (see above).
- **Windows containers** are untested. Every in-container command assumes a
  POSIX `sh`.
- **The sign-in copy only applies to `docker-run`.** An attached container
  is yours, so Fleetify copies nothing into it; mounts are fixed when a
  container starts, so it can't gain any either.
- **Containers started by an earlier Fleetify keep their old mounts**, with
  the project's `.git` and any credential folder writable, until Fleetify
  starts a new one: change the session's container recipe, or start a new
  session. Fleetify reuses a running container rather than re-creating it,
  because a new container starts without the agent's conversation history.

---

## Troubleshooting

**"The … CLI is not installed in container 'x'"** — install the agent's CLI
inside that container, or switch the session to a local folder. Fleetify
re-probes each turn, so no restart is needed after installing.

**"No credential to pass into the container for this agent"** — set the
variable the message names on Fleetify's environment, choose *Use a copy of
my login*, or run the login command it suggests inside the container.

**The container chip shows a red dot** — the container has stopped, or the
Docker daemon is unreachable. Start it and the chip recovers within ~15s.

**A turn hangs immediately after starting** — usually a missing `-i` on the
exec, which would mean the agent's stdin was never connected. If you see this,
it is a bug: file it with the agent id, since the ACP agents all depend on
that channel.

---

## Where the code lives

| Concern | File |
|---|---|
| Where a turn runs (parser) | `services/execution/target.rs` |
| Per-provider container facts | `services/execution/container/providers.rs` |
| The one spawn path | `services/execution/container/spawn.rs` |
| Credential tiers + loopback rewriting | `services/execution/container/credentials.rs` |
| Provisioning, probes, abort, teardown | `services/execution/container/lifecycle/` |
| Docker CLI wrappers | `routers/docker.rs` |
| Persistence | migration `0014_session_exec_target.sql` |
| UI | `crates/fleetify-viewmodel/src/container/mod.rs`, `apps/gpui/src/chat/composer/setup/container.rs`, `apps/macos/Fleetify/NewSession/ContainerTab.swift` |
