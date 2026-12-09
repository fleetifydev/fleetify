/**
 * The agent's presence in the composer: the Fleetify mark, alive. Its three
 * bars breathe while it waits, stir with each key you press, run in a wave
 * while it thinks and faster while it works, warm to amber when it needs
 * you and settle green when it is done. It speaks through the message
 * field's placeholder. Clicking it opens who it is and how it runs.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useChatStore } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { stepIcon, stepIconEl } from "./message/tool-rows";
import { rowSummary, rowParts, fmtDuration, fmtTokens } from "./message/tool-format";

export type PresenceState = "idle" | "listen" | "think" | "work" | "ask" | "done";

export function Presence({ state, pulse, open, onClick, label }: {
  state: PresenceState;
  /** Bumps on every key the user presses: one small stir per change. */
  pulse: number;
  open: boolean;
  onClick: () => void;
  label: string;
}) {
  const [stir, setStir] = useState(false);
  const first = useRef(true);
  useEffect(() => {
    if (first.current) { first.current = false; return; }
    setStir(true);
    const t = window.setTimeout(() => setStir(false), 140);
    return () => window.clearTimeout(t);
  }, [pulse]);
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      onMouseDown={(e) => e.preventDefault()}
      onClick={onClick}
      className={`cz-presence is-${state}${stir ? " is-stir" : ""}${open ? " is-open" : ""}`}
    >
      {/* The Fleetify mark itself, its three bars alive. */}
      <svg className="cz-presence__mark" viewBox="0 0 24 24" width="18" height="18" aria-hidden>
        <rect className="cz-pb cz-pb--1" x="3" y="4" width="18" height="3" rx="1.5" />
        <rect className="cz-pb cz-pb--2" x="3" y="10.5" width="11" height="3" rx="1.5" />
        <rect className="cz-pb cz-pb--3" x="3" y="17" width="7" height="3" rx="1.5" />
      </svg>
    </button>
  );
}

/* ── The presence card ──
   What opens from the mark: the agent itself rather than its settings. What
   it is doing now, what it has done in this session (messages, files it
   changed, commands it ran, how long you've been at it), its last few steps,
   and a few things to ask it next. The settings live on the identity line. */
const EDITS = /^(edit|multiedit|write|notebookedit|apply_patch|str_replace_editor|create_file)$/i;
const SHELL = /^(bash|shell|powershell|exec_command)$/i;

function since(iso: string | undefined, now: number): string | null {
  if (!iso) return null;
  const m = Math.max(0, Math.round((now - Date.parse(iso)) / 60000));
  if (!Number.isFinite(m)) return null;
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  return h < 24 ? `${h}h ${m % 60}m` : `${Math.floor(h / 24)}d`;
}

