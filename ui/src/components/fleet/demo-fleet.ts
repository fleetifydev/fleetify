/** A make-believe fleet for trying Fleet's design: fake agents that step, edit, plan, run sub-agents, ask for
 *  permission, ask questions, fail, finish and start, on a timer. Only Fleet's map sees them (chat-view adds
 *  them to the map's sessions); nothing reaches the backend, the sessions database or a provider. Their chat
 *  state lives in the chat store and their context and plan windows in the usage store under their own ids,
 *  and turning the demo off removes every trace of them. Opened from ⌘K in development builds. */
import { create, type StoreApi, type UseBoundStore } from "zustand";
import { useChatStore, type ProcessEvent, type SessionChatState, type SubagentTask } from "@/stores/chat-store";
import { useUsageStore } from "@/stores/usage-store";
import type { ChatMessage, ContentBlock } from "@/types/chat";
import type { Session, SessionStatus } from "@/types/session";

const PREFIX = "demo-";
export const isDemo = (id: string) => id.startsWith(PREFIX);
const ACCOUNT = { provider: "claude", account: "demo" };

type Phase = "working" | "needs-perm" | "needs-ask" | "failed" | "done";
interface Agent {
  id: string; title: string; project: string; tool: "claude-code" | "codex-cli"; model: string; branch: string; parent: string | null;
  phase: Phase; since: number; ctx: number; window: number; goal: string; files: string[]; plan: string[]; planAt: number;
}

const PROJECTS = ["web-app", "api-server", "ios", "design-system", "data-pipeline", "docs-site"];
const JOBS: Record<string, [string, string][]> = {
  "web-app": [["Checkout redesign", "Rebuild the checkout page with the new design system components."], ["Fix hydration warnings", "Find and fix the React hydration warnings on the product pages."], ["Dark mode polish", "Go through every screen and fix the dark mode contrast issues."]],
  "api-server": [["Rate limiter", "Add a token-bucket rate limiter to the public API, per key."], ["Refund webhook", "Handle Stripe refund webhooks and make them idempotent."], ["N+1 queries", "Profile the orders endpoint and remove the N+1 queries."]],
  ios: [["Widget extension", "Add a home screen widget that shows today's orders."], ["Crash on launch", "Investigate the crash on launch reported on iOS 26.1."]],
  "design-system": [["Button variants", "Add the tertiary and destructive button variants with tokens."], ["Token audit", "Audit the colour tokens and remove the unused ones."]],
  "data-pipeline": [["Backfill job", "Write a backfill job for last quarter's events."], ["Schema migration", "Migrate the events table to the new partitioned schema."]],
  "docs-site": [["API reference", "Generate the API reference pages from the OpenAPI spec."], ["Broken links", "Find and fix every broken link in the docs."]],
};
const FILES = ["src/app/checkout/page.tsx", "src/lib/rate-limit.ts", "src/routes/webhooks.ts", "src/db/orders.sql", "Sources/Widget/Widget.swift", "tokens/colors.json",
  "jobs/backfill.py", "migrations/0042_partition.sql", "docs/api/index.md", "src/components/Button.tsx", "src/server/stripe.ts", "tests/checkout.spec.ts"];
const PLANS = [["Read the current implementation", "Write the new module", "Wire it into the router", "Add tests", "Run the test suite"],
  ["Reproduce the issue", "Find the root cause", "Fix it", "Add a regression test"], ["Survey the code", "Draft the change", "Update the docs", "Verify the build"]];
const SUBS = ["Search the codebase for callers", "Review the change for edge cases", "Write the test fixtures", "Check the migration plan"];
const REPLIES = ["Done. The change is in, the tests pass and the build is green.", "Finished: I found the cause (a stale cache key) and fixed it, with a regression test.",
  "Ready for review. Three files changed; I left a note on the one trade-off."];
const ASKS = [{ q: "Should I keep the old endpoint for a deprecation period?", o: ["Keep it for 30 days", "Remove it now", "Keep it, behind a flag"] },
  { q: "Which storage should the cache use?", o: ["Redis", "In-memory", "Postgres"] }];
const COMMANDS = ["pnpm test", "pnpm build", "git push origin HEAD", "rm -rf dist && pnpm build", "psql -f migrations/0042_partition.sql"];

const pick = <T,>(xs: readonly T[]) => xs[Math.floor(Math.random() * xs.length)]!;
const chance = (p: number) => Math.random() < p;
let seq = 0;
const nid = (p: string) => `${p}${Date.now().toString(36)}${(++seq).toString(36)}`;

