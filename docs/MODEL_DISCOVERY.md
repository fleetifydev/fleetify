# Model Discovery & the Model Picker

How the model list a user sees is sourced — from the static catalog, from a live
CLI-agent probe, from a provider's `/models` endpoint, or from the published
remote catalog — and how those feed the unified picker.

> Related: [`PROVIDER_ARCHITECTURE.md`](PROVIDER_ARCHITECTURE.md),
> [`AGENT_BRIDGES.md`](AGENT_BRIDGES.md),
> [`REMOTE_MODEL_CATALOG.md`](REMOTE_MODEL_CATALOG.md).

---

## 1. Three sources, one precedence

For any provider tile, `buildPickerGroups` (`ui/src/lib/picker-groups.ts`) resolves
the model list with this precedence:

```
dynamicModels[id]  (runtime-discovered)   ▶  highest
   else  catalog default_models           ▶  curated, static
      else  CLI_MODELS[id]  fallback       ▶  hardcoded, last resort
```

- **`default_models`** — curated `ModelSpec`s in the catalog (most HTTP providers,
  GitHub Copilot, Antigravity SDK).
- **`CLI_MODELS`** — a hardcoded fallback in `picker-groups.ts` for CLI agents
  whose models are baked into the binary (Claude Code, Codex, Kimi) and a
  last-resort placeholder for live-model agents (e.g. Hermes' `"Hermes (configured
  model)"`, the Antigravity CLI's `"Antigravity (configured model)"`). The
  startup preload (§4) loads every list before the main UI, so the placeholder
  shows only for an agent nothing is known about: no probe has ever found its
  models, and neither the remote catalog nor the snapshot lists it.
- **`dynamicModels`** — discovered at runtime; **overrides** the others when
  present. Two backend endpoints feed it (below); both fall back to the remote
  catalog when their live source comes back empty.

---

## 2. Backend discovery endpoints (`routers/providers/`)

### `GET /agents/{id}/models?cwd=…` — live-model CLI agents

For agents whose real catalog lives in the binary, not the registry. Returns
`{ id, models:[{id,label}] }`; an **empty list** is the documented "discovery
unavailable" signal (agent not installed / not logged in, nothing known) → the
renderer keeps its static fallback. TTL-cached (120 s); `?refresh=1` bypasses.

The cache (`agent_models.rs`) keeps, per live-probe agent, the list its last
successful probe found, and writes it to `$FLEETIFY_HOME/models-cache/agents/<id>.json`
for the next start:

- A probe that finds nothing (signed out, failed, timed out) keeps the list
  found before, from this run or an earlier one, and the answer is that list.
  It isn't fresh, so the next request probes again.
- One probe per agent at a time: a request that arrives while one runs waits
  for it rather than spawning the agent again. The probe runs in its own task,
  so a request that goes away can't cut it off before it cleans up.
- `?cached=1` (the startup preload) answers at once with any list known, an
  earlier start's included, and probes behind the answer. Only an agent with
  nothing known yet is waited for.

`discover_agent_models` per id:

| id | How |
|---|---|
| `opencode` | runs `opencode models --standalone` (one id per line), so OpenCode 2 lists them from a private server instead of starting its background service; `opencode models` again if OpenCode refuses the flag (OpenCode 1) |
| `grok-build` | a short ACP probe (`bridges::grok_cli::list_models`) |
| `github-copilot` | `bridges::github_copilot::list_models` |
| `hermes-agent` | `bridges::hermes::list_provider_models` (every authenticated provider, ids `provider:model`) → falls back to a `session/new` probe (current provider only) |
| the generic ACP agents (`kilo-cli`, `cline-cli`, `qwen-code`, `goose`, `kiro-cli`, `oh-my-pi`, `openclaw`, `antigravity-cli`) | a short ACP `session/new` probe (`bridges::acp_agent::list_models`); for `antigravity-cli` the probe then deletes the empty conversation agy saved |

The Grok Build probe likewise deletes the empty session Grok saved
(`grok sessions delete`). Any other agent (`claude-code`, `codex-cli`,
`kimi-code`, …), or a live-probe agent with no list from a probe, now or
before, falls through to the remote catalog. A live-probe agent then falls
back to the embedded snapshot (`assets/models-snapshot.json`,
`snapshot_catalog`) before its `CLI_MODELS` placeholder; the baked-lineup
agents keep their offline `CLI_MODELS` list.

Hermes is special: it fans **one agent across multiple authenticated providers**.
`list_provider_models` shells to the Hermes venv Python
(`hermes_cli.inventory.build_models_payload`) and returns one entry per
`(provider, model)` with the id encoded `provider:model` (e.g.
`copilot:claude-opus-4.8`). Only authenticated providers are returned.

### `GET /providers/{id}/models` — HTTP providers with a live catalog

Live for OpenRouter (`/api/v1/models`, hundreds of models), Cloudflare Workers
AI, Grok (xAI) and Ollama Cloud. Returns `{ id, models:[{id,label,ctx?}] }`;
longer TTL. Every other HTTP provider, or a live call that comes back empty,
falls through to the remote catalog; empty there too → curated fallback. The
last live list of each of those four is kept in
`$FLEETIFY_HOME/models-cache/providers/<id>.json`; with `?cached=1` a list past
its TTL, or the one kept on disk, answers at once and is refreshed behind the
answer.

