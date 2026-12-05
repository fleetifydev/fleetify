/**
 * Routers section — Settings → Routers tab body.
 *
 * - **Top:** the switch that turns routing on.
 * - **Pickers:** the router (which picks the agent and model) and the
 *   gateway (which carries API providers' calls). Each is picked among the
 *   one always there (Built-in, Direct) and the services the user connected:
 *   a click, nothing typed.
 * - **Services:** every service once, to connect or edit: OpenRouter is one
 *   row whether it routes, carries calls or both.
 *
 * Built-in and Direct (`none-proxy`) never go away: they are the
 * fallbacks the orchestrator always has. Built-in is a row of the list;
 * Direct is only a pick, as it is no service.
 */
import { routers, type RouterTile } from "@/lib/routers-api";
import { useRouterConfig } from "@/hooks/use-router-config";
import { MasterToggle } from "./routers/master-toggle";
import { RoleSwitch } from "./routers/role-switch";
import { RouterCard } from "./routers/router-card";

interface RouterMeta {
  /** One line for its row. */
  summary: string;
  /** What it does in full, at the top of its open form. */
  description: string;
  /** Its name on the pickers, when shorter than its own. */
  shortName?: string;
  docsUrl?: string;
  managedBaseUrl?: string;
}

// Per-router presentation. The catalog (ids, names, capabilities, modes)
// lives in the shell; this adds the renderer's copy, the docs link and the
// URL its hosted mode means.
const ROUTER_META: Record<string, RouterMeta> = {
  builtin: {
    shortName: "Built-in",
    summary: "Picks by task size, price and how your agents did.",
    description:
      "Offline and always available. A task's complexity sets how capable a model it needs, the price ladder ranks the models you can run, and your own turns move the pick to a model that went clearly better. Every other router falls back to it.",
  },
  notdiamond: {
    summary: "Picks the model for each prompt.",
    description:
      "Not Diamond's model router recommends a model for each prompt, among the ones you can run. Built for autonomous coding agents.",
    docsUrl: "https://app.notdiamond.ai/api-keys",
    managedBaseUrl: "https://api.notdiamond.ai",
  },
  openrouter: {
    summary: "Auto Code picks the model; one key for every provider.",
    description:
      "As the router, OpenRouter's Auto Router picks the model for each task. Fleet runs the pick on your own provider of that model when you have one (Claude Code for a Claude model), and through OpenRouter otherwise. As the gateway, your API providers' calls go through OpenRouter.",
    docsUrl: "https://openrouter.ai/settings/keys",
    managedBaseUrl: "https://openrouter.ai/api/v1",
  },
  requesty: {
    summary: "Your routing policy picks the model.",
    description:
      "As the router, your Requesty routing policy picks the model for each task, and Fleet runs it on your own provider of that model. As the gateway, your API providers' calls go through Requesty, with its fallbacks and spend limits.",
    docsUrl: "https://app.requesty.ai/api-keys",
    managedBaseUrl: "https://router.requesty.ai/v1",
  },
  weave: {
    shortName: "Weave",
    summary: "Routing for each request, built for coding agents.",
    description:
      "Weave Router picks the model for each request. As the gateway, your API providers' calls go through it. One key works for both.",
    docsUrl: "https://router.workweave.ai/dashboard",
    managedBaseUrl: "https://router.workweave.ai",
  },
  litellm: {
    summary: "Your own proxy, with its auto router.",
    description:
      "Self-hosted: point Fleet at your LiteLLM proxy. As the router, it asks your proxy's auto router which model fits each task. As the gateway, your API providers' calls go through the proxy, with its fallbacks and budgets.",
    docsUrl: "https://docs.litellm.ai/docs/proxy/quick_start",
  },
  portkey: {
    summary: "Logs, caching, guardrails and budgets.",
    description:
      "An enterprise gateway: your API providers' calls go through Portkey with your own provider keys.",
    docsUrl: "https://app.portkey.ai/api-keys",
    managedBaseUrl: "https://api.portkey.ai/v1",
  },
  vercel: {
    shortName: "Vercel",
    summary: "One key for every provider, with failover.",
    description:
      "Vercel's AI Gateway: your API providers' calls go through it, with failover and usage in your Vercel dashboard.",
    docsUrl: "https://vercel.com/docs/ai-gateway",
    managedBaseUrl: "https://ai-gateway.vercel.sh/v1",
  },
  cloudflare: {
    shortName: "Cloudflare",
    summary: "Logs, caching and rate limits in your Cloudflare account.",
    description:
      "Cloudflare AI Gateway in front of your providers. Enter your gateway URL (https://gateway.ai.cloudflare.com/v1/<account>/<gateway>) and, for an authenticated gateway, its token.",
    docsUrl: "https://developers.cloudflare.com/ai-gateway/",
  },
  "none-proxy": {
    shortName: "Direct",
    summary: "Calls go straight to each provider.",
    description: "No gateway: each provider is called directly.",
  },
};