function stepOf(a: Agent, now: number): ProcessEvent {
  const file = pick(a.files), kind = pick(["Read", "Read", "Edit", "Edit", "Bash", "Grep", "Write"]);
  const input: Record<string, unknown> = kind === "Bash" ? { command: pick(["pnpm test", "pnpm lint", "pnpm build", "git status"]) }
    : kind === "Grep" ? { pattern: pick(["useCart", "rateLimit", "TODO", "refund"]) }
    : kind === "Edit" ? { file_path: file, old_string: "old\nlines", new_string: Array.from({ length: 2 + Math.floor(Math.random() * 14) }, (_, i) => `line ${i}`).join("\n") }
    : kind === "Write" ? { file_path: file, content: Array.from({ length: 6 + Math.floor(Math.random() * 30) }, (_, i) => `line ${i}`).join("\n") }
    : { file_path: file };
  const id = nid("t");
  return { id, tool_id: id, name: kind, input, startedAt: now, endedAt: null, status: "running" };
}
const todoEvent = (a: Agent, now: number): ProcessEvent => {
  const id = nid("todo");
  return { id, tool_id: id, name: "TodoWrite", startedAt: now, endedAt: now, status: "completed",
    input: { todos: a.plan.map((content, i) => ({ content, activeForm: content, status: i < a.planAt ? "completed" : i === a.planAt ? "in_progress" : "pending" })) } };
};
const msg = (role: "user" | "assistant", text: string, at: number): ChatMessage => ({ id: nid("m"), role, content: [{ type: "text", text } as ContentBlock], timestamp: new Date(at).toISOString() });

const base = (): SessionChatState => ({
  messages: [], streamingText: "", streamingThinking: "", isStreaming: false, sdkReady: true, streamStartTime: null, activeToolCalls: {}, contentSoFar: [],
  permissionRequest: null, cursorQuestion: null, cursorPlan: null, askQuestion: null, processLog: [], subagentTasks: {}, selectedSubagentTaskId: null,
  compactionPill: null, containerSetup: null,
});
const chatOf = (id: string) => useChatStore.getState().sessions[id] ?? base();
const putChat = (id: string, f: (c: SessionChatState) => Partial<SessionChatState>) =>
  useChatStore.setState(s => { const c = s.sessions[id] ?? base(); return { sessions: { ...s.sessions, [id]: { ...c, ...f(c) } } }; });

function sessionOf(a: Agent): Session {
  const status: SessionStatus = a.phase === "working" ? "running" : a.phase.startsWith("needs") ? "waiting" : a.phase === "failed" ? "error" : "idle";
  return {
    id: a.id, title: a.title, project_path: `/Users/demo/projects/${a.project}`, group_path: "", tool: a.tool, command: a.tool, status, pinned: false,
    parent_id: a.parent, worktree_path: null, worktree_branch: a.branch, claude_session_id: null, model_name: a.model, account_id: null,
    permission_mode: "default", session_mode: "agent", order_idx: 0, created_at: new Date(a.since).toISOString(), last_accessed: new Date().toISOString(),
    notes: null, budget_used: 0, local_only: true,
  } as Session;
}

interface DemoState { on: boolean; sessions: Session[]; start: () => void; stop: () => void }
/** One demo for the whole page, whatever copy of this module asks: a hot reload in development makes a new
 *  copy, and some importers would keep the old one (the ⌘K command starting one demo, the map reading another). */
const G = ((globalThis as { __fleetDemo?: { agents: Agent[]; timer: number; store?: unknown } }).__fleetDemo ??= { agents: [], timer: 0 });

function newAgent(now: number, phase: Phase, parent: Agent | null = null): Agent {
  const project = parent?.project ?? pick(PROJECTS), [title, goal] = pick(JOBS[project]!);
  const claude = chance(0.7);
  return {
    id: nid(PREFIX), title: parent ? `${title}: ${pick(["tests", "review", "docs", "migration"])}` : title, project, tool: claude ? "claude-code" : "codex-cli",
    model: claude ? pick(["claude-opus-5-5", "claude-sonnet-5-5"]) : "gpt-5.3-codex", branch: `fleet/${title.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`,
    parent: parent?.id ?? null, phase, since: now - Math.floor(Math.random() * 3600_000), ctx: 20_000 + Math.random() * 60_000, window: 200_000, goal,
    files: Array.from({ length: 3 }, () => pick(FILES)), plan: pick(PLANS), planAt: Math.floor(Math.random() * 3),
  };
}

