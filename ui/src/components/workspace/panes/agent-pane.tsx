/**
 * The Agent pane: the focused sub-agent's transcript, and `SubagentContent`,
 * which renders one sub-agent task's messages (also used by the chat).
 */
import { useEffect, useRef, useMemo, useContext } from "react";
import { Activity, X } from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { PaneCloseContext } from "@/components/workspace/pane-close-context";
import { fetchMessages } from "@/lib/api";
import { useChatStore, selectSession } from "@/stores/chat-store";
import { usePinnedSession } from "@/lib/session-pins";
import { parseStoredMessages } from "@/lib/session-messages";
import { MessageContent, StreamingMessage } from "@/components/chat/message-content";

/* ─── Agent Panel (focused current-task view) ───
 *
 * Shows ONLY the latest task — the most recent user prompt and
 * everything the agent did in response (thinking, tool calls,
 * streaming text). Past turns stay in the main chat; the Agent pane
 * is the "what is the agent doing RIGHT NOW" lens, matching Claude
 * Code Desktop's right pane reference the user gave.
 *
 * Renders chat-style content (the same MessageContent components the
 * main chat uses) so prompt cards / thinking rows / grouped tool
 * calls / diffs all stay in design sync. No chat input — this is a
 * read-only focused view.
 */
/* ─── Agent pane (focused sub-agent view) ───
 *
 * Renders the currently-selected sub-agent's live activity log —
 * its prompt (from description), its tool calls grouped chat-style,
 * its streaming text + thinking, and a header with name + live
 * metrics (tokens / tool uses / duration).
 *
 * If no sub-agent is selected and there are running ones, picks the
 * most-recent running task automatically. If there are none at all,
 * shows an empty-state instead of mirroring the main chat (regular
 * tools belong inline in chat, not in this pane).
 *
 * Provider-agnostic at this layer: reads only `subagentTasks` —
 * any bridge that emits subagent_start/progress/end fills it in.
 */
