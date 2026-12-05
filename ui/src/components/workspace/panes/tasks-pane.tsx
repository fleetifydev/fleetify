/**
 * The Tasks pane: one card per sub-agent task of the active session, with
 * its status, tool steps and token use.
 */
import { useState, useEffect, useMemo, useContext } from "react";
import { X, CheckSquare } from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { formatTokens } from "@/lib/format";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { useChatStore, selectSession } from "@/stores/chat-store";
import { wsManager } from "@/services/ws-manager";

/* ─── Tasks pane (card list) ───
 *
 * Lists agent tasks (one per user prompt → assistant response cycle)
 * as Claude-Code-Desktop-style cards. Each card shows: status icon,
 * task title (derived from the user prompt), and a metadata sub-line
 * with model · status · elapsed · tokens · tool count. The card for
 * the currently-running turn carries a Stop button that calls the
 * existing abort RPC.
 *
 * Two sections: Running (the in-flight turn, if any) on top,
 * Completed (every prior assistant message) below — most-recent first
 * so newly-finished tasks slide in just under the divider.
 *
 * Title derivation: walks back from each assistant message to the
 * nearest preceding user message and uses its first text block,
 * trimmed to 80 chars. If there's no preceding user message (very
 * rare — first message in session was assistant somehow), falls back
 * to a generic "Agent turn N" label so the card still has a name.
 */
