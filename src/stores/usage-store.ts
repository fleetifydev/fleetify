/** How each agent is billed, and how much of its plan it has used.
 *
 *  Most agents run on a subscription (Claude Pro/Max, ChatGPT): the price is flat and what runs
 *  out is the plan's usage windows (five hours, a week). A dollar figure at API prices means
 *  nothing there, so the app shows the windows instead; on an API key the dollars are real.
 *  The backend sends a `usage` event as an agent reports it (`bridges/usage.rs`): its billing
 *  when the agent starts, and its windows when they change. Windows belong to the account, not
 *  the session: every session on one account shares them. Kept across reloads. */
import { create } from "zustand";
import { fetchAccountAuth } from "@/lib/api";

export type Billing = "subscription" | "api";
export type WindowStatus = "ok" | "warning" | "limited";
export interface UsageWindow {
  /** five_hour, seven_day, seven_day_opus, seven_day_sonnet, overage, or `<n>m` */
  id: string;
  /** 0–1, absent when the agent did not say (Claude sends it near the limit only) */
  used: number | null;
  /** epoch ms */
  resetsAt: number | null;
  status: WindowStatus;
  minutes: number | null;
  overage: boolean;
  /** when this reading came in */
  at: number;
}
/** An account's sign-in, from its CLI, read before any session runs on it. */
export interface AccountAuth {
  provider: string;
  account: string;
  label: string;
  isDefault: boolean;
  loggedIn: boolean;
  billing: Billing | null;
  plan: string | null;
  method: string | null;
  org: string | null;
}
export interface AccountUsage {
  provider: string;
  account: string;
  plan: string | null;
  windows: Record<string, UsageWindow>;
}

interface UsageState {
  /** session id → how it is billed */
  billing: Record<string, Billing>;
  /** `${provider}:${account}` → its plan's windows */
  accounts: Record<string, AccountUsage>;
  /** session id → its account key, learnt from its events */
  accountOf: Record<string, string>;
  /** `${provider}:${account}` → its sign-in, read from its CLI */
  auth: Record<string, AccountAuth>;
  /** provider → the account a session with none set runs on */
  defaults: Record<string, string>;
  /** session id → how full its context window was after its last turn */
  context: Record<string, { used: number; window: number; at: number }>;
  setContext: (sessionId: string, used: number, window: number) => void;
  /** Forget the reading: after a /compact it describes the context before it. */
  clearContext: (sessionId: string) => void;
  /** Auto session id → what its last turn was routed to, and the effort the agent really ran with */
  routed: Record<string, RoutedTurn>;
  setRouted: (sessionId: string, r: object) => void;
  /** session id → what it runs with: CLI version, permission mode, MCP servers, tools, skills, plugins */
  env: Record<string, SessionEnv>;
  setEnv: (sessionId: string, e: Record<string, unknown>) => void;
  /** session id → how its last turns went, newest last (ten kept) */
  turns: Record<string, TurnStat[]>;
  addTurn: (sessionId: string, t: Record<string, unknown>) => void;
  /** session id → what it is going through right now (a retry, compacting, a model switch, thinking); not kept */
  live: Record<string, LiveState>;
  setLive: (sessionId: string, kind: string, detail: Record<string, unknown>) => void;
  /** clear it: all of it, or only when it is of `kind` */
  clearLive: (sessionId: string, kind?: string) => void;
  /** read every account's sign-in from the backend (cheap to call again: it is the CLIs' own answer) */
  loadAuth: () => Promise<void>;
  ingest: (sessionId: string, account: { provider: string; account: string }, ev: { billing?: unknown; plan?: unknown; windows?: unknown }) => void;
}

