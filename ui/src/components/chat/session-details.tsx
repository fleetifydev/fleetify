/**
 * A session's own chrome, as Claude's chat has it:
 *
 *  - `SessionDetailsPanel`, the column the header's list button opens beside
 *    the transcript: where the session runs (agent, folder, branch, its
 *    instructions and memory), how full its context is, its connectors, the
 *    files it wrote, and what it changed (with its pull request).
 *  - `TranscriptOutline`, the marks at the transcript's top left, one per
 *    thing the user said: hover lists them, a click scrolls there.
 *  - `ShareMenu` and `DetailsToggle`, the header's buttons for the two.
 *  - `HeaderSessionTitle`, the header's title with the session's menu.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { create } from "zustand";
import {
  Brain, ChevronDown, ChevronRight, FileText, Folder, FolderOpen, GitBranch, GitPullRequest, Image as ImageIcon,
  List, ScrollText, Share, FileDiff, ShieldCheck, Link2, X, TriangleAlert, Check,
  Laptop, Settings, BookMarked, GitMerge, GitPullRequestDraft, MoreHorizontal, Plug, Workflow,
  Shield, FilePen, SquareTerminal, Search, Globe, ListChecks, Wrench, FolderGit2, CircleAlert,
  Clock, Activity, Timer, MessageSquare, Server, ChevronsRight,
} from "lucide-react";
import { useDevServerStore, setManualUrl } from "@/stores/dev-server-store";
import { detectDevServerUrl } from "@/lib/dev-server-url";
import { useGitContext } from "@/lib/git-context";
import { formatAgo } from "@/lib/format";
import { useShallow } from "zustand/react/shallow";
import { lineOfUse, pickView, useUsageStore } from "@/stores/usage-store";
import { openExternalUrl } from "@/lib/links";
import { Spinner } from "@/components/ui/spinner";
import { Collapse } from "@/components/ui/collapse";
import { useAppStore } from "@/stores/app-store";
import { useChatStore, pushChatError } from "@/stores/chat-store";
import { COMPACTION_MARKER } from "@/services/ws/support";
import { useIsInPane, usePaneSessionId } from "@/components/chat/pane-session-context";
import { showWorkspaceTab } from "@/components/workspace/panes/active-tab";
import { useChatInfo } from "@/lib/chat-info";
import { ProviderLogo } from "@/components/ui/provider-logo";
import { folderName } from "@/lib/utils";
import { exportChat, messagesToMarkdown } from "@/lib/export-chat";
import { getSessionRules, setSessionRules, fetchMessages } from "@/lib/api";
import { parseStoredMessages, type StoredMessageRow } from "@/lib/session-messages";
import { copyText } from "@/lib/clipboard";
import { listServers, type MCPServerRow } from "@/lib/mcp-api";
import { git, type PRStatus } from "@/lib/git-api";
import { claimEscape } from "@/hooks/use-escape-to-stop";
import { SessionContextMenu } from "@/components/layout/session-context-menu";
import { useSessionDelete } from "@/components/layout/sidebar";
import { archiveSessionNow, togglePin, forkAndOpen, stopAgent, restartAgent, resetAgent } from "@/lib/session-actions";
import type { Session } from "@/types/session";
import type { ChatMessage } from "@/types/chat/messages";

/* ── whether the details column is open (one switch for every chat) ── */
const DETAILS_KEY = "fleet:details-open";
export const useDetailsOpen = create<{ open: boolean; toggle: () => void }>((set, get) => ({
  open: typeof localStorage !== "undefined" && localStorage.getItem(DETAILS_KEY) === "1",
  toggle: () => {
    const open = !get().open;
    try { localStorage.setItem(DETAILS_KEY, open ? "1" : "0"); } catch { /* private mode */ }
    set({ open });
  },
}));

/* ── a session's pull request, read once a minute at most per checkout and branch ── */
// Keyed by branch too: a checkout switched to another branch must not keep
// showing (and acting on) the pull request of the one it left.
const prKey = (folder: string, branch: string) => `${folder}\n${branch}`;
const usePRs = create<{ byKey: Record<string, { pr: PRStatus | null; at: number }>; put: (k: string, pr: PRStatus | null) => void }>((set) => ({
  byKey: {},
  put: (k, pr) => set(st => ({ byKey: { ...st.byKey, [k]: { pr, at: Date.now() } } })),
}));
const prInFlight = new Set<string>();
function useSessionPR(folder: string | null, branch: string | null | undefined, enabled: boolean): PRStatus | null {
  const key = folder && branch ? prKey(folder, branch) : null;
  const hit = usePRs(s => (key ? s.byKey[key] : undefined));
  useEffect(() => {
    if (!folder || !key || !enabled || prInFlight.has(key)) return;
    if (hit && Date.now() - hit.at < 60_000) return;
    prInFlight.add(key);
    git.prStatus(folder)
      .then(r => usePRs.getState().put(key, r.ok ? r.pr : null))
      .catch(() => usePRs.getState().put(key, null))
      .finally(() => prInFlight.delete(key));
  }, [folder, key, enabled, hit]);
  return enabled ? hit?.pr ?? null : null;
}

const AGENTS: Record<string, string> = {
  "claude-code": "Claude Code", claude: "Claude Code", "codex-cli": "Codex", opencode: "OpenCode", "cursor-cli": "Cursor",
  "kimi-code": "Kimi Code", "grok-build": "Grok", "antigravity-cli": "Antigravity", "hermes-agent": "Hermes", "kilo-cli": "Kilo",
  "gemini-cli": "Gemini", auto: "Auto",
};
const agentName = (tool: string) => AGENTS[tool] ?? tool.replace(/-(cli|code)$/, "").replace(/^./, c => c.toUpperCase());

/** A model id as people say it: "claude-sonnet-5-5" → "Sonnet 5.5"; anything else as it is. */
function modelName(id: string): string {
  const m = /^claude-(opus|sonnet|haiku|fable)-(\d+)(?:[-.](\d+))?/i.exec(id);
  if (!m) return id;
  const fam = m[1]!;
  return `${fam[0]!.toUpperCase()}${fam.slice(1)} ${m[2]}${m[3] ? "." + m[3] : ""}`;
}

/** "~/Desktop/projects" for a folder's parent, the home part shortened. */
function parentOf(path: string): string {
  const parent = path.replace(/\/+$/, "").split("/").slice(0, -1).join("/");
  return parent.replace(/^\/Users\/[^/]+|^\/home\/[^/]+/, "~") || "/";
}

/* ── files the agent wrote, newest first ── */
const WRITE_TOOLS = /^(write|edit|multiedit|notebookedit|str_replace_based_edit_tool|create_file|apply_patch|write_file|edit_file)$/i;
function outputsOf(messages: ChatMessage[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (!m || m.role !== "assistant" || !Array.isArray(m.content)) continue;
    for (let j = m.content.length - 1; j >= 0; j--) {
      const b = m.content[j] as { type: string; tool_name?: string; tool_kind?: string; input?: Record<string, unknown> };
      if (b.type !== "tool_use") continue;
      if (!WRITE_TOOLS.test(b.tool_name ?? "") && b.tool_kind !== "edit") continue;
      const p = (b.input?.file_path ?? b.input?.path ?? b.input?.notebook_path) as string | undefined;
      if (typeof p === "string" && p && !seen.has(p)) { seen.add(p); out.push(p); }
    }
  }
  return out;
}

const IMG = /\.(png|jpe?g|gif|webp|svg|avif|ico)$/i;

/** One tool call and what came back. */
export interface Call { id: string; name: string; input: Record<string, unknown>; output?: string; isError?: boolean; at?: string }

interface Trail {
  /** every tool call, newest first, each with its result once it came */
  log: Call[];
  /** the shell commands, newest first */
  bash: Call[];
  /** commands the agent left running (run_in_background), newest first */
  background: Call[];
  /** dev servers the agent's commands printed an address for */
  servers: { url: string; label: string }[];
  /** when the conversation was last compacted */
  compactedAt?: string;
  /** characters of conversation since the last compaction: a rough size of what the messages take of the context */
  chars: number;
  tools: { name: string; count: number }[];
  calls: number;
  errors: number;
  reads: string[];
  first?: string;
  last?: string;
}
/** What the session did, read from its messages: each tool and how often, the commands it ran and the files
 *  it read (newest first), how many calls failed, and when it began and last moved. */
