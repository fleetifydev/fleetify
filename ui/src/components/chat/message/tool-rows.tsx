/**
 * Tool calls in the transcript: one row per call, a sub-agent's row, and
 * the collapsible group a turn's calls fold into.
 */
import { usePaneSessionId } from "../pane-session-context";
import { ChevronRight, Bot, Layers, Loader2, Server, SquareTerminal, Wrench, type LucideIcon } from "lucide-react";
import { useState, useMemo, useRef, useEffect } from "react";
import { revealInChat } from "@/lib/reveal-in-chat";
import { useChatStore, selectSession } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import { parseServerTool } from "@/lib/tool-names";
import { useServerNames } from "@/stores/remote-store";
import { getToolMeta, rowParts, rowSummary, shellCommandLine, type RowParts } from "./tool-format";
import { commandLook, toolLook } from "@/lib/command-icons";
import { renderToolDetail } from "./tool-detail";

/** The icon a step leads with: the program a shell step ran (git, npm,
 *  grep…), else the tool's own. */
export function stepIcon(toolName: string, toolKind: string | undefined, input: Record<string, unknown>): LucideIcon {
  if ("command" in input) {
    const line = shellCommandLine(String(input.command));
    const prog = (line.replace(/^(?:sudo|env\s+\S+=\S+|time|npx|bunx|uv\s+run)\s+/, "").split(/\s+/)[0] ?? "").split("/").pop() ?? "";
    return prog ? commandLook(prog).Icon : SquareTerminal;
  }
  if (toolKind && !toolLookKnows(toolName)) {
    const byKind: Record<string, string> = { read: "Read", edit: "Edit", execute: "Bash", search: "Grep", fetch: "WebFetch", think: "Todo" };
    if (byKind[toolKind]) return toolLook(byKind[toolKind]!).Icon;
  }
  return toolLook(toolName).Icon;
}
/** The step's icon, drawn. */
export function stepIconEl(Icon: LucideIcon, size = 13) {
  return <Icon size={size} strokeWidth={1.8} />;
}
function toolLookKnows(name: string): boolean {
  return toolLook(name).Icon !== Wrench;
}

/** A step's text: verb, then what it acted on, then an edit's counts. */
export function StepText({ parts }: { parts: RowParts }) {
  return (
    <>
      <span className="step__verb">{parts.verb}</span>
      {parts.target && <span className={`step__target${parts.mono ? " is-mono" : ""}`}>{parts.target}</span>}
      {(parts.add || parts.del) ? (
        <span className="step__diff">
          {parts.add ? <span className="is-add">+{parts.add}</span> : null}
          {parts.del ? <span className="is-del">−{parts.del}</span> : null}
        </span>
      ) : null}
    </>
  );
}

/* ── Tool call row ──
   One line per step: the program's or tool's icon, a verb and what it
   acted on. Click to open the detail card below it (`renderToolDetail`:
   the command and its output, a diff, a file preview). */
export function ToolCallRow({ toolName, toolKind, input, output, isError, done, running, forceOpen }: {
  toolName: string;
  toolKind?: string;
  input: Record<string, unknown>;
  /** Result payload from the matching tool_result block. Undefined
   *  while the tool is still running, populated once it returns. */
  output?: string;
  isError?: boolean;
  /** Whether the matching tool_result block has arrived. */
  done?: boolean;
  /** Still running in the live turn: a spinner in place of the icon. */
  running?: boolean;
  /** When true, the row's expandable detail section is locked
   *  open. Driven by Verbose transcript view — the user wants
   *  to see every tool's raw payload without clicking each row. */
  forceOpen?: boolean;
}) {
  const [openLocal, setOpen] = useState(false);
  const open = forceOpen || openLocal;
  const wrapRef = useRef<HTMLDivElement>(null);
  // Opened by the user: the chat follows the output down as it opens.
  useEffect(() => { if (openLocal) revealInChat(wrapRef.current); }, [openLocal]);
  const paneSid = usePaneSessionId();
  const serverName = useServerNames(paneSid);
  const server = parseServerTool(toolName);
  const parts = rowParts(toolName, input, serverName);
  const summary = rowSummary(toolName, input, serverName);
  const icon = stepIconEl(stepIcon(toolName, toolKind, input));

  return (
    <div ref={wrapRef} className={`step-wrap${open ? " is-open" : ""}`}>
      <button
        type="button"
        className={`step${isError ? " is-err" : ""}${running ? " is-running" : ""}`}
        onClick={() => { if (!forceOpen) setOpen(!openLocal); }}
        aria-expanded={open}
        title={summary}
      >
        <span className="step__icon">
          {running ? <Loader2 size={13} className="animate-spin" /> : icon}
        </span>
        {/* An attached server's tool: a small badge says the call ran on a
            server, not here. */}
        {server && (
          <span
            role="img"
            aria-label={`Server ${serverName(server.slug)}`}
            title={serverName(server.slug)}
            style={{
              display: "inline-flex", alignItems: "center", justifyContent: "center",
              width: 16, height: 16, borderRadius: 4, flexShrink: 0,
              background: "var(--c-srf)", border: "1px solid var(--c-brd)",
              color: "var(--c-dim)",
            }}
          >
            <Server size={9} aria-hidden />
          </span>
        )}
        {/* The whole line once for screen readers (and text queries); the
            styled parts are for the eye. */}
        <span className="step__sr">{summary}</span>
        <span className="step__text" aria-hidden><StepText parts={parts} /></span>
        {isError && <span className="step__badge">failed</span>}
        <ChevronRight className="step__chev" size={12} strokeWidth={2} />
      </button>

      {/* Grid-row trick: a smooth 0fr → 1fr height animation without
          measuring the content. */}
      <div className="step__reveal" style={{ gridTemplateRows: open ? "1fr" : "0fr", opacity: open ? 1 : 0 }}>
        <div style={{ overflow: "hidden", minHeight: 0 }}>
          <div className="step__card">
            {renderToolDetail(toolName, input, output, isError, done, paneSid)}
          </div>
        </div>
      </div>
    </div>
  );
}