const KEY = "fleet:usage:v1";
type Kept = Pick<UsageState, "billing" | "accounts" | "accountOf" | "auth" | "defaults" | "context" | "turns" | "env">;
function load(): Kept {
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) {
      const v = JSON.parse(raw);
      return { billing: v.billing ?? {}, accounts: v.accounts ?? {}, accountOf: v.accountOf ?? {}, auth: v.auth ?? {}, defaults: v.defaults ?? {}, context: v.context ?? {}, turns: v.turns ?? {}, env: v.env ?? {} };
    }
  } catch { /* fresh */ }
  return { billing: {}, accounts: {}, accountOf: {}, auth: {}, defaults: {}, context: {}, turns: {}, env: {} };
}
let saveTimer = 0;
function save(s: UsageState) {
  window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => {
    try { localStorage.setItem(KEY, JSON.stringify({ billing: s.billing, accounts: s.accounts, accountOf: s.accountOf, auth: s.auth, defaults: s.defaults, context: s.context, turns: s.turns, env: s.env })); } catch { /* not kept */ }
  }, 300);
}

// Auto routes are kept apart from the usage snapshot: they are only display
// text (agent, model, effort), and keeping them out of that write leaves it
// as it was.
const ROUTED_KEY = "fleet:usage:routed:v1";
function loadRouted(): Record<string, RoutedTurn> {
  try {
    const v = JSON.parse(localStorage.getItem(ROUTED_KEY) ?? "{}");
    return v && typeof v === "object" ? v : {};
  } catch { return {}; }
}
function saveRouted(routed: Record<string, RoutedTurn>) {
  try { localStorage.setItem(ROUTED_KEY, JSON.stringify(routed)); } catch { /* not kept */ }
}

const num = (x: unknown) => (typeof x === "number" && isFinite(x) ? x : null);

/** One Auto turn's route: the agent and model it ran on, and its effort.
 *  `effort` is what the agent really got (null: no effort sent, the agent's
 *  own default), which can be below what the session asked for. */
export interface RoutedTurn {
  agent: string;
  model: string;
  effort: string | null;
  requested: string | null;
  at: number;
}

export function routedOf(d: Record<string, unknown>, now = Date.now()): RoutedTurn | null {
  const str = (v: unknown) => (typeof v === "string" && v !== "" ? v : null);
  const agent = str(d.agent);
  const model = str(d.model);
  if (!agent || !model) return null;
  return { agent, model, effort: str(d.effort), requested: str(d.requested_effort), at: now };
}

/** What a session runs with, as its agent reported on starting. */
export interface SessionEnv {
  version: string | null;
  permissionMode: string | null;
  outputStyle: string | null;
  mcp: { name: string; status: string }[];
  tools: string[];
  skills: string[];
  plugins: string[];
  agents: string[];
  slashCommands: number | null;
  at: number;
}
export function envOf(e: Record<string, unknown>, now = Date.now()): SessionEnv {
  const str = (x: unknown) => (typeof x === "string" ? x : null);
  const list = (x: unknown) => (Array.isArray(x) ? x.filter((v): v is string => typeof v === "string") : []);
  return {
    version: str(e.version), permissionMode: str(e.permission_mode), outputStyle: str(e.output_style),
    mcp: Array.isArray(e.mcp) ? (e.mcp as Record<string, unknown>[]).filter(m => m && typeof m.name === "string").map(m => ({ name: String(m.name), status: String(m.status ?? "unknown") })) : [],
    tools: list(e.tools), skills: list(e.skills), plugins: list(e.plugins), agents: list(e.agents),
    slashCommands: typeof e.slash_commands === "number" ? e.slash_commands : null, at: now,
  };
}

