# Fleetify routing

Fleetify can route a chat or a dispatched task through a **router** you
connect: given the turn, the router picks the agent and model to run instead
of whatever you pinned. Routing is off until you connect a router and turn it
on in **Settings → Routers**.

The official Fleetify app also has an **Auto** entry at the top of the model
picker ("Best model per message"). Auto is part of Fleet, the official app's
closed intelligence, and is not part of this repository; a build made from
this repository makes no Auto routing decisions. This document covers the routers you connect, the
gateways, and how routing is configured, persisted and reported.

Enabling Auto never touches your Settings → Routers configuration, and your
routers never use Fleet's own keys.

---

## 1. Decision routers and proxy gateways

All under `crates/fleetify-backend/src/services/routing/`. Two independent
kinds of connection:

- A **decision router** picks *what* to run: the `(agent, model)` of a turn.
- A **proxy gateway** changes *where the provider HTTP call goes*.

### Decision routers (`traits.rs`, `decision/`)

```rust
trait DecisionRouter {
    fn id(&self) -> &'static str;            // "notdiamond" | "weave" | "openrouter" | ...
    async fn recommend(&self, task, candidates) -> Result<RouterDecision, RouterError>;
    async fn health_check(&self) -> Result<(), RouterError>;
}
```

A `RouterDecision` is `{agent, model, rationale, source, fallback_chain}`.

| Router | File | Behaviour |
|---|---|---|
| **NotDiamondRouter** | `decision/notdiamond.rs` | `POST /v2/modelRouter/modelSelect` with `{messages, llm_providers:[{provider,model}], tradeoff:"cost"}`. Echoes back **one of the exact `(provider, model)` pairs we send**, so the choice is always dispatchable. Maps `anthropic↔Claude`, `openai↔OpenAI`, `google↔Gemini`. |
| **WeaveDecisionRouter** | `decision/weave.rs` | W&B Weave decision endpoint (self-hosted / managed). |
| **OpenRouter, Requesty, LiteLLM** | `decision/probe.rs` | A probe (one output token) of the router's own routing model names `vendor/model` in the response's `model` field; the vendor maps to an agent among the candidates. |

`DecisionRouterRegistry` (`decision/registry.rs`) holds routers by id with one
`active`. Removing the active router falls back to the default choice.