/** Write an agent's chat state for the phase it is in. */
function enter(a: Agent, phase: Phase, now: number) {
  a.phase = phase;
  const done = (c: SessionChatState) => c.processLog.map(e => (e.status === "running" ? { ...e, status: "completed" as const, endedAt: now, output: "ok" } : e));
  if (phase === "working") putChat(a.id, c => ({ isStreaming: true, streamStartTime: now, permissionRequest: null, askQuestion: null, processLog: [...done(c), todoEvent(a, now), stepOf(a, now)] }));
  if (phase === "needs-perm") putChat(a.id, c => ({ isStreaming: false, processLog: done(c), permissionRequest: { id: nid("p"), tool_name: "Bash", command: pick(COMMANDS), requestedAt: now } }));
  if (phase === "needs-ask") {
    const q = pick(ASKS);
    putChat(a.id, c => ({ isStreaming: false, processLog: done(c), askQuestion: { id: nid("q"), questions: [{ question: q.q, header: "Decision", options: q.o.map(label => ({ label, description: "" })) }] } }));
  }
  if (phase === "failed") putChat(a.id, c => ({ isStreaming: false, streamingText: "", processLog: [...done(c), { ...stepOf(a, now), name: "Bash", input: { command: "pnpm test" }, status: "errored", endedAt: now, output: "FAIL tests/checkout.spec.ts\n  ✕ applies the discount (42 ms)\nexpected 90, received 100" }] }));
  if (phase === "done") {
    a.planAt = a.plan.length;
    putChat(a.id, c => ({ isStreaming: false, streamingText: "", processLog: [...done(c), todoEvent(a, now)], messages: [...c.messages, msg("assistant", pick(REPLIES), now)] }));
  }
}

/** One beat of the make-believe: every agent may move on. */
function tick() {
  const now = Date.now(), use = useUsageStore.getState();
  for (const a of G.agents) {
    const c = chatOf(a.id);
    if (a.phase === "working") {
      // its running step finishes and the next one starts; now and then it writes instead
      const running = c.processLog.find(e => e.status === "running");
      if (!running || chance(0.45)) {
        const log = c.processLog.map(e => (e.status === "running" ? { ...e, status: "completed" as const, endedAt: now, output: "ok" } : e));
        const writing = chance(0.25);
        if (chance(0.18) && a.planAt < a.plan.length - 1) { a.planAt++; log.push(todoEvent(a, now)); }
        putChat(a.id, () => ({ processLog: writing ? log : [...log, stepOf(a, now)], streamingText: writing ? pick(["Looking at how the cart is built", "The tests cover the happy path; adding the refund case", "Wiring the limiter into the middleware"]) : "" }));
      }
      // a sub-agent now and then
      const subs = Object.values(c.subagentTasks);
      if (subs.length < 2 && chance(0.04)) {
        const t: SubagentTask = { id: nid("task"), toolUseId: null, description: pick(SUBS), taskType: "general-purpose", status: "running", startedAt: now, endedAt: null,
          totalTokens: 0, toolUses: 0, durationMs: 0, lastToolName: "Read", summary: null, content: [], streamingText: "", streamingThinking: "", activeToolCalls: {} };
        putChat(a.id, cc => ({ subagentTasks: { ...cc.subagentTasks, [t.id]: t } }));
      }
      for (const t of subs.filter(t => t.status === "running")) {
        if (chance(0.08)) putChat(a.id, cc => ({ subagentTasks: { ...cc.subagentTasks, [t.id]: { ...t, status: "completed", endedAt: now, durationMs: now - t.startedAt, summary: "Found 4 callers; all handle the new error." } } }));
        else putChat(a.id, cc => ({ subagentTasks: { ...cc.subagentTasks, [t.id]: { ...t, toolUses: t.toolUses + 1, totalTokens: t.totalTokens + 1800, lastToolName: pick(["Read", "Grep", "Bash"]) } } }));
      }
      a.ctx = Math.min(a.window * 0.97, a.ctx + 1500 + Math.random() * 4000);
      use.setContext(a.id, Math.round(a.ctx), a.window);
      if (chance(0.015)) use.setLive(a.id, "retry", { error: "overloaded_error", attempt: 2, max: 10, delay_ms: 4000 });
      else if (chance(0.2)) use.clearLive(a.id, "retry");
      // how its turn may end
      const r = Math.random();
      if (r < 0.012) enter(a, "needs-perm", now);
      else if (r < 0.02) enter(a, "needs-ask", now);
      else if (r < 0.025) enter(a, "failed", now);
      else if (r < 0.04) enter(a, "done", now);
    } else if (a.phase.startsWith("needs")) {
      // the make-believe user answers after a while
      if (chance(0.03)) enter(a, "working", now);
    } else if (a.phase === "failed") {
      if (chance(0.01)) enter(a, "working", now);
    } else if (chance(0.006)) {
      putChat(a.id, cc => ({ messages: [...cc.messages, msg("user", pick(["Now add tests for it.", "Can you also update the docs?", "Looks good, ship it."]), now)] }));
      enter(a, "working", now);
    }
  }
  // a new agent joins now and then, sometimes started by another
  if (G.agents.length < 24 && chance(0.05)) {
    const parent = chance(0.35) ? pick(G.agents.filter(a => a.phase === "working")) ?? null : null;
    const a = newAgent(now, "working", parent);
    a.since = now;
    seed(a, now);
    G.agents.push(a);
  }
  useFleetDemo.setState({ sessions: G.agents.map(sessionOf) });
}

