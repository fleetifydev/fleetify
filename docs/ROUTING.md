# Fleetify routing & "Auto" mode

Fleetify ships a full **provider-routing engine** — given a chat/dispatch
turn, it can pick the best `(agent, model)` instead of running whatever the
user pinned. **"Auto"** is the one-click, user-facing front end of that
engine: it routes through Not Diamond with **Fleet's own key** when
`NOTDIAMOND_API_KEY` is set in the environment, and through the offline
built-in router otherwise, which is what an installed Fleetify does unless its
environment sets the key (§5). This document covers both:
the engine (layers, routers, gateways, persistence) and the Auto feature built
on top of it.

There are two *independent* ways routing happens, and keeping them separate is
a hard design invariant:

| Surface | Which router | Whose key | Code entry point |
|---|---|---|---|
| **Picker → "Auto"** | Not Diamond | **Fleet's own** (`NOTDIAMOND_API_KEY` from the environment) | `persist::fleet_auto_resolve` |
| **Manual chat / dispatch-to-agent** | User's *active decision router* (builtin / their Not Diamond / Weave), gated on the master toggle | **User's** (OS keychain, via Settings → Routers) | `persist::resolve_routing_for_turn` / `resolve_routing_for_dispatch` → `st.routing` |

Enabling Auto never touches the user's Settings → Routers config; the user's
dispatch routing never uses Fleet's key. When the user's routing **is on**,
though, Auto and Fleet's spawns run on the user's router's **Fleet pick**
instead (§4a): the user chose a router, so it decides.

---

## 1. The routing engine (the "how")

All under `crates/fleetify-backend/src/services/routing/`. The engine is a
three-layer pipeline feeding a pluggable decision router, with an offline
router as the immortal fallback.

```
RoutingTask ─▶ Layer 0: IntentClassifier   (heuristic complexity)
            ─▶ Layer 1: AgentSelector       (rank allowed_agents vs CapabilityMatrix)
            ─▶ Layer 2: DecisionRouter       (builtin | notdiamond | weave) ─▶ RouterDecision
                              │
                              └─ orchestrated by RoutingOrchestrator
                                 (2 s timeout on external routers, fallback ▶ builtin, telemetry)
```

### Layer 0 — `IntentClassifier` (`intent.rs`)

Turns a `RoutingTask` into a `ComplexityHint` (`Trivial | Simple | Medium |
Complex`). v1 is rule-based: an explicit `user_hint` wins; otherwise complex
keywords (`refactor`, `migrate`, `architect`, `deadlock`, …) or `>20` files →
`Complex`; simple keywords (`typo`, `rename`, `lint`) on a short, code-block-free
prompt → `Trivial`; then word-count buckets (`<20` Simple, `<100` Medium, else
Complex). (Embedding-based intent clustering is a possible next step.)

### Layer 1 — `AgentSelector` + `CapabilityMatrix` (`agent_selector.rs`, `capability_matrix.rs`)

`AgentSelector::rank(task)` filters the task's `allowed_agents` against the
**capability matrix** (from `config/agents.toml`, compiled in: per-agent
`supports_tool_use`, `supports_vision`, `max_context`, `mcp_support`, `acp`,
`default_model`, `tiers`). Agents lacking tool-use are dropped when the prompt
needs it (code block present or `file_count > 0`); if that empties the list it
falls back to "any allowed agent present in the matrix". Output: a
`Vec<AgentCandidate>` (`{agent, tiers}`) — the candidate set Layer 2 chooses
from.

### Layer 2 — `DecisionRouter` trait + registry (`traits.rs`, `decision/`)

```rust
trait DecisionRouter {
    fn id(&self) -> &'static str;            // "builtin" | "notdiamond" | "weave"
    async fn recommend(&self, task, candidates) -> Result<RouterDecision, RouterError>;
    async fn health_check(&self) -> Result<(), RouterError>;
}
```

A `RouterDecision` is `{agent, model, rationale, source, fallback_chain}`.