export function TaskCardsWorkspace({ sessionId }: { sessionId: string | null }) {
  const requestClose = useContext(PaneCloseContext);
  const sessionState = useChatStore(selectSession(sessionId));
  const setSelected = useChatStore(s => s.setSelectedSubagentTask);
  const clearFinished = useChatStore(s => s.clearFinishedSubagents);
  const addView = useAppStore(s => s.addWorkspaceView);
  const { subagentTasks, selectedSubagentTaskId } = sessionState;

  // 500ms ticker — keeps the live duration on Running cards counting
  // up between TaskProgressMessage events (those arrive every few
  // seconds, the ticker fills the gap).
  const hasRunning = useMemo(
    () => Object.values(subagentTasks).some(t => t.status === "running"),
    [subagentTasks],
  );
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!hasRunning) return;
    const iv = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(iv);
  }, [hasRunning]);

  const taskList = useMemo(() => Object.values(subagentTasks), [subagentTasks]);
  // Running first (newest first), Completed below (newest first).
  // Cards inside each section render most-recent-first so a newly-
  // dispatched task lands at the top of Running, and a freshly-
  // completed one lands at the top of Completed.
  const runningCards = useMemo(
    () => taskList.filter(t => t.status === "running")
      .sort((a, b) => b.startedAt - a.startedAt),
    [taskList],
  );
  const finishedCards = useMemo(
    () => taskList.filter(t => t.status !== "running")
      .sort((a, b) => (b.endedAt ?? b.startedAt) - (a.endedAt ?? a.startedAt)),
    [taskList],
  );

  const fmt = (ms: number) => {
    if (ms <= 0) return "—";
    const s = Math.round(ms / 1000);
    if (s < 60) return `${s}s`;
    const m = Math.floor(s / 60), rs = s % 60;
    return rs > 0 ? `${m}m ${rs}s` : `${m}m`;
  };
  const fmtTokens = (n: number) => formatTokens(n, { millions: false });

  const onPick = (taskId: string) => {
    if (!sessionId) return;
    // Click opens the Agent pane and selects this task. When the task
    // is backed by a real session (Fleet dispatch), SubagentContent
    // pulls that session's full chat history straight from chat-store
    // — so the user sees every tool call with real input + output
    // without leaving their current workspace.
    setSelected(sessionId, taskId);
    try { addView("process"); } catch { /* noop */ }
  };

  return (
    <div style={{
      flex: 1, display: "flex", flexDirection: "column",
      minHeight: 0, height: "100%",
      background: "var(--sidebar)",
    }}>
      <div style={{
        height: 40, flexShrink: 0,
        display: "flex", alignItems: "center", justifyContent: "space-between",
        padding: "0 12px",
      }}>
        <span data-pane-handle="true" style={{
          fontSize: 12.5, fontWeight: 600, color: "var(--c-high)",
          letterSpacing: 0.1, cursor: "grab",
        }}>Tasks</span>
        <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
        {finishedCards.length > 0 && (
          <button
            onClick={() => sessionId && clearFinished(sessionId)}
            style={{
              padding: "2px 8px", borderRadius: 5,
              background: "transparent", border: "none",
              cursor: "pointer", color: "var(--c-ghost)",
              fontSize: 11, fontWeight: 500, fontFamily: "inherit",
              transition: "background 0.12s, color 0.12s",
            }}
            onMouseEnter={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-high)"; }}
            onMouseLeave={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-ghost)"; }}
            title="Clear finished tasks"
          >
            Clear
          </button>
        )}
        <button
          onClick={() => requestClose?.("tasks")}
          style={{
            display: "inline-flex", alignItems: "center", justifyContent: "center",
            width: 22, height: 22, borderRadius: 5,
            background: "transparent", border: "none",
            cursor: "pointer", color: "var(--c-ghost)",
            transition: "background 0.12s, color 0.12s",
          }}
          onMouseEnter={e => { (e.currentTarget as HTMLElement).style.background = "var(--c-srf)"; (e.currentTarget as HTMLElement).style.color = "var(--c-med)"; }}
          onMouseLeave={e => { (e.currentTarget as HTMLElement).style.background = "transparent"; (e.currentTarget as HTMLElement).style.color = "var(--c-ghost)"; }}
          title="Close pane"
        >
          <X size={13} strokeWidth={1.8} />
        </button>
        </div>
      </div>

      <div className="scroll-subtle" style={{
        flex: 1, minHeight: 0, overflowY: "auto",
        padding: "12px 14px 16px",
      }}>
        {runningCards.length === 0 && finishedCards.length === 0 ? (
          <div style={{
            display: "flex", flexDirection: "column",
            alignItems: "center", justifyContent: "center",
            height: "100%", gap: 8, opacity: 0.5, textAlign: "center", padding: "0 24px",
          }}>
            <CheckSquare size={22} color="var(--c-ghost)" />
            <span style={{ fontSize: 12, color: "var(--c-dim)" }}>
              No tasks yet
            </span>
            <span style={{ fontSize: 11, color: "var(--c-ghost)", lineHeight: 1.5 }}>
              When the agent dispatches a Task, it appears here with live
              tokens, tool uses, and duration.
            </span>
          </div>
        ) : (
          <>
            {runningCards.length > 0 && (
              <>
                <SectionLabel>Running</SectionLabel>
                {runningCards.map(t => (
                  <SubagentTaskCard
                    key={t.id}
                    task={t}
                    nowMs={now}
                    selected={selectedSubagentTaskId === t.id}
                    fmt={fmt}
                    fmtTokens={fmtTokens}
                    onPick={() => onPick(t.id)}
                    onStop={sessionId ? () => wsManager.abort(sessionId) : undefined}
                  />
                ))}
              </>
            )}
            {finishedCards.length > 0 && (
              <>
                <SectionLabel style={{ marginTop: runningCards.length > 0 ? 14 : 0 }}>
                  Finished
                </SectionLabel>
                {finishedCards.map(t => (
                  <SubagentTaskCard
                    key={t.id}
                    task={t}
                    nowMs={now}
                    selected={selectedSubagentTaskId === t.id}
                    fmt={fmt}
                    fmtTokens={fmtTokens}
                    onPick={() => onPick(t.id)}
                  />
                ))}
              </>
            )}
          </>
        )}
      </div>
    </div>
  );
}

function SectionLabel({ children, style }: { children: React.ReactNode; style?: React.CSSProperties }) {
  return (
    <div style={{
      fontSize: 11, color: "var(--c-dim)",
      letterSpacing: 0.04, fontWeight: 500,
      margin: "0 0 8px 4px",
      ...(style ?? {}),
    }}>
      {children}
    </div>
  );
}

/* ─── Card rendered for each entry in the Tasks pane ───
 *
 * Pure presentation — reads from a SubagentTask straight from the
 * store. Live state (Running's elapsed counter, last_tool_name) comes
 * directly from TaskProgressMessage, so the card always shows real
 * per-sub-agent metrics, not parent aggregates.
 *
 * Selection highlight: the currently-viewed task in the Agent pane
 * gets a lifted background + accent border. Click → setSelected
 * pushes that task into the Agent pane view.
 */