Local Ollama is an exception. Its installed models come from its daemon probe,
while Settings uses `GET /providers/ollama/suggestions` for remote pull
suggestions. That route uses the remote catalog and its last-good disk cache.
If neither returns suggestions, Settings keeps its built-in list and still
accepts custom tags.

### The remote catalog

The key-less baseline both endpoints fall back to: the published lineup from
[`fleetifydev/models`](https://github.com/fleetifydev/models), fetched from
`fleetify.dev/api` or the jsDelivr CDN and kept on disk for offline starts.
[`REMOTE_MODEL_CATALOG.md`](REMOTE_MODEL_CATALOG.md) describes it.

---

## 3. Live models from a running session (WS)

When an ACP agent cold-starts, its `session/new` result includes the offered
models. The bridge emits a `BridgeEvent::AvailableModels { models, current }`,
which becomes the WS `available_models_update` message. The renderer stores it in
`chat-store.dynamicModels[sessionId]`. This is the **freshest** list for the
*running* session's provider.

---

## 4. The dual feed: toolbar (HTTP) + composer (WS)

The picker is fed from **both** paths, which must be reconciled:

1. **HTTP discovery** — `ui/src/stores/discovered-models-store.ts` keeps one
   app-wide cache. `preload` fills it at startup with every list, live-probe
   agents included (below). `hydrate` runs once per app run for the
   remote-catalog agents (`claude-code`, `codex-cli`, `kimi-code`) and the
   connected HTTP providers, a no-op after `preload`; `discoverLive` runs when
   a picker opens and refreshes the live-probe agents (`opencode`,
   `grok-build`, `github-copilot`, `hermes-agent`, and the generic ACP
   agents, `antigravity-cli` among them), each a local CLI or ACP probe.
2. **Startup** — the backend probes every installed live-probe agent at boot
   (`prewarm_agent_models`, started from `boot/warmup.rs`), each on its own.
   The renderer holds its splash for the lists before it shows the main UI
   (`App.tsx` → `ui/src/lib/startup-models.ts` → `preload`, with `?cached=1`),
   for at most `STARTUP_MODELS_TIMEOUT_MS` (8 s): a request joins a probe
   still running, and a later start is answered at once from the lists kept
   on disk while the boot probes refresh them. So the first picker open shows
   the real list instead of a placeholder.
3. **Running-session WS list** — `chat-store.dynamicModels[sessionId]`.

These are **unioned** (not replaced) into the `dynamicModels` map passed to
`buildPickerGroups`: the discovered catalog (which for Hermes spans *all*
providers) is kept, and any live session models not already present are appended.
(Replacing collapsed Hermes' multi-provider list to just the active provider on a
running session.)

---

## 5. The unified picker

`ui/src/components/chat/unified-model-picker.tsx` renders three columns —
**Providers | Models | Effort** — from `buildPickerGroups`'s output:

- In the official app, **Auto** is the first rail (see [`ROUTING.md`](ROUTING.md)).
- **CLI agents** use `display_name` verbatim; **HTTP providers** use short brand
  labels. Large catalogs (OpenRouter) get a search box.
- **Effort** is enabled only when the active model's `supports_effort` is true.

### Hermes' provider sub-selector

A `PickerGroup` may carry an optional `providers: [{id,label}]`. For Hermes,
`buildPickerGroups` extracts the distinct providers from the `provider:model` id
prefixes (only when there's more than one) with friendly labels. The picker then
renders a **provider dropdown** above the model list and filters models to the
selected provider, defaulting to the active model's provider. Picking
`copilot:gpt-5.5` round-trips through `session/set_model`, which Hermes resolves
back into a provider+model switch.

---

## 6. Applying a pick

`onPickModel(groupId, modelId)`:

- **Active session** → patches `session.model_name` (+ `tool` on a cross-provider
  switch) and, for live ACP agents, calls `wsManager.switchModel` to switch the
  running session in place.
- **Composer / Fleet hub (no session yet)** → writes the pick into the composer
  field (`setComposerField`), which the picker reads back when there's no
  effective session, and which seeds the session on creation.

The chip face (provider logo + label) and the dispatch `tool` are reconciled by
`resolveModelChip` / `resolveDispatchTool` so the toolbar and composer never
disagree.

---

## Key files

| Concern | File |
|---|---|
| Picker group builder + precedence + Hermes providers | `ui/src/lib/picker-groups.ts` |
| The 3-column picker + provider dropdown | `ui/src/components/chat/unified-model-picker.tsx` |
| Discovery endpoints + pre-warm | `crates/fleetify-backend/src/routers/providers/`, `crates/fleetify-backend/src/boot/warmup.rs` |
| Startup gate (splash) | `ui/src/App.tsx`, `ui/src/lib/startup-models.ts` |
| Hermes multi-provider inventory | `crates/fleetify-backend/src/bridges/hermes.rs` |
| WS `available_models_update` | `crates/fleetify-backend/src/bridges/mod.rs`, `ui/src/services/ws-manager.ts` |
| Remote catalog fetch + disk cache | `crates/fleetify-backend/src/services/model_catalog/remote.rs` (`fetch_remote_catalog`) |
| App-wide discovered-models cache | `ui/src/stores/discovered-models-store.ts` |
| Toolbar / composer discovery + merge | `ui/src/components/chat/session-toolbar.tsx`, `ui/src/components/chat/chat-input.tsx` |