| Router | File | Behaviour |
|---|---|---|
| **BuiltInRouter** | `decision/builtin.rs` | Offline, deterministic, capability-matrix based. **Contract: NEVER returns `Err`** given a non-empty candidate set — picks a tier by complexity. The universal fallback. |
| **NotDiamondRouter** | `decision/notdiamond.rs` | `POST /v2/modelRouter/modelSelect` with `{messages, llm_providers:[{provider,model}], tradeoff:"cost"}`. Echoes back **one of the exact `(provider, model)` pairs we send**, so the choice is always dispatchable. Maps `anthropic↔Claude`, `openai↔OpenAI`, `google↔Gemini`. |
| **WeaveDecisionRouter** | `decision/weave.rs` | W&B Weave decision endpoint (self-hosted / managed). |

`DecisionRouterRegistry` (`decision/registry.rs`) holds routers by id with one
`active`. **`builtin` is mandatory and immortal** — it's inserted at
construction, `register("builtin")` is a no-op, `unregister("builtin")` is a
no-op, and removing the active router falls back to builtin.

### The orchestrator — `RoutingOrchestrator` (`orchestrator.rs`)

`route(task, candidates) -> RouteOutcome` — **never returns `Err`**:

1. **Happy path:** if the active router *is* builtin, call it directly (no
   timeout, no fallback bookkeeping).
2. **External primary:** race `recommend()` against a **2 s timeout**
   (`timeout_ms = 2000`). On success, use it (`fallback_used = false`).
3. **Failure/timeout:** categorise into a `RoutingFailureKind`
   (`Timeout | Network | Upstream | InvalidResponse | Auth | NotConfigured`),
   fire a fire-and-forget `routing_failure` telemetry event, then **fall back to
   builtin** (`fallback_used = true`). The fallback is transparent — no user
   banner on day 1.

`enabled()` is the master "intelligent routing" toggle. The orchestrator does
**not** self-enforce it inside `route()`; callers (chat / dispatch) check
`enabled()` first and only route when it's on. `proxy_for(provider)` resolves
`(base_url, extra_headers)` via the active **proxy gateway**.

### Proxy gateways (`proxy/`)

Orthogonal to decision routing: where decision routers pick *what* to run,
proxy gateways change *where the provider HTTP call goes*.

| Gateway | id | base_url |
|---|---|---|
| `DirectGateway` | `direct` | `None` — calls the provider directly (default) |
| `WeaveProxyGateway` | `weave` | W&B Weave router root for every provider |
| `LiteLLMGateway` | `litellm` | a user-supplied LiteLLM proxy root |
| `CompatGateway` | `openrouter` | `https://openrouter.ai/api/v1`; models as `anthropic/claude-sonnet-4.6` |
| `CompatGateway` | `requesty` | `https://router.requesty.ai/v1`; models as `anthropic/claude-sonnet-4-6` |
| `CompatGateway` | `vercel` | `https://ai-gateway.vercel.sh/v1`; models as `anthropic/claude-sonnet-4-6` |
| `CompatGateway` | `portkey` | `https://api.portkey.ai/v1`; `x-portkey-api-key` + `x-portkey-provider`, the provider's own key and model ids |
| `CompatGateway` | `cloudflare` | the user's gateway URL + `/compat`; `cf-aig-authorization`, the provider's own key |

A gateway takes HTTP providers' calls only (a CLI agent calls its own
service). One that names models its own way rewrites the model through
`ProxyGateway::model_id` (`orchestrator.proxy_model`), on a chat turn and on a
dispatch; one that names the upstream in a header sets it in
`ProxyGateway::headers_for`. The vendor names per gateway are best effort, and
a model id that already names its vendor is kept.

`ProxyGatewayRegistry` mirrors the decision registry (Direct is the immortal
default). When a non-Direct gateway is active and routing is enabled, chat.rs
applies its `base_url`/headers to the bridge for the (possibly routed)
provider.

### Configuration & live reload (`setup.rs`)

The Tauri shell composes a `RoutingSetup { enabled, active_decision_router,
active_proxy_gateway, resolved: {id → {api_key, base_url}} }` from
`fleet.config.json` + the OS keychain and hands it to the backend at boot
(`serve`, in its `ServeOptions`) or POSTs it to `/api/internal/routing/reload`
while running. `RoutingOrchestrator::reload_from_setup` wipes external registry
entries and re-hydrates Not Diamond / Weave / LiteLLM **without an app
restart**, so connect/disconnect/activate from Settings → Routers takes effect
live.

---

## 2. Per-turn resolution (`persist.rs`)

`resolve_routing_for_turn(pool, routing, session_id, manual_tool, manual_model,
task)` folds three branches into one `RoutingResolution { agent, model,
decision_id, freshly_routed, base_url_override, extra_headers }`:

1. **Pinned** — session has both `pinned_agent` + `pinned_model` → reuse them.
   Checked **first, regardless of `enabled()`** (toggling routing off
   mid-session must not unpin). A self-heal guard ignores a pin whose agent
   disagrees with `session.tool` (stale data) and re-resolves.
2. **Disabled** — master toggle off and no pin → pass through the user's manual
   `(tool, model)`. No DB write.
3. **Routed** — enabled and no pin → call `orchestrator.route()`, **insert a
   `routing_decisions` row**, **pin the session** (`pinned_agent/model`), emit a
   `routing_decision` telemetry event, return the new id. The pin makes the
   choice sticky for the session lifetime.

`resolve_routing_for_dispatch` is the dispatch-flow analogue (staff → sub-agent)
and additionally computes the proxy `base_url_override`. Both run against the
**user's** `st.routing`.

> **The `"auto"` sentinel.** `str_to_agent_kind("auto")` returns `None`, so an
> Auto session can never satisfy Branch 1's "pin agent == manual_tool" check →
> the pin never sticks → an Auto turn re-resolves *every message*. That's what
> makes Auto pick fresh per turn rather than locking to the first pick.

---

## 3. "Auto" mode (the user-facing feature)

### What the user sees

A first-class **Auto** entry at the top of the model picker's Providers column
(sparkle icon, "Best model per message"). One click puts the session in Auto
mode; the toolbar/composer chip reads a neutral **"Auto"** (not attributed to
any provider).

### Frontend wiring (`src/`)

- **`lib/picker-groups.ts`** — `buildPickerGroups` prepends
  `{ id: "auto", label: "Auto", subtitle: "Best model per message", models: [] }`
  as the first group. `resolveModelChip` short-circuits:
  `if (model === "auto" || tool === "auto") return { dispatchTool: "auto", label: "Auto" }`
  so the chip renders neutrally.
- **`components/ui/provider-logo.tsx`** — `AutoLogo` (gradient sparkle), wired as
  the `"auto"` case.
- **`components/chat/unified-model-picker.tsx`** — the Auto rail row is a
  one-click action (no model sub-list); selecting it calls
  `onPickModel("auto", "auto")`.
- **`components/chat/session-toolbar.tsx` + `chat-input.tsx`** — the Auto branch
  of `onPickModel` **only pins the sentinel**:
  `{ tool: "auto", model_name: "auto" }` (persisted for an existing session, or
  staged on the composer for a new one). It deliberately does **not** touch the
  user's routers config — Auto is Fleet-owned.
- **`types/session.ts`** — `AgentTool` union includes `"auto"`.

### Backend: `auto_pool` + `fleet_auto_resolve` (`persist.rs`)

When a turn is Auto (`session.model_name == "auto" || session.tool == "auto"`),
chat.rs calls `fleet_auto_resolve(pool, task, routes)` **instead of**
`resolve_routing_for_turn` — bypassing the user's orchestrator entirely:

1. chat.rs builds the **active-provider-scoped** candidate pool via
   `auto_pool::select_routes(cli_authed, has_key, anthropic_api_available)`,
   reading active state from the agent scan cache (CLI agents) + `providers::keys`
   (API keys). It yields one `AutoRoute { agent, execution_tool, nd_models }` per
   model family the user can actually run, in execution-preference order:

   ```
   Claude → Claude Code CLI, else Anthropic API (not wired yet, gated off)
   OpenAI → Codex CLI,       else OpenAI API
   Gemini → Gemini API       (no CLI path — the gemini-CLI agent was removed)
   ```

   A family with no active path is **omitted**, so Not Diamond can never
   recommend a model Fleet can't execute (the old fixed `[Claude, OpenAI,
   Gemini]` set could). The `nd_models` are a cost↔quality spread in **Not
   Diamond-catalog form** (e.g. `claude-sonnet-4.6`, `claude-opus-4.7`,
   `gpt-5.5`, `gemini-2.5-pro`). On the way back, `auto_pool::nd_model_to_dispatch`
   maps Not Diamond's id to the bridge-dispatch id (dot→dash for the newest
   Claudes: `claude-sonnet-4.6` → `claude-sonnet-4-6`) and the chosen
   `execution_tool` (e.g. `codex`, `gemini-api`) rides on
   `RoutingResolution.tool_override`.
2. Read `NOTDIAMOND_API_KEY` from the environment (debug builds also load it
   from `.env` with `dotenvy` at backend startup; release builds never read
   `.env`):
   - **key set** → `NotDiamondRouter::new(key).recommend(...)`; on `Ok`, use it;
     on any error (network / quota / auth), fall back to the offline router.
   - **key unset** → the offline built-in router picks from the same candidates.

   Either way Auto **always resolves** (built-in never errs on a non-empty
   candidate set; a final hard-default to Claude/Sonnet guards the impossible
   case).
3. **Persist a `routing_decisions` row** for cost/telemetry attribution, but do
   **not** pin the session (Auto re-routes every turn — see the sentinel note
   above).

### Bridge-swap (`routers/chat.rs`)

The chat bridge (`any_bridge`) is built from `session.tool`, *before* routing
historically resolved. For Auto we resolve **first**, then rebind
`session.tool` / `session.model_name` to the routed `(agent, model)` so the
existing bridge match builds the **routed provider's** bridge — never a literal
`"auto"` bridge:

```rust
let is_auto = session.model_name.as_deref() == Some("auto") || session.tool == "auto";
// is_auto widens allowed_agents to [Claude, OpenAI, Gemini]; non-auto keeps a single-agent set.
let resolution = if is_auto {
    persist::fleet_auto_resolve(&st.auth.pool, &route_task).await        // Fleet's own key
} else {
    persist::resolve_routing_for_turn(&st.auth.pool, &st.routing, …).await // user's orchestrator
};
if is_auto {
    session.tool = agent_kind_to_str(resolution.agent).to_string();
    session.model_name = Some(/* routed model, or claude-sonnet-4-6 if empty */);
}
// …existing bridge match builds from the (now routed) session.tool…
```

The two **dispatch-to-agent** sites (`resolve_routing_for_dispatch`, staff →
sub-agent) are untouched and continue to use the user's `st.routing`.

---

## 4. Auto vs the user's Routers — the boundary

| | **Auto** (picker) | **Routers** (Settings → Routers) |
|---|---|---|
| Trigger | Pick "Auto" in the picker | Connect a router + flip the master toggle |
| Not Diamond key | Fleet's `NOTDIAMOND_API_KEY` (environment) | User's key (OS keychain) |
| Scope | Per-session, re-routes every turn, never pins | Per-turn for *manual* sessions; pins on first route |
| Candidates | Active-provider-scoped pool (`auto_pool::select_routes`) — only families with a live execution path | The session's single agent family (or dispatch target) |
| Code | `fleet_auto_resolve` | `resolve_routing_for_turn` / `_for_dispatch` via `st.routing` |
| Fallback | Built-in router (key unset / ND error) | Orchestrator's 2 s timeout → built-in |

## 4a. Fleet picks (`fleet_pick.rs`)

With the master toggle on, two places ask the user's active decision router
for an agent **and** a model, not just a model inside one family:

- **Fleet's spawns.** A `[[SPAWN]]` with a task that names no provider, or no
  model, gets the pick for its task (a named provider is kept: the pick is
  then among its models).
- **Auto.** A turn of a session on Auto runs on the pick, made once per
  message of the user's (its follow-ups and reports turns share it, keyed by
  the `fleet_mission` mission) instead of `fleet_auto_resolve`.

The candidates are everything the user can run now: each signed-in CLI agent
and each API provider with a key, with its models from the catalog snapshot
(`providers::catalog_snapshot`) that call tools and aren't hidden or
retired. Each candidate carries its vendor (in OpenRouter's names), its price
and whether it reasons. OpenRouter isn't a candidate of its own.

| Active router | How it picks |
|---|---|
| `builtin` | The task's complexity (`intent`) sets a point on the candidates' price ladder (Trivial cheapest … Complex dearest, a reasoning model for Complex), among the CLI agents when there are any. Fleet's track record then moves the pick to a model near that rung whose turns went clearly better (below). Never fails while there is a candidate. |
| `notdiamond` | `NotDiamondRouter::select` over the candidates' `(provider, model)` pairs in Not Diamond's names (dotted versions for the newer Claudes). |
| `openrouter`, `requesty`, `litellm` | A probe (`decision::probe`: one output token) of the router's own routing model names `vendor/model` in the response's `model` field. The routing model is the user's, set on the card (`routing_models`, `routing-models.json`, `GET/PUT /api/routing/models`): OpenRouter's card offers its two routers to pick from, `openrouter/auto-code` (the default), its Auto Router for coding agents, and `openrouter/auto` for mixed work; LiteLLM defaults to `auto_router`, and Requesty has no default: it refuses its old `smart-task` alias ("Invalid model ID"), so the user creates an Auto Routing policy in its console and enters `policy/<name>`. It runs on the user's own provider of that vendor (a CLI agent first, then the same model, then the nearest by name). OpenRouter's pick runs through the `openrouter` provider when the user has no provider of the vendor but has its key. |

Any failure falls back to the built-in pick. The probe routers are decision
routers for the per-session routing too (`DecisionRouter`): the vendor maps to
an `AgentKind` among the candidates, or the orchestrator falls back to
builtin. OpenRouter and Requesty are also gateways, LiteLLM both.

A probe for a turn of a session (an Auto turn, or the per-session routing of
a chat) names the session to OpenRouter in `x-session-id`. OpenRouter's
router then takes the session's turns as one conversation, so they keep to
one model and its cache. A spawn's probe names none: the agent has no session
yet.

**Fleet's track record (`track_record.rs`).** The built-in pick also weighs
what the user's own turns say about each agent and model:

- **The turns.** Every `session_turns` row (`services::metrics`) that ended in
  the last 30 days, wherever it ran: a session, a task Fleet gave out, a
  session in a terminal. Fleet's own plumbing, a prompt that starts with
  `[fleet:` (a reports turn, a compaction), is left out.
- **The class.** A turn's prompt is the session's latest user message with
  text or an image before it, as `metrics::derive` reads a turn. Its class is
  the complexity the built-in pick gives a task.
- **The figures.** Per class, agent and model, and per agent and model over
  every class, computed as `/api/metrics` computes them: the success rate
  with its 95% Wilson interval, the usual active time and the cost per turn.
  A figure from fewer than 8 turns with a known end isn't used, and a class
  without enough turns falls back to the model's figure over every class.
- **The rule.** A model with too few turns counts as 0.6. A model with a
  record counts as the lower bound of its success rate's Wilson interval, so
  a record from few turns counts for less. A model within a sixth of the
  ladder of the ladder's pick (at least one rung either way) takes the pick
  when its figure is more than 0.1 higher. Among those, figures within 0.03
  are even, and then the cheaper turn wins, then the quicker one, then the
  lower price. A Complex task's reasoning pick stays among models that
  reason.
- **Where it shows.** The pick's rationale, in its `routing_decisions` row
  and the log, says what the record said, e.g. "a Medium task, on the price
  ladder of 19 models: claude-code claude-opus-5-5 ended well in 120 of its
  124 Medium turns".

The record is read at most every 10 minutes and stays on the device. It
weighs only the built-in pick, which is also every other router's fallback:
Not Diamond's and a probe router's own picks are theirs.

**Testing a router.** Connecting one in Settings → Routers now asks the
router itself: the shell posts `/api/internal/routing/test`, and the backend
runs the router's health check with the key it was set up with (OpenRouter:
`GET /api/v1/key`; Not Diamond, Requesty, LiteLLM, Vercel, Portkey: their
model listings; Cloudflare: its gateway, which counts as reachable unless it
refuses the token). A key the router refuses leaves the card open with the
reason.

---

## 5. Configuration

### Auto (Fleet-owned)

`.env` (gitignored; `.env.example` is the committed template):

```
# Read at runtime by the backend (std::env::var; debug builds load .env with
# dotenvy). Fleet's own key — independent of any Not Diamond a user connects
# in Settings → Routers.
NOTDIAMOND_API_KEY=sk-...
```

Unset ⇒ Auto silently falls back to the offline built-in router (still routes,
just without Not Diamond's cross-provider intelligence). The key is **never**
committed — it lives only in `.env`. Release builds never read `.env`, so an
installed Fleetify uses the built-in router for Auto unless its environment
sets `NOTDIAMOND_API_KEY`.

### Routers (user-owned)

Driven from the renderer via `src/lib/routers-api.ts` → IPC:
`routers.connect(id, secret, metadata)` / `disconnect(id)` /
`setActive("decision" | "proxy", id)` / `setMasterToggle(enabled)` /
`testRouter` / `getKeyPreview`. Keys are stored in the OS keychain; the active
selections + master toggle live in `fleet.config.json` and flow to the backend
as a `RoutingSetup` (boot or live reload).

---

## 6. Data & telemetry

- **`routing_decisions` table** — one row per fresh route (incl. every Auto
  turn): `{id, ts, task_flow, task_ref, agent, model, source, rationale,
  latency_ms, fallback_used, primary_router_if_fallback, candidates_json}`.
  `source` is `builtin | notdiamond | weave | pinned`.
- **`sessions.pinned_agent / pinned_model / routing_decision_id`** — the sticky
  pin for *manually-routed* sessions (Auto does not pin).
- **Telemetry events** (opt-in/out per `docs/ANALYTICS.md`): `routing_decision`
  on a fresh route, `routing_failure` when an external router falls back. No
  prompt content is sent.

To confirm Auto is reaching Not Diamond (not just the built-in fallback), look
for `routing_decisions` rows with `source = notdiamond`, or the backend log
`fleetify.routing: routing decision … router_source=notdiamond`.

---

## 7. File map

| File | Responsibility |
|---|---|
| `services/routing/intent.rs` | Layer 0 — heuristic complexity classifier |
| `services/routing/agent_selector.rs` | Layer 1 — capability-matched agent ranking |
| `services/routing/capability_matrix.rs` | The capability matrix from `config/agents.toml`, compiled in (per-agent caps + tiers) |
| `services/routing/traits.rs` | `DecisionRouter` / `ProxyGateway` traits + core types |
| `services/routing/decision/builtin.rs` | Offline router (never errs) — the fallback |
| `services/routing/decision/notdiamond.rs` | Not Diamond `modelSelect` client |
| `services/routing/decision/weave.rs` | Weave decision router |
| `services/routing/decision/registry.rs` | Decision-router registry (builtin immortal) |
| `services/routing/proxy/*` | Proxy gateways (direct / weave / litellm) + registry |
| `services/routing/orchestrator.rs` | `route()` (timeout + fallback + telemetry), `proxy_for()` |
| `services/routing/setup.rs` | `RoutingSetup` boot/reload bundle |
| `services/routing/persist.rs` | `resolve_routing_for_turn` / `_for_dispatch`, **`fleet_auto_resolve`**, pin + decision persistence |
| `services/routing/fleet_pick.rs` | Fleet's picks: the agent and model for a spawn or an Auto turn, by the active router |
| `services/routing/track_record.rs` | Fleet's track record: the user's turns per class, agent and model, for the built-in pick |
| `routers/chat.rs` | Per-turn resolution + **Auto bridge-swap**; dispatch sites |
| `src/lib/picker-groups.ts` | `buildPickerGroups` (Auto entry) + `resolveModelChip` |
| `src/components/chat/unified-model-picker.tsx` | Picker UI (Auto rail row) |
| `src/components/chat/{session-toolbar,chat-input}.tsx` | `onPickModel` Auto branch (pins the sentinel) |
| `src/lib/routers-api.ts` | Settings → Routers IPC surface |

---

## 8. Limitations & future work

- **Candidate pool is scoped to active providers** (`auto_pool`), so Auto only
  routes to a family with a live execution path. Claude runs via the Claude
  Code CLI; the **Anthropic API** fallback (for when Claude Code is off) is a
  planned item — a native Anthropic adapter — currently gated off.
- **Models we have that Not Diamond doesn't know** (e.g. `claude-opus-4-8`,
  bare `gpt-5.4`) stay **manually selectable only** — they're excluded from the
  Auto pool. Adding them to *routing* would need a trained Not Diamond *custom
  router* (`train_custom_router` → `preference_id`), which isn't wired up.
- **The candidate model ids are tunable.** They must remain both Not
  Diamond-recognised and dispatchable on each bridge; revisit as provider model
  catalogs evolve.
- **Cost.** Each Auto turn with a key set is one paid Not Diamond call
  (recommend-only; execution is on the user's own provider keys).
- **`tradeoff` is hard-coded to `"cost"`.** Exposing `latency` / `quality` as a
  user preference is a natural extension.
- **Classifier v1 is heuristic.** Embedding-based intent clustering (Semantic
  Router) is a possible next step.