export function PresenceCard({ sessionId, state, status, who, where, ctxPct, totals, onAsk, onClose }: {
  /** The session's token totals, as the chat counts them. */
  totals?: { inputTotal: number; outputTotal: number; cacheReadTotal: number; turns: number };
  /** How full this chat's context window is, 0–100 (null when unknown). */
  ctxPct?: number | null;
  sessionId: string | null;
  state: PresenceState;
  /** Its sentence right now (the same one the field shows). */
  status: string;
  who: string;
  where: string | null;
  /** Put a request in the message box. */
  onAsk: (text: string) => void;
  onClose: () => void;
}) {
  const messages = useChatStore((s) => (sessionId ? s.sessions[sessionId]?.messages : undefined));
  const startedAt = useAppStore((s) => (sessionId ? s.sessions.find((x) => x.id === sessionId)?.created_at : undefined));
  const [now] = useState(() => Date.now());
  const sum = useMemo(() => {
    const changed = new Map<string, number>();
    const touched = new Map<string, number>();
    let prompts = 0, replies = 0, steps = 0, commands = 0, tests = 0, failed = 0, subagents = 0;
    let add = 0, del = 0, workMs = 0, thinkMs = 0, outTok = 0, cacheTok = 0, longest = 0;
    const recent: Array<{ name: string; kind?: string; input: Record<string, unknown> }> = [];
    for (const m of messages ?? []) {
      if (m.role === "user") { prompts++; continue; }
      if (m.role !== "assistant") continue;
      replies++;
      const mm = m as { duration_ms?: number; usage?: { output_tokens?: number; cache_read_tokens?: number } };
      if (mm.duration_ms) { workMs += mm.duration_ms; longest = Math.max(longest, mm.duration_ms); }
      outTok += mm.usage?.output_tokens ?? 0;
      cacheTok = Math.max(cacheTok, mm.usage?.cache_read_tokens ?? 0);
      for (const b of m.content) {
        if (b.type === "thinking") { thinkMs += (b as { duration_ms?: number }).duration_ms ?? 0; continue; }
        if (b.type === "tool_result") { if ((b as { is_error?: boolean }).is_error) failed++; continue; }
        if (b.type !== "tool_use") continue;
        const t = b as { tool_id?: string; tool_name?: string; name?: string; tool_kind?: string; input?: Record<string, unknown> };
        const name = t.tool_name || t.name || "";
        const input = t.input ?? {};
        steps++;
        const file = typeof input.file_path === "string" ? input.file_path : typeof input.path === "string" ? input.path : null;
        const short = file ? file.split(/[\\/]/).pop()! : null;
        if (short) touched.set(short, (touched.get(short) ?? 0) + 1);
        if (EDITS.test(name) && short) {
          changed.set(short, (changed.get(short) ?? 0) + 1);
          const rp = rowParts(name, input);
          add += Number(rp.add ?? 0) || 0;
          del += Number(rp.del ?? 0) || 0;
        }
        if (SHELL.test(name)) {
          commands++;
          if (/\btest|jest|vitest|pytest|cargo test/i.test(String(input.command ?? ""))) tests++;
        }
        if (/^(task|agent|dispatch_to_agent)$/i.test(name)) subagents++;
        recent.push({ name, kind: t.tool_kind, input });
      }
    }
    // Working time from the messages' own clock: from each prompt to the last
    // reply before the next one (the replies' duration fields are often absent).
    let span = 0, longestSpan = 0, start: number | null = null, lastReply: number | null = null;
    const close = () => { if (start != null && lastReply != null && lastReply > start) { const d = lastReply - start; span += d; longestSpan = Math.max(longestSpan, d); } };
    for (const m of messages ?? []) {
      const t = Date.parse((m as { timestamp?: string }).timestamp || "");
      if (!Number.isFinite(t)) continue;
      if (m.role === "user") { close(); start = t; lastReply = null; }
      else if (m.role === "assistant") lastReply = t;
    }
    close();
    if (span > workMs) workMs = span;
    if (longestSpan > longest) longest = longestSpan;
    const top = [...touched.entries()].sort((a, b) => b[1] - a[1]).slice(0, 3);
    return {
      prompts, replies, steps, commands, tests, failed, subagents, add, del, workMs, thinkMs, outTok, cacheTok, longest,
      files: changed.size, top, recent: recent.slice(-3).reverse(),
    };
  }, [messages]);
  const together = since(startedAt, now);

  // ── You and Fleetify, across every chat ──
  // Days you worked (a session made or opened that day, a prompt sent that
  // day), the run of days up to today, a 14-day strip, and this week's tally.
  const allSessions = useAppStore((s) => s.sessions);
  const allChats = useChatStore((s) => s.sessions);
  const life = useMemo(() => {
    const day = (t: number) => { const d = new Date(t); return `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`; };
    const hits = new Map<string, number>();
    const bump = (iso: string | null | undefined, w = 1) => { if (!iso) return; const t = Date.parse(iso); if (Number.isFinite(t)) hits.set(day(t), (hits.get(day(t)) ?? 0) + w); };
    const weekAgo = now - 7 * 86400000;
    let weekSessions = 0, weekPrompts = 0;
    const weekProjects = new Set<string>();
    for (const x of allSessions) {
      bump(x.created_at); bump(x.last_accessed);
      const last = Math.max(Date.parse(x.created_at || "") || 0, Date.parse(x.last_accessed || "") || 0);
      if (last >= weekAgo) { weekSessions++; if (x.project_path) weekProjects.add(x.project_path); }
    }
    for (const c of Object.values(allChats)) {
      for (const m of c?.messages ?? []) {
        if (m.role !== "user") continue;
        bump(m.timestamp, 1);
        const t = Date.parse(m.timestamp || "");
        if (Number.isFinite(t) && t >= weekAgo) weekPrompts++;
      }
    }
    let streak = 0;
    for (let k = 0; k < 365; k++) {
      const has = hits.has(day(now - k * 86400000));
      if (has) streak++;
      else if (k === 0) continue; // today may not have started yet
      else break;
    }
    const strip = Array.from({ length: 14 }, (_, k) => hits.get(day(now - (13 - k) * 86400000)) ?? 0);
    const peak = Math.max(1, ...strip);
    return { streak, strip: strip.map((n) => (n === 0 ? 0 : Math.min(4, Math.ceil((n / peak) * 4)))), weekSessions, weekPrompts, weekProjects: weekProjects.size, total: allSessions.length };
  }, [allSessions, allChats, now]);

  const rootRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      const t = e.target as Element | null;
      if (t?.closest?.(".cz-presence")) return;
      if (!rootRef.current?.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { claimEscape(e); onClose(); } };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey);
    return () => { document.removeEventListener("mousedown", onDown, true); document.removeEventListener("keydown", onKey); };
  }, [onClose]);

  const avg = sum.prompts > 0 && sum.workMs > 0 ? sum.workMs / sum.prompts : 0;
  const tokIn = totals?.inputTotal ?? 0, tokOut = totals?.outputTotal || sum.outTok;
  const tilesAll: Array<{ label: string; value: string; sub?: string; tone?: "bad"; show: boolean }> = [
    { label: "Prompts", value: String(sum.prompts), sub: sum.replies ? `${sum.replies} replies` : undefined, show: true },
    { label: "Steps", value: String(sum.steps), sub: sum.failed ? `${sum.failed} failed` : sum.steps ? "none failed" : undefined, tone: sum.failed ? "bad" : undefined, show: true },
    { label: "Files changed", value: String(sum.files), sub: sum.add || sum.del ? `+${sum.add} −${sum.del}` : undefined, show: true },
    { label: "Commands", value: String(sum.commands), sub: sum.tests ? `${sum.tests} test run${sum.tests === 1 ? "" : "s"}` : undefined, show: sum.commands > 0 },
    { label: "Working time", value: fmtDuration(sum.workMs), sub: avg >= 1000 ? `~${fmtDuration(avg)} each` : undefined, show: sum.workMs >= 1000 },
    { label: "Longest turn", value: fmtDuration(sum.longest), sub: sum.thinkMs ? `${fmtDuration(sum.thinkMs)} thinking` : undefined, show: sum.longest >= 1000 },
    { label: "Tokens", value: fmtTokens(tokIn + tokOut), sub: tokOut ? `${fmtTokens(tokOut)} written` : undefined, show: tokIn + tokOut > 0 },
    { label: "Context", value: `${ctxPct}%`, sub: sum.cacheTok ? `${fmtTokens(sum.cacheTok)} cached` : undefined, show: ctxPct != null && ctxPct > 0 },
    { label: "Together", value: together ?? "", sub: sum.subagents ? `${sum.subagents} sub-agent${sum.subagents === 1 ? "" : "s"}` : undefined, show: !!together },
  ];
  const tiles = tilesAll.filter((t) => t.show);
  // One friendly line about the run you're on.
  const milestone = life.streak >= 2
    ? `${life.streak} days in a row with Fleetify`
    : sum.prompts >= 10 ? `${sum.prompts} prompts in this chat`
    : life.total > 1 ? `${life.total} sessions since you started` : "Your first session together";
  const ideas = sum.prompts === 0
    ? ["Look around this project and tell me what it does", "Find something worth fixing", "What can you do here?"]
    : ["Continue where we left off", "What did we change so far?", sum.files ? "Review what you changed" : "What should we do next?"];

  return (
    <div ref={rootRef} className="cz-pcard" role="dialog" aria-label="The agent">
      <div className="cz-pcard__head">
        <span className={`cz-pcard__mark cz-presence is-${state}`} aria-hidden>
          <svg className="cz-presence__mark" viewBox="0 0 24 24" width="22" height="22">
            <rect className="cz-pb cz-pb--1" x="3" y="4" width="18" height="3" rx="1.5" />
            <rect className="cz-pb cz-pb--2" x="3" y="10.5" width="11" height="3" rx="1.5" />
            <rect className="cz-pb cz-pb--3" x="3" y="17" width="7" height="3" rx="1.5" />
          </svg>
        </span>
        <div className="cz-pcard__id">
          <div className="cz-pcard__who">{who}</div>
          <div className="cz-pcard__status">{status}</div>
        </div>
      </div>
      <div className="cz-pcard__sec cz-pcard__you">
        <div className="cz-pcard__mile"><span className="cz-pcard__flame" aria-hidden />{milestone}</div>
        <div className="cz-pcard__strip" aria-label="Your last 14 days">
          {life.strip.map((lv, k) => <i key={k} className={`lv${lv}${k === 13 ? " is-today" : ""}`} style={{ animationDelay: `${k * 18}ms` }} />)}
        </div>
        <div className="cz-pcard__week">
          This week: <b>{life.weekSessions}</b> session{life.weekSessions === 1 ? "" : "s"}
          {life.weekProjects > 0 && <> in <b>{life.weekProjects}</b> project{life.weekProjects === 1 ? "" : "s"}</>}
          {life.weekPrompts > 0 && <> · <b>{life.weekPrompts}</b> prompts</>}
        </div>
      </div>
      <div className="cz-pcard__sec">
        <div className="cz-pcard__label">This session{where ? ` · ${where}` : ""}</div>
        <div className="cz-pcard__grid">
          {tiles.map((t, i) => (
            <div key={t.label} className="cz-pcard__tile" style={{ animationDelay: `${40 + i * 25}ms` }}>
              <div className="cz-pcard__tlabel">{t.label}</div>
              <div className="cz-pcard__tval">{t.value}</div>
              {t.sub && <div className={`cz-pcard__tsub${t.tone === "bad" ? " is-bad" : ""}`}>{t.sub}</div>}
            </div>
          ))}
        </div>
      </div>
      {sum.top.length > 0 && (
        <div className="cz-pcard__sec">
          <div className="cz-pcard__label">Most touched</div>
          {sum.top.map(([f, n]) => (
            <div key={f} className="cz-pcard__row"><span>{f}</span><em>{n}×</em></div>
          ))}
        </div>
      )}
      {sum.recent.length > 0 && (
        <div className="cz-pcard__sec">
          <div className="cz-pcard__label">Lately</div>
          {sum.recent.map((r, i) => (
            <div key={i} className="cz-pcard__step" style={{ animationDelay: `${60 + i * 45}ms` }}>
              {stepIconEl(stepIcon(r.name, r.kind, r.input), 13)}
              <span>{rowSummary(r.name, r.input)}</span>
            </div>
          ))}
        </div>
      )}
      <div className="cz-pcard__sec cz-pcard__ideas">
        {ideas.map((t, i) => (
          <button key={t} type="button" className="cz-pcard__idea" style={{ animationDelay: `${100 + i * 50}ms` }}
            onMouseDown={(e) => e.preventDefault()} onClick={() => { onAsk(t); onClose(); }}>
            {t}
          </button>
        ))}
      </div>
    </div>
  );
}