function trailOf(messages: ChatMessage[]): Trail {
  const counts = new Map<string, number>();
  const log: Call[] = [];
  const byId = new Map<string, Call>();
  const reads: string[] = [];
  const seenRead = new Set<string>();
  let calls = 0, errors = 0, chars = 0;
  let compactedAt: string | undefined;

  const servers = new Map<string, string>();
  const cmdById = new Map<string, string>();
  for (const m of messages) {
    if (!Array.isArray(m.content)) continue;
    for (const raw of m.content) {
      const b = raw as { type: string; tool_id?: string; tool_name?: string; input?: Record<string, unknown>; is_error?: boolean; output?: string; text?: string };
      if (b.type === "text" && typeof b.text === "string") {
        if (b.text.includes("[fleet:compact-summary]")) { compactedAt = m.timestamp; chars = 0; }
        chars += b.text.length;
      }
      if (b.type === "tool_result") {
        if (b.is_error) errors++;
        const out = typeof b.output === "string" ? b.output : "";
        const call = b.tool_id ? byId.get(b.tool_id) : undefined;
        if (call) { call.output = out; call.isError = !!b.is_error; }
        chars += Math.min(out.length, 40_000);
        const url = out ? detectDevServerUrl(out.slice(-4000)) : null;
        if (url && !servers.has(url)) servers.set(url, (b.tool_id && cmdById.get(b.tool_id)) || "Dev server");
      }
      if (b.type !== "tool_use") continue;
      chars += JSON.stringify(b.input ?? {}).length;
      if (b.tool_id && typeof b.input?.command === "string") cmdById.set(b.tool_id, (b.input.command as string).trim().split("\n")[0]!.slice(0, 60));
      calls++;
      const name = b.tool_name || "Tool";
      const call: Call = { id: b.tool_id ?? `c${calls}`, name, input: b.input ?? {}, at: m.timestamp };
      log.push(call);
      if (b.tool_id) byId.set(b.tool_id, call);
      counts.set(name, (counts.get(name) ?? 0) + 1);
      const fp = b.input?.file_path ?? b.input?.path;
      if (typeof fp === "string" && /^(read|read_file|view|notebookread)$/i.test(name) && !seenRead.has(fp)) { seenRead.add(fp); reads.push(fp); }
    }
  }
  const stamps = messages.map(m => m.timestamp).filter(Boolean);
  const newest = [...log].reverse();
  const bash = newest.filter(c => typeof c.input.command === "string" && /^(bash|shell|run_shell_command|execute|exec_command)$/i.test(c.name));
  return {
    log: newest, bash, background: bash.filter(c => c.input.run_in_background === true), servers: [...servers.entries()].map(([url, label]) => ({ url, label })), compactedAt, chars,
    tools: [...counts.entries()].map(([name, count]) => ({ name, count })).sort((a, b) => b.count - a.count),
    calls, errors, reads: reads.reverse(), first: stamps[0], last: stamps[stamps.length - 1],
  };
}

function toolIcon(name: string) {
  const n = name.toLowerCase();
  if (/todo/.test(n)) return <ListChecks size={15} />;
  if (/edit|write|patch|create_file/.test(n)) return <FilePen size={15} />;
  if (/bash|shell|exec|command/.test(n)) return <SquareTerminal size={15} />;
  if (/^read|view/.test(n)) return <FileText size={15} />;
  if (/grep|glob|search|find/.test(n)) return <Search size={15} />;
  if (/web|fetch|browse/.test(n)) return <Globe size={15} />;
  if (/task|agent|dispatch/.test(n)) return <Workflow size={15} />;
  if (/todo/.test(n)) return <ListChecks size={15} />;
  return <Wrench size={15} />;
}

/** A call in a few words: the command, the file, the pattern, the address. */
function callSummary(c: Call): string {
  const i = c.input;
  const pick = (k: string) => (typeof i[k] === "string" ? (i[k] as string) : undefined);
  const cmd = pick("command");
  if (cmd) return cmd.trim().split("\n")[0]!;
  const fp = pick("file_path") ?? pick("path") ?? pick("notebook_path");
  if (fp) return fp.split("/").pop() || fp;
  const pat = pick("pattern") ?? pick("query");
  if (pat) return `“${pat}”`;
  const url = pick("url");
  if (url) { try { return new URL(url).host + new URL(url).pathname; } catch { return url; } }
  const d = pick("description") ?? pick("prompt") ?? pick("subject");
  if (d) return d;
  const keys = Object.keys(i);
  return keys.length ? keys.slice(0, 3).join(", ") : c.name;
}

const clip = (t: string, n: number) => (t.length > n ? t.slice(0, n) + "\n…" : t);
const tailOf = (t: string, n: number) => (t.length > n ? "…\n" + t.slice(-n) : t);

/** A call opened: what it was given, what came back, when, and the actions for it. */
function CallDetail({ call, onOpenFile }: { call: Call; onOpenFile?: (p: string) => void }) {
  const i = call.input;
  const cmd = typeof i.command === "string" ? (i.command as string) : null;
  const fp = (typeof i.file_path === "string" ? i.file_path : typeof i.path === "string" ? i.path : null) as string | null;
  const written = (typeof i.content === "string" ? i.content : typeof i.new_string === "string" ? i.new_string : null) as string | null;
  const input = cmd ?? (written != null ? written : JSON.stringify(i, null, 2));
  const out = call.output ?? "";
  const copy = (t: string) => void navigator.clipboard.writeText(t);
  return (
    <div className="sd-call">
      <div className="sd-call__meta">
        <span className={`sd-dot ${call.output == null ? "is-wait" : call.isError ? "is-fail" : "is-ok"}`} />
        <span>{call.output == null ? "No result yet" : call.isError ? "Failed" : "Finished"}</span>
        <span className="sd-dim">· {call.name}{call.at ? ` · ${ago(call.at)}` : ""}</span>
      </div>
      {fp && <div className="sd-call__path" title={fp}>{fp}</div>}
      {input && input !== "{}" && <>
        <div className="sd-call__cap">{cmd ? "Command" : written != null ? (typeof i.new_string === "string" ? "New text" : "Content") : "Input"}</div>
        <pre className="sd-call__pre">{clip(input, 2400)}</pre>
      </>}
      {call.output != null && <>
        <div className="sd-call__cap">{call.isError ? "Error" : "Output"}{out ? "" : " · empty"}</div>
        {out && <pre className={`sd-call__pre is-out${call.isError ? " is-err" : ""}`}>{tailOf(out, 3000)}</pre>}
      </>}
      <div className="sd-call__bar">
        <button type="button" className="sd-btn" onClick={() => copy(input)}>{cmd ? "Copy command" : "Copy input"}</button>
        {out && <button type="button" className="sd-btn" onClick={() => copy(out)}>Copy output</button>}
        {fp && onOpenFile && <button type="button" className="sd-btn" onClick={() => onOpenFile(fp)}>Open file</button>}
      </div>
    </div>
  );
}

/** A list of calls, each opening its own detail. */
function CallList({ calls, onOpenFile, max = 12 }: { calls: Call[]; onOpenFile?: (p: string) => void; max?: number }) {
  const [all, setAll] = useState(false);
  if (!calls.length) return <div className="sd-empty is-flush">Nothing yet</div>;
  const shown = all ? calls : calls.slice(0, max);
  return (
    <>
      {shown.map(c => (
        <Row key={c.id} icon={toolIcon(c.name)} label={<span className={/command/.test(Object.keys(c.input).join()) ? "sd-mono" : undefined}>{callSummary(c)}</span>}
          end={<span className={`sd-row__end${c.isError ? " sd-del" : ""}`}>{c.isError ? "failed" : c.output == null ? "…" : c.at ? ago(c.at) : ""}</span>}
          detail={<CallDetail call={c} onOpenFile={onOpenFile} />} />
      ))}
      {calls.length > max && <button type="button" className="sd-more" onClick={() => setAll(v => !v)}>{all ? "Show less" : `Show all ${calls.length}`}</button>}
    </>
  );
}

/** A file the agent wrote, opened: where it is, each write or edit of it (newest first), and the ways to open it. */
function FileDetail({ path, calls, onOpen }: { path: string; calls: Call[]; onOpen: () => void }) {
  const copy = (t: string) => void navigator.clipboard.writeText(t);
  return (
    <div className="sd-call">
      <div className="sd-call__path" title={path}>{path}</div>
      <div className="sd-call__bar">
        <button type="button" className="sd-btn is-primary" onClick={onOpen}>Open</button>
        <button type="button" className="sd-btn" onClick={() => void window.electronAPI?.showItemInFolder?.(path)}>Show in Finder</button>
        <button type="button" className="sd-btn" onClick={() => copy(path)}>Copy path</button>
      </div>
      {calls.length > 0 && <>
        <div className="sd-call__cap">{calls.length === 1 ? "Written once" : `${calls.length} writes and edits`}</div>
        <CallList calls={calls} max={6} />
      </>}
    </div>
  );
}

