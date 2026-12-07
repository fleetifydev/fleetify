/**
 * The Tasks pane, as Claude's "Background tasks": everything the session has
 * going on beside the chat, in two groups, Running and Finished.
 *
 *  - sub-agents the agent handed work to (with their tokens, tool uses, result),
 *  - commands the agent left running (`run_in_background`), with their live output,
 *  - dev servers the terminal or the agent started, up while their port answers.
 *
 * Each is a quiet card: a title, a dim line under it, the time on the right and,
 * while it runs, a stop square. A card folds open to its command and output, its
 * result, or its address.
 */
import { Collapse } from "@/components/ui/collapse";
import { useState, useEffect, useMemo, useRef, useContext, useCallback } from "react";
import { createPortal } from "react-dom";
import { ChevronRight, ListChecks, Trash2, Globe, ArrowUpRight } from "lucide-react";
import { create } from "zustand";
import { useAppStore } from "@/stores/app-store";
import { formatTokens } from "@/lib/format";
import { useChatStore, selectSession, type SubagentTask } from "@/stores/chat-store";
import { wsManager } from "@/services/ws-manager";
import { useDevServers, type DevServer } from "@/lib/dev-servers";
import { openInBrowser } from "@/lib/browser-open";
import { useIsInPane } from "@/components/chat/pane-session-context";
import { PaneHeader, PaneEmpty, PaneSlotContext, PaneBtn } from "./pane-kit";
import { showWorkspaceTab } from "./active-tab";
import { apiOpenPorts, apiTaskOutput, type TaskOutput } from "./fs-api";

type State = "running" | "done" | "failed" | "stopped" | "ended";

interface Item {
  key: string;
  kind: "agent" | "command" | "server";
  title: string;
  sub: string;
  state: State;
  startedAt: number | null;
  endedAt: number | null;
  /** a duration the agent reported, preferred over the clock */
  durationMs: number;
  task?: SubagentTask;
  command?: string;
  outputFile?: string | null;
  /** what the agent's tool call printed, when there is no output file to read */
  output?: string;
  server?: DevServer;
}

/* Finished cards the user cleared, per session: history the messages would bring back. */
const useDismissed = create<{ bySession: Record<string, string[]>; add: (sid: string, keys: string[]) => void }>((set) => ({
  bySession: {},
  add: (sid, keys) => set(s => ({ bySession: { ...s.bySession, [sid]: [...(s.bySession[sid] ?? []), ...keys] } })),
}));

/* When each dev server was first seen up, for as long as the app runs. */
const useServerSince = create<{ byUrl: Record<string, number> }>(() => ({ byUrl: {} }));
const EMPTY_PORTS = new Set<number>();

const OUTPUT_FILE = /Output is being written to:\s*(\S+?\.output)\b/;
const SHELL_TOOL = /^(bash|shell|run_shell_command|execute|exec_command)$/i;