A router that fails or times out never blocks a turn: Fleetify falls back to
its own choice and reports the failure (see [§5](#5-data-and-telemetry)).

**The routing model of a probe router** is yours, set on the router's card
(`routing_models`, `routing-models.json`, `GET/PUT /api/routing/models`):
OpenRouter's card offers its two routers to pick from, `openrouter/auto-code`
(the default), its Auto Router for coding agents, and `openrouter/auto` for
mixed work; LiteLLM defaults to `auto_router`; Requesty has no default: it
refuses its old `smart-task` alias, so you create an Auto Routing policy in its
console and enter `policy/<name>`.

A probe for a turn of a session names the session to OpenRouter in
`x-session-id`, so OpenRouter's router takes the session's turns as one
conversation and they keep to one model and its cache.

**Testing a router.** Connecting one in Settings → Routers asks the router
itself: the shell posts `/api/internal/routing/test`, and the backend runs the
router's health check with the key it was set up with (OpenRouter:
`GET /api/v1/key`; Not Diamond, Requesty, LiteLLM, Vercel, Portkey: their model
listings; Cloudflare: its gateway, which counts as reachable unless it refuses
the token). A key the router refuses leaves the card open with the reason.

### Proxy gateways (`proxy/`)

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
`ProxyGateway::model_id`, on a chat turn and on a dispatch; one that names the
upstream in a header sets it in `ProxyGateway::headers_for`. The vendor names
per gateway are best effort, and a model id that already names its vendor is
kept.

`ProxyGatewayRegistry` mirrors the decision registry (Direct is the immortal
default). When a non-Direct gateway is active and routing is enabled, the chat
router applies its `base_url`/headers to the bridge for the (possibly routed)
provider.

### Configuration and live reload (`setup.rs`)

The app's host (`crates/fleetify-host/src/routing_setup.rs`) composes a `RoutingSetup { enabled, active_decision_router,
active_proxy_gateway, resolved: {id → {api_key, base_url}} }` from
`fleet.config.json` + the OS keychain and hands it to the backend at boot
(`serve`, in its `ServeOptions`) or POSTs it to `/api/internal/routing/reload`
while running. Reloading wipes the external registry entries and re-hydrates
Not Diamond / Weave / LiteLLM **without an app restart**, so
connect/disconnect/activate from Settings → Routers takes effect live.
A router the build registered itself has no key in the setup, so a reload
keeps it, and selecting it holds.

**What is registered.** `GET /api/internal/routing/registered` (shell-only,
like the reload) answers `{ enabled, decision_routers, proxy_gateways }`, each
list a `{ id, display_name, active }` row per router the registries hold right
now, sorted by id: the always-present defaults, and every connected router
whose key resolved. Settings → Routers lists its tiles from it: a router shows
as connected and active as the running backend has it (a router saved as
connected whose key didn't resolve shows as not connected), and a router the build
registered that the shell's catalog doesn't name gets a tile of its own, under
the backend's name for it. When
the backend hasn't bound yet or doesn't answer, the tiles come from the shell's
catalog and `fleet.config.json` alone.

---

## 2. Per-turn resolution (`persist.rs`)

For a manual (non-Auto) session, a turn resolves to one `RoutingResolution {
agent, model, decision_id, freshly_routed, base_url_override, extra_headers }`
in three branches:

1. **Pinned** — session has both `pinned_agent` + `pinned_model` → reuse them.
   Checked **first, regardless of the master toggle** (toggling routing off
   mid-session must not unpin). A self-heal guard ignores a pin whose agent
   disagrees with `session.tool` (stale data) and re-resolves.
2. **Disabled** — master toggle off and no pin → pass through your manual
   `(tool, model)`. No DB write.
3. **Routed** — enabled and no pin → ask the active router, **insert a
   `routing_decisions` row**, **pin the session** (`pinned_agent/model`), emit a
   `routing_decision` telemetry event, return the new id. The pin makes the
   choice sticky for the session lifetime.

The dispatch flow (an agent handing a task to another) resolves the same way
and additionally computes the proxy `base_url_override`. Both run against your
`st.routing`.

---

## 3. Configuration

Settings → Routers connects and disconnects a service, puts one to use for a role
(what picks the model, or what carries the calls) and turns the master toggle, all
through `RouterServices` (`crates/fleetify-host/src/router_services.rs`) and
`crates/fleetify-desktop/src/routers.rs`. Keys are stored in the OS keychain; the active
selections and the master toggle live in `fleet.config.json` and flow to the
backend as a `RoutingSetup` (boot or live reload).

---

## 4. Auto in the official app

The official app adds an **Auto** model-picker entry that chooses the model per
message. It is part of the official app's Fleet intelligence and is not
described here. A build made from this repository doesn't make Auto routing
decisions; the routers you connect (above) work in both.

---

## 5. Data and telemetry

- **`routing_decisions` table**: one row per fresh route: `{id, ts, task_flow,
  task_ref, agent, model, source, rationale, latency_ms, fallback_used,
  primary_router_if_fallback, candidates_json}`. `source` is the router's id
  or `pinned`.
- **`sessions.pinned_agent / pinned_model / routing_decision_id`**: the sticky
  pin for manually routed sessions.
- **Telemetry events** (opt-in/out per [ANALYTICS.md](ANALYTICS.md)):
  `routing_decision` on a fresh route, `routing_failure` when an external
  router fails and Fleetify falls back. No prompt content is sent.

---

## 6. File map

| File | Responsibility |
|---|---|
| `services/routing/traits.rs` | `DecisionRouter` / `ProxyGateway` traits + core types |
| `services/routing/decision/notdiamond.rs` | Not Diamond `modelSelect` client |
| `services/routing/decision/weave.rs` | Weave decision router |
| `services/routing/decision/probe.rs` | Probe routers (OpenRouter, Requesty, LiteLLM) |
| `services/routing/decision/registry.rs` | Decision-router registry |
| `services/routing/proxy/*` | Proxy gateways + registry |
| `services/routing/setup.rs` | `RoutingSetup` boot/reload bundle |
| `services/routing/persist.rs` | Per-turn resolution, pin + decision persistence |
| `crates/fleetify-viewmodel/src/settings/routers.rs`, `crates/fleetify-host/src/router_services.rs` | Settings → Routers |