/** How one turn went: its times, its model calls, why it stopped, what was denied, its tokens per model. */
export interface TurnStat {
  at: number;
  durationMs: number | null;
  apiMs: number | null;
  ttftMs: number | null;
  calls: number | null;
  stopReason: string | null;
  isError: boolean;
  denied: string[];
  models: { model: string; input: number; output: number; cacheRead: number; cacheWrite: number; webSearches: number }[];
}
export function turnOf(t: Record<string, unknown>, now = Date.now()): TurnStat {
  const n = (x: unknown) => (typeof x === "number" && isFinite(x) ? x : null);
  const models = Array.isArray(t.models) ? (t.models as Record<string, unknown>[]).map(m => ({
    model: String(m.model ?? ""), input: n(m.input) ?? 0, output: n(m.output) ?? 0, cacheRead: n(m.cache_read) ?? 0, cacheWrite: n(m.cache_write) ?? 0, webSearches: n(m.web_searches) ?? 0,
  })) : [];
  return {
    at: now, durationMs: n(t.duration_ms), apiMs: n(t.api_ms), ttftMs: n(t.ttft_ms), calls: n(t.turns),
    stopReason: typeof t.stop_reason === "string" ? t.stop_reason : null, isError: t.is_error === true,
    denied: Array.isArray(t.denied) ? (t.denied as unknown[]).filter((x): x is string => typeof x === "string") : [], models,
  };
}
/** a duration said shortly: 840ms, 4.2s, 2m 14s, 1h 5m */
export function took(ms: number | null): string {
  if (ms == null) return "";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(ms < 10_000 ? 1 : 0)}s`;
  const m = Math.floor(ms / 60_000), s = Math.round((ms % 60_000) / 1000);
  return m < 60 ? `${m}m${s ? ` ${s}s` : ""}` : `${Math.floor(m / 60)}h ${m % 60}m`;
}

/** What a session is going through, in words, with how it should read. */
export interface LiveState { kind: string; text: string; tone: "info" | "warning" | "error"; at: number; until: number | null }
const RETRY_REASON: Record<string, string> = {
  overloaded: "API overloaded", rate_limit: "Rate limited", server_error: "Server error", authentication_failed: "Sign-in failed",
  oauth_org_not_allowed: "Organisation not allowed", billing_error: "Billing problem", invalid_request: "Request rejected",
  model_not_found: "Model not found", max_output_tokens: "Reply too long", unknown: "Connection problem",
};
export function liveOf(kind: string, d: Record<string, unknown>, now = Date.now()): LiveState | null {
  const n = (x: unknown) => (typeof x === "number" ? x : null);
  if (kind === "retry") {
    const reason = typeof d.error === "string" ? RETRY_REASON[d.error] ?? "API error" : d.status == null ? "Connection problem" : `API error ${d.status}`;
    const att = n(d.attempt), max = n(d.max), wait = n(d.delay_ms);
    const tone = d.error === "authentication_failed" || d.error === "billing_error" ? "error" : "warning";
    return { kind, text: `${reason} · retrying${att && max ? ` ${att}/${max}` : ""}${wait ? ` in ${Math.max(1, Math.round(wait / 1000))}s` : ""}`, tone, at: now, until: null };
  }
  if (kind === "compacting") return { kind, text: "Compacting the conversation…", tone: "info", at: now, until: null };
  if (kind === "compacted") return { kind, text: d.ok === false ? "Compacting failed" : "Conversation compacted", tone: d.ok === false ? "error" : "info", at: now, until: now + 5000 };
  if (kind === "fallback") return { kind, text: `Switched to ${typeof d.to === "string" ? d.to : "another model"}`, tone: "warning", at: now, until: now + 8000 };
  if (kind === "thinking") { const t = n(d.tokens); return { kind, text: `Thinking${t ? ` · ~${tokens(t)} tokens` : ""}`, tone: "info", at: now, until: null }; }
  return null;
}

let authLoading: Promise<void> | null = null;
export const useUsageStore = create<UsageState>((set, get) => ({
  ...load(),
  routed: loadRouted(),
  loadAuth: () => {
    authLoading ??= fetchAccountAuth().then(rows => {
      if (!rows.length) return;
      const auth: Record<string, AccountAuth> = {}, defaults: Record<string, string> = {};
      for (const r of rows) {
        const key = `${r.provider}:${r.account}`;
        auth[key] = {
          provider: r.provider, account: r.account, label: r.label, isDefault: r.is_default,
          loggedIn: !!r.auth?.logged_in, billing: r.auth?.billing ?? null, plan: r.auth?.plan ?? null, method: r.auth?.method ?? null, org: r.auth?.org ?? null,
        };
        if (r.is_default) defaults[r.provider] = r.account;
      }
      set({ auth, defaults });
      save(get());
    }).catch(() => {}).finally(() => { authLoading = null; });
    return authLoading;
  },
  setEnv: (sessionId, e) => {
    set(s => ({ env: { ...s.env, [sessionId]: envOf(e) } }));
    save(get());
  },
  addTurn: (sessionId, t) => {
    const turn = turnOf(t);
    set(s => ({ turns: { ...s.turns, [sessionId]: [...(s.turns[sessionId] ?? []), turn].slice(-10) } }));
    save(get());
  },
  live: {},
  setLive: (sessionId, kind, detail) => {
    const l = liveOf(kind, detail);
    if (!l) { get().clearLive(sessionId); return; }
    set(s => ({ live: { ...s.live, [sessionId]: l } }));
    if (l.until) window.setTimeout(() => { const cur = get().live[sessionId]; if (cur && cur.at === l.at) get().clearLive(sessionId); }, l.until - l.at);
  },
  clearLive: (sessionId, kind) => {
    const cur = get().live[sessionId];
    if (!cur || (kind && cur.kind !== kind)) return;
    set(s => { const live = { ...s.live }; delete live[sessionId]; return { live }; });
  },
  setContext: (sessionId, used, window) => {
    if (!(window > 0) || !(used >= 0)) return;
    set(s => ({ context: { ...s.context, [sessionId]: { used, window, at: Date.now() } } }));
    save(get());
  },
  clearContext: (sessionId) => {
    if (!get().context[sessionId]) return;
    set(s => { const context = { ...s.context }; delete context[sessionId]; return { context }; });
    save(get());
  },
  setRouted: (sessionId, d) => {
    const r = routedOf(d as Record<string, unknown>);
    if (!r) return;
    set(s => ({ routed: { ...s.routed, [sessionId]: r } }));
    saveRouted(get().routed);
  },
  ingest: (sessionId, { provider, account }, ev) => {
    const key = `${provider}:${account}`;
    const s = get();
    const billing = ev.billing === "subscription" || ev.billing === "api" ? (ev.billing as Billing) : null;
    const now = Date.now();
    const prev = s.accounts[key] ?? { provider, account, plan: null, windows: {} };
    const windows = { ...prev.windows };
    for (const w of Array.isArray(ev.windows) ? ev.windows as Record<string, unknown>[] : []) {
      if (!w || typeof w.id !== "string") continue;
      const old = windows[w.id];
      windows[w.id] = {
        id: w.id,
        // a reading without the share keeps the last known one while it is still the same window
        used: num(w.used) ?? (old && old.resetsAt === num(w.resets_at) ? old.used : null),
        resetsAt: num(w.resets_at),
        status: w.status === "limited" || w.status === "warning" ? w.status : "ok",
        minutes: num(w.minutes),
        overage: w.overage === true,
        at: now,
      };
    }
    const plan = typeof ev.plan === "string" ? ev.plan : prev.plan;
    const next: Partial<UsageState> = {
      accountOf: s.accountOf[sessionId] === key ? s.accountOf : { ...s.accountOf, [sessionId]: key },
      accounts: { ...s.accounts, [key]: { ...prev, plan, windows } },
    };
    if (billing && s.billing[sessionId] !== billing) next.billing = { ...s.billing, [sessionId]: billing };
    set(next);
    save(get());
  },
}));

/** a window past its reset time is a fresh window: nothing used of it yet */
export function liveWindow(w: UsageWindow, now = Date.now()): UsageWindow {
  if (w.resetsAt && w.resetsAt <= now) return { ...w, used: 0, status: "ok", resetsAt: null };
  return w;
}

const WINDOW_LABEL: Record<string, string> = { five_hour: "5-hour", seven_day: "Weekly", seven_day_opus: "Weekly Opus", seven_day_sonnet: "Weekly Sonnet", overage: "Extra usage" };
export function windowLabel(w: Pick<UsageWindow, "id" | "minutes">): string {
  if (WINDOW_LABEL[w.id]) return WINDOW_LABEL[w.id]!;
  if (w.minutes) return w.minutes % 1440 === 0 ? `${w.minutes / 1440}-day` : w.minutes % 60 === 0 ? `${w.minutes / 60}-hour` : `${w.minutes}-minute`;
  return "Usage";
}

/** when a window resets, said shortly: "in 2h 10m", "Mon 14:30" */
export function resetsIn(at: number | null, now = Date.now()): string {
  if (!at) return "";
  const ms = at - now;
  if (ms <= 0) return "now";
  const m = Math.round(ms / 60000);
  if (m < 60) return `in ${m}m`;
  if (m < 24 * 60) return `in ${Math.floor(m / 60)}h${m % 60 ? ` ${m % 60}m` : ""}`;
  return new Date(at).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit", hour12: false });
}

/** The tightest window of an account: the one most used (a limited one first), for a one-line summary. */
export function tightest(acc: AccountUsage | undefined, now = Date.now()): UsageWindow | null {
  if (!acc) return null;
  const ws = Object.values(acc.windows).map(w => liveWindow(w, now)).filter(w => w.id !== "overage");
  if (!ws.length) return null;
  const rank = (w: UsageWindow) => (w.status === "limited" ? 3 : w.status === "warning" ? 2 : 1) * 10 + (w.used ?? 0);
  return ws.sort((a, b) => rank(b) - rank(a))[0]!;
}

/** What a session's use reads as: on a subscription, its account's tightest window; on an API key,
 *  dollars. While the billing is not known nothing is said, unless `estimate` asks for the API-price
 *  figure (only where it is labelled as such): a dollar figure for a subscription is not what anyone pays. */
export type UseLine = { kind: "plan"; text: string; title: string; status: WindowStatus } | { kind: "money"; text: string; title: string; estimate: boolean };
/** what the store knows that a reading needs: billing, windows, accounts and their sign-in */
export type UsageView = Pick<UsageState, "billing" | "accounts" | "accountOf" | "auth" | "defaults">;
export const pickView = (s: UsageState): UsageView => ({ billing: s.billing, accounts: s.accounts, accountOf: s.accountOf, auth: s.auth, defaults: s.defaults });

export function lineOfUse(session: { id: string; tool?: string | null; account_id?: string | null; budget_used?: number }, state: UsageView, now = Date.now(), { estimate = false }: { estimate?: boolean } = {}): UseLine | null {
  const billing = billingOf(session, state);
  const cost = session.budget_used ?? 0;
  if (billing === "subscription") {
    const key = state.accountOf[session.id] ?? accountKey(session, state.defaults);
    const acc = state.accounts[key], plan = acc?.plan ?? state.auth[key]?.plan ?? null;
    const w = tightest(acc, now);
    if (!w) return { kind: "plan", text: plan ? planName(plan) : "Subscription", title: `Runs on a subscription${plan ? ` (${planName(plan)})` : ""}: no per-use cost. Its plan's limits show here once the agent reports them, as it runs.`, status: "ok" };
    const pct = w.used == null ? null : Math.round(w.used * 100);
    const text = w.status === "limited" ? `${windowLabel(w)} limit reached` : pct == null ? `${windowLabel(w)} ok` : `${windowLabel(w)} ${pct}%`;
    return { kind: "plan", text, title: `${windowLabel(w)} window${pct == null ? "" : `: ${pct}% used`}${w.resetsAt ? `, resets ${resetsIn(w.resetsAt, now)}` : ""}${acc?.plan ? ` · ${acc.plan} plan` : ""}. Subscription: no per-use cost.`, status: w.status };
  }
  if (cost <= 0 || (billing !== "api" && !estimate)) return null;
  return billing === "api"
    ? { kind: "money", text: `$${cost.toFixed(2)}`, title: "Paid per use, on an API key", estimate: false }
    : { kind: "money", text: `≈$${cost.toFixed(2)} API value`, title: "At API prices. How this agent is billed is not known yet: on a subscription this is not what you pay.", estimate: true };
}