function SubagentTaskCard({
  task, nowMs, selected, fmt, fmtTokens, onPick, onStop,
}: {
  task: import("@/stores/chat-store").SubagentTask;
  nowMs: number;
  selected: boolean;
  fmt: (ms: number) => string;
  fmtTokens: (n: number) => string;
  onPick: () => void;
  /** Optional — when set, renders a Stop button on running cards.
   *  Today this calls wsManager.abort(sessionId) which terminates
   *  the WHOLE session (parent + any sub-agents) — see commit log
   *  for why. */
  onStop?: () => void;
}) {
  const running = task.status === "running";
  const failed = task.status === "failed" || task.status === "stopped";
  const statusLabel = running ? "Running"
    : task.status === "stopped" ? "Stopped"
    : task.status === "failed"  ? "Failed"
    : "Completed";

  // Duration: running cards tick locally so the counter moves between
  // progress events; finished cards use the SDK-reported duration.
  const elapsed = running
    ? Math.max(task.durationMs, nowMs - task.startedAt)
    : task.durationMs;

  // Third-line detail: what is/was the agent actually doing?
  // Priority: running → active tool input; completed → summary first line
  // (only if it adds info beyond the title); fallback → lastToolName.
  // Returns null when there's nothing meaningful — the third line then
  // collapses so we don't repeat the title.
  const detailLine = (() => {
    if (running) {
      const active = Object.values(task.activeToolCalls ?? {})[0];
      if (active) {
        const peek = peekToolInput(active.name, active.input);
        if (peek) return peek;
      }
      if (task.lastToolName) return `Running ${task.lastToolName}`;
      return "Starting…";
    }
    if (task.summary) {
      const first = task.summary.split("\n").map(s => s.trim()).find(Boolean);
      if (first && first !== task.description) return first;
    }
    if (task.lastToolName) return `Last: ${task.lastToolName}`;
    return null;
  })();

  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onPick}
      onKeyDown={e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); onPick(); } }}
      style={{
        display: "flex", flexDirection: "column", gap: 3,
        width: "100%", textAlign: "left",
        padding: "8px 10px",
        marginBottom: 6,
        borderRadius: 7,
        background: "rgba(255,255,255,0.025)",
        border: "1px solid var(--c-brd)",
        cursor: "pointer",
        transition: "background 0.10s, border-color 0.10s",
        fontFamily: "inherit",
        outline: "none",
      }}
      onMouseEnter={e => {
        (e.currentTarget as HTMLElement).style.background = "rgba(255,255,255,0.04)";
        (e.currentTarget as HTMLElement).style.borderColor = "var(--c-brd2)";
      }}
      onMouseLeave={e => {
        (e.currentTarget as HTMLElement).style.background = "rgba(255,255,255,0.025)";
        (e.currentTarget as HTMLElement).style.borderColor = "var(--c-brd)";
      }}
    >
      {/* Title row — status icon, description, chevron-down. */}
      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <span style={{
          flexShrink: 0, width: 12, height: 12,
          display: "inline-flex", alignItems: "center", justifyContent: "center",
        }}>
          {running ? (
            <span style={{
              width: 6, height: 6, borderRadius: "50%",
              background: "var(--c-med)",
              animation: "fleetPulse 1.4s ease-in-out infinite",
            }}/>
          ) : (
            // Static dot — gray when completed, red when failed/stopped
            // (matches the Claude-Code Tasks panel's leading dot).
            <span style={{
              width: 6, height: 6, borderRadius: "50%",
              background: failed ? "#f87171" : "var(--c-low)",
            }}/>
          )}
        </span>
        <span style={{
          flex: 1, minWidth: 0,
          fontSize: 12.5, fontWeight: 600,
          color: "var(--c-high)", letterSpacing: -0.005,
          overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
        }}>{task.description}</span>
        {running && onStop && (
          <span
            role="button"
            tabIndex={0}
            onClick={e => { e.stopPropagation(); onStop(); }}
            onMouseDown={e => e.preventDefault()}
            style={{
              flexShrink: 0,
              padding: "1px 6px",
              borderRadius: 4,
              background: "var(--c-srf2)",
              border: "1px solid var(--sidebar-border)",
              color: "var(--c-med)",
              fontSize: 10.5, fontWeight: 500,
              cursor: "pointer",
              fontFamily: "inherit",
            }}
            onMouseEnter={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-high)"; }}
            onMouseLeave={e => { (e.currentTarget as HTMLElement).style.color = "var(--c-med)"; }}
          >Stop</span>
        )}
      </div>

      {/* Row 2 — "<Agent type>  <Status>  <duration>" (Claude-Code Tasks layout). */}
      <div style={{
        marginLeft: 20, marginTop: 3,
        fontSize: 11, color: "var(--c-dim)",
        display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap",
      }}>
        <span style={{ color: "var(--c-med)" }}>{task.taskType || "Agent"}</span>
        <span className={running ? "status-sheen" : undefined} data-label={statusLabel}>{statusLabel}</span>
        {elapsed > 0 && <span style={{ fontFamily: "var(--font-mono)" }}>{fmt(elapsed)}</span>}
      </div>

      {/* Row 3 — "<N> Tokens  <N> Tool uses  View transcript". */}
      <div style={{
        marginLeft: 20, marginTop: 3,
        fontSize: 11, color: "var(--c-dim)",
        display: "flex", alignItems: "center", gap: 9, flexWrap: "wrap",
      }}>
        {task.totalTokens > 0 && (
          <span>
            <span style={{ color: "var(--c-med)", fontFamily: "var(--font-mono)" }}>{fmtTokens(task.totalTokens)}</span> Tokens
          </span>
        )}
        {task.toolUses > 0 && (
          <span>
            <span style={{ color: "var(--c-med)", fontFamily: "var(--font-mono)" }}>{task.toolUses}</span> {task.toolUses === 1 ? "Tool use" : "Tool uses"}
          </span>
        )}
        <span
          role="button"
          tabIndex={0}
          onClick={e => { e.stopPropagation(); onPick(); }}
          onKeyDown={e => { if (e.key === "Enter" || e.key === " ") { e.stopPropagation(); onPick(); } }}
          style={{ color: "rgb(110,162,228)", cursor: "pointer", fontWeight: 500 }}
          onMouseEnter={e => { (e.currentTarget as HTMLElement).style.textDecoration = "underline"; }}
          onMouseLeave={e => { (e.currentTarget as HTMLElement).style.textDecoration = "none"; }}
        >View transcript</span>
      </div>

      {/* Live activity line — only while running, shows the current tool. */}
      {running && detailLine && (
        <div style={{
          marginLeft: 20, marginTop: 4,
          fontSize: 11, color: "var(--c-med)",
          lineHeight: 1.4,
          overflow: "hidden", textOverflow: "ellipsis",
          display: "-webkit-box", WebkitLineClamp: 2, WebkitBoxOrient: "vertical",
        }}>{detailLine}</div>
      )}

      <style>{`@keyframes fleetPulse { 0%,100% { opacity: 1; } 50% { opacity: 0.4; } }`}</style>
      {/* `selected` no longer paints a special chrome — the user explicitly
          asked for no blue tint. Selection is implicit (the side panel
          mirrors whichever card was last clicked). Suppressing the prop
          access lint without dropping the API for callers. */}
      <span style={{ display: "none" }} aria-hidden>{selected ? "1" : "0"}</span>
    </div>
  );
}

