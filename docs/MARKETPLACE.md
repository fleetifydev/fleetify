# Marketplace & Plugins

How a Fleetify plugin is structured, how it installs, and how its components
**materialize into every CLI agent's native config** so one install reaches
Claude Code, Codex, Kimi, OpenCode, GitHub Copilot, Grok Build,
Hermes, and Antigravity.

> Related: [`MCP_INTEGRATION.md`](MCP_INTEGRATION.md), [`PROVIDERS.md`](PROVIDERS.md).

---

## 1. What a plugin is

A plugin is a git repo (or a subdir of a marketplace repo) with a manifest
plus per-provider component directories:

```
my-plugin/
├── .fleetify-plugin/plugin.json   # REQUIRED manifest
├── mcp.json                       # optional — MCP servers (shared, all agents)
├── templates/                     # optional — Fleet-internal agent templates
├── workflows/                     # optional — Fleet workflows
├── .fleetify/prompts/             # optional — Fleetify-native prompts
└── .<provider>/                   # per-agent components, in the agent's vendor folder (§2)
    ├── skills/<name>/SKILL.md      #   Agent-Skills (universal format)
    ├── commands/<name>.md          #   slash commands (claude/opencode)
    ├── prompts/<name>.md           #   codex only
    ├── agents/<name>.md            #   sub-agents (claude/opencode/agy/copilot)
    └── hooks/…                     #   provider-native hook files
```

Root-level `skills/` / `commands/` / `prompts/` / `hooks/` are **rejected** at
parse time — components must live under `.<provider>/` so the materializer
never half-applies a plugin.

## 2. The manifest (`.fleetify-plugin/plugin.json`)

```jsonc
{
  "name": "diff-summarizer",            // kebab-case, ^[a-z0-9][a-z0-9-]*$
  "version": "0.1.0",                   // semver
  "providers": ["claude-code", "kimi-code", …],   // ⊆ KNOWN_PROVIDERS (below)
  "tags": ["productivity"],
  "requires_secrets": [{ "key": "GITHUB_TOKEN", "label": "…", "url": "…" }],
  "declares": {
    "mcp_servers": 0, "templates": 0, "workflows": 0, "prompts": 0,
    "providers": {                      // a MAP keyed by provider id …
      "claude-code": { "skills": 1, "commands": 0, "hooks": 0 },
      "kimi-code":   { "skills": 1, "commands": 0, "hooks": 0 }
    }
  }
}
```

- **`providers`** lists the agents the plugin targets. **`KNOWN_PROVIDERS`** =
  `claude-code, codex-cli, kimi-code, opencode, github-copilot,
  hermes-agent, antigravity-cli, grok-build, antigravity-sdk` (the last is
  MCP-only — no on-disk home).