/** a session's account key: the account it names, else the provider's default account, else System */
export const accountKey = (s: { tool?: string | null; account_id?: string | null }, defaults: Record<string, string> = useUsageStore.getState().defaults) => {
  const provider = providerOf(s.tool);
  return `${provider}:${s.account_id || defaults[provider] || "system"}`;
};
/** how a session is billed: what its agent said, else what its account's CLI says */
export function billingOf(s: { id: string; tool?: string | null; account_id?: string | null }, state: Pick<UsageView, "billing" | "auth" | "defaults" | "accountOf">): Billing | undefined {
  return state.billing[s.id] ?? state.auth[state.accountOf[s.id] ?? accountKey(s, state.defaults)]?.billing ?? undefined;
}
/** the agent a session runs, as the backend names it in its usage events */
export const providerOf = (tool: string | null | undefined) => (tool && /codex/i.test(tool) ? "codex" : tool && /claude/i.test(tool) ? "claude" : tool || "unknown");

/** The fleet's use, summed the honest way: each subscription account with its windows, what was
 *  paid per use on API keys, and what is only an API-price estimate (billing unknown). */
export interface FleetUse {
  plans: { key: string; provider: string; account: string; plan: string | null; windows: UsageWindow[]; tightest: UsageWindow | null; sessions: number }[];
  paid: number;
  estimate: number;
}
export function fleetUse(sessions: { id: string; tool?: string | null; account_id?: string | null; budget_used?: number }[], state: UsageView, now = Date.now()): FleetUse {
  let paid = 0, estimate = 0;
  const plans = new Map<string, FleetUse["plans"][number]>();
  for (const s of sessions) {
    const b = billingOf(s, state), cost = s.budget_used ?? 0;
    if (b === "api") { paid += cost; continue; }
    if (b !== "subscription") { estimate += cost; continue; }
    const key = state.accountOf[s.id] ?? accountKey(s, state.defaults);
    const acc = state.accounts[key], au = state.auth[key];
    const row = plans.get(key) ?? {
      key, provider: acc?.provider ?? au?.provider ?? providerOf(s.tool), account: acc?.account ?? au?.account ?? (s.account_id || "system"), plan: acc?.plan ?? au?.plan ?? null,
      windows: acc ? Object.values(acc.windows).map(w => liveWindow(w, now)).sort((x, y) => (x.minutes ?? 0) - (y.minutes ?? 0)) : [],
      tightest: tightest(acc, now), sessions: 0,
    };
    row.sessions++;
    plans.set(key, row);
  }
  return { plans: [...plans.values()], paid, estimate };
}