function seed(a: Agent, now: number) {
  putChat(a.id, () => ({ ...base(), messages: [msg("user", a.goal, a.since)] }));
  useUsageStore.getState().ingest(a.id, ACCOUNT, { billing: "subscription", plan: "max",
    windows: [{ id: "five_hour", used: 0.42 + Math.random() * 0.1, resets_at: now + 2.2 * 3600_000, minutes: 300, status: "ok" }, { id: "seven_day", used: 0.61, resets_at: now + 3 * 86400_000, minutes: 10080, status: "ok" }] });
  useUsageStore.getState().setContext(a.id, Math.round(a.ctx), a.window);
  enter(a, a.phase, now);
}

/** What the app does to a fake agent, done here instead of on the backend (ws-manager and Fleet route them):
 *  an answer or a message puts it back to work, a stop ends its turn. */
export function demoAct(id: string, act: "answer" | "message" | "stop", text?: string) {
  const a = G.agents.find(x => x.id === id);
  if (!a) return;
  const now = Date.now();
  if (act === "stop") { putChat(id, c => ({ processLog: c.processLog.map(e => (e.status === "running" ? { ...e, status: "completed" as const, endedAt: now } : e)) })); enter(a, "done", now); }
  else {
    if (act === "message" && text) putChat(id, c => ({ messages: [...c.messages, msg("user", text, now)] }));
    enter(a, "working", now);
  }
  useFleetDemo.setState({ sessions: G.agents.map(sessionOf) });
}

export const useFleetDemo = (G.store ??= create<DemoState>(set => ({
  on: false,
  sessions: [],
  start: () => {
    if (G.timer) return;
    const now = Date.now();
    const plan: Phase[] = ["working", "working", "working", "working", "working", "working", "needs-perm", "needs-ask", "failed", "done", "done", "done", "done", "done"];
    G.agents = plan.map(p => newAgent(now, p));
    // two agents started by others, so sub-trees show
    G.agents.push(newAgent(now, "working", G.agents[0]!), newAgent(now, "done", G.agents[1]!));
    G.agents.forEach(a => seed(a, now));
    set({ on: true, sessions: G.agents.map(sessionOf) });
    G.timer = window.setInterval(tick, 1000);
  },
  stop: () => {
    window.clearInterval(G.timer);
    G.timer = 0;
    const ids = new Set(G.agents.map(a => a.id));
    G.agents = [];
    useChatStore.setState(s => ({ sessions: Object.fromEntries(Object.entries(s.sessions).filter(([id]) => !ids.has(id))) }));
    useUsageStore.setState(s => {
      const drop = <T,>(r: Record<string, T>) => Object.fromEntries(Object.entries(r).filter(([id]) => !ids.has(id)));
      const accounts = { ...s.accounts };
      delete accounts[`${ACCOUNT.provider}:${ACCOUNT.account}`];
      return { context: drop(s.context), turns: drop(s.turns), env: drop(s.env), live: drop(s.live), billing: drop(s.billing), accountOf: drop(s.accountOf), accounts };
    });
    set({ on: false, sessions: [] });
  },
}))) as UseBoundStore<StoreApi<DemoState>>;