/* ── What it says after a turn ──
   A line about the turn that just ended, taken from the conversation itself:
   the question its answer ended on, a step that failed, the files it changed,
   or a nudge to follow up on what it said. Null when there is no turn yet. */
type Block = { type: string; text?: string; tool_name?: string; name?: string; input?: Record<string, unknown>; is_error?: boolean };
type Msg = { role: string; content: Block[] };

function plain(t: string): string {
  return t.replace(/```[\s\S]*?```/g, " ").replace(/`([^`]*)`/g, "$1").replace(/(^|\n)\s*#{1,6}\s+/g, "$1").replace(/[*>]+/g, "").replace(/(^|[^\w])_+|_+(?=[^\w]|$)/g, "$1").replace(/\[([^\]]*)\]\([^)]*\)/g, "$1").replace(/\s+/g, " ").trim();
}
function clip(t: string, n = 72): string {
  return t.length > n ? `${t.slice(0, n - 1).trimEnd()}…` : t;
}
const base = (p: unknown) => (typeof p === "string" ? p.split(/[\\/]/).pop() || p : "");

export function followUpLine(messages: Msg[] | undefined): string | null {
  if (!messages?.length) return null;
  let i = messages.length - 1;
  while (i >= 0 && messages[i]!.role !== "user") i--;
  const turn = messages.slice(i + 1).filter((m) => m.role === "assistant");
  if (turn.length === 0) return null;
  const blocks = turn.flatMap((m) => m.content ?? []);

  const failed = blocks.filter((b) => b.type === "tool_result" && b.is_error).length;
  const files: string[] = [];
  for (const b of blocks) {
    if (b.type !== "tool_use") continue;
    const n = (b.tool_name || b.name || "").toLowerCase();
    if (/^(edit|multiedit|write|notebookedit|apply_patch|create_file)$/.test(n)) {
      const f = base(b.input?.file_path ?? b.input?.path);
      if (f && !files.includes(f)) files.push(f);
    }
  }
  const text = plain(blocks.filter((b) => b.type === "text").map((b) => b.text ?? "").join(" "));
  const sentences = text.match(/[^.!?]+[.!?]+|[^.!?]+$/g)?.map((s) => s.trim()).filter(Boolean) ?? [];
  const question = [...sentences].reverse().find((s) => s.endsWith("?"));

  if (question) return clip(question);
  if (failed > 0) return `${failed} step${failed === 1 ? "" : "s"} failed. Want me to look into it?`;
  if (files.length > 0) return `Changed ${files[0]}${files.length > 1 ? ` and ${files.length - 1} more` : ""}. Review it, or say what's next`;
  if (sentences[0]) return `Follow up on “${clip(sentences[0].replace(/[.!]+$/, ""), 56)}”`;
  return null;
}