export function AgentPaneView({ sessionId }: { sessionId: string | null }) {
  const requestClose = useContext(PaneCloseContext);
  const sessionState = useChatStore(selectSession(sessionId));
  const setSelected = useChatStore(s => s.setSelectedSubagentTask);
  const { subagentTasks, selectedSubagentTaskId } = sessionState;
  const scrollRef = useRef<HTMLDivElement>(null);
  const pinnedToBottom = useRef(true);

  // Pick which task to show. Explicit user selection wins; otherwise
  // fall back to the newest running task, then the newest task
  // overall — keeps the pane useful right after a dispatch ends.
  const taskList = useMemo(() => Object.values(subagentTasks), [subagentTasks]);
  const activeTask = useMemo(() => {
    if (selectedSubagentTaskId && subagentTasks[selectedSubagentTaskId]) {
      return subagentTasks[selectedSubagentTaskId];
    }
    const running = taskList
      .filter(t => t.status === "running")
      .sort((a, b) => b.startedAt - a.startedAt)[0];
    if (running) return running;
    return taskList.sort((a, b) => b.startedAt - a.startedAt)[0] ?? null;
  }, [selectedSubagentTaskId, subagentTasks, taskList]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    pinnedToBottom.current =
      el.scrollHeight - (el.scrollTop + el.clientHeight) < 40;
  };

  // Auto-pin scroll to bottom as new tokens / tools land inside the
  // selected sub-agent's content log.
  useEffect(() => {
    if (!pinnedToBottom.current) return;
    const el = scrollRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [
    activeTask?.id,
    activeTask?.content.length,
    activeTask?.streamingText,
    activeTask?.streamingThinking,
    activeTask?.status,
  ]);

  // Reset selection back to auto-pick when the chosen task disappears
  // (e.g. cleared by session reset). Without this the pane would lock
  // on a stale id that no longer resolves.
  useEffect(() => {
    if (selectedSubagentTaskId && !subagentTasks[selectedSubagentTaskId]) {
      setSelected(sessionId ?? "", null);
    }
  }, [selectedSubagentTaskId, subagentTasks, sessionId, setSelected]);

  const isRunning = activeTask?.status === "running";

  return (
    <div style={{
      flex: 1, display: "flex", flexDirection: "column",
      minHeight: 0, height: "100%",
      background: "var(--sidebar)",
    }}>
      {/* Header — task name + live status pulse */}
      <div style={{
        height: 40, flexShrink: 0,
        display: "flex", alignItems: "center", justifyContent: "space-between",
        padding: "0 12px",
        borderBottom: `1px solid var(--c-brd)`,
        gap: 8,
      }}>
        <span data-pane-handle="true" style={{
          flex: 1, minWidth: 0,
          fontSize: 12.5, fontWeight: 600, color: "var(--c-high)",
          letterSpacing: 0.1, cursor: "grab",
          overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap",
        }}>
          {activeTask ? activeTask.description : "Agent"}
          {isRunning && (
            <span style={{
              marginLeft: 8,
              fontSize: 10.5, fontFamily: "var(--font-mono)",
              color: "#22c55e", fontWeight: 500,
            }}>
              ● live
            </span>
          )}
        </span>
        <button
          onClick={() => requestClose?.("process")}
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

      {/* Body */}
      <div
        ref={scrollRef}
        onScroll={handleScroll}
        className="scroll-subtle"
        style={{
          flex: 1, minHeight: 0, overflowY: "auto",
          padding: "16px 14px 12px",
        }}
      >
        {!activeTask ? (
          <div style={{
            display: "flex", flexDirection: "column",
            alignItems: "center", justifyContent: "center",
            height: "100%", gap: 8, opacity: 0.5, textAlign: "center", padding: "0 24px",
          }}>
            <Activity size={22} color="var(--c-ghost)" />
            <span style={{ fontSize: 12, color: "var(--c-dim)" }}>
              No sub-agent activity yet
            </span>
            <span style={{ fontSize: 11, color: "var(--c-ghost)", lineHeight: 1.5 }}>
              When the agent dispatches a Task, its live activity appears here.
              Regular tools (Bash, Read, Edit…) stay inline in the chat.
            </span>
          </div>
        ) : (
          <SubagentContent task={activeTask} />
        )}
      </div>
    </div>
  );
}

/* Renders a sub-agent's prompt card + nested content blocks +
 * in-flight streaming buffers. Maps each content block kind to the
 * same primitives the main chat uses (text → markdown, tool_use →
 * ToolCallRow, thinking → ThinkingBlock) by wrapping them inside a
 * synthetic ChatMessage so MessageContent can render the lot.
 *
 * Fleet-dispatched workers run as their own sessions, and the worker
 * session has the FULL conversation in chat fidelity — including tool
 * inputs / outputs that the dispatch_stream events lose. When the
 * task's id matches a known session, we render that session's
 * messages directly (full detail). Otherwise we fall back to the
 * compact `task.content` log that Claude SDK Task tool / Codex
 * spawnAgent dispatches populate.
 *
 * Exported for its unit test only.
 */
export function SubagentContent({ task }: { task: import("@/stores/chat-store").SubagentTask }) {
  // Stable refs — selectors that returned `??[]`/`find()` re-create a
  // value every render, so Zustand sees a new reference each tick and
  // re-runs the component forever. Pull the slice directly; let it be
  // `undefined` when missing and guard below.
  const workerSession = useAppStore(s => s.sessions.find(x => x.id === task.id));
  const workerSessionState = useChatStore(s => s.sessions[task.id]);
  const workerMessages = workerSessionState?.messages;
  const setMessages = useChatStore(s => s.setMessages);
  // A Fleet worker is normally not the active, staff or split-pane session, so
  // once it stops streaming the inactive-session sweep would empty its
  // transcript, and this pane would drop to the lossy dispatch log below. Pin
  // it while the pane shows it. A sub-agent with no session of its own has
  // nothing to pin.
  usePinnedSession(workerSession ? task.id : null);

  // When the task is backed by a real session (Fleet dispatch) but
  // chat-store hasn't loaded its messages yet (user never opened it),
  // pull them via the same /sessions/:id/messages endpoint chat-view
  // uses. Without this hydration the worker-mode branch sees an empty
  // messages list and falls back to the dispatch-stream log (which is
  // lossy — no tool inputs/outputs).
  const taskId = task.id;
  const needsFetch = !!workerSession && (!workerMessages || workerMessages.length === 0);
  // The task id last fetched for: at most one fetch per task id. A ref, not
  // state, so recording the attempt cannot re-run this effect. When it was
  // state in the deps, the re-run's cleanup cancelled the fetch it had just
  // started, and its result never landed. The cleanup still drops a late
  // result once the task changes, the pane unmounts, or the fetch is no longer
  // needed (a fresher transcript streamed in first). A fetch dropped before it
  // settled gives the slot back, so returning to the task fetches it again.
  const fetchedFor = useRef<string | null>(null);
  useEffect(() => {
    if (!needsFetch || fetchedFor.current === taskId) return;
    fetchedFor.current = taskId;
    let cancelled = false;
    // Set first thing in the handlers: storing the rows re-renders, and the
    // cleanup that re-render runs must already see the fetch as settled.
    let settled = false;
    fetchMessages(taskId).then(rows => {
      settled = true;
      if (cancelled) return;
      if (Array.isArray(rows) && rows.length > 0) {
        // The endpoint returns `content` as JSON text; MessageContent needs blocks.
        setMessages(taskId, parseStoredMessages(rows));
      }
    }).catch(() => { settled = true; /* best-effort */ });
    return () => {
      cancelled = true;
      if (!settled && fetchedFor.current === taskId) fetchedFor.current = null;
    };
  }, [taskId, needsFetch, setMessages]);

  // Prefer the worker session's full chat history when available —
  // that's what surfaces every tool call with its real input + output,
  // every assistant turn, every file edit, every thinking block.
  // Falls back to the in-task `content` log for sub-agents that don't
  // have a session of their own.
  const useWorker = !!workerSession && !!workerMessages && workerMessages.length > 0;

  const synthetic = useMemo(() => ({
    id: `subagent-${task.id}`,
    role: "assistant" as const,
    content: task.content,
    timestamp: new Date(task.startedAt).toISOString(),
  }), [task.id, task.content, task.startedAt]);

  return (
    <>
      {/* Prompt card — mirrors how user-message bubbles look in chat
          (the parent's "Task" dispatch is conceptually the prompt the
          sub-agent is working on). description is the short title;
          full prompt isn't included in the SDK's TaskStartedMessage
          so the title is what we show. */}
      <div style={{
        background: "rgba(56,114,224,0.10)",
        border: "1px solid rgba(56,114,224,0.20)",
        borderRadius: 10,
        padding: "12px 14px",
        marginBottom: 16,
        color: "rgba(180,200,255,0.95)",
        fontSize: 13.5, lineHeight: 1.55, letterSpacing: -0.005,
      }}>
        {task.description}
        {task.taskType && (
          <div style={{
            marginTop: 6,
            fontSize: 10.5, fontFamily: "var(--font-mono)",
            color: "rgba(180,200,255,0.55)",
            letterSpacing: 0.04,
          }}>
            {task.taskType}
          </div>
        )}
      </div>

      {/* Content stream — when the task is backed by a real session
          we render that session's full chat history (every tool call
          with real input + output, every assistant turn). Otherwise
          fall back to the in-task content log for sub-agents that
          only stream through dispatch_stream. */}
      {useWorker ? (
        <>
          {workerMessages.map(m => (
            <div key={m.id} style={{ marginBottom: 12 }}>
              <MessageContent message={m} />
            </div>
          ))}
        </>
      ) : (
        <>
          {task.content.length > 0 && <MessageContent message={synthetic} />}
          {(task.streamingText || task.streamingThinking) && (
            <StreamingMessage
              text={task.streamingText}
              thinking={task.streamingThinking}
            />
          )}
        </>
      )}

      {/* Final summary banner when the task is done */}
      {task.status !== "running" && task.summary && (
        <div style={{
          marginTop: 16,
          padding: "10px 14px",
          background: "var(--c-srf)",
          border: "1px solid var(--c-brd)",
          borderRadius: 8,
          fontSize: 12, lineHeight: 1.55,
          color: "var(--c-med)",
        }}>
          <div style={{
            fontSize: 10.5, color: "var(--c-ghost)",
            letterSpacing: 0.08, textTransform: "uppercase",
            marginBottom: 6, fontFamily: "var(--font-mono)",
          }}>
            {task.status === "failed" ? "Failed" :
             task.status === "stopped" ? "Stopped" : "Summary"}
          </div>
          {task.summary}
        </div>
      )}
    </>
  );
}