const severity = (w: UsageWindow) => (w.status === "limited" ? 2 : w.status === "warning" ? 1 : 0);
/** One line for the whole fleet: the tightest subscription window, else the money. */
export function fleetUseLine(u: FleetUse): { text: string; status: WindowStatus } | null {
  const tight = u.plans.flatMap(p => (p.tightest ? [{ p, w: p.tightest }] : []))
    .sort((a, b) => severity(b.w) - severity(a.w) || (b.w.used ?? 0) - (a.w.used ?? 0))[0];
  if (tight) {
    const name = providerName(tight.p.provider), pct = tight.w.used == null ? null : Math.round(tight.w.used * 100), label = windowLabel(tight.w).toLowerCase();
    return { text: tight.w.status === "limited" ? `${name} ${label} limit reached` : `${name} ${label} ${pct == null ? "ok" : `${pct}%`}`, status: tight.w.status };
  }
  if (u.paid > 0) return { text: `$${u.paid.toFixed(2)}`, status: "ok" };
  return null;
}
/** How full a context window reads: its share, and how close to compacting (agents compact near the top). */
export function contextLevel(c: { used: number; window: number } | undefined): { pct: number; tone: "ok" | "warning" | "limited" } | null {
  if (!c || !(c.window > 0)) return null;
  const pct = Math.min(100, Math.round((c.used / c.window) * 100));
  return { pct, tone: pct >= 92 ? "limited" : pct >= 80 ? "warning" : "ok" };
}
export const tokens = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(n >= 1e7 ? 0 : 1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : String(n));

/** a plan as people say it: max → Max, pro → Pro, plus → Plus */
export const planName = (p: string) => p.charAt(0).toUpperCase() + p.slice(1).replace(/_/g, " ");
export const providerName = (p: string) => (p === "claude" ? "Claude" : p === "codex" ? "Codex" : p.charAt(0).toUpperCase() + p.slice(1));
