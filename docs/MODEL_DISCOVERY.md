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
  whose models are baked into the binary (Claude Code, Codex, Kimi) and as a
  cold-start placeholder for live-model agents (e.g. Hermes' `"Hermes (configured
  model)"`, the Antigravity CLI's `"Antigravity (configured model)"`).
- **`dynamicModels`** — discovered at runtime; **overrides** the others when
  present. Two backend endpoints feed it (below); both fall back to the remote
  catalog when their live source comes back empty.

---

## 2. Backend discovery endpoints (`routers/providers/`)

### `GET /agents/{id}/models?cwd=…` — live-model CLI agents

For agents whose real catalog lives in the binary, not the registry. Returns
`{ id, models:[{id,label}] }`; an **empty list** is the documented "discovery
unavailable" signal (agent not installed / not logged in) → the renderer keeps
its static fallback. TTL-cached (120 s); `?refresh=1` bypasses.

`discover_agent_models` per id:

| id | How |
|---|---|
| `opencode` | runs `opencode models` (one id per line) |
| `cursor-cli` | a short ACP `session/new` probe (`bridges::cursor::list_models`) |
| `grok-build` | a short ACP probe (`bridges::grok_cli::list_models`) |
| `github-copilot` | `bridges::github_copilot::list_models` |
| `hermes-agent` | `bridges::hermes::list_provider_models` (every authenticated provider, ids `provider:model`) → falls back to a `session/new` probe (current provider only) |
| the generic ACP agents (`kilo-cli`, `cline-cli`, `qwen-code`, `goose`, `kiro-cli`, `oh-my-pi`, `openclaw`, `antigravity-cli`) | a short ACP `session/new` probe (`bridges::acp_agent::list_models`); for `antigravity-cli` the probe then deletes the empty conversation agy saved |

Any other agent (`claude-code`, `codex-cli`, `kimi-code`, …),
or a live probe that comes back empty, falls through to the remote catalog.

Hermes is special: it fans **one agent across multiple authenticated providers**.
`list_provider_models` shells to the Hermes venv Python
(`hermes_cli.inventory.build_models_payload`) and returns one entry per
`(provider, model)` with the id encoded `provider:model` (e.g.
`copilot:claude-opus-4.8`). Only authenticated providers are returned.

### `GET /providers/{id}/models` — HTTP providers with a live catalog

Live for OpenRouter (`/api/v1/models`, hundreds of models), Cloudflare Workers
AI, Grok (xAI) and Ollama Cloud. Returns `{ id, models:[{id,label,ctx?}] }`;
longer TTL. Every other HTTP provider, or a live call that comes back empty,
falls through to the remote catalog; empty there too → curated fallback.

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
   app-wide cache. `hydrate` runs once per app run for the remote-catalog
   agents (`claude-code`, `codex-cli`, `kimi-code`) and the connected HTTP
   providers; `discoverLive` runs when a picker opens and adds the live-probe
   agents (`opencode`, `cursor-cli`, `grok-build`, `github-copilot`,
   `hermes-agent`, and the generic ACP agents, `antigravity-cli` among them),
   each a local CLI or ACP probe.
2. **Startup pre-warm** — the backend warms the Hermes model cache at boot
   (`prewarm_hermes_models`, called from `lib.rs`'s startup task) so the first
   picker open is instant instead of flashing the placeholder.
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
| Discovery endpoints + pre-warm | `crates/fleetify-backend/src/routers/providers/`, `crates/fleetify-backend/src/lib.rs` |
| Hermes multi-provider inventory | `crates/fleetify-backend/src/bridges/hermes.rs` |
| WS `available_models_update` | `crates/fleetify-backend/src/bridges/mod.rs`, `ui/src/services/ws-manager.ts` |
| Remote catalog fetch + disk cache | `crates/fleetify-backend/src/services/model_catalog/remote.rs` (`fetch_remote_catalog`) |
| App-wide discovered-models cache | `ui/src/stores/discovered-models-store.ts` |
| Toolbar / composer discovery + merge | `ui/src/components/chat/session-toolbar.tsx`, `ui/src/components/chat/chat-input.tsx` |