/* ── Tool group ──
   Claude Code Desktop collapses consecutive tool actions into a single
   "Edited a file, used N tools v" summary line; expanding it reveals
   the individual rows. Keeps the chat scannable when the model fires
   off five reads / two edits in a row — instead of five floating cards
   the user sees one summary, expands it on demand. */

/* ─── Sub-agent dispatch chat row ───
 *
 * Renders the "Ran agent Opus 4.7 MW3 security audit" line we see in
 * Claude Code Desktop's parent chat — one slim row per Task tool
 * dispatch. Clicking the row focuses the Agent pane on that sub-agent
 * and pops the right panel open (if it isn't already). The row
 * mirrors live state from the matching SubagentTask entry: pulsing
 * blue dot while running, a checkmark when complete.
 *
 * Matched to its task via tool_use_id — the parent tool_use that
 * triggered the dispatch is the tool_use_id field on TaskStartedMessage.
 */
export function SubagentChatRow({
  toolUseId,
  fallbackTitle,
}: {
  toolUseId: string;
  fallbackTitle: string;
}) {
  // Per-field selectors — `useAppStore()` with no selector
  // subscribed every SubagentChatRow to the entire app store, so a
  // single notification push or pane-focus change re-rendered every
  // dispatch row in the chat.
  // the pane's own session when inside one (a split pane, Fleet's session view), else the active one
  const paneSid = usePaneSessionId();
  const staffSessionId = useAppStore(s => s.staffSessionId);
  const sid = paneSid || staffSessionId;
  const subagentTasks = useChatStore(s => selectSession(sid)(s).subagentTasks);
  const setSelected = useChatStore(s => s.setSelectedSubagentTask);
  const addView = useAppStore(s => s.addWorkspaceView);

  // Match the SubagentTask by the parent's tool_use.id. The SDK's
  // TaskStartedMessage carries this in tool_use_id, which the bridge
  // copies onto our SubagentTask.toolUseId.
  const task = useMemo(() => {
    return Object.values(subagentTasks).find(t => t.toolUseId === toolUseId)
      ?? null;
  }, [subagentTasks, toolUseId]);

  const onClick = () => {
    if (!task || !sid) return;
    setSelected(sid, task.id);
    try { addView("process"); } catch { /* noop */ }
  };

  const running = task?.status === "running";
  const failed = task && (task.status === "failed" || task.status === "stopped");
  const title = task?.description ?? fallbackTitle;

  return (
    <div className="step-wrap">
      <button
        type="button"
        className={`step${failed ? " is-err" : ""}${running ? " is-running" : ""}`}
        onClick={onClick}
        disabled={!task}
        title={task ? "Open this agent's run" : undefined}
      >
        <span className="step__icon">
          {running ? <Loader2 size={13} className="animate-spin" /> : <Bot size={13} strokeWidth={1.8} />}
        </span>
        <span className="step__text">
          <span className="step__verb">{running ? "Running agent" : "Ran agent"}</span>
          <span className="step__target is-strong">{title}</span>
        </span>
        {failed && <span className="step__badge">{task?.status === "stopped" ? "Stopped" : "Failed"}</span>}
        {task && <ChevronRight className="step__chev" size={12} strokeWidth={2} />}
      </button>
    </div>
  );
}

const PAST_VERB: Record<string, string> = {
  Run: "ran", Read: "read", Edit: "edited", Write: "wrote",
  Glob: "globbed", Search: "searched", Fetch: "fetched",
  Web: "searched the web", Tasks: "updated", Agent: "dispatched",
  Move: "moved", Delete: "deleted", Think: "thought",
  Message: "messaged", Agents: "listed",
};
const VERB_TARGET: Record<string, [string, string]> = {
  // [singular, plural]
  Edit:  ["a file",  "files"],
  Write: ["a file",  "files"],
  Read:  ["a file",  "files"],
  Run:   ["a command", "commands"],
  Glob:  ["a pattern", "patterns"],
  Search:["the code", "times"],
  Fetch: ["a request","requests"],
  Web:   ["the web", "the web"],
  Tasks: ["todos",   "todos"],
  Agent: ["an agent","agents"],
  Move:  ["a file",  "files"],
  Delete:["a file",  "files"],
  Message:["an agent", "agents"],
  Agents:["the agents", "agent lists"],
};