function portOf(url: string): number | null {
  try {
    const u = new URL(url);
    return Number(u.port || (u.protocol === "https:" ? 443 : 80)) || null;
  } catch { return null; }
}
const hostOf = (url: string) => url.replace(/^https?:\/\//, "").replace(/\/$/, "");

/** "48s", "12m 05s", "20h 21m 01s", "1d 18h 39m" */
export function fmtElapsed(ms: number): string {
  if (!(ms > 0)) return "";
  const t = Math.floor(ms / 1000);
  const d = Math.floor(t / 86400), h = Math.floor((t % 86400) / 3600), m = Math.floor((t % 3600) / 60), s = t % 60;
  const p = (n: number) => String(n).padStart(2, "0");
  if (d > 0) return `${d}d ${h}h ${m}m`;
  if (h > 0) return `${h}h ${p(m)}m ${p(s)}s`;
  if (m > 0) return `${m}m ${p(s)}s`;
  return `${s}s`;
}

/** Which of these ports answer, asked every 4 s; null until the first answer. */
function useOpenPorts(ports: number[]): Set<number> | null {
  const [open, setOpen] = useState<Set<number> | null>(null);
  const key = ports.join(",");
  useEffect(() => {
    if (!key) return;
    let dead = false;
    const list = key.split(",").map(Number);
    const tick = async () => {
      const r = await apiOpenPorts(list);
      if (!dead && r) setOpen(new Set(r));
    };
    void tick();
    const iv = window.setInterval(tick, 4000);
    return () => { dead = true; window.clearInterval(iv); };
  }, [key]);
  return key ? open : EMPTY_PORTS;
}

export function TaskCardsWorkspace({ sessionId }: { sessionId: string | null }) {
  const session = useChatStore(selectSession(sessionId));
  const setSelected = useChatStore(s => s.setSelectedSubagentTask);
  const clearFinished = useChatStore(s => s.clearFinishedSubagents);
  const addView = useAppStore(s => s.addWorkspaceView);
  const servers = useDevServers(sessionId);
  const dismissed = useDismissed(s => (sessionId ? s.bySession[sessionId] : undefined));
  const dismiss = useDismissed(s => s.add);
  const slot = useContext(PaneSlotContext);
  const inPane = useIsInPane();
  const { subagentTasks, messages, selectedSubagentTaskId } = session;

  const ports = useMemo(() => [...new Set(servers.map(s => portOf(s.url)).filter((p): p is number => !!p))].sort((a, b) => a - b), [servers]);
  const open = useOpenPorts(ports);
  const since = useServerSince(s => s.byUrl);
  // note when each server came up, and forget the ones that went down
  useEffect(() => {
    if (open == null) return;
    const cur = useServerSince.getState().byUrl;
    const next: Record<string, number> = {};
    for (const s of servers) {
      const k = s.url.replace(/\/$/, "");
      const port = portOf(s.url);
      if (port && open.has(port)) next[k] = cur[k] ?? Date.now();
    }
    const same = Object.keys(next).length === Object.keys(cur).length && Object.keys(next).every(k => cur[k] === next[k]);
    if (!same) useServerSince.setState({ byUrl: next });
  }, [open, servers]);

  // what the agent's shell calls asked and printed, by tool call
  const calls = useMemo(() => {
    const byId = new Map<string, { command: string; background: boolean; at: number | null; output?: string; isError?: boolean }>();
    for (const m of messages ?? []) {
      if (!Array.isArray(m.content)) continue;
      const at = m.timestamp ? Date.parse(m.timestamp) : NaN;
      for (const raw of m.content) {
        const b = raw as { type: string; tool_id?: string; tool_name?: string; input?: Record<string, unknown>; output?: string; is_error?: boolean };
        if (b.type === "tool_use" && b.tool_id && typeof b.input?.command === "string" && SHELL_TOOL.test(b.tool_name ?? "")) {
          byId.set(b.tool_id, { command: b.input.command, background: b.input.run_in_background === true, at: Number.isFinite(at) ? at : null });
        } else if (b.type === "tool_result" && b.tool_id) {
          const c = byId.get(b.tool_id);
          if (c) { c.output = typeof b.output === "string" ? b.output : ""; c.isError = !!b.is_error; }
        }
      }
    }
    return byId;
  }, [messages]);

  const items = useMemo<Item[]>(() => {
    const out: Item[] = [];
    const covered = new Set<string>();
    for (const t of Object.values(subagentTasks)) {
      if (t.toolUseId) covered.add(t.toolUseId);
      const state: State = t.status === "running" ? "running" : t.status === "completed" ? "done" : t.status;
      if (t.kind === "local_bash") {
        const c = t.toolUseId ? calls.get(t.toolUseId) : undefined;
        out.push({
          key: `t:${t.id}`, kind: "command", title: t.description || c?.command.split("\n")[0] || "Command",
          sub: "Background command", state, startedAt: t.startedAt, endedAt: t.endedAt, durationMs: 0, task: t,
          command: c?.command ?? t.description, outputFile: c?.output ? OUTPUT_FILE.exec(c.output)?.[1] ?? null : null,
          output: t.summary && t.summary !== t.description ? t.summary : undefined,
        });
      } else {
        const bits = [t.taskType || (t.kind === "local_workflow" ? "Workflow" : "Agent")];
        if (t.totalTokens > 0) bits.push(`${formatTokens(t.totalTokens, { millions: false })} tokens`);
        if (t.toolUses > 0) bits.push(`${t.toolUses} ${t.toolUses === 1 ? "tool use" : "tool uses"}`);
        out.push({
          key: `t:${t.id}`, kind: "agent", title: t.description || "Agent", sub: bits.join(" · "),
          state, startedAt: t.startedAt, endedAt: t.endedAt, durationMs: t.durationMs, task: t,
        });
      }
    }
    // commands the agent left running in turns this window did not watch: they ended with their turn
    for (const [id, c] of calls) {
      if (!c.background || covered.has(id)) continue;
      out.push({
        key: `c:${id}`, kind: "command", title: c.command.trim().split("\n")[0] || "Command", sub: "Background command",
        state: c.isError ? "failed" : "ended", startedAt: c.at, endedAt: null, durationMs: 0,
        command: c.command, outputFile: c.output ? OUTPUT_FILE.exec(c.output)?.[1] ?? null : null,
      });
    }
    for (const s of servers) {
      const port = portOf(s.url);
      const up = open == null ? true : !!port && open.has(port);
      const k = s.url.replace(/\/$/, "");
      out.push({
        key: `s:${k}`, kind: "server", title: s.label, sub: hostOf(s.url), state: up ? "running" : "stopped",
        startedAt: up ? since[k] ?? null : null, endedAt: null, durationMs: 0, server: s,
      });
    }
    const gone = new Set(dismissed ?? []);
    return out.filter(i => i.state === "running" || !gone.has(i.key));
  }, [subagentTasks, calls, servers, open, since, dismissed]);

  const running = useMemo(() => items.filter(i => i.state === "running")
    .sort((a, b) => (a.kind === "server" ? 0 : 1) - (b.kind === "server" ? 0 : 1) || (b.startedAt ?? 0) - (a.startedAt ?? 0)), [items]);
  const finished = useMemo(() => items.filter(i => i.state !== "running")
    .sort((a, b) => (b.endedAt ?? b.startedAt ?? 0) - (a.endedAt ?? a.startedAt ?? 0)), [items]);

  // the clock the running cards count with
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running.length) return;
    const iv = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(iv);
  }, [running.length]);

  const [finishedOpen, setFinishedOpen] = useState(true);
  const [shown, setShown] = useState(40);

  const clear = useCallback(() => {
    if (!sessionId) return;
    clearFinished(sessionId);
    // a background command's task goes, and with it the card its tool call would bring back as "ended"
    dismiss(sessionId, finished.flatMap(i => (i.kind === "command" && i.task?.toolUseId ? [i.key, `c:${i.task.toolUseId}`] : [i.key])));
  }, [sessionId, clearFinished, dismiss, finished]);

  const openAgent = (taskId: string) => {
    if (!sessionId) return;
    setSelected(sessionId, taskId);
    try { addView("process"); } catch { /* hydrating */ }
  };
  const openServer = (url: string) => {
    openInBrowser(url);
    try { addView("browser"); } catch { /* hydrating */ }
    showWorkspaceTab(inPane && sessionId ? sessionId : "main", "browser");
  };
  const stopTurn = sessionId ? () => wsManager.abort(sessionId) : undefined;

  const empty = !running.length && !finished.length;
  const clearBtn = finished.length > 0 && (
    <button type="button" className="chat-head-btn" title="Clear finished" aria-label="Clear finished" onClick={clear} onMouseDown={e => e.preventDefault()}>
      <Trash2 size={15} strokeWidth={1.75} />
    </button>
  );

  const card = (i: Item) => (
    <TaskCard key={i.key} item={i} now={now}
      selected={!!i.task && i.kind === "agent" && i.task.id === selectedSubagentTaskId}
      onStop={i.state === "running" && i.kind !== "server" ? stopTurn : undefined}
      onOpenAgent={i.task && i.kind === "agent" ? () => openAgent(i.task!.id) : undefined}
      onOpenServer={i.server ? () => openServer(i.server!.url) : undefined} />
  );

  return (
    <div className="pk-tm-pane bt">
      {slot && clearBtn && createPortal(clearBtn, slot)}
      {!slot && (
        <PaneHeader title="Tasks" note={running.length ? `${running.length} running` : undefined} view="tasks">
          {finished.length > 0 && <PaneBtn title="Clear finished" onClick={clear}><Trash2 size={14} /></PaneBtn>}
        </PaneHeader>
      )}
      <div className="pk-tm-body scroll-subtle">
        {empty ? (
          <PaneEmpty
            icon={<ListChecks size={18} />}
            title="No background tasks"
            text="Sub-agents, commands the agent leaves running and your dev servers show up here while they work."
          />
        ) : (
          <div className="bt-list">
            {running.length > 0 && (
              <>
                <div className="bt-cap">Running <span>{running.length}</span></div>
                {running.map(card)}
              </>
            )}
            {finished.length > 0 && (
              <>
                <button type="button" className={`bt-cap is-btn${finishedOpen ? " is-open" : ""}`} aria-expanded={finishedOpen}
                  onClick={() => setFinishedOpen(o => !o)} onMouseDown={e => e.preventDefault()}>
                  <ChevronRight size={13} className="bt-cap__chev" />Finished <span>{finished.length}</span>
                </button>
                {finishedOpen && finished.slice(0, shown).map(card)}
                {finishedOpen && finished.length > shown && (
                  <button type="button" className="bt-more" onClick={() => setShown(n => n + 40)}>Show {Math.min(40, finished.length - shown)} more</button>
                )}
              </>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

function TaskCard({ item: i, now, selected, onStop, onOpenAgent, onOpenServer }: {
  item: Item;
  now: number;
  selected: boolean;
  onStop?: () => void;
  onOpenAgent?: () => void;
  onOpenServer?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const running = i.state === "running";
  const elapsed = running
    ? (i.startedAt ? Math.max(i.durationMs, now - i.startedAt) : 0)
    : i.durationMs || (i.startedAt && i.endedAt ? i.endedAt - i.startedAt : 0);
  const stateWord = i.state === "failed" ? "Failed" : i.state === "stopped" ? (i.kind === "server" ? "Not running" : "Stopped") : null;

  // a running sub-agent's line: what it is doing now
  const live = (() => {
    if (!running || i.kind !== "agent" || !i.task) return null;
    const active = Object.values(i.task.activeToolCalls ?? {})[0];
    if (active) { const peek = peekToolInput(active.name, active.input); if (peek) return peek; }
    return i.task.lastToolName ? `Running ${i.task.lastToolName}` : null;
  })();

  const toggle = () => setOpen(o => !o);
  return (
    <div className={`bt-card${open ? " is-open" : ""}${selected ? " is-on" : ""}`}>
      <div role="button" tabIndex={0} className="bt-card__head" aria-expanded={open} onClick={toggle}
        onKeyDown={e => { if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); toggle(); } }}>
        <ChevronRight size={13} className="bt-card__chev" />
        <span className="bt-card__text">
          <span className="bt-card__title" title={i.title}>{i.title}</span>
          {(i.sub || stateWord || live) && (
            <span className="bt-card__sub">
              {stateWord && <span className={`bt-state${i.state === "failed" ? " is-fail" : ""}`}>{stateWord}</span>}
              {stateWord && (i.sub || live) && <span className="bt-sep">·</span>}
              <span className={live ? "pk-mono" : ""}>{live ?? i.sub}</span>
            </span>
          )}
        </span>
        {elapsed > 0 && <span className="bt-card__time">{fmtElapsed(elapsed)}</span>}
        {onStop && (
          <button type="button" className="bt-stop" title="Stop — ends the agent's turn" aria-label="Stop"
            onClick={e => { e.stopPropagation(); onStop(); }} onKeyDown={e => e.stopPropagation()} onMouseDown={e => e.preventDefault()}>
            <span />
          </button>
        )}
      </div>
      <Collapse open={open}>
        <div className="bt-card__body">
          {i.kind === "command" && <CommandDetail item={i} live={running && open} />}
          {i.kind === "agent" && i.task && <AgentDetail task={i.task} onOpen={onOpenAgent} />}
          {i.kind === "server" && i.server && (
            <div className="bt-detail">
              <div className="bt-kv"><Globe size={12} /><span className="pk-mono">{i.server.url}</span></div>
              {i.server.cwd && <div className="bt-kv bt-dim">{i.server.cwd.replace(/^\/Users\/[^/]+/, "~")}</div>}
              {onOpenServer && (
                <button type="button" className="bt-link" onClick={onOpenServer}>Open in Browser <ArrowUpRight size={12} /></button>
              )}
            </div>
          )}
        </div>
      </Collapse>
    </div>
  );
}

// eslint-disable-next-line no-control-regex
const ANSI = /\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\r(?!\n)/g;

/** A command and what it printed: its output file's tail, followed while it runs. */
function CommandDetail({ item, live }: { item: Item; live: boolean }) {
  const [out, setOut] = useState<TaskOutput | null | undefined>(undefined);
  const pre = useRef<HTMLPreElement>(null);
  const stick = useRef(true);
  const file = item.outputFile;
  useEffect(() => {
    if (!file) return;
    let dead = false;
    const read = async () => { const r = await apiTaskOutput(file); if (!dead) setOut(r); };
    void read();
    if (!live) return () => { dead = true; };
    const iv = window.setInterval(read, 1500);
    return () => { dead = true; window.clearInterval(iv); };
  }, [file, live]);
  const got = file ? out : null;
  const text = (got?.text ?? item.output ?? "").replace(ANSI, "").replace(/\s+$/, "");
  useEffect(() => {
    const el = pre.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [text]);
  return (
    <div className="bt-detail">
      {item.command && <pre className="bt-cmd"><span className="bt-cmd__ps">$</span>{item.command.trim()}</pre>}
      <div className="bt-rule" />
      {text ? (
        <pre ref={pre} className="bt-out" onScroll={e => { const el = e.currentTarget; stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24; }}>
          {got?.truncated && <span className="bt-dim">…{"\n"}</span>}{text}
        </pre>
      ) : (
        <div className="bt-dim bt-pad">{got === undefined ? "Reading output…" : item.state === "running" ? "No output yet" : "No output"}</div>
      )}
    </div>
  );
}

/** A sub-agent's result, and the way to its transcript. */
function AgentDetail({ task, onOpen }: { task: SubagentTask; onOpen?: () => void }) {
  const result = task.status !== "running" && task.summary ? task.summary.trim() : "";
  return (
    <div className="bt-detail">
      {result ? <div className="bt-result">{result}</div>
        : <div className="bt-dim bt-pad">{task.status === "running" ? "Working…" : "No result"}</div>}
      {onOpen && <button type="button" className="bt-link" onClick={onOpen}>View transcript <ArrowUpRight size={12} /></button>}
    </div>
  );
}

/* Best-effort "what is this tool doing right now": the command, the file, the pattern. */
function peekToolInput(name: string, input: Record<string, unknown>): string | null {
  const lower = name.toLowerCase();
  if (lower === "bash" || lower === "shell") {
    const cmd = String(input.command ?? "").trim();
    if (cmd) return cmd.split("\n")[0]?.slice(0, 120) ?? null;
  }
  if (lower === "edit" || lower === "write" || lower === "multiedit" || lower === "read") {
    const path = String(input.file_path ?? input.path ?? "").trim();
    if (path) return path.split("/").filter(Boolean).slice(-2).join("/") || path;
  }
  if (lower === "grep" || lower === "glob") {
    const pat = String(input.pattern ?? input.query ?? "").trim();
    if (pat) return pat;
  }
  if (lower === "webfetch" || lower === "websearch") {
    const url = String(input.url ?? input.query ?? "").trim();
    if (url) return url;
  }
  for (const v of Object.values(input)) {
    if (typeof v === "string" && v.trim()) return v.trim().slice(0, 120);
  }
  return null;
}
