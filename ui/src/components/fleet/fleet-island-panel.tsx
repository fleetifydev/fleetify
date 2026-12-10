/** Fleet's island, opened: the control centre. One launcher, in the app's own menu style, for everything about the
 *  fleet: an overview with what needs the user and what the fleet costs, every agent with all there is to know and
 *  do about it, the projects with their branches and pull requests, the fleet's settings, and the health of what it
 *  runs on. Each section is a list on the left and the picked row on the right, with what can be done to it under.
 *  Everything works from the keys: Tab changes the section, ↑↓ move, → goes into the actions (←→ walk them), ↵ runs,
 *  ⌘↵ dives into an agent, Esc steps back. Typing searches all of it at once. */
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { KeyRound, Palette } from "lucide-react";
import { LOOKS, useFleetLook } from "./fleet-look";
import { useShallow } from "zustand/react/shallow";
import { ProviderLogo, providerName as agentName } from "@/components/ui/provider-logo";
import { liveNow, useMetricsStore, WINDOWS } from "@/stores/metrics-store";
import { LiveTurnDetail, paceLine, PerfDetail, perfLine, SessionPerf } from "./fleet-perf";
import { Activity as ActivityIcon, Archive, ChevronsDownUp, ChevronsUpDown, CircleDot, CornerDownLeft, Crosshair, Eye, EyeOff, FileText, FolderGit2, Gauge, Keyboard, LayoutDashboard, Maximize2, MessageSquare, Minus, Plug, Plus, Search, Server, Settings2, Sparkles, Square, Users } from "lucide-react";
import { AgentStatusIcon } from "@/components/layout/sidebar";
import { LogoMark } from "@/components/brand/logo-mark";
import { useFleetStore, type FleetMode } from "@/stores/fleet-store";
import { useMCPStore } from "@/stores/mcp-store";
import { fleetModeMeta } from "@/components/chat/fleet-mode-meta";
import { getFleetRules, setFleetRules } from "@/lib/api";
import { providers, type ProviderHealthSnapshot } from "@/lib/providers-api";
import { saveConfigPatch } from "@/components/settings/general/_config";
import { usePRStatus } from "@/hooks/use-pr-status";
import type { Session } from "@/types/session";
import { accountKey, fleetUse, liveWindow, pickView, planName, providerName, resetsIn, tokens, took, useUsageStore, windowLabel, type AccountAuth, type FleetUse, type SessionEnv, type TurnStat, type UsageWindow } from "@/stores/usage-store";
import { cleanQuery, modelName } from "./fleet-text";
import { AgentControls } from "./card-controls";
import { ContextMeter } from "@/components/usage/context-meter";
import { ringOf } from "./fleet-cards";
import { matchCommands, matchSessions, type Command, type Findable } from "./fleet-commands";
import { ago, Kbd } from "./fleet-tools";
import type { NodeState } from "./roots-layout";
import type { IslandAgent, IslandCamera, IslandDetail } from "./fleet-island";

export type Section = "overview" | "agents" | "projects" | "performance" | "providers" | "settings" | "system";
const SECTIONS: { id: Section; label: string; Icon: typeof Users }[] = [
  { id: "overview", label: "Overview", Icon: LayoutDashboard },
  { id: "agents", label: "Agents", Icon: Users },
  { id: "projects", label: "Projects", Icon: FolderGit2 },
  { id: "performance", label: "Performance", Icon: Gauge },
  { id: "providers", label: "Providers", Icon: KeyRound },
  { id: "settings", label: "Settings", Icon: Settings2 },
  { id: "system", label: "System", Icon: Server },
];
const STATE_TITLE: Record<NodeState, string> = { needs: "Needs you", failed: "Failed", working: "Working", done: "Done" };
const ORDER: NodeState[] = ["needs", "failed", "working", "done"];
const MODES: FleetMode[] = ["manual", "refine-only", "copilot", "auto"];
const EFFORTS = ["low", "medium", "high", "extra_high", "max"] as const;
const EFFORT_LABEL: Record<string, string> = { low: "Low", medium: "Medium", high: "High", extra_high: "Extra high", max: "Max", ultra_code: "Ultra" };

/** what the panel can do with an agent, from the map */
export interface AgentAction { key: string; label: string; danger?: boolean; run: () => void }

export interface PanelProps {
  /** the section to open on (a fact in the island about the plan opens Providers), else it picks */
  initialSection?: Section;
  use: FleetUse;
  agents: IslandAgent[];
  counts: Record<NodeState, number>;
  camera: IslandCamera;
  now: number;
  unread: number;
  query: string | null;
  setQuery: (q: string) => void;
  commands: Command[];
  findable: Findable[];
  sessionOf: (id: string) => Session | undefined;
  detailOf: (id: string) => IslandDetail;
  actionsOf: (id: string) => AgentAction[];
  close: () => void;
  onRun: (id: string) => void;
  onGo: (id: string) => void;
  onDive: (id: string) => void;
  onAllow: (id: string) => void;
  onAlways: (id: string) => void;
  onDeny: (id: string) => void;
  onAnswer: (id: string, label: string) => void;
  onReply: (id: string) => void;
  onStop: (ids: string[]) => void;
  onArchive: (ids: string[]) => void;
  onFitProject: (project: string) => void;
  onNewSession: (projectPath?: string) => void;
  onMessageAll: () => void;
  onActivity: () => void;
  onHelp: () => void;
}

interface Act { id: string; label: string; key?: string; tone?: "primary" | "danger"; confirm?: boolean; run: () => void }
interface Row { key: string; icon: ReactNode; title: string; sub?: string; meta?: string; tone?: string; detail: () => ReactNode; acts: Act[]; primary?: () => void; dive?: () => void }
interface Group { title: string; rows: Row[] }

interface Project { name: string; path: string; agents: IslandAgent[]; sessions: Session[]; cost: number }

