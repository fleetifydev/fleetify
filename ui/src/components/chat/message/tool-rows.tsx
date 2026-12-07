/**
 * Tool calls in the transcript: one row per call, a sub-agent's row, and
 * the collapsible group a turn's calls fold into.
 */
import { usePaneSessionId } from "../pane-session-context";
import { ChevronRight, Check, X, Server } from "lucide-react";
import { useState, useMemo } from "react";
import { useChatStore, selectSession } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import { parseServerTool } from "@/lib/tool-names";
import { useServerNames } from "@/stores/remote-store";
import { getToolMeta, rowSummary } from "./tool-format";
import { renderToolDetail } from "./tool-detail";

/* ── Tool call row ──
   Claude-Desktop-style summary chip: "Ran <thing>" or "Read <file>"
   with a small chevron. Click to expand into the detail card
   (`renderToolDetail` paints the actual Bash/Edit/etc. card body)
   plus the tool's output (stdout / stderr / file contents). */
export function ToolCallRow({ toolName, toolKind, input, output, isError, done, forceOpen }: {
  toolName: string;
  toolKind?: string;
  input: Record<string, unknown>;
  /** Result payload from the matching tool_result block. Undefined
   *  while the tool is still running, populated once it returns. */
  output?: string;
  isError?: boolean;
  /** Whether the matching tool_result block has arrived. */
  done?: boolean;
  /** When true, the row's expandable detail section is locked
   *  open. Driven by Verbose transcript view — the user wants
   *  to see every tool's raw payload without clicking each row. */
  forceOpen?: boolean;
}) {
  const [openLocal, setOpen] = useState(false);
  const open = forceOpen || openLocal;
  const paneSid = usePaneSessionId();
  void toolKind; // legacy plumbing — kept on the prop for ToolGroup callers
  const activeSessionId = useAppStore(s => s.activeSessionId);
  const serverName = useServerNames(activeSessionId);
  const summary = rowSummary(toolName, input, serverName);
  const server = parseServerTool(toolName);

  // Claude Code Desktop pattern: each tool action is a single line of
  // body-color text with the chevron at the END (not the start) and no
  // leading icon. The expand surface is the entire row; hover darkens
  // the background subtly. The heavy diff/output card only appears
  // BELOW the row when the user opens it.
  return (
    <div style={{ margin: "2px 0" }}>
      <button
        onClick={() => { if (!forceOpen) setOpen(!openLocal); }}
        style={{
          display: "inline-flex", alignItems: "center", gap: 6,
          padding: 0,
          background: "transparent", border: "none",
          cursor: forceOpen ? "default" : "pointer",
          textAlign: "left",
          color: "inherit",
        }}
      >
        {/* An attached server's tool: a small badge says the call ran
            on a server, not here. */}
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
        <span style={{
          fontSize: 13, fontWeight: 400,
          color: "var(--c-low)",
          letterSpacing: "-0.005em",
        }}
          onMouseEnter={e => { if (!forceOpen) (e.currentTarget as HTMLElement).style.color = "var(--c-med)"; }}
          onMouseLeave={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-low)"; }}
        >
          {summary}
        </span>
        {isError && (
          <span style={{
            fontSize: 11, fontWeight: 500,
            color: "rgb(248,113,113)",
            fontFamily: "var(--font-mono)",
          }}>
            failed
          </span>
        )}
        <ChevronRight size={12} style={{
          color: "var(--c-ghost)",
          transform: open ? "rotate(90deg)" : "none",
          transition: "transform 220ms cubic-bezier(0.32, 0.72, 0, 1)",
        }} />
      </button>

      {/* Grid-row trick gives us a smooth 0fr → 1fr → 0fr height
          animation without measuring the content. The chevron rotation
          + opacity fade run in step, so opening/closing feels like
          one motion instead of pop-in / pop-out. */}
      <div style={{
        display: "grid",
        gridTemplateRows: open ? "1fr" : "0fr",
        opacity: open ? 1 : 0,
        transition: "grid-template-rows 220ms cubic-bezier(0.32, 0.72, 0, 1), opacity 200ms ease",
      }}>
        <div style={{ overflow: "hidden", minHeight: 0 }}>
          <div style={{
            margin: "6px 0 10px 0",
            borderRadius: 8,
            border: "1px solid var(--sidebar-border)",
            background: "var(--sidebar)",
            overflow: "hidden",
          }}>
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
    <button
      type="button"
      onClick={onClick}
      disabled={!task}
      style={{
        display: "inline-flex", alignItems: "center", gap: 7,
        padding: "3px 0",
        margin: "2px 0",
        background: "transparent", border: "none",
        cursor: task ? "pointer" : "default",
        fontSize: 13, color: "var(--c-low)",
        letterSpacing: "-0.005em",
        textAlign: "left",
        fontFamily: "inherit",
      }}
      onMouseEnter={e => {
        if (task) (e.currentTarget as HTMLElement).style.color = "var(--c-med)";
      }}
      onMouseLeave={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-low)"; }}
    >
      <span style={{
        flexShrink: 0,
        width: 10, height: 10,
        display: "inline-flex", alignItems: "center", justifyContent: "center",
      }}>
        {running ? (
          <span style={{
            width: 7, height: 7, borderRadius: "50%",
            background: "#3b82f6",
            boxShadow: "0 0 0 2.5px rgba(59,130,246,0.18)",
            animation: "fleetPulse 1.4s ease-in-out infinite",
          }}/>
        ) : failed ? (
          <X size={10} strokeWidth={2.4} color="#f87171" />
        ) : (
          <Check size={10} strokeWidth={2.4} color="var(--c-ghost)" />
        )}
      </span>
      <span>
        Ran agent{" "}
        <span style={{ color: "var(--c-med)", fontWeight: 500 }}>{title}</span>
      </span>
      {task && <ChevronRight size={11} style={{ color: "var(--c-ghost)" }} />}
    </button>
  );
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
  const verbBuckets = new Map<string, number>();
  let errorCount = 0;
  for (const t of tools) {
    const meta = getToolMeta(t.tool_name || t.name || "", t.tool_kind);
    verbBuckets.set(meta.verb, (verbBuckets.get(meta.verb) ?? 0) + 1);
    if (t.tool_id && results[t.tool_id]?.is_error) errorCount++;
  }
  const pastVerb: Record<string, string> = {
    Run: "ran", Read: "read", Edit: "edited", Write: "wrote",
    Glob: "globbed", Search: "searched", Fetch: "fetched",
    Web: "searched the web", Tasks: "updated", Agent: "dispatched",
    Move: "moved", Delete: "deleted", Think: "thought",
    Message: "messaged", Agents: "listed",
  };
  const target: Record<string, [string, string]> = {
    // [singular, plural]
    Edit:  ["a file",  "files"],
    Write: ["a file",  "files"],
    Read:  ["a file",  "files"],
    Run:   ["a command", "commands"],
    Glob:  ["a pattern", "patterns"],
    Search:["a search", "searches"],
    Fetch: ["a request","requests"],
    Web:   ["the web", "the web"],
    Tasks: ["todos",   "todos"],
    Agent: ["an agent","agents"],
    Move:  ["a file",  "files"],
    Delete:["a file",  "files"],
    Message:["an agent", "agents"],
    Agents:["the agents", "agent lists"],
  };
  const phrases: string[] = [];
  for (const [verb, count] of verbBuckets) {
    const word = pastVerb[verb] || verb.toLowerCase();
    const [sg, pl] = target[verb] || ["one thing", "things"];
    phrases.push(count === 1 ? `${word} ${sg}` : `${word} ${count} ${pl}`);
  }
  // Capitalize the leading phrase: "Edited a file, ran 2 commands".
  const summary = phrases.length
    ? phrases[0]!.charAt(0).toUpperCase() + phrases[0]!.slice(1) +
      (phrases.length > 1 ? ", " + phrases.slice(1).join(", ") : "")
    : `Used ${tools.length} tools`;

  return (
    <div style={{ margin: "2px 0" }}>
      <button
        onClick={() => { if (!forceOpen) setOpen(!openLocal); }}
        style={{
          display: "inline-flex", alignItems: "center", gap: 6,
          padding: 0,
          background: "transparent", border: "none",
          cursor: forceOpen ? "default" : "pointer",
          textAlign: "left",
          color: "inherit",
        }}
      >
        <span style={{
          fontSize: 13, fontWeight: 400,
          color: "var(--c-low)",
          letterSpacing: "-0.005em",
        }}
          onMouseEnter={e => { if (!forceOpen) (e.currentTarget as HTMLElement).style.color = "var(--c-med)"; }}
          onMouseLeave={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-low)"; }}
        >
          {summary}
        </span>
        {errorCount > 0 && (
          <span style={{
            fontSize: 11.5, fontWeight: 500,
            color: "rgb(248,113,113)",
            fontFamily: "var(--font-mono)",
          }}>
            {errorCount} failed
          </span>
        )}
        <ChevronRight size={12} style={{
          color: "var(--c-ghost)",
          transform: open ? "rotate(90deg)" : "none",
          transition: "transform 220ms cubic-bezier(0.32, 0.72, 0, 1)",
        }} />
      </button>

      {/* Same grid-row animation as ToolCallRow so the group + its
          inner rows feel like one continuous expand instead of two
          independent toggles. */}
      <div style={{
        display: "grid",
        gridTemplateRows: open ? "1fr" : "0fr",
        opacity: open ? 1 : 0,
        transition: "grid-template-rows 220ms cubic-bezier(0.32, 0.72, 0, 1), opacity 200ms ease",
      }}>
        <div style={{ overflow: "hidden", minHeight: 0 }}>
          <div style={{
            margin: "4px 0 8px 0",
            padding: "6px 12px",
            borderRadius: 8,
            border: "1px solid var(--sidebar-border)",
            background: "var(--sidebar)",
          }}>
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