const ago = (iso?: string) => iso ? formatAgo(Date.now() - new Date(iso).getTime(), { suffix: true }) : undefined;
function span(fromIso?: string, toIso?: string): string | undefined {
  if (!fromIso || !toIso) return undefined;
  const ms = new Date(toIso).getTime() - new Date(fromIso).getTime();
  if (!(ms > 0)) return undefined;
  const m = Math.round(ms / 60000);
  return m < 1 ? "under a minute" : m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${m % 60} min`;
}
const PERMISSIONS: Record<string, string> = {
  default: "Ask before edits", acceptEdits: "Accept edits", bypassPermissions: "Bypass permissions", plan: "Plan first", auto: "Auto",
};

/** One folder's diff, for a nested session that works in a folder of its own. */
function FolderChanges({ folder, label, tick, onReview }: { folder: string; label: string; tick: unknown; onReview: () => void }) {
  const c = useGitContext(folder, tick);
  if (!c || (!c.plus && !c.minus)) return null;
  return (
    <Row icon={<FileDiff size={15} />} title="Review the diff" onClick={onReview} tip={{ head: label, sub: folder }}
      label={<span className="sd-dim">{label} <span className="sd-add">+{c.plus.toLocaleString()}</span> <span className="sd-del">−{c.minus.toLocaleString()}</span></span>} />
  );
}
const NO_MESSAGES: ChatMessage[] = [];

/** "Compact now": the composer's compaction path (chat-input.tsx), its
 *  pre-flight floor first, then `/compact` tagged with the marker the
 *  backend's compactor answers to, sent by the chat that shows the session. */
const COMPACT_MIN_MESSAGES = 6;
const COMPACT_MIN_CHARS = 4000;
function compactNow(sessionId: string): void {
  const msgs = useChatStore.getState().sessions[sessionId]?.messages ?? [];
  const chars = msgs.reduce((sum, m) => sum + m.content.reduce((n, b) =>
    n + ((b as { type: string }).type === "text" ? ((b as { text?: string }).text?.length ?? 0) : 0), 0), 0);
  if (msgs.length < COMPACT_MIN_MESSAGES || chars < COMPACT_MIN_CHARS) {
    pushChatError(sessionId, msgs.length < COMPACT_MIN_MESSAGES
      ? `Need at least ${COMPACT_MIN_MESSAGES} messages — have ${msgs.length}.`
      : `Need at least ${COMPACT_MIN_CHARS} chars of conversation — have ${chars}.`);
    return;
  }
  useChatStore.getState().clearCompactionPill(sessionId);
  window.dispatchEvent(new CustomEvent("fleet:send", { detail: { sessionId, text: `${COMPACTION_MARKER}/compact` } }));
}

function Section({ title, children, end, onTitle, open }: { title: string; children?: React.ReactNode; end?: React.ReactNode; onTitle?: () => void; open?: boolean }) {
  return (
    <section className="sd-sec">
      <div className="sd-sec__head">
        {onTitle
          ? <button type="button" className={`sd-sec__title is-link${open ? " is-open" : ""}`} onClick={onTitle} aria-expanded={open}>{title}<ChevronRight size={14} /></button>
          : <span className="sd-sec__title">{title}</span>}
        {end}
      </div>
      {children}
    </section>
  );
}

function Row({ icon, label, note, end, onClick, title, tip, detail }: {
  icon: React.ReactNode; label: React.ReactNode; note?: React.ReactNode; end?: React.ReactNode; onClick?: () => void; title?: string;
  /** what the row opens in place when clicked: the whole command and its output, a call's input and result */
  detail?: React.ReactNode;
  /** a card shown after a short hover: what the row stands for in full (a file's path, a whole command) */
  tip?: { head: string; sub?: string; mono?: boolean };
}) {
  const [at, setAt] = useState<{ left: number; top: number; above: boolean } | null>(null);
  const t = useRef<number | undefined>(undefined);
  const show = (el: HTMLElement) => {
    if (!tip) return;
    window.clearTimeout(t.current);
    t.current = window.setTimeout(() => {
      const r = el.getBoundingClientRect();
      const above = r.top > 120;
      setAt({ left: Math.max(8, r.left + 40), top: above ? r.top - 6 : r.bottom + 6, above });
    }, 450);
  };
  const hide = () => { window.clearTimeout(t.current); setAt(null); };
  useEffect(() => () => window.clearTimeout(t.current), []);
  const [open, setOpen] = useState(false);
  const body = <>
    <span className="sd-row__icon">{icon}</span>
    <span className="sd-row__label">{label}{note && <span className="sd-row__note"> · {note}</span>}</span>
    {end}
    {detail != null && <ChevronRight size={13} className={`sd-row__chev${open ? " is-open" : ""}`} />}
  </>;
  if (detail != null) onClick = () => setOpen(v => !v);
  const hover = tip ? { onMouseEnter: (e: React.MouseEvent<HTMLElement>) => show(e.currentTarget), onMouseLeave: hide } : {};
  return (
    <>
      {onClick
        ? <button type="button" className={`sd-row is-link${open ? " is-open" : ""}`} aria-expanded={detail != null ? open : undefined}
            onClick={() => { hide(); onClick!(); }} title={tip ? undefined : title} {...hover}>{body}</button>
        : <div className="sd-row" title={tip ? undefined : title} {...hover}>{body}</div>}
      {detail != null && <Collapse open={open}><div className="sd-detail">{detail}</div></Collapse>}
      {at && tip && createPortal(
        <div className={`sd-tip${at.above ? " is-above" : ""}`} style={{ left: at.left, top: at.top }} role="tooltip">
          <div className={`sd-tip__head${tip.mono ? " is-mono" : ""}`}>{tip.head}</div>
          {tip.sub && <div className="sd-tip__sub">{tip.sub}</div>}
        </div>,
        document.body,
      )}
    </>
  );
}

/** "owner/repo" from a remote's web address. */
function repoOf(url: string | null | undefined): string | null {
  const m = url ? /github\.com[/:]([^/]+\/[^/.]+)/i.exec(url) : null;
  return m ? m[1]! : null;
}
const kTokens = (n: number) => n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1000 ? `${Math.round(n / 1000)}k` : String(n);

/** A small menu of a row's own (the PR's "…", Create PR's chevron). */
function RowMenu({ items, children, title }: { items: { label: string; run: () => void }[]; children: React.ReactNode; title: string }) {
  const [at, setAt] = useState<{ top: number; right: number } | null>(null);
  const btn = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!at) return;
    const click = (e: MouseEvent) => { const t = e.target as Node; if (!btn.current?.contains(t) && !menu.current?.contains(t)) setAt(null); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { claimEscape(e); setAt(null); } };
    document.addEventListener("mousedown", click);
    document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", click); document.removeEventListener("keydown", esc); };
  }, [at]);
  return (
    <>
      <button ref={btn} type="button" className="sd-icon-btn" title={title} aria-haspopup="menu"
        onClick={(e) => { e.stopPropagation(); if (at) { setAt(null); return; } const r = e.currentTarget.getBoundingClientRect(); setAt({ top: r.bottom + 4, right: window.innerWidth - r.right }); }}>
        {children}
      </button>
      {at && createPortal(
        <div ref={menu} role="menu" className="ctx-menu chat-panel-menu" style={{ top: at.top, right: at.right, width: 200 }}>
          {items.map(it => (
            <button key={it.label} type="button" role="menuitem" className="ctx-row" onClick={() => { setAt(null); it.run(); }}>
              <span className="ctx-row__label">{it.label}</span>
            </button>
          ))}
        </div>,
        document.body,
      )}
    </>
  );
}

const STATUS_NOTE: Record<string, string> = { connected: "Connected", auth_needed: "Sign in again", failed: "Failed", checking: "Checking…", unknown: "Not checked" };

export function SessionDetailsPanel({ session }: { session: Session }) {
  const folder = session.worktree_path || session.project_path || null;
  const messages = useChatStore(s => s.sessions[session.id]?.messages ?? NO_MESSAGES);
  const streaming = useChatStore(s => s.sessions[session.id]?.isStreaming ?? false);
  const subagents = useChatStore(useShallow(s => Object.values(s.sessions[session.id]?.subagentTasks ?? {})));
  const nested = useAppStore(useShallow(s => s.sessions.filter(x => x.parent_id === session.id)));
  const ctx = useChatInfo(s => s.context[session.id]);
  const usage = useChatInfo(s => s.usage[session.id]);
  const openFile = useAppStore(s => s.openFile);
  const addWorkspaceView = useAppStore(s => s.addWorkspaceView);
  const paneAddWorkspaceView = useAppStore(s => s.paneAddWorkspaceView);
  const setActiveSession = useAppStore(s => s.setActiveSession);
  const plan = lineOfUse(session, useUsageStore(useShallow(pickView)));
  // in a split pane the view opens in that pane's own panel, not the main one
  const inPane = useIsInPane();
  const paneSid = usePaneSessionId();

  const openView = (v: Parameters<typeof addWorkspaceView>[0]) => {
    if (inPane && paneSid) {
      paneAddWorkspaceView(paneSid, v);
      showWorkspaceTab(paneSid, v);
      return;
    }
    addWorkspaceView(v);
    showWorkspaceTab("main", v);
    if (!useAppStore.getState().rightPanelOpen) useAppStore.getState().toggleRightPanel();
  };
  const openSettings = (tab?: string) => window.dispatchEvent(new CustomEvent("fleet:open-settings", tab ? { detail: { tab } } : undefined));

  // instructions: the session's own rule file, edited in place
  const [rules, setRules] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [rulesErr, setRulesErr] = useState<string | null>(null);
  const rulesFor = useRef(session.id);
  useEffect(() => {
    rulesFor.current = session.id;
    // another session's draft must never be saved to this one
    setEditing(false);
    setDraft("");
    setRulesErr(null);
    let off = false;
    getSessionRules(session.id).then(r => { if (!off) setRules(r); }).catch(() => { if (!off) setRules(""); });
    return () => { off = true; };
  }, [session.id]);
  const saveRules = async () => {
    const id = session.id;
    try {
      const saved = await setSessionRules(id, draft);
      if (rulesFor.current !== id) return;
      setRules(saved);
      setRulesErr(null);
      setEditing(false);
    } catch (e) {
      // the editor stays open with the draft, to try again
      if (rulesFor.current === id) setRulesErr(`Couldn't save the instructions${e instanceof Error && e.message ? `: ${e.message}` : "."}`);
    }
  };

  // connectors: the MCP servers and how each is
  const [servers, setServers] = useState<MCPServerRow[] | null>(null);
  useEffect(() => {
    let off = false;
    listServers().then(r => { if (!off) setServers(r); }).catch(() => { if (!off) setServers([]); });
    return () => { off = true; };
  }, []);
  const toReconnect = servers?.filter(s => s.status?.status === "auth_needed" || s.status?.status === "failed").length ?? 0;

  // git: read again after each turn
  const turnTick = streaming ? -1 : messages.length;
  const git_ = useGitContext(folder, turnTick);
  const repo = repoOf(git_?.remoteHttpsUrl);
  const branch = git_?.branch || session.worktree_branch;
  const pr = useSessionPR(folder, branch, !!branch && branch !== git_?.baseBranch);
  const [ready, setReady] = useState<"idle" | "busy">("idle");
  const markReady = async () => {
    if (!folder || !branch || !pr) return;
    setReady("busy");
    try { await git.markPRReady(folder, pr.number); usePRs.getState().put(prKey(folder, branch), { ...pr, isDraft: false }); } finally { setReady("idle"); }
  };

  const outputs = useMemo(() => outputsOf(messages), [messages]);
  const trail = useMemo(() => trailOf(messages), [messages]);
  const [allOutputs, setAllOutputs] = useState(false);
  const [allTools, setAllTools] = useState(false);
  const [allCommands, setAllCommands] = useState(false);
  const [allReads, setAllReads] = useState(false);
  const [checksOpen, setChecksOpen] = useState(false);
  const nestedFolders = useMemo(() => {
    const seen = new Set<string>(folder ? [folder] : []);
    const out: { folder: string; label: string }[] = [];
    for (const n of nested) {
      const f = n.worktree_path || n.project_path;
      if (f && !seen.has(f)) { seen.add(f); out.push({ folder: f, label: n.title || folderName(f) }); }
    }
    return out;
  }, [nested, folder]);
  const copy = (text: string) => void navigator.clipboard.writeText(text);
  const termUrl = useDevServerStore(st => (folder ? (st.byCwd[folder]?.manual ?? st.byCwd[folder]?.detected ?? null) : null));
  const servers_ = useMemo(() => {
    const out = [...trail.servers];
    if (termUrl && !out.some(x => x.url === termUrl)) out.unshift({ url: termUrl, label: "Terminal" });
    return out;
  }, [trail.servers, termUrl]);
  const [ctxOpen, setCtxOpen] = useState(false);
  const [connOpen, setConnOpen] = useState(false);
  const pct = ctx ? Math.max(0, Math.min(1, ctx.percent)) : null;
  const changed = git_ && (git_.plus > 0 || git_.minus > 0);
  const checks = pr?.checks;
  const checkTone = !checks || !checks.total ? null : checks.failing > 0 ? "is-fail" : checks.pending > 0 ? "is-wait" : "is-ok";

  return (
    <aside className="sd-panel" aria-label="Session details">
      <Section title="Environment">
        <Row icon={<Laptop size={15} />} label="This Mac" note="local"
          end={<button type="button" className="sd-icon-btn" title="Settings" onClick={() => openSettings()}><Settings size={15} /></button>} />
        <Row icon={<ProviderLogo tool={session.tool} size={15} />} label={agentName(session.tool)} note={session.model_name ? modelName(session.model_name) : undefined} />
        {session.project_path && (
          <Row icon={<Folder size={15} />} label={folderName(session.project_path)} note={parentOf(session.project_path)}
            tip={{ head: folderName(session.project_path), sub: session.project_path }} onClick={() => void window.electronAPI?.openPath?.(folder!)} />
        )}
        {branch && <Row icon={<GitBranch size={15} />} label={branch} note={session.worktree_path ? "worktree" : undefined} />}
        {repo && <Row icon={<BookMarked size={15} />} label={repo} title="Open the repository" onClick={() => git_?.remoteHttpsUrl && openExternalUrl(git_.remoteHttpsUrl)} />}
        {git_?.baseBranch && git_.baseBranch !== branch && <Row icon={<GitMerge size={15} />} label={git_.baseBranch} note="base" />}
        {session.worktree_path && (
          <Row icon={<FolderGit2 size={15} />} label="Worktree" note={folderName(session.worktree_path)}
            tip={{ head: "Worktree", sub: session.worktree_path }} onClick={() => void window.electronAPI?.openPath?.(session.worktree_path!)} />
        )}
        <Row icon={<Shield size={15} />} label={PERMISSIONS[session.permission_mode] ?? session.permission_mode ?? "Ask before edits"} note="permissions" />
        <Row icon={<ScrollText size={15} />} label="Instructions" end={rules ? <span className="sd-row__end">Set</span> : null}
          onClick={() => { setDraft(rules ?? ""); setRulesErr(null); setEditing(v => !v); }} />
        <Collapse open={editing}>
          <div className="sd-rules">
            <textarea value={draft} onChange={e => setDraft(e.target.value)} rows={5} spellCheck={false}
              placeholder="Rules for this session only. The agent reads them on its next start."
              onKeyDown={e => { if (e.key === "Escape") { claimEscape(e.nativeEvent); setEditing(false); } }} />
            <div className="sd-rules__bar">
              <button type="button" className="sd-btn" onClick={() => setEditing(false)}>Cancel</button>
              <button type="button" className="sd-btn is-primary" onClick={() => void saveRules()}>Save</button>
            </div>
            {rulesErr && <p role="alert" className="sd-del" style={{ margin: "6px 0 0", fontSize: 12 }}>{rulesErr}</p>}
          </div>
        </Collapse>
        <Row icon={<Brain size={15} />} label="Memory" onClick={() => openView("memories")} />
      </Section>

      <Section title="Context" open={ctxOpen} onTitle={() => setCtxOpen(v => !v)} end={!ctxOpen && pct != null && (
        <span className="sd-meter">
          <span className="sd-meter__pct">{Math.round(pct * 100)}%</span>
          <span className="sd-meter__bar"><span style={{ width: `${Math.max(4, pct * 100)}%` }} /></span>
        </span>
      )}>
        <Collapse open={ctxOpen}>{(() => {
          const max = ctx?.max ?? 0;
          const used = ctx?.used ?? (max ? Math.round((ctx?.percent ?? 0) * max) : 0);
          if (!max) return <div className="sd-empty">Nothing read yet. It shows after the agent's first reply.</div>;
          const msgs = Math.min(used, Math.round(trail.chars / 4));
          const sys = Math.max(0, used - msgs);
          const buffer = Math.round(max * 0.1);
          const free = Math.max(0, max - used - buffer);
          const share = (n: number) => `${((n / max) * 100).toFixed(1)}%`;
          const parts = [
            { key: "msgs", label: "Messages", n: msgs, approx: true },
            { key: "sys", label: "System and tools", n: sys, approx: true },
          ];
          return (
            <div className="sd-ctx">
              <div className="sd-ctx__top"><b>{Math.round((used / max) * 100)}% used</b><span>{kTokens(used)} / {kTokens(max)}</span></div>
              <div className="sd-ctx__bar" aria-hidden>
                {parts.map(p => <span key={p.key} className={`is-${p.key}`} style={{ width: `${(p.n / max) * 100}%` }} />)}
                <span className="is-buffer" style={{ marginLeft: "auto", width: `${(buffer / max) * 100}%` }} />
              </div>
              <div className="sd-ctx__rule"><span>Auto-compact at</span><b>90%</b></div>
              <p className="sd-ctx__note">When the context is this full, Fleetify summarizes older messages before the next turn, so the agent keeps room to work.</p>
              {parts.map(p => (
                <div key={p.key} className="sd-ctx__row"><i className={`is-${p.key}`} /><span>{p.label}</span><b>{p.approx ? "≈" : ""}{kTokens(p.n)}</b><em>{share(p.n)}</em></div>
              ))}
              <div className="sd-ctx__gap" />
              <div className="sd-ctx__row"><i className="is-buffer" /><span>Autocompact buffer</span><b>{kTokens(buffer)}</b><em>{share(buffer)}</em></div>
              <div className="sd-ctx__row"><i className="is-free" /><span>Free space</span><b>{kTokens(free)}</b><em>{share(free)}</em></div>
              {usage && (usage.turns > 0 || usage.inputTotal + usage.outputTotal + usage.cacheReadTotal > 0) && <>
                <div className="sd-ctx__gap" />
                <div className="sd-ctx__cap">This session</div>
                <div className="sd-ctx__row is-plain"><span>Input</span><b>{kTokens(usage.inputTotal)}</b></div>
                <div className="sd-ctx__row is-plain"><span>Output</span><b>{kTokens(usage.outputTotal)}</b></div>
                <div className="sd-ctx__row is-plain"><span>Cache read</span><b>{kTokens(usage.cacheReadTotal)}</b></div>
                <div className="sd-ctx__row is-plain"><span>Cache write</span><b>{kTokens(usage.cacheWriteTotal)}</b></div>
                {plan && <div className="sd-ctx__row is-plain"><span>{plan.kind === "money" ? "Spent" : "Plan"}</span><b>{plan.text}</b></div>}
              </>}
              <div className="sd-ctx__foot">
                <span>{trail.compactedAt ? `Compacted ${ago(trail.compactedAt)}` : "Not compacted yet"}</span>
                <button type="button" className="sd-btn" disabled={streaming}
                  onClick={() => compactNow(session.id)}>Compact now</button>
              </div>
            </div>
          );
        })()}</Collapse>
      </Section>

      <Section title="Connectors" open={connOpen} onTitle={() => setConnOpen(v => !v)}
        end={servers && <span className="sd-sec__end">{toReconnect > 0 ? `${toReconnect} to reconnect` : servers.length ? `${servers.length} connected` : "None"}</span>}>
        <Collapse open={connOpen}><>
          {servers?.map(s => (
            <Row key={s.name} icon={<span className={`sd-dot is-${s.status?.status ?? "unknown"}`} />} label={s.name}
              end={<span className="sd-row__end">{STATUS_NOTE[s.status?.status ?? "unknown"] ?? ""}</span>}
              detail={
                <div className="sd-call">
                  <div className="sd-kv"><span>Kind</span><b>{s.config?.type ?? "stdio"}</b></div>
                  {s.status?.probed_at && <div className="sd-kv"><span>Checked</span><b>{ago(s.status.probed_at)}</b></div>}
                  {s.status?.error && <><div className="sd-call__cap">Error</div><pre className="sd-call__pre is-out is-err">{clip(s.status.error, 1200)}</pre></>}
                  {s.status?.auth_hint && <p className="sd-call__note">{s.status.auth_hint}</p>}
                  {(s.status?.tools?.length ?? 0) > 0 && <>
                    <div className="sd-call__cap">{s.status!.tools.length} tools</div>
                    <div className="sd-chips">{s.status!.tools.slice(0, 40).map(t => <span key={t.name} className="pk-pill" title={t.description}>{t.name}</span>)}</div>
                  </>}
                  <div className="sd-call__bar"><button type="button" className="sd-btn" onClick={() => openSettings("Tools & MCPs")}>Manage</button></div>
                </div>
              } />
          ))}
          <Row icon={<Plug size={15} />} label="Manage connectors" onClick={() => openSettings("Tools & MCPs")} />
        </></Collapse>
      </Section>

      {(nested.length > 0 || subagents.length > 0) && (
        <Section title="Agents">
          {nested.map(n => (
            <Row key={n.id} icon={n.status === "running" ? <Spinner size={13} stroke={1.7} /> : <ProviderLogo tool={n.tool} size={14} />}
              label={n.title || "Untitled"} note={n.status === "waiting" ? "your turn" : n.status === "error" ? "failed" : undefined}
              detail={
                <div className="sd-call">
                  <div className="sd-call__meta"><ProviderLogo tool={n.tool} size={13} /><span>{agentName(n.tool)}{n.model_name ? ` · ${modelName(n.model_name)}` : ""}</span></div>
                  <div className="sd-kv"><span>Status</span><b>{n.status}</b></div>
                  {(n.worktree_path || n.project_path) && <div className="sd-kv"><span>Folder</span><b title={n.worktree_path || n.project_path || ""}>{folderName(n.worktree_path || n.project_path || "")}</b></div>}
                  {n.worktree_branch && <div className="sd-kv"><span>Branch</span><b>{n.worktree_branch}</b></div>}
                  <div className="sd-kv"><span>Started</span><b>{ago(n.created_at) ?? "—"}</b></div>
                  <div className="sd-call__bar"><button type="button" className="sd-btn is-primary" onClick={() => setActiveSession(n.id)}>Open session</button></div>
                </div>
              } />
          ))}
          {subagents.map(t => (
            <Row key={t.id} icon={t.status === "running" ? <Spinner size={13} stroke={1.7} /> : <Workflow size={15} />}
              label={t.description || t.taskType || "Sub-agent"}
              note={t.status === "running" ? undefined : t.status === "completed" ? "done" : t.status === "failed" ? "failed" : "stopped"}
              detail={
                <div className="sd-call">
                  <div className="sd-call__meta"><span>{t.taskType || "Sub-agent"}</span><span className="sd-dim">· {t.status}</span></div>
                  <div className="sd-kv"><span>Tokens</span><b>{kTokens(t.totalTokens ?? 0)}</b></div>
                  <div className="sd-kv"><span>Tool uses</span><b>{t.toolUses ?? 0}</b></div>
                  {t.durationMs ? <div className="sd-kv"><span>Took</span><b>{Math.max(1, Math.round(t.durationMs / 60000))} min</b></div> : null}
                  {t.lastToolName && t.status === "running" && <div className="sd-kv"><span>Now</span><b>{t.lastToolName}</b></div>}
                  {t.summary && <><div className="sd-call__cap">Summary</div><pre className="sd-call__pre is-prose">{clip(t.summary, 2000)}</pre></>}
                  <div className="sd-call__bar"><button type="button" className="sd-btn" onClick={() => { useChatStore.getState().setSelectedSubagentTask(session.id, t.id); openView("tasks"); }}>View transcript</button></div>
                </div>
              } />
          ))}
        </Section>
      )}

      <Section title="Activity">
        <Row icon={<Clock size={15} />} label="Started" end={<span className="sd-val">{ago(session.created_at) ?? "—"}</span>} />
        {trail.last && <Row icon={<Activity size={15} />} label="Last activity" end={<span className="sd-val">{ago(trail.last)}</span>} />}
        {span(trail.first, trail.last) && <Row icon={<Timer size={15} />} label="Worked for" end={<span className="sd-val">{span(trail.first, trail.last)}</span>} />}
        <Row icon={<MessageSquare size={15} />} label="Replies" end={<span className="sd-val">{Math.max(usage?.turns ?? 0, messages.filter(m => m.role === "assistant").length)}</span>} />
        <Row icon={<Wrench size={15} />} label="Tool calls" end={<span className="sd-val">{trail.calls}</span>}
          detail={trail.calls ? <CallList calls={trail.log} onOpenFile={openFile} /> : undefined} />
        <Row icon={<FilePen size={15} />} label="Files written" end={<span className="sd-val">{outputs.length}</span>}
          detail={outputs.length ? <CallList calls={trail.log.filter(c => WRITE_TOOLS.test(c.name))} onOpenFile={openFile} /> : undefined} />
        {trail.errors > 0 && <Row icon={<CircleAlert size={15} />} label="Failed calls" end={<span className="sd-val sd-del">{trail.errors}</span>}
          detail={<CallList calls={trail.log.filter(c => c.isError)} onOpenFile={openFile} />} />}
      </Section>

      <Section title="Servers">
        {servers_.length ? servers_.map(sv => (
          <Row key={sv.url} icon={<Server size={15} />} label={sv.label}
            end={<span className="sd-row__end">{sv.url.replace(/^https?:\/\//, "").replace(/\/$/, "")}</span>}
            detail={
              <div className="sd-call">
                <div className="sd-call__meta"><span className="sd-dot is-ok" /><span>Running</span><span className="sd-dim">· {sv.label === "Terminal" ? "found in the terminal" : "started by the agent"}</span></div>
                <div className="sd-kv"><span>Address</span><b className="sd-mono">{sv.url}</b></div>
                {(() => { const c = trail.bash.find(b => (b.output ?? "").includes(sv.url.replace(/\/$/, ""))); return c ? <><div className="sd-call__cap">Started with</div><pre className="sd-call__pre">{String(c.input.command)}</pre></> : null; })()}
                <div className="sd-call__bar">
                  <button type="button" className="sd-btn is-primary" onClick={() => { if (folder) setManualUrl(folder, sv.url); openView("browser"); }}>Open in the browser</button>
                  <button type="button" className="sd-btn" onClick={() => openExternalUrl(sv.url)}>Open in browser</button>
                  <button type="button" className="sd-btn" onClick={() => copy(sv.url)}>Copy</button>
                </div>
              </div>
            } />
        )) : <div className="sd-empty">No dev server running</div>}
      </Section>

      <Section title="Background tasks">
        {trail.background.slice(0, 5).map(c => (
          <Row key={c.id} icon={<SquareTerminal size={15} />} label={<span className="sd-mono">{callSummary(c)}</span>}
            end={c.at ? <span className="sd-row__end">{ago(c.at)}</span> : undefined} detail={<CallDetail call={c} onOpenFile={openFile} />} />
        ))}
        {trail.calls > 0
          ? <Row icon={<ChevronsRight size={15} />} label={`${Math.max(0, trail.calls - trail.errors)} finished`}
              end={trail.errors > 0 ? <span className="sd-row__end sd-del">{trail.errors} failed</span> : undefined}
              detail={<CallList calls={trail.log.filter(c => c.output != null)} onOpenFile={openFile} />} />
          : !trail.background.length && <div className="sd-empty">No background tasks</div>}
      </Section>

      {trail.tools.length > 0 && (
        <Section title="Tools" end={<span className="sd-sec__end">{trail.calls} calls</span>}>
          {(allTools ? trail.tools : trail.tools.slice(0, 6)).map(t => (
            <Row key={t.name} icon={toolIcon(t.name)} label={t.name}
              detail={<CallList calls={trail.log.filter(c => c.name === t.name)} onOpenFile={openFile} max={8} />}
              end={<span className="sd-bar"><span className="sd-bar__track"><span style={{ width: `${Math.max(6, (t.count / trail.tools[0]!.count) * 100)}%` }} /></span><b>{t.count}</b></span>} />
          ))}
          {trail.tools.length > 6 && <button type="button" className="sd-more" onClick={() => setAllTools(v => !v)}>{allTools ? "Show less" : "Show more"}</button>}
        </Section>
      )}

      {trail.bash.length > 0 && (
        <Section title="Commands" end={<span className="sd-sec__end">{trail.bash.length}</span>}>
          {(allCommands ? trail.bash : trail.bash.slice(0, 4)).map(c => (
            <Row key={c.id} icon={<SquareTerminal size={15} />} label={<span className="sd-mono">{callSummary(c)}</span>}
              end={c.isError ? <span className="sd-row__end sd-del">failed</span> : undefined}
              detail={<CallDetail call={c} onOpenFile={openFile} />} />
          ))}
          {trail.bash.length > 4 && <button type="button" className="sd-more" onClick={() => setAllCommands(v => !v)}>{allCommands ? "Show less" : `Show all ${trail.bash.length}`}</button>}
        </Section>
      )}

      {(
        <Section title="Outputs" end={outputs.length ? <span className="sd-sec__end">{outputs.length}</span> : undefined}>
          {!outputs.length && <div className="sd-empty">No files written yet</div>}
          {(allOutputs ? outputs : outputs.slice(0, 5)).map(p => (
            <Row key={p} icon={IMG.test(p) ? <ImageIcon size={15} /> : <FileText size={15} />} label={p.split("/").pop()} tip={{ head: p.split("/").pop() ?? p, sub: p }}
              end={(() => { const n = trail.log.filter(c => WRITE_TOOLS.test(c.name) && (c.input.file_path ?? c.input.path) === p).length; return n > 1 ? <span className="sd-row__end">{n} edits</span> : null; })()}
              detail={<FileDetail path={p} calls={trail.log.filter(c => WRITE_TOOLS.test(c.name) && (c.input.file_path ?? c.input.path ?? c.input.notebook_path) === p)} onOpen={() => openFile(p)} />} />
          ))}
          {outputs.length > 5 && (
            <button type="button" className="sd-more" onClick={() => setAllOutputs(v => !v)}>{allOutputs ? "Show less" : "Show more"}</button>
          )}
        </Section>
      )}

      {trail.reads.length > 0 && (
        <Section title="Read" end={<span className="sd-sec__end">{trail.reads.length} files</span>}>
          {(allReads ? trail.reads : trail.reads.slice(0, 5)).map(p => (
            <Row key={p} icon={<FileText size={15} />} label={p.split("/").pop()} tip={{ head: p.split("/").pop() ?? p, sub: p }}
              detail={(() => {
                const reads = trail.log.filter(c => /^(read|read_file|view|notebookread)$/i.test(c.name) && (c.input.file_path ?? c.input.path) === p);
                return (
                  <div className="sd-call">
                    <div className="sd-call__path" title={p}>{p}</div>
                    <div className="sd-call__bar">
                      <button type="button" className="sd-btn is-primary" onClick={() => openFile(p)}>Open</button>
                      <button type="button" className="sd-btn" onClick={() => copy(p)}>Copy path</button>
                    </div>
                    <div className="sd-call__cap">{reads.length === 1 ? "Read once" : `Read ${reads.length} times`}</div>
                    <CallList calls={reads} max={4} />
                  </div>
                );
              })()} />
          ))}
          {trail.reads.length > 5 && <button type="button" className="sd-more" onClick={() => setAllReads(v => !v)}>{allReads ? "Show less" : "Show more"}</button>}
        </Section>
      )}

      {(
        <Section title="Changes">
          {!changed && !pr && !nestedFolders.length && <div className="sd-empty">{folder ? "No changes yet" : "This session has no folder"}</div>}
          {changed && (
            <Row icon={<FileDiff size={15} />} title="Review the diff" onClick={() => openView("diff")}
              label={<span className="sd-dim">{session.project_path ? folderName(session.project_path) : "Changes"} <span className="sd-add">+{git_!.plus.toLocaleString()}</span> <span className="sd-del">−{git_!.minus.toLocaleString()}</span></span>}
              end={!pr || pr.state !== "OPEN" ? (
                <span className="sd-split" onClick={e => e.stopPropagation()}>
                  <button type="button" className="sd-split__main" onClick={() => window.dispatchEvent(new CustomEvent("fleet:create-pr", { detail: { sessionId: session.id } }))}>Create PR</button>
                  <RowMenu title="More" items={[
                    { label: "Review changes", run: () => openView("diff") },
                    ...(git_?.remoteHttpsUrl ? [{ label: "Open repository", run: () => openExternalUrl(git_.remoteHttpsUrl!) }] : []),
                  ]}><ChevronDown size={14} /></RowMenu>
                </span>
              ) : null} />
          )}
          {nestedFolders.map(f => <FolderChanges key={f.folder} folder={f.folder} label={f.label} tick={turnTick} onReview={() => openView("diff")} />)}
          {pr && folder && (
            <div className="sd-pr-row">
              <span className="sd-row__icon">
                {pr.state === "MERGED" ? <GitMerge size={15} className="sd-pr is-merged" />
                  : pr.isDraft ? <GitPullRequestDraft size={15} className="sd-dim" /> : <GitPullRequest size={15} className="sd-pr" />}
              </span>
              <span className="sd-pr-row__body">
                <span className="sd-pr-row__l1">
                  <button type="button" className="sd-pr-row__title" title="Open the pull request" onClick={() => void git.openPR(folder, pr.number)}>{pr.title || session.title || pr.headRefName}</button>
                  <RowMenu title="Pull request" items={[
                    { label: "Open on GitHub", run: () => void git.openPR(folder, pr.number) },
                    ...(pr.url ? [{ label: "Copy link", run: () => void navigator.clipboard.writeText(pr.url) }] : []),
                    ...(branch ? [{ label: "Refresh", run: () => { const k = prKey(folder, branch); usePRs.getState().put(k, pr); git.prStatus(folder, pr.number).then(r => r.ok && usePRs.getState().put(k, r.pr)); } }] : []),
                  ]}><MoreHorizontal size={15} /></RowMenu>
                </span>
                <span className="sd-pr-row__l2">
                  <span className="sd-pr-row__repo">{repo ? repo.split("/")[1] : folderName(folder)} #{pr.number}</span>
                  {pr.additions != null && <span className="sd-add">+{pr.additions.toLocaleString()}</span>}
                  {pr.deletions != null && <span className="sd-del">−{pr.deletions.toLocaleString()}</span>}
                  <span className="sd-dim">{pr.state === "MERGED" ? "merged" : pr.state === "CLOSED" ? "closed" : pr.isDraft ? "draft" : "open"}</span>
                  {checkTone && <span className={`sd-dot ${checkTone}`} title={`${checks!.passing} passing · ${checks!.failing} failing · ${checks!.pending} pending`} />}
                </span>
                {checks && checks.total > 0 && (
                  <button type="button" className="sd-checks" onClick={() => setChecksOpen(v => !v)} aria-expanded={checksOpen}>
                    {checks.failing > 0 ? <CircleAlert size={13} className="sd-del" /> : <span className={`sd-dot ${checkTone}`} />}
                    <span className="sd-checks__text">
                      {checks.failing > 0 ? `${checks.failing} of ${checks.total} checks failing` : checks.pending > 0 ? `${checks.pending} of ${checks.total} checks running` : `${checks.total} checks passing`}
                      {pr.commentsCount > 0 && <span className="sd-dim"> · {pr.commentsCount} comments</span>}
                    </span>
                    <ChevronRight size={13} className={checksOpen ? "is-open" : ""} />
                  </button>
                )}
                {checks?.runs && <Collapse open={checksOpen}>
                  <div className="sd-runs">
                    {checks.runs.map((r, i) => (
                      <button key={r.name + i} type="button" className="sd-run" disabled={!r.url} onClick={() => r.url && openExternalUrl(r.url)}>
                        <span className={`sd-dot is-${r.bucket === "passing" ? "ok" : r.bucket === "failing" ? "fail" : "wait"}`} />
                        <span className="sd-run__name">{r.name}</span>
                      </button>
                    ))}
                  </div>
                </Collapse>}
                {pr.isDraft && pr.state === "OPEN" && (
                  <button type="button" className="sd-btn sd-pr-row__ready" disabled={ready === "busy"} onClick={() => void markReady()}>
                    {ready === "busy" ? "Marking…" : "Mark ready"}
                  </button>
                )}
              </span>
            </div>
          )}
        </Section>
      )}
    </aside>
  );
}

/* ── the transcript's outline: one mark per thing the user said ── */
export function TranscriptOutline({ scrollRef, messages }: { scrollRef: React.RefObject<HTMLDivElement | null>; messages: ChatMessage[] }) {
  const asks = useMemo(() => messages.filter(m => m.role === "user").map(m => {
    const t = Array.isArray(m.content) ? m.content.find((b: unknown) => (b as { type: string }).type === "text") as { text?: string } | undefined : undefined;
    const text = (t?.text ?? "").replace(/\s+/g, " ").trim();
    return { id: m.id, text };
  }).filter(a => a.text && !a.text.startsWith("[fleet:")), [messages]);
  const [active, setActive] = useState(0);
  const [open, setOpen] = useState(false);
  const closeT = useRef<number | undefined>(undefined);

  const elOf = useCallback((id: string) => scrollRef.current?.querySelector<HTMLElement>(`[data-msg-id="${CSS.escape(id)}"]`) ?? null, [scrollRef]);

  useEffect(() => {
    const sc = scrollRef.current;
    if (!sc || asks.length < 2) return;
    const read = () => {
      const top = sc.getBoundingClientRect().top + 80;
      let at = 0;
      asks.forEach((a, i) => { const el = elOf(a.id); if (el && el.getBoundingClientRect().top <= top) at = i; });
      setActive(at);
    };
    read();
    sc.addEventListener("scroll", read, { passive: true });
    return () => sc.removeEventListener("scroll", read);
  }, [scrollRef, asks, elOf]);

  if (asks.length < 2) return null;
  const shown = asks.slice(-16);
  const offset = asks.length - shown.length;
  const go = (id: string) => { elOf(id)?.scrollIntoView({ behavior: "smooth", block: "start" }); setOpen(false); };
  const hold = () => { window.clearTimeout(closeT.current); setOpen(true); };
  const leave = () => { closeT.current = window.setTimeout(() => setOpen(false), 160); };

  return (
    <div className="tx-outline" onMouseEnter={hold} onMouseLeave={leave}>
      <div className="tx-outline__marks" aria-hidden>
        {shown.map((a, i) => <span key={a.id} className={i + offset === active ? "is-on" : ""} />)}
      </div>
      {open && (
        <div className="tx-outline__list" role="menu">
          <button type="button" role="menuitem" className="tx-item" onClick={() => { scrollRef.current?.scrollTo({ top: 0, behavior: "smooth" }); setOpen(false); }}>
            <span className="tx-item__dash" /><span className="tx-item__text">Session start</span>
          </button>
          {shown.map((a, i) => (
            <button key={a.id} type="button" role="menuitem" className={`tx-item${i + offset === active ? " is-on" : ""}`} onClick={() => go(a.id)}>
              <span className="tx-item__dash" /><span className="tx-item__text">{a.text}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/* ── the header's buttons ── */
export function DetailsToggle() {
  const open = useDetailsOpen(s => s.open);
  const toggle = useDetailsOpen(s => s.toggle);
  const onClick = toggle;
  return (
    <button type="button" className={`chat-head-btn${open ? " is-on" : ""}`} onClick={onClick}
      title={open ? "Hide session details" : "Show session details"} aria-pressed={open}>
      <List size={16} strokeWidth={1.75} />
    </button>
  );
}

/** Every message of a session for an export: the chat loads only its latest
 *  page, so the older pages are fetched back to the start. */
const HISTORY_PAGE = 200;
async function wholeHistory(session: Session): Promise<ChatMessage[]> {
  let all = useChatStore.getState().sessions[session.id]?.messages ?? [];
  if (session.local_only) return all;
  for (;;) {
    const before = all[0]?.timestamp;
    if (!before) return all;
    const rows = await fetchMessages(session.id, { limit: HISTORY_PAGE, before }) as StoredMessageRow[];
    if (!Array.isArray(rows) || rows.length === 0) return all;
    const seen = new Set(all.map(m => m.id));
    const older = parseStoredMessages(rows).filter(m => !seen.has(m.id));
    if (!older.length) return all;
    all = [...older, ...all];
    if (rows.length < HISTORY_PAGE) return all;
  }
}

export function ShareMenu({ session }: { session: Session }) {
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!open) return;
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") { claimEscape(e); setOpen(false); } };
    document.addEventListener("keydown", esc);
    return () => document.removeEventListener("keydown", esc);
  }, [open]);
  // the whole conversation, not only the pages the chat has loaded so far
  const [busy, setBusy] = useState(false);
  const [exportErr, setExportErr] = useState<string | null>(null);
  const withHistory = async (act: (msgs: ChatMessage[]) => void | Promise<void>) => {
    setBusy(true); setExportErr(null);
    try { await act(await wholeHistory(session)); }
    catch { setExportErr("Couldn't load the whole conversation, so nothing was exported. Try again."); }
    finally { setBusy(false); }
  };
  const doExport = (format: "md" | "json") => void withHistory(msgs => exportChat({ title: session.title, sessionId: session.id, messages: msgs, format }));
  const copy = () => void withHistory(async msgs => {
    if (!(await copyText(messagesToMarkdown(session.title, msgs)))) { setExportErr("Couldn't copy to the clipboard."); return; }
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1400);
  });
  return (
    <>
      <button type="button" className={`chat-head-btn${open ? " is-on" : ""}`} title="Share session" onClick={() => { setExportErr(null); setOpen(true); }}>
        <Share size={16} strokeWidth={1.75} />
      </button>
      {open && createPortal(
        <div className="share-scrim" onMouseDown={(e) => { if (e.target === e.currentTarget) setOpen(false); }}>
          <div className="share-dlg" role="dialog" aria-modal="true" aria-label="Share session">
            <div className="share-dlg__head">
              <span>Share session</span>
              <button type="button" className="share-dlg__x" aria-label="Close" onClick={() => setOpen(false)}><X size={16} /></button>
            </div>
            <div className="share-opt is-on" aria-checked="true" role="radio">
              <ShieldCheck size={17} className="share-opt__icon" />
              <span className="share-opt__text"><b>Private</b><span>Only you have access</span></span>
              <Check size={17} className="share-opt__tick" />
            </div>
            <div className="share-opt is-off" aria-checked="false" aria-disabled="true" role="radio" title="Share links aren't available yet">
              <Link2 size={17} className="share-opt__icon" />
              <span className="share-opt__text"><b>Public</b><span>Anyone with the link can view · not available yet</span></span>
            </div>
            <div className="share-dlg__row">
              <span className="share-dlg__label">Export a copy</span>
              <span className="share-dlg__btns">
                <button type="button" className="sd-btn" disabled={busy} onClick={copy}>{copied ? "Copied" : "Copy as Markdown"}</button>
                <button type="button" className="sd-btn" disabled={busy} onClick={() => doExport("md")}>Markdown</button>
                <button type="button" className="sd-btn" disabled={busy} onClick={() => doExport("json")}>JSON</button>
              </span>
            </div>
            {exportErr && <p role="alert" className="share-dlg__note sd-del">{exportErr}</p>}
            <p className="share-dlg__note">Don’t share personal information or other people’s content without their permission.</p>
            <div className="share-dlg__warn">
              <TriangleAlert size={17} />
              <span>A session can show files and paths from anywhere on your computer, and anything the agent read, secrets included. Read it through before you pass it on.</span>
            </div>
          </div>
        </div>,
        document.body,
      )}
    </>
  );
}

/* ── the header's title, with the session's menu under its chevron ── */
export function HeaderSessionTitle({ session, onRename, onClear, canClear }: {
  session: Session;
  onRename: (next: string) => void;
  onClear: () => void;
  canClear: boolean;
}) {
  const del = useSessionDelete(session);
  const folder = session.worktree_path || session.project_path || null;
  const pr = useSessionPR(folder, session.worktree_branch, !!session.worktree_branch);
  const isActive = ["running", "waiting", "starting"].includes(session.status);
  return (
    <>
      <SessionBreadcrumb
        projectPath={session.project_path || null}
        worktreePath={session.worktree_path || null}
        title={session.title || "Untitled session"}
        branch={session.worktree_branch || null}
        onRename={onRename}
        renderMenu={({ left, top }, close, menuRef, startRename) => (
          <SessionContextMenu x={left} y={top} menuRef={menuRef} session={session} onClose={close}
            onOpenPR={pr && folder ? () => void git.openPR(folder, pr.number) : undefined}
            onPin={() => void togglePin(session)}
            onRename={startRename}
            onFork={() => void forkAndOpen(session)}
            onFeedback={() => window.dispatchEvent(new Event("fleet:feedback"))}
            onClear={canClear ? onClear : undefined}
            onStop={isActive ? () => void stopAgent(session) : undefined}
            onRestart={() => void restartAgent(session)}
            onReset={() => void resetAgent(session)}
            onArchive={() => archiveSessionNow(session)}
            onDelete={del.ask} />
        )}
      />
      {del.dialog}
    </>
  );
}


/* ── SessionBreadcrumb ────────────────────────────────────────────
   Top-left of the chat header, as Claude's: the session's title and a
   chevron. The title renames in place (Enter commits, Esc cancels, blur
   saves); the chevron opens the session menu, which says where the session
   runs (its folder and branch) and holds the path actions. Exported for
   tests. */
export function SessionBreadcrumb({
  projectPath,
  worktreePath,
  title,
  branch,
  onRename,
  readonly = false,
  renderMenu,
}: {
  projectPath: string | null;
  worktreePath?: string | null;
  title: string;
  branch?: string | null;
  onRename: (next: string) => void;
  readonly?: boolean;
  /** the chevron's menu, in place of the folder-and-path one: where it opens, how to close it, the ref its
   *  root takes (a click outside closes it), and how to start renaming */
  renderMenu?: (at: { left: number; top: number }, close: () => void, menuRef: React.RefObject<HTMLDivElement | null>, startRename: () => void) => React.ReactNode;
}) {
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(title);
  const [menuAt, setMenuAt] = useState<{ left: number; top: number } | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (editing) {
      setDraft(title);
      requestAnimationFrame(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      });
    }
  }, [editing, title]);

  const commit = () => {
    const next = draft.trim();
    if (next && next !== title) onRename(next);
    setEditing(false);
  };

  useEffect(() => {
    if (!menuAt) return;
    const click = (e: MouseEvent) => {
      const t = e.target as Node;
      if (wrapRef.current?.contains(t) || menuRef.current?.contains(t)) return;
      setMenuAt(null);
    };
    // a menu of the caller's handles its own keys
    const esc = (e: KeyboardEvent) => { if (!renderMenu && e.key === "Escape") { claimEscape(e); setMenuAt(null); } };
    document.addEventListener("mousedown", click);
    document.addEventListener("keydown", esc);
    return () => { document.removeEventListener("mousedown", click); document.removeEventListener("keydown", esc); };
  }, [menuAt, renderMenu]);

  if (readonly) return <span className="chat-title chat-title--static"><span className="chat-title__text">{title}</span></span>;

  const where = worktreePath || projectPath;
  const folder = projectPath ? folderName(projectPath) : null;
  const run = (fn: () => void) => () => { fn(); setMenuAt(null); };
  const openMenu = () => {
    if (menuAt) { setMenuAt(null); return; }
    const r = wrapRef.current?.getBoundingClientRect();
    if (r) setMenuAt({ left: r.left, top: r.bottom + 6 });
  };

  return (
    <div ref={wrapRef} className={`chat-title${menuAt ? " is-open" : ""}`}>
      {editing ? (
        <input
          ref={inputRef}
          className="chat-title__input"
          value={draft}
          onChange={e => setDraft(e.target.value)}
          onKeyDown={e => {
            if (e.key === "Enter") { e.preventDefault(); commit(); }
            // Claim it: cancelling the rename must not also deny a pending
            // permission card.
            else if (e.key === "Escape") { claimEscape(e.nativeEvent); setEditing(false); }
          }}
          onBlur={commit}
          spellCheck={false}
        />
      ) : (
        <span className="chat-title__text" title="Rename session" onClick={() => setEditing(true)}>{title}</span>
      )}
      <button type="button" className="chat-title__chev" title="Session menu" aria-haspopup="menu" aria-expanded={!!menuAt}
        onMouseDown={e => e.preventDefault()} onClick={openMenu}>
        <ChevronDown size={14} strokeWidth={2} />
      </button>
      {menuAt && renderMenu && createPortal(renderMenu(menuAt, () => setMenuAt(null), menuRef, () => setEditing(true)), document.body)}
      {menuAt && !renderMenu && createPortal(
        <div ref={menuRef} role="menu" className="ctx-menu chat-title__menu" style={{ left: menuAt.left, top: menuAt.top }}>
          {(folder || branch) && (
            <div className="chat-title__where">
              {folder && <span><FolderOpen size={13} />{folder}</span>}
              {branch && <span><GitBranch size={13} />{branch}</span>}
            </div>
          )}
          {(folder || branch) && <div className="ctx-sep" role="separator" />}
          <button type="button" role="menuitem" className="ctx-row" onClick={run(() => setEditing(true))}>
            <span className="ctx-row__label">Rename</span>
          </button>
          {where && (
            <button type="button" role="menuitem" className="ctx-row" onClick={run(() => window.electronAPI?.showItemInFolder?.(where))}>
              <span className="ctx-row__label">Show in Finder</span>
            </button>
          )}
          {projectPath && (
            <button type="button" role="menuitem" className="ctx-row" onClick={run(() => void navigator.clipboard.writeText(projectPath))}>
              <span className="ctx-row__label">Copy path</span>
            </button>
          )}
          {branch && (
            <button type="button" role="menuitem" className="ctx-row" onClick={run(() => void navigator.clipboard.writeText(branch))}>
              <span className="ctx-row__label">Copy branch name</span>
            </button>
          )}
        </div>,
        document.body,
      )}
    </div>
  );
}