export function ControlPanel(p: PanelProps) {
  const [section, setSection] = useState<Section>(() => p.initialSection ?? (p.counts.needs || p.counts.failed ? "overview" : "agents"));
  const q = (p.query ?? "").trim();
  const field = useRef<HTMLInputElement>(null);
  const wantFocus = p.query !== null;
  useEffect(() => { if (wantFocus) field.current?.focus(); }, [wantFocus]);

  // ── what the fleet runs on and how it is set, read when the panel opens
  const fleetMode = useFleetStore(s => s.globalMode);
  const look = useFleetLook(s => s.look), setLook = useFleetLook(s => s.setLook);
  const setFleetMode = useFleetStore(s => s.setGlobalMode);
  const mcp = useMCPStore(s => s.servers);
  useEffect(() => { void useMCPStore.getState().fetchAll().catch(() => {}); }, []);
  const [health, setHealth] = useState<Record<string, ProviderHealthSnapshot> | null>(null);
  useEffect(() => { let on = true; providers.fetchHealth().then(r => { if (on) setHealth(r.providers ?? {}); }).catch(() => {}); return () => { on = false; }; }, []);
  const [cfg, setCfg] = useState<FleetConfig | null>(null);
  useEffect(() => { let on = true; window.electronAPI?.getConfig?.().then(c => { if (on) setCfg(c); }).catch(() => {}); return () => { on = false; }; }, []);
  const [rules, setRules] = useState<string | null>(null);
  const [rulesDraft, setRulesDraft] = useState<string | null>(null);
  useEffect(() => { let on = true; getFleetRules().then(r => { if (on) setRules(r); }).catch(() => setRules("")); return () => { on = false; }; }, []);
  const patchCfg = (patch: Partial<FleetConfig>) => { setCfg(c => ({ ...(c ?? {}), ...patch } as FleetConfig)); void saveConfigPatch(patch); };

  const uv = useUsageStore(useShallow(pickView));
  const envs = useUsageStore(s => s.env), turnsBy = useUsageStore(s => s.turns);
  const report = useMetricsStore(s => s.report), since = useMetricsStore(s => s.since), readAt = useMetricsStore(s => s.at), setSince = useMetricsStore(s => s.setSince);
  // the fleet's tokens over the window the Performance section shows, counted as the cards count them: what was read from cache is read
  const ft = report?.fleet.tokens;
  const tokens = !report ? null : { input: ft ? ft.input + ft.cache_read + ft.cache_write : 0, output: ft?.output ?? 0, over: since === "all" ? "all time" : `the last ${WINDOWS.find(w => w.id === since)!.label}` };

  // ── the fleet in numbers
  const sessions = p.agents.map(a => p.sessionOf(a.id)).filter((s): s is Session => !!s);
  const money = p.use.paid > 0 ? `$${p.use.paid.toFixed(2)} paid` : "";
  const projects: Project[] = useMemo(() => {
    const by = new Map<string, Project>();
    for (const a of p.agents) {
      const s = p.sessionOf(a.id), name = a.project || "No project", path = s?.project_path ?? "";
      const pr = by.get(name) ?? { name, path, agents: [], sessions: [], cost: 0 };
      pr.agents.push(a); if (s) { pr.sessions.push(s); }
      by.set(name, pr);
    }
    return [...by.values()].sort((x, y) => rank(x) - rank(y) || y.agents.length - x.agents.length);
  // the agents decide; sessionOf is the map's lookup
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.agents]);
  const idle = sessions.filter(s => { const last = Date.parse(s.last_accessed ?? s.created_at); return isFinite(last) && Date.now() - last > 24 * 3_600_000; });
  const working = p.agents.filter(a => a.state === "working").map(a => a.id);
  const mcpBad = mcp.filter(m => m.status?.status === "failed" || m.status?.status === "auth_needed").length;
  const healthBad = health ? Object.values(health).filter(h => h.kind === "failed").length : 0;

  // ── rows, section by section
  const agentRow = (a: IslandAgent): Row => {
    const id = a.id;
    return {
      key: `a:${id}`, icon: <AgentStatusIcon status={ringOf(a.state)} size={12} />, title: a.title, sub: a.sub || a.project, meta: a.at ? ago(p.now, a.at) : undefined, tone: `s-${a.state}`,
      detail: () => <AgentDetail a={a} d={p.detailOf(id)} s={p.sessionOf(id)} now={p.now} />,
      acts: agentActs(a),
      primary: () => { p.close(); p.onGo(id); }, dive: () => { p.close(); p.onDive(id); },
    };
  };
  const agentActs = (a: IslandAgent): Act[] => {
    const id = a.id, d = p.detailOf(id), out: Act[] = [];
    if (d.now.kind === "perm") out.push({ id: "allow", label: "Allow", tone: "primary", run: () => p.onAllow(id) }, { id: "always", label: "Always allow", run: () => p.onAlways(id) }, { id: "deny", label: "Deny", run: () => p.onDeny(id) });
    if (d.now.kind === "ask" && d.now.options) d.now.options.forEach((o, i) => out.push({ id: `opt:${o}`, label: o, tone: i === 0 && !out.length ? "primary" : undefined, run: () => p.onAnswer(id, o) }));
    out.push({ id: "go", label: "Show on the map", key: "↵", run: () => { p.close(); p.onGo(id); } });
    out.push({ id: "dive", label: "Dive in", key: "⌘↵", run: () => { p.close(); p.onDive(id); } });
    out.push({ id: "reply", label: d.now.kind === "ask" ? "Answer in words" : "Write to it", run: () => { p.close(); p.onReply(id); } });
    for (const x of p.actionsOf(id)) out.push({ id: `do:${x.key}`, label: x.label, tone: x.danger ? "danger" : undefined, confirm: x.danger, run: x.run });
    return out;
  };
  const dashboard = (lead?: ReactNode) => (
    <Dashboard lead={lead} counts={p.counts} total={p.agents.length} use={p.use} tokens={tokens} projects={projects.length}
      mode={fleetMode} mcp={{ total: mcp.length, bad: mcpBad }} health={health ? { total: Object.keys(health).length, bad: healthBad } : null} />
  );
  const fleetAct = (id: string, label: string, run: () => void, tone?: "danger", confirm?: boolean): Act => ({ id, label, tone, confirm, run });

  const build = (sec: Section): Group[] => {
    if (sec === "overview") {
      const waiting = p.agents.filter(a => a.state === "needs" || a.state === "failed").sort((x, y) => ORDER.indexOf(x.state) - ORDER.indexOf(y.state));
      const actRow = (key: string, Icon: typeof Users, title: string, sub: string, act: Act): Row => ({ key, icon: <Icon size={13} />, title, sub, detail: () => dashboard(<p className="fr-isl-text">{sub}</p>), acts: [act], primary: act.confirm ? undefined : act.run });
      const fleet: Row[] = [
        actRow("f:new", Plus, "Start a new session", "Opens the composer for a new agent", fleetAct("new", "Start", () => { p.close(); p.onNewSession(); })),
        ...(working.length ? [actRow("f:msg", MessageSquare, `Message every working agent`, `${working.length} at work: the composer will write to all of them`, fleetAct("msg", "Write to all", () => { p.close(); p.onMessageAll(); }))] : []),
        ...(working.length ? [actRow("f:stop", Square, `Stop every agent at work`, `Stops ${working.length} agent${working.length === 1 ? "" : "s"}`, fleetAct("stop", "Stop all", () => p.onStop(working), "danger", true))] : []),
        ...(idle.length ? [actRow("f:archive", Archive, `Archive idle agents`, `${idle.length} with nothing for a day or more`, fleetAct("archive", "Archive", () => p.onArchive(idle.map(s => s.id)), "danger", true))] : []),
        actRow("f:fit", Maximize2, "Fit everything on the map", "Every agent in view", fleetAct("fit", "Fit", () => { p.close(); p.camera.onFit(); })),
      ];
      // first, the fleet at a glance: what the right side shows when the panel opens
      const glance: Row = { key: "f:glance", icon: <LogoMark size={12} ariaLabel="" />, title: "Fleet at a glance",
        sub: [`${p.agents.length} agents`, p.counts.needs ? `${p.counts.needs} need you` : "", p.counts.working ? `${p.counts.working} at work` : "", money].filter(Boolean).join(" · "),
        detail: () => dashboard(), acts: [fleetAct("fit", "Fit everything", () => { p.close(); p.camera.onFit(); }), fleetAct("act", "Activity", () => { p.close(); p.onActivity(); })] };
      return [
        { title: "Now", rows: [glance] },
        ...(waiting.length ? [{ title: "Waiting on you", rows: waiting.map(agentRow) }] : []),
        { title: "The fleet", rows: fleet },
      ];
    }
    if (sec === "agents") {
      return ORDER.map(st => ({ title: STATE_TITLE[st], rows: p.agents.filter(a => a.state === st).sort((x, y) => (y.at ?? 0) - (x.at ?? 0)).map(agentRow) })).filter(g => g.rows.length);
    }
    if (sec === "projects") {
      return [{ title: "Projects", rows: projects.map(pr => {
        const needs = pr.agents.filter(a => a.state === "needs").length, live = pr.agents.filter(a => a.state === "working").length, failed = pr.agents.filter(a => a.state === "failed").length;
        const top: NodeState = needs ? "needs" : failed ? "failed" : live ? "working" : "done";
        return {
          key: `p:${pr.name}`, icon: <AgentStatusIcon status={ringOf(top)} size={12} />, title: pr.name, tone: `s-${top}`,
          sub: [`${pr.agents.length} agent${pr.agents.length === 1 ? "" : "s"}`, needs ? `${needs} need you` : "", live ? `${live} at work` : "", failed ? `${failed} failed` : ""].filter(Boolean).join(" · "),
          meta: projectMoney(pr.sessions, p.use),
          detail: () => <ProjectDetail pr={pr} now={p.now} onGo={id => { p.close(); p.onGo(id); }} />,
          acts: [
            { id: "show", label: "Show on the map", key: "↵", run: () => { p.close(); p.onFitProject(pr.name); } },
            // a server's folder marker isn't a folder on this machine
            ...(pr.path && !pr.path.startsWith("ssh://") && !pr.path.startsWith("sshrun://") ? [{ id: "new", label: "New session here", run: () => { p.close(); p.onNewSession(pr.path); } }] : []),
            ...(live ? [{ id: "stop", label: `Stop its ${live} at work`, tone: "danger" as const, confirm: true, run: () => p.onStop(pr.agents.filter(a => a.state === "working").map(a => a.id)) }] : []),
          ],
          primary: () => { p.close(); p.onFitProject(pr.name); },
        };
      }) }];
    }
    if (sec === "performance") {
      if (!report) return [];
      const chip = since === "all" ? "All time" : `Last ${WINDOWS.find(w => w.id === since)!.label}`;
      const winActs: Act[] = WINDOWS.map(w => ({ id: `win:${w.id}`, label: w.label, tone: w.id === since ? "primary" as const : undefined, run: () => setSince(w.id) }));
      const groupRow = (key: string, icon: ReactNode, title: string, g: { sessions: number; summary: typeof report.fleet }): Row => ({
        key, icon, title, sub: g.summary.turns ? perfLine(g.summary) : "No turn ended in this window", meta: `${g.sessions} session${g.sessions === 1 ? "" : "s"}`,
        detail: () => <PerfDetail icon={icon} title={title} chip={chip} s={g.summary} note={`over ${g.sessions} session${g.sessions === 1 ? "" : "s"}`} />, acts: winActs,
      });
      // a turn running now, against what is usual for it: the ones past it, or gone quiet, first
      const running = p.agents.flatMap(a => {
        const m = report.sessions[a.id];
        if (a.state !== "working" || !m?.live) return [];
        const at = liveNow(m.live, readAt, p.now), line = paceLine(at, m.pace);
        return [{ a, m, at, line, r: m.pace ? at.active / m.pace.usual_ms : 0 }];
      }).sort((x, y) => Number(y.line.warn) - Number(x.line.warn) || y.r - x.r);
      const runRows: Row[] = running.map(({ a, m, line }) => {
        const icon = <AgentStatusIcon status={ringOf(a.state)} size={12} />;
        return {
          key: `pr:${a.id}`, icon, title: a.title, sub: line.text, tone: line.warn ? "s-needs" : "",
          detail: () => (
            <>
              <div className="fr-isl-dh"><AgentStatusIcon status={ringOf(a.state)} size={13} /><b>{a.title}</b><span className="fr-isl-state s-working">{STATE_TITLE[a.state]}</span></div>
              <LiveTurnDetail live={m.live!} pace={m.pace} readAt={readAt} now={p.now} model={modelName(m.live!.model ?? p.sessionOf(a.id)?.model_name ?? "")} />
              <SessionPerf m={m} />
            </>
          ),
          acts: [
            { id: "go", label: "Show on the map", key: "↵", run: () => { p.close(); p.onGo(a.id); } },
            { id: "dive", label: "Dive in", key: "⌘↵", run: () => { p.close(); p.onDive(a.id); } },
          ],
          primary: () => { p.close(); p.onGo(a.id); }, dive: () => { p.close(); p.onDive(a.id); },
        };
      });
      const all = report.agents.reduce((n, g) => n + g.sessions, 0);
      return [
        ...(runRows.length ? [{ title: "Running now", rows: runRows }] : []),
        { title: chip, rows: [groupRow("pf:fleet", <LogoMark size={12} ariaLabel="" />, "The whole fleet", { sessions: all, summary: report.fleet })] },
        ...(report.agents.length ? [{ title: "By agent", rows: report.agents.map(g => groupRow(`pa:${g.key}`, <ProviderLogo tool={g.key} size={13} />, agentName(g.key) || g.key, g)) }] : []),
        ...(report.models.length ? [{ title: "By model", rows: report.models.map(g => groupRow(`pm:${g.key}`, <Sparkles size={13} />, g.key === "unknown" ? "Unknown model" : modelName(g.key) || g.key, g)) }] : []),
      ];
    }
    if (sec === "providers") {
      const keyOf = (x: Session) => uv.accountOf[x.id] ?? accountKey(x, uv.defaults);
      const keys = [...new Set([...Object.keys(uv.auth), ...sessions.map(keyOf).filter(k => /^(claude|codex):/.test(k))])];
      const rows: Row[] = keys.map(key => {
        const au: AccountAuth | undefined = uv.auth[key];
        const [provider, ...rest] = key.split(":"), account = rest.join(":");
        const its = sessions.filter(x => keyOf(x) === key);
        const billing = au?.billing ?? its.map(x => uv.billing[x.id]).find(Boolean) ?? null;
        const acc = uv.accounts[key], plan = acc?.plan ?? au?.plan ?? null;
        const windows = acc ? Object.values(acc.windows).map(w => liveWindow(w)).sort((x, y) => (x.minutes ?? 0) - (y.minutes ?? 0)) : [];
        const worst = windows.find(w => w.status === "limited") ?? windows.find(w => w.status === "warning");
        // the window to name in the row: one in trouble, else the most used
        const named = worst ?? [...windows].filter(w => w.id !== "overage" && w.used != null).sort((x, y) => (y.used ?? 0) - (x.used ?? 0))[0];
        const env = its.map(x => envs[x.id]).filter((e): e is SessionEnv => !!e).sort((x, y) => y.at - x.at)[0];
        const turns = its.flatMap(x => turnsBy[x.id] ?? []);
        const paid = billing === "api" ? its.reduce((n, x) => n + (x.budget_used ?? 0), 0) : 0;
        const signedOut = au && !au.loggedIn;
        const name = `${providerName(provider!)}${au?.label && au.label !== "System" ? ` · ${au.label}` : account !== "system" ? ` · ${account.replace(/^dir:/, "")}` : ""}`;
        return {
          key: `pv:${key}`, icon: <ProviderLogo tool={provider === "codex" ? "codex-cli" : "claude-code"} size={13} />, title: name,
          tone: signedOut || worst?.status === "limited" ? "s-failed" : worst ? "s-needs" : "",
          sub: signedOut ? "Not signed in" : [billing === "subscription" ? (plan ? `${planName(plan)} plan` : "Subscription") : billing === "api" ? "API key" : "", named ? `${windowLabel(named)} ${named.status === "limited" ? "limit reached" : named.used == null ? "near its limit" : `${Math.round(named.used * 100)}%`}` : "", paid > 0 ? `$${paid.toFixed(2)} paid` : ""].filter(Boolean).join(" · ") || "Signed in",
          meta: its.length ? `${its.length} agent${its.length === 1 ? "" : "s"}` : undefined,
          detail: () => <ProviderDetail provider={provider!} name={name} au={au} billing={billing} plan={plan} windows={windows} env={env} turns={turns} paid={paid}
            agents={p.agents.filter(a => its.some(x => x.id === a.id))} now={p.now} onGo={id => { p.close(); p.onGo(id); }} />,
          acts: [
            { id: "recheck", label: "Check sign-in again", tone: signedOut ? "primary" : undefined, run: () => { void useUsageStore.getState().loadAuth(); } },
            { id: "accounts", label: "Open accounts settings", run: () => { p.close(); window.dispatchEvent(new Event("fleet:open-settings")); } },
          ],
        };
      });
      return [{ title: "Accounts", rows }];
    }
    if (sec === "settings") {
      const meta = fleetModeMeta(fleetMode);
      const effort = cfg?.sessionDefaultEffort ?? "high";
      const model = cfg?.sessionDefaultModel ? `${cfg.sessionDefaultProvider ?? ""} · ${cfg.sessionDefaultModel}` : "Last used, else Auto";
      return [
        { title: "Fleet", rows: [
          { key: "s:look", icon: <Palette size={13} />, title: "Map look", sub: `${LOOKS.find(l => l.id === look)!.label} · ${LOOKS.find(l => l.id === look)!.hint}`, detail: () => (
            <SettingDetail title="Map look" text="How the map is drawn: its space, its cables, its cards, its composer and how it opens. Try each; it changes at once and is kept."
              options={LOOKS.map(l => ({ label: l.label, hint: l.hint, on: l.id === look }))} />
          ), acts: LOOKS.map(l => ({ id: `look:${l.id}`, label: l.label, tone: l.id === look ? "primary" as const : undefined, run: () => setLook(l.id) })) },
          { key: "s:mode", icon: <Sparkles size={13} />, title: "Fleet mode", sub: `${meta.label} · ${meta.hint}`, detail: () => (
            <SettingDetail title="Fleet mode" text="How much Fleet does on its own when you send: nothing, rewriting your message, a decision card after each reply, or carrying on by itself within its cap."
              options={MODES.map(m => ({ label: fleetModeMeta(m).label, hint: fleetModeMeta(m).hint, on: m === fleetMode }))} />
          ), acts: MODES.map(m => ({ id: `mode:${m}`, label: fleetModeMeta(m).label, tone: m === fleetMode ? "primary" as const : undefined, run: () => setFleetMode(m) })) },
          { key: "s:cam", icon: <Crosshair size={13} />, title: "Camera", sub: p.camera.mode === "still" ? "Still: it stays where you put it" : "Follows what needs you", detail: () => (
            <SettingDetail title="Camera" text="Following, the map moves to a question or a permission request as it comes in, never while you read. Still, it never moves on its own."
              options={[{ label: "Following", on: p.camera.mode !== "still" }, { label: "Still", on: p.camera.mode === "still" }]} />
          ), acts: [
            { id: "follow", label: "Follow", tone: p.camera.mode !== "still" ? "primary" : undefined, run: () => { if (p.camera.mode === "still") p.camera.onMode(); } },
            { id: "still", label: "Keep still", tone: p.camera.mode === "still" ? "primary" : undefined, run: () => { if (p.camera.mode !== "still") { if (p.camera.mode === "user") p.camera.onMode(); p.camera.onMode(); } } },
          ] },
          { key: "s:rules", icon: <FileText size={13} />, title: "Fleet rules", sub: rules === null ? "Loading…" : rules.trim() ? `${rules.trim().split("\n").length} lines in FLEET.md` : "None yet", detail: () => (
            <div className="fr-isl-rules">
              <div className="fr-isl-label">Fleet rules<em>~/.fleetify/FLEET.md</em></div>
              <textarea value={rulesDraft ?? rules ?? ""} spellCheck={false} placeholder="What every agent should know and keep to…" onChange={e => setRulesDraft(e.target.value)}
                onKeyDown={e => { e.stopPropagation(); if ((e.metaKey || e.ctrlKey) && e.key === "s") { e.preventDefault(); saveRules(); } if (e.key === "Escape") { (e.target as HTMLTextAreaElement).blur(); field.current?.focus(); } }} />
            </div>
          ), acts: [{ id: "save", label: rulesDraft !== null && rulesDraft !== rules ? "Save" : "Saved", key: "⌘S", tone: rulesDraft !== null && rulesDraft !== rules ? "primary" : undefined, run: saveRules }] },
        ] },
        { title: "New sessions", rows: [
          { key: "s:effort", icon: <Gauge size={13} />, title: "Effort", sub: EFFORT_LABEL[effort] ?? effort, detail: () => (
            <SettingDetail title="Effort for new sessions" text="How hard a new agent thinks before it acts. Each session can still change its own."
              options={EFFORTS.map(e => ({ label: EFFORT_LABEL[e]!, on: e === effort }))} />
          ), acts: EFFORTS.map(e => ({ id: `eff:${e}`, label: EFFORT_LABEL[e]!, tone: e === effort ? "primary" as const : undefined, run: () => patchCfg({ sessionDefaultEffort: e } as Partial<FleetConfig>) })) },
          { key: "s:model", icon: <Sparkles size={13} />, title: "Model", sub: model, detail: () => (
            <SettingDetail title="Model for new sessions" text={`${model}. Pick the provider and model in Settings → Providers; until then a new session takes the last one used.`} />
          ), acts: [{ id: "open", label: "Open Providers settings", run: () => { p.close(); window.dispatchEvent(new Event("fleet:open-settings")); } }] },
        ] },
      ];
    }
    // system
    const mcpRows: Row[] = mcp.map(m => {
      const st = m.status?.status ?? "unknown", bad = st === "failed" || st === "auth_needed";
      return {
        key: `m:${m.name}`, icon: <Plug size={13} />, title: m.name, tone: bad ? "s-failed" : st === "connected" ? "s-working" : "", meta: st === "connected" ? `${m.status?.tool_count ?? 0} tools` : undefined,
        sub: st === "connected" ? "Connected" : st === "auth_needed" ? "Needs you to sign in" : st === "failed" ? (m.status?.error || "Failed") : st === "checking" ? "Checking…" : "Not checked yet",
        detail: () => (
          <div className="fr-isl-kv">
            <div className="fr-isl-dh"><Plug size={13} /><b>{m.name}</b><span className={`fr-isl-state ${bad ? "s-failed" : st === "connected" ? "s-working" : ""}`}>{st.replace("_", " ")}</span></div>
            {m.status?.error && <div className="fr-isl-code">{m.status.error}</div>}
            {m.status?.auth_hint && <div className="fr-isl-text">{m.status.auth_hint}</div>}
            {!!m.status?.tools?.length && <div className="fr-isl-text is-dim">{m.status.tools.slice(0, 12).map(t => t.name).join(" · ")}</div>}
            {m.status?.probed_at && <div className="fr-isl-facts"><span>checked {ago(p.now, Date.parse(m.status.probed_at))} ago</span></div>}
          </div>
        ),
        acts: [{ id: "probe", label: "Check again", tone: "primary", run: () => { void useMCPStore.getState().probe(m.name).catch(() => {}); } }],
      };
    });
    const provRows: Row[] = Object.entries(health ?? {}).map(([id, h]) => ({
      key: `h:${id}`, icon: <CircleDot size={13} />, title: id, tone: h.kind === "failed" ? "s-failed" : h.kind === "ok" ? "s-working" : "",
      sub: h.kind === "ok" ? "Reachable" : h.kind === "no_key" ? "No key set" : (h.message || h.code), meta: h.kind === "ok" ? `${h.latency_ms} ms` : undefined,
      detail: () => (
        <div className="fr-isl-kv">
          <div className="fr-isl-dh"><CircleDot size={13} /><b>{id}</b><span className={`fr-isl-state ${h.kind === "failed" ? "s-failed" : h.kind === "ok" ? "s-working" : ""}`}>{h.kind === "ok" ? "ok" : h.kind === "no_key" ? "no key" : "failed"}</span></div>
          {h.kind === "ok" && <div className="fr-isl-facts"><span>{h.latency_ms} ms</span>{h.model_count != null && <span>{h.model_count} models</span>}</div>}
          {h.kind === "failed" && <div className="fr-isl-code">{h.message || h.code}</div>}
          {h.kind === "no_key" && <div className="fr-isl-text">This provider has no key yet. Add one in Settings → Providers.</div>}
        </div>
      ),
      acts: [
        { id: "recheck", label: "Check again", tone: "primary", run: () => { providers.fetchHealth().then(r => setHealth(r.providers ?? {})).catch(() => {}); } },
        { id: "settings", label: "Open Providers settings", run: () => { p.close(); window.dispatchEvent(new Event("fleet:open-settings")); } },
      ],
    }));
    return [
      ...(mcpRows.length ? [{ title: "MCP servers", rows: mcpRows }] : [{ title: "MCP servers", rows: [] }]),
      ...(provRows.length ? [{ title: "Provider health", rows: provRows }] : []),
    ];
  };
  function saveRules() {
    const next = rulesDraft ?? rules ?? "";
    setFleetRules(next).then(saved => { setRules(saved); setRulesDraft(null); }).catch(() => {});
  }

  // typed: everything at once — agents, projects, settings, then commands
  const groups: Group[] = q ? (() => {
    const lower = q.toLowerCase();
    const byId = new Map(p.agents.map(a => [a.id, a]));
    const ag = matchSessions(q, p.findable).map(f => byId.get(f.id)).filter((a): a is IslandAgent => !!a).slice(0, 6).map(agentRow);
    const pick = (sec: Section) => build(sec).flatMap(g => g.rows).filter(r => r.title.toLowerCase().includes(lower) || (r.sub ?? "").toLowerCase().includes(lower));
    const prj = pick("projects").slice(0, 4), set = pick("settings"), sys = pick("system").slice(0, 4);
    const cmds: Row[] = matchCommands(q, p.commands).slice(0, 8).map(c => ({
      key: `c:${c.id}`, icon: <CornerDownLeft size={11} />, title: c.label, meta: c.key, tone: c.danger ? "is-danger" : "",
      detail: () => <div className="fr-isl-dh"><CornerDownLeft size={13} /><b>{c.label}</b>{c.key && <Kbd k={c.key} />}</div>,
      acts: [{ id: "run", label: "Run", key: "↵", tone: c.danger ? "danger" : "primary", confirm: c.danger, run: () => { p.close(); p.onRun(c.id); } }],
    }));
    return [
      ...(ag.length ? [{ title: "Agents", rows: ag }] : []), ...(prj.length ? [{ title: "Projects", rows: prj }] : []),
      ...(set.length ? [{ title: "Settings", rows: set }] : []), ...(sys.length ? [{ title: "System", rows: sys }] : []),
      ...(cmds.length ? [{ title: "Commands", rows: cmds }] : []),
    ];
  })() : build(section);

  // ── the pick, the actions, the keys
  const flat = groups.flatMap(g => g.rows);
  const [pick, setPick] = useState<string | null>(null);
  const idx = Math.max(0, pick ? flat.findIndex(r => r.key === pick) : 0);
  const cur: Row | undefined = flat[idx];
  const acts = cur?.acts ?? [];
  const [pane, setPane] = useState<"list" | "acts">("list");
  const [actIdx, setActIdx] = useState(0);
  const [confirm, setConfirm] = useState<string | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => { listRef.current?.querySelector<HTMLElement>(`[data-i="${idx}"]`)?.scrollIntoView({ block: "nearest" }); }, [idx]);
  const runAct = (a: Act | undefined) => {
    if (!a) return;
    const k = `${cur?.key}:${a.id}`;
    if (a.confirm && confirm !== k) { setConfirm(k); return; }
    setConfirm(null); a.run();
  };
  const go = (sec: Section) => { setSection(sec); setPick(null); setPane("list"); setConfirm(null); if (p.query) p.setQuery(""); field.current?.focus(); };
  const onKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    const el = e.currentTarget, atEnd = el.selectionStart === el.value.length && el.selectionEnd === el.value.length;
    const stop = () => { e.preventDefault(); e.stopPropagation(); };
    // ⌘K again, in the field: start a new search (left alone, macOS would type a control character into it)
    if ((e.metaKey || e.ctrlKey) && (e.key === "k" || e.key === "K")) { stop(); el.select(); return; }
    if (e.key === "Escape") { stop(); if (pane === "acts") setPane("list"); else if (p.query) { p.setQuery(""); setPick(null); } else p.close(); return; }
    if (e.key === "Tab") { stop(); const i = SECTIONS.findIndex(s => s.id === section); go(SECTIONS[(i + (e.shiftKey ? -1 : 1) + SECTIONS.length) % SECTIONS.length]!.id); return; }
    if ((e.metaKey || e.ctrlKey) && /^[1-7]$/.test(e.key)) { stop(); go(SECTIONS[Number(e.key) - 1]!.id); return; }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      stop(); const d = e.key === "ArrowDown" ? 1 : -1;
      if (pane === "acts") setActIdx(i => Math.min(acts.length - 1, Math.max(0, i + d)));
      else if (flat.length) { setPick(flat[Math.min(flat.length - 1, Math.max(0, idx + d))]!.key); setConfirm(null); }
      return;
    }
    if (e.key === "ArrowRight" && pane === "list" && atEnd && acts.length) { stop(); setPane("acts"); setActIdx(0); return; }
    if (pane === "acts" && (e.key === "ArrowRight" || e.key === "ArrowLeft")) {
      stop();
      if (e.key === "ArrowRight") setActIdx(i => Math.min(acts.length - 1, i + 1)); else if (actIdx === 0) setPane("list"); else setActIdx(i => i - 1);
      return;
    }
    if (e.key === "Enter") {
      stop();
      if ((e.metaKey || e.ctrlKey) && cur?.dive) { cur.dive(); return; }
      if (pane === "acts") runAct(acts[actIdx]); else if (cur?.primary) cur.primary(); else runAct(acts[0]);
      return;
    }
    e.stopPropagation(); // typing is for the field, not the map's keys
  };
  const hints: [string, string][] = pane === "acts"
    ? [["←→", "choose"], ["↵", "do it"], ["esc", "back"]]
    : [["⇥", "section"], ["↑↓", "move"], ["→", "actions"], ["↵", cur?.primary ? "open" : "do it"], ...(cur?.dive ? [["⌘↵", "dive in"] as [string, string]] : [])];
  const c = p.camera;
  const badge: Partial<Record<Section, ReactNode>> = {
    overview: p.counts.needs + p.counts.failed ? <em className="is-needs">{p.counts.needs + p.counts.failed}</em> : null,
    agents: <em>{p.agents.length}</em>, projects: <em>{projects.length}</em>,
    system: mcpBad + healthBad ? <em className="is-bad">{mcpBad + healthBad}</em> : null,
  };
  let n = -1;
  return (
    <div className="fr-isl">
      <div className="fr-isl-top">
        <label className="fr-isl-field">
          <Search size={14} />
          <input ref={field} value={p.query ?? ""} placeholder="Search agents, projects, settings, commands" spellCheck={false} aria-label="Search agents, projects, settings, commands"
            onFocus={() => { if (p.query === null) p.setQuery(""); }}
            onChange={e => { p.setQuery(cleanQuery(e.target.value)); setPick(null); setPane("list"); setConfirm(null); }} onKeyDown={onKey} />
        </label>
      </div>
      <div className="fr-isl-tabs" role="tablist" aria-label="Sections">
        {SECTIONS.map((s, i) => (
          <button key={s.id} type="button" role="tab" aria-selected={!q && section === s.id} className={`fr-isl-tab${!q && section === s.id ? " is-on" : ""}`} onClick={() => go(s.id)} title={`${s.label} (⌘${i + 1})`}>
            <s.Icon size={12} /><span>{s.label}</span>{badge[s.id]}
          </button>
        ))}
        {q && <span className="fr-isl-tab is-search"><Search size={11} />Results for “{q}”</span>}
      </div>
      <div className="fr-isl-body">
        <div className={`fr-isl-list${pane === "list" ? " is-active" : ""}`} ref={listRef}>
          {!flat.length && <div className="fr-isl-none">{q ? `Nothing matches “${q}”` : section === "system" ? "Nothing to show yet" : section === "performance" ? "Reading the figures…" : "Nothing here"}</div>}
          {groups.map(g => (
            <div key={g.title}>
              <div className="fr-isl-h">{g.title}<em>{g.rows.length || ""}</em></div>
              {g.rows.map(r => {
                n++;
                const i = n, on = i === idx;
                return (
                  <div key={r.key} data-i={i} className={`fr-isl-row ${r.tone ?? ""}${on ? " is-on" : ""}`} onPointerMove={() => { if (!on) setPick(r.key); }}
                    onClick={() => { setPick(r.key); setPane("list"); field.current?.focus(); }} onDoubleClick={() => (r.dive ?? r.primary)?.()}>
                    <span className="fr-isl-ic">{r.icon}</span>
                    <span className="fr-isl-main"><b>{r.title}</b>{r.sub && <span>{r.sub}</span>}</span>
                    {r.meta && <em>{r.meta}</em>}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
        <div className={`fr-isl-detail${pane === "acts" ? " is-active" : ""}`}>
          <div className="fr-isl-info">{cur ? cur.detail() : dashboard()}</div>
          {acts.length > 0 && (
            <div className="fr-isl-acts">
              {acts.map((x, i) => {
                const asking = confirm === `${cur?.key}:${x.id}`;
                return (
                  <button key={x.id} type="button" className={`fr-isl-act${x.tone ? ` t-${x.tone}` : ""}${pane === "acts" && i === actIdx ? " is-on" : ""}${asking ? " is-asking" : ""}`}
                    onPointerMove={() => { if (pane === "acts") setActIdx(i); }} onClick={() => runAct(x)}>
                    <span>{asking ? `${x.label}? Again to confirm` : x.label}</span>{x.key && <Kbd k={x.key} />}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      </div>
      <div className="fr-isl-foot">
        <span className="fr-isl-hints">{hints.map(([k, v]) => <span key={k + v}><Kbd k={k} />{v}</span>)}</span>
        <span className="fr-isl-cam">
          <button type="button" className={`fr-isl-cb${c.mode === "follow" ? " is-on" : ""}`} onClick={c.onMode}
            title={c.mode === "still" ? "The camera stays where you put it. Click to let it follow what needs you." : c.mode === "user" ? "You are steering. Click to let the camera take over again." : "The camera follows what needs you. Click to keep it still."}>
            {c.mode === "still" ? <EyeOff size={12} /> : c.mode === "user" ? <Crosshair size={12} /> : <Eye size={12} />}{c.mode === "still" ? "Still" : c.mode === "user" ? "Re-center" : "Following"}
          </button>
          <button type="button" className="fr-isl-cb is-ic" aria-label="Zoom out" title="Zoom out (−)" onClick={c.onZoomOut}><Minus size={11} /></button>
          <button type="button" className="fr-isl-cb fr-isl-pct" title="Full size (1)" onClick={c.onFullSize}>{Math.round(c.zoom * 100)}%</button>
          <button type="button" className="fr-isl-cb is-ic" aria-label="Zoom in" title="Zoom in (+)" onClick={c.onZoomIn}><Plus size={11} /></button>
          <button type="button" className="fr-isl-cb is-ic" aria-label="Fit everything" title="Fit everything (0)" onClick={c.onFit}><Maximize2 size={11} /></button>
          <button type="button" className="fr-isl-cb is-ic" aria-label={c.anyOpen ? "Close every card" : "Open what needs you"} title={c.anyOpen ? "Close every card (C)" : "Open what needs you (C)"} onClick={c.onToggleAll}>{c.anyOpen ? <ChevronsDownUp size={12} /> : <ChevronsUpDown size={12} />}</button>
          <i />
          <button type="button" className="fr-isl-cb is-ic" aria-label="Activity" title="Activity (L)" onClick={() => { p.close(); p.onActivity(); }}><ActivityIcon size={12} />{p.unread > 0 && <em className="fr-is-badge">{p.unread > 9 ? "9+" : p.unread}</em>}</button>
          <button type="button" className="fr-isl-cb is-ic" aria-label="Shortcuts" title="Shortcuts (?)" onClick={() => { p.close(); p.onHelp(); }}><Keyboard size={12} /></button>
        </span>
      </div>
    </div>
  );
}

const rank = (pr: Project) => (pr.agents.some(a => a.state === "needs") ? 0 : pr.agents.some(a => a.state === "failed") ? 1 : pr.agents.some(a => a.state === "working") ? 2 : 3);

/** The fleet at a glance: its agents by state, what it has cost, the tokens, and how it is set and running. */
function Dashboard({ lead, counts, total, use, tokens, projects, mode, mcp, health }: {
  lead?: ReactNode; counts: Record<NodeState, number>; total: number; use: FleetUse; tokens: { input: number; output: number; over: string } | null; projects: number;
  mode: FleetMode; mcp: { total: number; bad: number }; health: { total: number; bad: number } | null;
}) {
  const k = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : String(n));
  return (
    <>
      <div className="fr-isl-dh"><LogoMark size={14} ariaLabel="" /><b>Fleet</b><span className="fr-isl-state">{fleetModeMeta(mode).label}</span></div>
      {lead}
      <div className="fr-isl-stats">
        <div><span>Agents</span><b>{total}</b><small>{projects} project{projects === 1 ? "" : "s"}</small></div>
        <UseTile use={use} />
        <div title={tokens ? `Over ${tokens.over}, as on Performance` : undefined}><span>Tokens</span><b>{tokens ? k(tokens.input + tokens.output) : "…"}</b><small>{tokens ? `${k(tokens.input)} in · ${k(tokens.output)} out` : "counting"}</small></div>
      </div>
      <div className="fr-isl-states">
        {ORDER.map(st => (
          <div key={st} className={`s-${st}${counts[st] ? "" : " is-zero"}`}><AgentStatusIcon status={ringOf(st)} size={11} /><span>{STATE_TITLE[st]}</span><b>{counts[st]}</b></div>
        ))}
      </div>
      {use.plans.length > 0 && (
        <div className="fr-isl-plans">
          {use.plans.map(pl => <PlanRow key={pl.key} pl={pl} />)}
        </div>
      )}
      <div className="fr-isl-facts">
        <span className={mcp.bad ? "is-bad" : undefined}>{mcp.total ? `MCP ${mcp.total - mcp.bad}/${mcp.total} up` : "No MCP servers"}</span>
        {health && health.total > 0 && <span className={health.bad ? "is-bad" : undefined}>{`providers ${health.total - health.bad}/${health.total} reachable`}</span>}
      </div>
    </>
  );
}

/** What a project's agents cost per use (API keys), or an estimate while their billing is unknown. A subscription has
 *  no per-project cost: its limits belong to the account. */
function projectMoney(sessions: Session[], _use: FleetUse): string | undefined {
  const u = fleetUse(sessions, useUsageStore.getState());
  return u.paid > 0 ? `$${u.paid.toFixed(2)}` : undefined;
}

/** The overview's use tile: the tightest subscription window when there is one, else the money paid per use. */
function UseTile({ use }: { use: FleetUse }) {
  const tight = use.plans.flatMap(pl => (pl.tightest ? [{ pl, w: pl.tightest }] : [])).sort((a, b) => (b.w.used ?? 0) - (a.w.used ?? 0))[0];
  if (tight) {
    const pct = tight.w.used == null ? null : Math.round(tight.w.used * 100);
    return (
      <div className={`s-${tight.w.status}`} title={`${providerName(tight.pl.provider)} ${windowLabel(tight.w).toLowerCase()} window`}><span>{windowLabel(tight.w)}</span>
        <b>{tight.w.status === "limited" ? "Limit" : pct == null ? "OK" : `${pct}%`}</b>
        <small>{tight.w.resetsAt ? `resets ${resetsIn(tight.w.resetsAt)}` : use.paid > 0 ? `$${use.paid.toFixed(2)} on API keys` : "subscription"}</small></div>
    );
  }
  if (use.paid > 0) return <div><span>Paid per use</span><b>${use.paid.toFixed(2)}</b><small>on API keys</small></div>;
  return <div title="Limits show once an agent on a subscription reports them, as it runs; money shows for agents on an API key."><span>Usage</span><b>—</b><small>shows as agents run</small></div>;
}

/** One subscription account and its windows, in the overview. */
function PlanRow({ pl }: { pl: FleetUse["plans"][number] }) {
  return (
    <div className="fr-isl-plan-acc">
      <div className="fr-isl-label">{providerName(pl.provider)}{pl.account !== "system" ? ` · ${pl.account}` : ""}<em>{pl.plan ?? "subscription"}</em></div>
      {pl.windows.length ? pl.windows.map(w => <WindowBar key={w.id} w={w} />) : <div className="fr-isl-text is-dim">Limits show once the agent reports them.</div>}
    </div>
  );
}

/** A usage window as a bar: how much is used, and when it resets. */
function WindowBar({ w }: { w: UsageWindow }) {
  const pct = w.used == null ? null : Math.round(w.used * 100);
  return (
    <div className={`fr-isl-win s-${w.status}`} title={w.used == null ? "The agent reports the share only near the limit" : undefined}>
      <span className="fr-isl-win-l">{windowLabel(w)}{w.overage ? " · extra usage" : ""}</span>
      <i><b style={{ width: `${pct ?? (w.status === "limited" ? 100 : 0)}%` }} /></i>
      <span className="fr-isl-win-v">{w.status === "limited" ? "limit" : pct == null ? "ok" : `${pct}%`}</span>
      <em>{w.resetsAt ? resetsIn(w.resetsAt) : ""}</em>
    </div>
  );
}

/** Everything about one agent: where it is, what it costs, what it is doing, its plan, its task and its settings. */
function AgentDetail({ a, d, s, now }: { a: IslandAgent; d: IslandDetail; s?: Session; now: number }) {
  return (
    <>
      <div className="fr-isl-dh">
        <AgentStatusIcon status={ringOf(a.state)} size={13} />
        <b>{a.title}</b>
        <span className={`fr-isl-state s-${a.state}`}>{STATE_TITLE[a.state]}</span>
      </div>
      <div className="fr-isl-facts">
        {[d.project, d.branch, d.model, d.cost, d.steps ? `${d.steps} step${d.steps === 1 ? "" : "s"}` : "", d.failed ? `${d.failed} failed` : "", d.files ? `${d.files} file${d.files === 1 ? "" : "s"}` : "", d.since ? `started ${ago(now, d.since)} ago` : ""].filter(Boolean).map((t, i) => <span key={i} className={String(t).endsWith("failed") ? "is-bad" : undefined}>{t}</span>)}
      </div>
      <LiveNow sessionId={a.id} />
      <AgentPace a={a} s={s} now={now} />
      <div className={`fr-isl-now k-${d.now.kind}`}>
        <div className="fr-isl-label">{{ perm: "Wants to run", ask: "Asks", step: "Now", failed: "What went wrong", reply: "Last said", idle: "Now" }[d.now.kind]}</div>
        <div className={d.now.kind === "perm" || d.now.kind === "failed" ? "fr-isl-code" : "fr-isl-text"}>{d.now.text}</div>
      </div>
      <ContextMeter sessionId={a.id} wide />
      {d.plan && (
        <div className="fr-isl-plan">
          <div className="fr-isl-label">Plan<em>{d.plan.done}/{d.plan.total}</em></div>
          <div className="fr-isl-bar"><i style={{ width: `${Math.round((d.plan.done / d.plan.total) * 100)}%` }} /></div>
          {d.plan.current && <div className="fr-isl-text is-dim">{d.plan.current}</div>}
        </div>
      )}
      {d.task && <div className="fr-isl-task"><div className="fr-isl-label">Asked to</div><div className="fr-isl-text is-dim">{d.task}</div></div>}
      <LastTurn sessionId={a.id} />
      <AgentPerf id={a.id} />
      <Environment sessionId={a.id} />
      {s && (
        <div className="fr-isl-sets">
          <div className="fr-isl-label">Its settings</div>
          <AgentControls session={s} live={a.state === "working"} parts={["settings"]} compact />
        </div>
      )}
    </>
  );
}

/** A working agent's turn against what is usual for it. */
function AgentPace({ a, s, now }: { a: IslandAgent; s?: Session; now: number }) {
  const m = useMetricsStore(st => st.report?.sessions[a.id]), readAt = useMetricsStore(st => st.at);
  if (a.state !== "working" || !m?.live) return null;
  return <LiveTurnDetail live={m.live} pace={m.pace} readAt={readAt} now={now} model={modelName(m.live.model ?? s?.model_name ?? "")} />;
}

/** The agent's figures over every turn it has had. */
function AgentPerf({ id }: { id: string }) {
  return <SessionPerf m={useMetricsStore(st => st.report?.sessions[id])} />;
}

/** How the agent's last turn went, and its recent turns at a glance: how long, how long waiting on the
 *  API, the first token, its model calls, its tokens per model, what was denied. */
function LastTurn({ sessionId }: { sessionId: string }) {
  const turns = useUsageStore(s => s.turns[sessionId]);
  const t = turns?.[turns.length - 1];
  if (!t) return null;
  const avg = turns!.length > 1 ? turns!.reduce((n, x) => n + (x.durationMs ?? 0), 0) / turns!.length : null;
  const facts = [
    t.durationMs != null ? `took ${took(t.durationMs)}` : "",
    t.apiMs != null ? `API ${took(t.apiMs)}` : "",
    t.ttftMs != null ? `first token ${took(t.ttftMs)}` : "",
    t.calls != null ? `${t.calls} model call${t.calls === 1 ? "" : "s"}` : "",
    avg != null ? `avg ${took(avg)} over ${turns!.length}` : "",
  ].filter(Boolean);
  return (
    <div className="fr-isl-turn">
      <div className="fr-isl-label">Last turn{t.isError ? <em className="is-bad">ended with an error</em> : t.stopReason && t.stopReason !== "end_turn" ? <em>{t.stopReason.replace(/_/g, " ")}</em> : null}</div>
      <div className="fr-isl-facts">{facts.map(f => <span key={f}>{f}</span>)}</div>
      {t.models.map(m => (
        <div key={m.model} className="fr-isl-model">
          <b>{modelName(m.model) || m.model}</b>
          <span>{tokens(m.input + m.cacheRead + m.cacheWrite)} in{m.cacheRead ? ` (${tokens(m.cacheRead)} cached)` : ""}</span>
          <span>{tokens(m.output)} out</span>
          {m.webSearches > 0 && <span>{m.webSearches} web search{m.webSearches === 1 ? "" : "es"}</span>}
        </div>
      ))}
      {t.denied.length > 0 && <div className="fr-isl-facts"><span className="is-bad">denied: {[...new Set(t.denied)].join(", ")}</span></div>}
    </div>
  );
}

/** What the session runs with: its CLI, permission mode, MCP servers (a failed one in red), and how
 *  many tools, skills, plugins and sub-agents it has. */
function Environment({ sessionId }: { sessionId: string }) {
  const e = useUsageStore(s => s.env[sessionId]);
  if (!e) return null;
  const bad = e.mcp.filter(m => m.status !== "connected" && m.status !== "pending");
  const facts = [
    e.version ? `CLI ${e.version}` : "",
    e.permissionMode ? `permissions: ${e.permissionMode}` : "",
    e.tools.length ? `${e.tools.length} tools` : "",
    e.skills.length ? `${e.skills.length} skill${e.skills.length === 1 ? "" : "s"}` : "",
    e.plugins.length ? `${e.plugins.length} plugin${e.plugins.length === 1 ? "" : "s"}` : "",
    e.agents.length ? `${e.agents.length} sub-agent${e.agents.length === 1 ? "" : "s"}` : "",
  ].filter(Boolean);
  return (
    <div className="fr-isl-env">
      <div className="fr-isl-label">Runs with{bad.length ? <em className="is-bad">{bad.length} MCP server{bad.length === 1 ? "" : "s"} down</em> : null}</div>
      <div className="fr-isl-facts">{facts.map(f => <span key={f}>{f}</span>)}</div>
      {e.mcp.length > 0 && (
        <div className="fr-isl-mcp">
          {e.mcp.map(m => <span key={m.name} className={m.status === "connected" ? "is-up" : m.status === "pending" ? "" : "is-down"} title={`${m.name}: ${m.status}`}><i />{m.name}</span>)}
        </div>
      )}
    </div>
  );
}

/** One provider account: how it is signed in and billed, its plan and limits (or the money paid), the CLI,
 *  the agents on it, and the tokens its models used in their recent turns. */
function ProviderDetail({ provider, name, au, billing, plan, windows, env, turns, paid, agents, now, onGo }: {
  provider: string; name: string; au: AccountAuth | undefined; billing: string | null; plan: string | null; windows: UsageWindow[];
  env: SessionEnv | undefined; turns: TurnStat[]; paid: number; agents: IslandAgent[]; now: number; onGo: (id: string) => void;
}) {
  const byModel = new Map<string, { input: number; output: number; cacheRead: number; web: number; turns: number }>();
  for (const t of turns) for (const m of t.models) {
    const r = byModel.get(m.model) ?? { input: 0, output: 0, cacheRead: 0, web: 0, turns: 0 };
    r.input += m.input + m.cacheRead + m.cacheWrite; r.output += m.output; r.cacheRead += m.cacheRead; r.web += m.webSearches; r.turns++;
    byModel.set(m.model, r);
  }
  const method = au?.method === "claude.ai" ? "claude.ai login" : au?.method === "chatgpt" ? "ChatGPT login" : au?.method === "api_key" ? "API key" : au?.method ?? null;
  return (
    <>
      <div className="fr-isl-dh"><ProviderLogo tool={provider === "codex" ? "codex-cli" : "claude-code"} size={14} /><b>{name}</b>
        <span className={`fr-isl-state ${au && !au.loggedIn ? "s-failed" : ""}`}>{au ? (au.loggedIn ? "signed in" : "not signed in") : "sign-in not read yet"}</span></div>
      <div className="fr-isl-facts">
        {[method, billing === "subscription" ? `subscription${plan ? ` · ${planName(plan)}` : ""}` : billing === "api" ? "paid per use" : "", au?.org, env?.version ? `CLI ${env.version}` : ""].filter(Boolean).map(f => <span key={f!}>{f}</span>)}
      </div>
      {billing === "subscription" && (
        <div className="fr-isl-plans">
          <div className="fr-isl-label">Plan limits</div>
          {windows.length ? windows.map(w => <WindowBar key={w.id} w={w} />) : <div className="fr-isl-text is-dim">The limits show once an agent on this account reports them, as it runs.</div>}
        </div>
      )}
      {billing === "api" && <div className="fr-isl-now"><div className="fr-isl-label">Paid per use</div><div className="fr-isl-text">${paid.toFixed(2)} across the agents on this key.</div></div>}
      {byModel.size > 0 && (
        <div className="fr-isl-turn">
          <div className="fr-isl-label">Tokens in recent turns<em>{turns.length}</em></div>
          {[...byModel.entries()].sort((a, b) => b[1].input - a[1].input).map(([m, r]) => (
            <div key={m} className="fr-isl-model"><b>{modelName(m) || m}</b><span>{tokens(r.input)} in{r.cacheRead ? ` (${tokens(r.cacheRead)} cached)` : ""}</span><span>{tokens(r.output)} out</span>{r.web > 0 && <span>{r.web} web searches</span>}</div>
          ))}
        </div>
      )}
      <div>
        <div className="fr-isl-label">Agents on it<em>{agents.length}</em></div>
        {agents.length ? agents.map(a => (
          <button key={a.id} type="button" className="fr-isl-mini" onClick={() => onGo(a.id)}>
            <i className="fr-isl-ic"><AgentStatusIcon status={ringOf(a.state)} size={11} /></i><b>{a.title}</b><span className="fr-isl-mini-sub">{a.sub}</span>{a.at ? <em>{ago(now, a.at)}</em> : null}
          </button>
        )) : <div className="fr-isl-text is-dim">None right now</div>}
      </div>
    </>
  );
}

/** What the agent is going through right now, when it is something (a retry, compacting, a model switch). */
function LiveNow({ sessionId }: { sessionId: string }) {
  const l = useUsageStore(s => s.live[sessionId]);
  if (!l) return null;
  return <div className={`fr-isl-livenow t-${l.tone}`}><div className="fr-isl-label">Right now</div><div className="fr-isl-text">{l.text}</div></div>;
}

/** A project: its agents, and the pull request of the branch its checkout is on. */
function ProjectDetail({ pr, now, onGo }: { pr: Project; now: number; onGo: (id: string) => void }) {
  const status = usePRStatus(pr.path || null);
  const branches = [...new Set(pr.sessions.map(s => s.worktree_branch).filter((b): b is string => !!b))];
  return (
    <>
      <div className="fr-isl-dh"><FolderGit2 size={13} /><b>{pr.name}</b></div>
      {pr.path && <div className="fr-isl-facts"><span>{pr.path}</span></div>}
      {status && (
        <div className="fr-isl-now">
          <div className="fr-isl-label">Pull request<em>#{status.number}</em></div>
          <div className="fr-isl-text">{status.isDraft ? "Draft · " : ""}{status.state.toLowerCase()} · {status.headRefName} → {status.baseRefName}</div>
          <div className="fr-isl-facts" style={{ marginTop: 4 }}>
            {status.checks.total > 0 && <span className={status.checks.failing ? "is-bad" : undefined}>checks {status.checks.passing}/{status.checks.total}{status.checks.failing ? ` · ${status.checks.failing} failing` : ""}{status.checks.pending ? ` · ${status.checks.pending} running` : ""}</span>}
            {status.mergeable === "CONFLICTING" && <span className="is-bad">conflicts</span>}
            {status.commentsCount > 0 && <span>{status.commentsCount} comments</span>}
          </div>
        </div>
      )}
      <div>
        <div className="fr-isl-label">Its agents<em>{pr.agents.length}</em></div>
        {pr.agents.map(a => (
          <button key={a.id} type="button" className="fr-isl-mini" onClick={() => onGo(a.id)}>
            <i className="fr-isl-ic"><AgentStatusIcon status={ringOf(a.state)} size={11} /></i><b>{a.title}</b><span className="fr-isl-mini-sub">{a.sub}</span>{a.at ? <em>{ago(now, a.at)}</em> : null}
          </button>
        ))}
      </div>
      {branches.length > 0 && <div><div className="fr-isl-label">Branches<em>{branches.length}</em></div><div className="fr-isl-facts">{branches.map(b => <span key={b}>{b}</span>)}</div></div>}
    </>
  );
}

/** A setting: what it does, and its choices with the current one marked (the buttons below set it). */
function SettingDetail({ title, text, options }: { title: string; text: string; options?: { label: string; hint?: string; on: boolean }[] }) {
  return (
    <>
      <div className="fr-isl-dh"><Settings2 size={13} /><b>{title}</b></div>
      <div className="fr-isl-text">{text}</div>
      {options && (
        <div className="fr-isl-opts">
          {options.map(o => <div key={o.label} className={o.on ? "is-on" : undefined}><i />{o.label}{o.hint && <span>{o.hint}</span>}</div>)}
        </div>
      )}
    </>
  );
}