/** Claude Code Desktop summary pattern: describe each verb bucket as its own
 *  phrase ("edited a file" / "ran 2 commands") joined with commas, e.g.
 *  "Edited a file, ran 2 commands". A single-verb run collapses to "Edited 4
 *  files". `max` keeps only the biggest buckets, for one-line headers. */
export function summarizeTools(
  tools: Array<{ tool_name?: string; name?: string; tool_kind?: string }>,
  max = Infinity,
): string {
  const verbBuckets = new Map<string, number>();
  for (const t of tools) {
    const meta = getToolMeta(t.tool_name || t.name || "", t.tool_kind);
    verbBuckets.set(meta.verb, (verbBuckets.get(meta.verb) ?? 0) + 1);
  }
  let entries = [...verbBuckets];
  if (entries.length > max) entries = entries.sort((a, b) => b[1] - a[1]).slice(0, max);
  const phrases = entries.map(([verb, count]) => {
    const word = PAST_VERB[verb] || verb.toLowerCase();
    const [sg, pl] = VERB_TARGET[verb] || ["one thing", "things"];
    return count === 1 ? `${word} ${sg}` : `${word} ${count} ${pl}`;
  });
  return phrases.length
    ? phrases[0]!.charAt(0).toUpperCase() + phrases[0]!.slice(1) +
      (phrases.length > 1 ? ", " + phrases.slice(1).join(", ") : "")
    : `Used ${tools.length} tools`;
}

export function ToolGroup({ tools, results, forceOpen, dropTools }: {
  tools: Array<{
    tool_id?: string;
    tool_name?: string;
    name?: string;
    tool_kind?: string;
    input?: Record<string, unknown>;
  }>;
  results: Record<string, { output: string; is_error: boolean }>;
  forceOpen?: boolean;
  dropTools?: boolean;
}) {
  const [openLocal, setOpen] = useState(false);
  const open = forceOpen || openLocal;
  const wrapRef = useRef<HTMLDivElement>(null);
  useEffect(() => { if (openLocal) revealInChat(wrapRef.current); }, [openLocal]);

  if (dropTools || tools.length === 0) return null;

  // Single tool runs render flat — the group wrapper would only add
  // noise (an extra "1 tool" header on top of the row that already
  // shows the verb and target).
  if (tools.length === 1) {
    const t = tools[0]!;
    const result = t.tool_id ? results[t.tool_id] : undefined;
    return (
      <ToolCallRow
        toolName={t.tool_name || t.name || ""}
        toolKind={t.tool_kind}
        input={t.input || {}}
        output={result?.output}
        isError={result?.is_error}
        done={result !== undefined}
        forceOpen={forceOpen}
      />
    );
  }

  // Claude Code Desktop summary pattern: describe each verb bucket as
  // its own phrase ("edited a file" / "ran 2 commands") and join them
  // with commas — e.g. "Edited a file, ran 2 commands". A single-verb
  // run collapses to "Edited 4 files" / "Ran 2 commands". The user only
  // needs the headline at this level; the rows below carry the detail.
  let errorCount = 0;
  for (const t of tools) {
    if (t.tool_id && results[t.tool_id]?.is_error) errorCount++;
  }
  const summary = summarizeTools(tools);

  // One verb (all commands, all reads…) leads with that tool's icon.
  const verbs = new Set(tools.map((t) => getToolMeta(t.tool_name || t.name || "", t.tool_kind).verb));
  const first = tools[0]!;
  const groupIcon = stepIconEl(verbs.size !== 1 ? Layers
    : verbs.has("Run") ? SquareTerminal
    : stepIcon(first.tool_name || first.name || "", first.tool_kind, first.input || {}));

  return (
    <div ref={wrapRef} className={`step-wrap${open ? " is-open" : ""}`}>
      <button
        type="button"
        className="step is-group"
        onClick={() => { if (!forceOpen) setOpen(!openLocal); }}
        aria-expanded={open}
      >
        <span className="step__icon">{groupIcon}</span>
        <span className="step__text"><span className="step__verb">{summary}</span></span>
        {errorCount > 0 && <span className="step__badge">{errorCount} failed</span>}
        <ChevronRight className="step__chev" size={12} strokeWidth={2} />
      </button>

      {/* Same grid-row animation as ToolCallRow so the group and its rows
          open as one motion. The rows hang off a thin rail, not a card. */}
      <div className="step__reveal" style={{ gridTemplateRows: open ? "1fr" : "0fr", opacity: open ? 1 : 0 }}>
        <div style={{ overflow: "hidden", minHeight: 0 }}>
          <div className="step-group__list">
            {tools.map((t, i) => {
              const result = t.tool_id ? results[t.tool_id] : undefined;
              return (
                <ToolCallRow
                  key={t.tool_id || i}
                  toolName={t.tool_name || t.name || ""}
                  toolKind={t.tool_kind}
                  input={t.input || {}}
                  output={result?.output}
                  isError={result?.is_error}
                  done={result !== undefined}
                  forceOpen={forceOpen}
                />
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}