- The **component folders** use the vendor's own name, which differs from the
  id for the suffixed ones (`providers::component_basename`): `.claude/` for
  `claude-code`, `.codex/` for `codex-cli`, `.kimi/` for `kimi-code`,
  `.hermes/` for `hermes-agent`, `.agy/` for `antigravity-cli`
  and `.grok/` for `grok-build`; the others match their id. A plugin's
  `.cursor/` folder (the retired Cursor CLI's) is still read as a fan-out
  source for the other agents (§4); nothing is written to `~/.cursor`.
- **`declares.providers`** is a **map** (`provider id → {skills, commands,
  hooks}`), not a fixed struct — new agents are additive.
- **`provides`** (`["mcp","skills",…]`, the marketplace filter chips) is
  auto-derived from `declares` by the backend; authors may omit it.
- The ids are the app's **canonical** ones — Antigravity CLI is **`antigravity-cli`**. An
  id outside `KNOWN_PROVIDERS` is skipped: one Fleetify no longer supports
  (`cursor-cli`, which published plugins still list) or one a newer Fleetify
  added. The listing doesn't show it and the install leaves it out. A plugin
  that names none of `KNOWN_PROVIDERS` isn't listed and doesn't install; one
  already installed stays in Installed, where it can be turned off or removed.

## 3. The provider registry — where each agent reads its components

`services/extensions/plugins/providers.rs` is the single source of truth. Homes are **not**
naive `~/.{id}`:

| id | home | skills | command/prompt | sub-agents | hooks |
|---|---|---|---|---|---|
| `claude-code` | `~/.claude` | `skills/` | `commands/*.md` | `agents/*.md` | `settings.json` (merge†) |
| `codex-cli` | `~/.codex` | `skills/` | `prompts/*.md` | — | — |
| `kimi-code` | `~/.kimi` | `skills/` | — | — | `config.toml` (TOML merge†) |
| `opencode` | `~/.config/opencode` | `skills/` | `commands/*.md` | `agents/*.md` | `plugins/*.ts` (copy) |
| `github-copilot` | `~/.copilot` | `skills/` | — | `agents/*.agent.md` | `hooks/*.json` (copy) |
| `hermes-agent` | `~/.hermes`‡ | `skills/` | — | — | `hooks/<n>/` (copy dir) |
| `antigravity-cli` | `~/.gemini/antigravity-cli` | `skills/` | — | `agents/*.md` | `hooks.json` (merge†) |
| `grok-build` | `~/.grok` | `skills/` | — | — | — (not supported yet) |
| `antigravity-sdk` | — | — | — | — | — (MCP only) |

‡ Hermes uses `%LOCALAPPDATA%\hermes` on Windows. † merge = next step (§7).

## 4. Materialization

On install, for each provider in `providers[]`, `materializers::materialize`
copies the plugin's components into that agent's home (`installer.rs` loops the
providers). A target that already exists (the user's own skill, another
plugin's) is skipped, never overwritten, and a symlink in the plugin is never
copied. The install records the paths it wrote, and update, disable and
uninstall remove exactly those.

- **Skills** (universal). Each `.<provider>/skills/<name>/SKILL.md` → the
  agent's `skills/<plugin>-<name>/`. Two correctness rules:
  - **Namespacing** is `<plugin>-<name>` (single hyphen, lowercase) — OpenCode
    rejects underscores **and** requires the SKILL.md frontmatter
    `name` to equal the directory, so the materializer **rewrites the
    frontmatter `name`** to match the dir.
  - **Canonical fan-out**: a plugin shipping a single `.claude/skills/…`
    reaches *every* agent — if a provider's own `.<provider>/skills/` is
    absent, the materializer reads the first dir the plugin did ship (skills
    are byte-identical across agents). No 9× duplication required.
- **Commands / prompts**: `.<provider>/commands/*.md` → `commands/` (Claude /
  OpenCode) or `prompts/` (Codex), namespaced.
- **Sub-agents**: `.<provider>/agents/*.md` → the agent's `agents/` dir; GitHub
  Copilot gets the `.agent.md` extension, others plain `.md`.
- **Hooks** (copy strategies): `.<provider>/hooks/…` → Copilot `~/.copilot/hooks/*.json`,
  OpenCode `~/.config/opencode/plugins/*.ts`, Hermes `~/.hermes/hooks/<n>/`.
- **MCP** (`mcp_materialize`): the plugin's `mcp.json` servers are added to the
  **shared** `~/.fleetify/mcp_servers.json` registry. The per-bridge emitters
  (`mcp_dispatch`) then fan them out to every MCP-capable agent at spawn —
  **one write covers all providers**. `${secret:KEY}` placeholders are resolved
  from the install-time secret map (a missing key stays literal, never blanked),
  in a server's `env` and `headers` only. One in `args`, `command` or `url` is
  left unfilled, since those end up on command lines and in logs: the server is
  still added, a warning is logged without the value, and the install result's
  `mcp.unfilled` names the field (`<server>.args`).

## 5. Install / uninstall

```
POST /api/plugins/install  { source_id, plugin_path, scope, secrets,
                             expected_version, expected_declares, confirm_inventory }
  └─ git clone → parse+validate manifest → refuse symlinks
     → check the version and the real inventory against what the dialog showed
     → place at ~/.fleetify/plugins/<name>/
     → materialize(provider) for each provider → MCP → registry
POST /api/plugins/{id}/update  { expected_version, expected_declares,
                                 confirm_inventory, attended }
POST /api/plugins/{id}/uninstall
  └─ remove the paths the install recorded → drop the MCP servers it added
     (and their stored sign-ins) → rm the install dir
```

**What the user was shown.** `services/extensions/plugins/inventory.rs` reads a plugin's
real inventory from its files (MCP servers with their commands, URLs, the
settings that name a command an agent runs for them such as `headersHelper`, and
the names of their env vars, headers and sign-in settings; hooks, commands, skills,
sub-agents, templates, workflows) and digests every file but `.git`. An install
or update whose inventory exceeds the counts the user was shown (sub-agents
share the `templates` count; Codex prompts may be listed under `prompts`)
answers 409 `inventory_exceeds_declared` with the inventory and a `fingerprint`
of the whole file tree, and goes ahead only when the request repeats that
fingerprint in `confirm_inventory`. A clone whose version isn't
`expected_version` answers 409 `version_mismatch`. An update without
`attended: true` (the launch sweep, or a request that doesn't say) answers 409
`update_needs_review` when it adds or redefines an MCP server, adds a command,
adds or changes a hook, installs for more agents, requires a new secret, or adds
or changes any file other than the plugin's root-level `README.md`, `LICENSE`,
`LICENSE.md`, `CHANGELOG.md`, `NOTICE` and images (markdown bodies count: they
are what the agent follows); the Installed tab shows it until the user applies
it.

**MCP servers.** A plugin's servers join the shared registry only under names
that are free; a name already taken is skipped, and `fleet_` names and names
outside `[A-Za-z0-9_-]{1,64}` are refused. The install records the names it
added (`mcp_servers` in its state entry), and update, secret edits, disable and
uninstall touch only those. A server the user adds under such a name later is
the user's. A plugin's `oauth` block isn't installed: signing in to a plugin's
server always runs discovery with its checks.

**Files.** Each path an install writes is recorded with a digest of every file
it wrote. Disable, update and uninstall delete the files that still match and
Python caches (`__pycache__/`, `*.pyc`). Everything else, a written file whose
content changed, a file added to one of its folders, a link (moved, never
followed), or anything recorded without a digest, moves to
`~/.fleetify/plugin-backups/<plugin>/<time>-<id>/` (private to the user, never
overwritten, never reached through a link), so nothing of the plugin stays live
and nothing of the user's is lost. An install made before paths were recorded
has the paths its files would write backed up the same way. Backups are kept
for 30 days, judged by the time in their folder's name; `GET
/api/plugins/backups` lists them, and the Installed tab shows the recent ones.
The install, update, uninstall and disable responses name the folder they used.
Paths that can't be taken out stay on the record; a later disable or uninstall,
a reinstall, and a check at startup (for removed or turned-off plugins) retry
them. The startup check also backs up (all but caches) any folder a removal had
moved aside, as `.<name>.fleetify-removing-<id>`, when the process stopped. Recorded paths are checked first: only absolute paths under an agent's
component folders, without `..`, are taken out. Uninstall refuses while the
plugin state file can't be read.

State (master enable, per-scope user/project/agent toggles, recorded paths and
MCP servers) lives in `~/.fleetify/plugin_state.json`. The master toggle is
enforced: off removes the plugin's files from the agents' homes, keeps its MCP
servers out of sessions and probes, and hides its templates, workflows and
commands. If the file can't be read, every plugin counts as off. Per-scope
toggles are recorded but not enforced yet, so the UI offers no per-project
install, no add or remove scope controls and no per-scope uninstall.

## 6. The marketplace repo

A plugin catalog is a repo with a root `plugins.json` indexing plugin subdirs
(each with its own `.fleetify-plugin/plugin.json`); Fleet falls back to a root
`marketplace.json` (the older name, which Fleet before 0.5.0 reads) when there
is no `plugins.json` with plugins in it. The index inlines each plugin's
manifest for fast listing. The official repo is `fleetifydev/plugins`. Provider-id conventions:

- **MCP plugins** (github, slack, postgres, …) → `providers` = the agents that
  mount MCP servers ([`MCP_INTEGRATION.md`](MCP_INTEGRATION.md) §4 lists how each
  does); per-provider `declares` empty.
- **Skill / template plugins** (diff-summarizer, code-reviewer, …) → `providers`
  = every CLI agent the plugin supports.

## 7. Roadmap — hook merge strategies

Three agents register hooks by **merging into a user's live config** rather than
a standalone file: Claude (`settings.json`), Kimi (`config.toml`) and agy
(`hooks.json`). `providers::hook_strategy` already classifies these as
`MergeJson` / `MergeToml`. Library hook items already merge into them, with a
recorded, reversible merge (`services/extensions/plugins/hook_merge.rs`, see
[`LIBRARY.md`](LIBRARY.md) §7), but the plugin materializer still skips them.
Wiring plugin installs into the merger is the next step — it needs: backup the
target → inject **namespaced** entries → parse-fail-skip (never corrupt) →
idempotent un-merge on uninstall. It's deferred (not faked) because merging into
a hand-edited config is the one genuinely risky operation here, and **no
marketplace plugin ships hooks yet**, so it's forward infrastructure with no
consumer to break.

Also pending: threading the install-dialog **secret map** through to
`mcp_materialize` so `${secret:KEY}` resolves at install (the resolver +
placeholder-passthrough are already built + tested).