/* Best-effort "what is this tool doing right now" string for the
   detail line. Keeps the card readable without dumping the full
   tool input. Matches the reference target where Bash shows the
   command, Edit shows the file, etc. */
function peekToolInput(name: string, input: Record<string, unknown>): string | null {
  const lower = name.toLowerCase();
  if (lower === "bash" || lower === "shell") {
    const cmd = String(input.command ?? "").trim();
    if (cmd) return cmd.split("\n")[0]?.slice(0, 120) ?? null;
  }
  if (lower === "edit" || lower === "write" || lower === "multiedit" || lower === "read") {
    const path = String(input.file_path ?? input.path ?? "").trim();
    if (path) {
      const parts = path.split("/").filter(Boolean);
      return parts.slice(-2).join("/") || path;
    }
  }
  if (lower === "grep" || lower === "glob") {
    const pat = String(input.pattern ?? input.query ?? "").trim();
    if (pat) return pat;
  }
  if (lower === "webfetch" || lower === "websearch") {
    const url = String(input.url ?? input.query ?? "").trim();
    if (url) return url;
  }
  // Fall back to the first stringy field.
  for (const v of Object.values(input)) {
    if (typeof v === "string" && v.trim().length > 0) {
      return v.trim().slice(0, 120);
    }
  }
  return null;
}