const sectionHeader: React.CSSProperties = {
  fontSize: 11,
  color: "var(--c-low)",
  fontWeight: 700,
  textTransform: "uppercase",
  letterSpacing: 0.6,
};

const panel: React.CSSProperties = {
  border: "1px solid var(--c-brd)",
  borderRadius: 10,
  background: "var(--card)",
  padding: "14px 16px",
  display: "flex",
  flexDirection: "column",
  gap: 14,
};

const list: React.CSSProperties = {
  border: "1px solid var(--c-brd)",
  borderRadius: 10,
  background: "var(--card)",
  overflow: "hidden",
};

export function RoutersSection() {
  const { tiles, masterEnabled, setMasterEnabled, refresh, loading } =
    useRouterConfig();

  if (loading) {
    return (
      <div
        data-testid="routers-section-loading"
        style={{ padding: 4, color: "var(--c-dim)", fontSize: 12.5 }}
      >
        Loading routers…
      </div>
    );
  }

  const metaOf = (t: RouterTile): RouterMeta =>
    ROUTER_META[t.id] ?? { summary: "", description: "" };
  const nameOf = (t: RouterTile) => metaOf(t).shortName ?? t.display_name;
  const can = (t: RouterTile, role: "decision" | "proxy") =>
    t.capabilities.includes(role);

  const routerChoices = tiles.filter(
    (t) => can(t, "decision") && (t.id === "builtin" || t.connected),
  );
  const gatewayChoices = tiles.filter(
    (t) => can(t, "proxy") && (t.id === "none-proxy" || t.connected),
  );
  const services = tiles.filter((t) => t.id !== "none-proxy");

  // A service connected for the first time is put to use. It becomes the
  // router when it can be one and Built-in is the router. Otherwise it
  // becomes the gateway when it can only carry calls and Direct is the
  // gateway. A service that can do both is never made the gateway unasked:
  // that would send API calls through it.
  const onConnected = async (t: RouterTile) => {
    const builtinInUse = tiles.some((x) => x.id === "builtin" && x.active_for_decision);
    const directInUse = tiles.some((x) => x.id === "none-proxy" && x.active_for_proxy);
    if (can(t, "decision") && builtinInUse) {
      await routers.setActive("decision", t.id);
    } else if (!can(t, "decision") && can(t, "proxy") && directInUse) {
      await routers.setActive("proxy", t.id);
    }
  };

  return (
    <div
      data-testid="routers-section"
      style={{ display: "flex", flexDirection: "column", gap: 18 }}
    >
      <MasterToggle enabled={masterEnabled} onChange={setMasterEnabled} />

      <div style={panel}>
        <RoleSwitch
          role="decision"
          label="Router"
          caption="Picks the agent and model for Fleet's tasks and Auto turns."
          choices={routerChoices}
          nameOf={nameOf}
          onChanged={refresh}
        />
        <div style={{ borderTop: "1px solid var(--c-brd)" }} />
        <RoleSwitch
          role="proxy"
          label="Gateway"
          caption="Carries your API providers' calls. A CLI agent calls its own service."
          choices={gatewayChoices}
          nameOf={nameOf}
          onChanged={refresh}
        />
      </div>

      <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
        <div style={sectionHeader}>Services</div>
        <div style={list}>
          {services.map((t, i) => (
            <div
              key={t.id}
              style={{ borderTop: i ? "1px solid var(--c-brd)" : "none" }}
            >
              <RouterCard
                tile={t}
                meta={metaOf(t)}
                onChanged={refresh}
                onConnected={onConnected}
              />
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
