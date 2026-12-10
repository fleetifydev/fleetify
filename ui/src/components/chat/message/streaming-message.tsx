/**
 * The message still streaming: live text and thinking, and the verb line
 * for the tool that is running.
 */
import React from "react";
import { LogoMark } from "@/components/brand/logo-mark";
import { ChevronRight } from "lucide-react";
import { useState, useEffect } from "react";
import { useChatStore, selectSession } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import { useTypewriter } from "@/hooks/use-typewriter";
import { humanizeToolName, parseServerTool } from "@/lib/tool-names";
import { useServerNames } from "@/stores/remote-store";
import { countSpawnTokens, stripDispatch, stripStreamingTokens } from "./directive-text";
import { ChatSessionProvider } from "../pane-session-context";
import { MarkdownBody } from "./markdown-body";
import { ToolCallRow } from "./tool-rows";
import { foldsTurns } from "./turn-fold";
import { fmtDuration } from "./tool-format";

/* Present-tense verb for the live activity line — "editing products.py",
 * "reading config", "running command"… Mirrors the tool-name → action
 * mapping used elsewhere; falls back to a generic verb for unknown tools. */
export function liveVerb(
  name: string,
  input: Record<string, unknown> | undefined,
  serverName?: (slug: string) => string,
): string {
  // An attached server's tool, first: its name may hold "test" or "build".
  if (parseServerTool(name)) return `using ${humanizeToolName(name, serverName)}`;
  const n = (name || "").toLowerCase();
  const base = (p: unknown) =>
    typeof p === "string" && p ? p.split(/[\\/]/).pop() || "" : "";
  const fp = base(input?.file_path ?? input?.path ?? input?.notebook_path);
  if (n === "read" || n === "notebookread") return fp ? `reading ${fp}` : "reading";
  if (n === "edit" || n === "multiedit" || n === "notebookedit")
    return fp ? `editing ${fp}` : "editing";
  if (n === "write") return fp ? `creating ${fp}` : "creating a file";
  if (n === "bash" || n === "powershell" || n === "shell") return "running a command";
  if (n === "grep") return "searching the code";
  if (n === "glob") return "finding files";
  if (n === "ls" || n === "listdir") return "listing files";
  if (n === "webfetch") return "reading a page";
  if (n === "websearch") return "searching the web";
  if (n === "task" || n === "agent" || n === "dispatch_to_agent") return "delegating to an agent";
  if (n.endsWith("send_message")) return "messaging an agent";
  if (n.endsWith("list_agents")) return "looking up the agents";
  if (n === "todowrite" || n === "todoread") return "planning";
  if (n === "exitplanmode") return "finishing the plan";
  if (n.includes("remember") || n.includes("memory")) return "saving to memory";
  if (n.includes("recall")) return "recalling memory";
  if (n.includes("review")) return "reviewing changes";
  if (n.includes("commit")) return "committing";
  if (n.includes("test")) return "running tests";
  if (n.includes("build") || n.includes("compile")) return "building";
  if (n.includes("install")) return "installing packages";
  if (n.startsWith("mcp__")) {
    return `using ${humanizeToolName(name).toLowerCase()}`;
  }
  return name ? `running ${name}` : "working";
}

/* Full file path a file-touching tool is operating on (Read/Edit/Write/…),
 * or null for non-file tools — used to make the live activity line clickable
 * so it opens that file in the right-side editor pane. */
function toolFilePath(name: string, input: Record<string, unknown> | undefined): string | null {
  const n = (name || "").toLowerCase();
  if (["read", "edit", "multiedit", "write", "notebookread", "notebookedit"].includes(n)) {
    const p = input?.file_path ?? input?.path ?? input?.notebook_path;
    return typeof p === "string" && p ? p : null;
  }
  return null;
}

/* ── Streaming message ── */
export function StreamingMessage({ text, thinking, sessionId }: { text: string; thinking: string; sessionId?: string | null }) {
  // Per-field selectors — full-state useAppStore() subscribed the
  // streaming bubble to every notification push, draft keystroke and
  // pane-focus change on top of the per-token deltas it already needs
  // to render. With markdown re-parse + content-block map per render
  // this is the hottest component during a stream.
  const activeSessionId = useAppStore(s => s.activeSessionId);
  const staffSessionId = useAppStore(s => s.staffSessionId);
  // a caller that shows a given session (a card on Fleet's map) names it: the active one is someone else's
  const sid = sessionId ?? (activeSessionId || staffSessionId);
  const serverName = useServerNames(sid);
  const { activeToolCalls, streamStartTime, isStreaming, contentSoFar } = useChatStore(selectSession(sid));
  const toolCallList = Object.entries(activeToolCalls);
  // Smoothly reveal the trailing (still-streaming) text block so the live
  // response types out at a steady cadence — decoupled from the bursty network
  // deltas — the way Claude / ChatGPT / Cursor animate their streams. Only the
  // LAST text block is typed; earlier ones (already capped by a following tool
  // call) stay fully shown, preserving the chronological text↔tool interleave
  // rendered below. The hook runs unconditionally to keep React hook order.
  let lastTextIdx = -1;
  for (let i = contentSoFar.length - 1; i >= 0; i--) {
    if (contentSoFar[i]?.type === "text") { lastTextIdx = i; break; }
  }
  const lastBlock = lastTextIdx >= 0 ? contentSoFar[lastTextIdx] : undefined;
  const lastTextRaw = lastBlock ? stripStreamingTokens((lastBlock as { text: string }).text) : "";
  const typedTail = useTypewriter(lastTextRaw);

  // Apply the same transcript-view rules the finalised messages use,
  // otherwise the toggle silently no-ops on the row that's actually
  // moving (the live stream). Summary → drop thinking & tools;
  // thinking/verbose → force-expand the relevant rows.
  const transcriptView = useAppStore(s => s.transcriptView);
  const forceToolOpen     = transcriptView === "verbose";
  const dropThinking      = transcriptView === "summary";
  const dropTools         = transcriptView === "summary";
  // Reading and Focused fold a finished turn's steps into "Worked for…";
  // while it runs they show only its latest text and a live step count.
  const chatStyle = useAppStore(s => s.chatStyle);
  const foldSteps = foldsTurns(chatStyle, transcriptView);

  // Build a tool_id → result lookup so each in-history tool_use row can
  // render with its output if the tool_result has already landed.
  const completedResults: Record<string, { output: string; is_error: boolean }> = {};
  for (const b of contentSoFar) {
    if (b.type === "tool_result") {
      const tr = b as { tool_id: string; output: string; is_error: boolean };
      if (tr.tool_id) completedResults[tr.tool_id] = { output: tr.output, is_error: tr.is_error };
    }
  }
  // Filter active tools that have already landed in contentSoFar so
  // we don't render the same tool twice (once from history, once from
  // the still-running map). Match by tool_id.
  const completedToolIds = new Set(
    contentSoFar.filter(b => b.type === "tool_use").map(b => (b as { tool_id: string }).tool_id)
  );
  const visibleTools = dropTools
    ? []
    : toolCallList.filter(([id]) => !completedToolIds.has(id));
  const hasContent = contentSoFar.length > 0;
  const showLiveThinking = !dropThinking && !!thinking;

  // Live activity line — the single morphing status word at the foot of the
  // stream. When a tool is running it reflects the action ("editing X",
  // "reading Y"); otherwise it reads "thinking". Shown while idle OR while a
  // tool runs, so the user always sees what the agent is doing right now.
  const lastVisible = visibleTools.at(-1);
  const activeTool = lastVisible
    ? (lastVisible[1] as { name: string; input: Record<string, unknown> })
    : null;
  // Spawn directives in the live text are masked from the markdown; the
  // label is where the user sees what's happening ("creating 3 agents").
  const spawnCount = countSpawnTokens(text);
  const liveLabel = activeTool
    ? liveVerb(activeTool.name, activeTool.input, serverName)
    : spawnCount > 1 ? `creating ${spawnCount} agents`
    : spawnCount === 1 ? "creating agent"
    : showLiveThinking ? "thinking"
    : (text || hasContent) ? "writing" : "thinking";
  const liveText = liveLabel.charAt(0).toUpperCase() + liveLabel.slice(1);
  const liveFilePath = activeTool ? toolFilePath(activeTool.name, activeTool.input) : null;
  const stepCount = completedToolIds.size + visibleTools.length;

  // Unified elapsed timer — used by both ThinkingIndicator and StreamingStats
  const [elapsed, setElapsed] = useState(0);
  // Live reasoning is collapsed by default — the user clicks the Fleetify
  // mark to reveal it (no auto-expand). Same as the finished-message thoughts.
  const [liveThoughtsOpen, setLiveThoughtsOpen] = useState(false);
  useEffect(() => {
    if (!isStreaming || !streamStartTime) { setElapsed(0); return; }
    const iv = setInterval(() => setElapsed(Date.now() - streamStartTime), 300);
    return () => clearInterval(iv);
  }, [isStreaming, streamStartTime]);

  return (
    // A caller that shows a given session names it: links in the stream are that session's.
    <ChatSessionProvider sessionId={sessionId}>
    <div style={{ marginBottom: 28 }} className="fade-in">
      <div>
        {/* Render contentSoFar in chronological order so thinking,
            text and tool blocks interleave the way the model emitted
            them — Claude Code Desktop's pattern of "short comment →
            tool batch → short comment → tool batch" instead of
            "everything thinking then everything tools". Each block
            stays flat (no grouping). MessageContent's batching kicks
            in once the message lands in messages[]. */}
        {contentSoFar.map((block, i) => {
          if (block.type === "text") {
            // Trailing block reveals through the typewriter (typedTail); the
            // earlier, settled blocks render in full.
            if (foldSteps && i !== lastTextIdx) return null;
            const t = i === lastTextIdx ? typedTail : stripDispatch((block as { text: string }).text);
            if (!t) return null;
            return <MarkdownBody key={`cs-${i}`} text={t} />;
          }
          if (block.type === "thinking") {
            // Consolidated into the ThoughtsChip rendered below the
            // live tools — inline rendering stacks 5+ chips when
            // Codex emits one reasoning burst per tool batch.
            return null;
          }
          if (block.type === "tool_use") {
            if (dropTools || foldSteps) return null;
            const tb = block as {
              tool_id: string;
              tool_name: string;
              tool_kind?: string;
              input: Record<string, unknown>;
            };
            return (
              <ToolCallRow
                key={`cs-${tb.tool_id || i}`}
                toolName={tb.tool_name}
                toolKind={tb.tool_kind}
                input={tb.input}
                output={completedResults[tb.tool_id]?.output}
                isError={completedResults[tb.tool_id]?.is_error}
                done={completedResults[tb.tool_id] !== undefined}
                running={completedResults[tb.tool_id] === undefined}
                forceOpen={forceToolOpen}
              />
            );
          }
          return null;
        })}
        {/* Still-running tools (no output yet) */}
        {!foldSteps && visibleTools.map(([id, tc]) => (
          <ToolCallRow key={id} toolName={tc.name} input={tc.input} running forceOpen={forceToolOpen} />
        ))}
        {/* Unified live indicator — ONE persistent glowing Fleetify mark
            that stays mounted across every working state (thinking →
            responding → editing X). Only the LABEL swaps, with a soft
            fade-slide crossfade (key forces the remount that triggers the
            animation). Previously two separate elements (a thinking chip
            and an activity line) each carried their own logo, so the mark
            "jumped" when the state changed. Now the logo never unmounts —
            just the text morphs. Below, the live reasoning text scrolls
            while the model is thinking. */}
        {isStreaming && (() => {
          const hasLiveThinking = !dropThinking && showLiveThinking && !!thinking && !!thinking.trim();
          const reasoningOpen = liveThoughtsOpen && hasLiveThinking;
          // The mark is clickable when there's either a file to open (tool)
          // or reasoning to reveal. File wins (open in editor); otherwise it
          // toggles the live reasoning — collapsed by default, never auto-open.
          const clickable = !!liveFilePath || hasLiveThinking;
          const onClick = liveFilePath
            ? (e: React.MouseEvent) => { e.stopPropagation(); useAppStore.getState().openFile(liveFilePath, sid); }
            : hasLiveThinking
              ? () => setLiveThoughtsOpen(v => !v)
              : undefined;
          return (
          <div className="fade-in live-line" style={{ margin: "8px 0", maxWidth: 640 }}>
            <button
              type="button"
              onClick={onClick}
              onMouseDown={e => e.preventDefault()}
              disabled={!clickable}
              title={liveFilePath ? `Open ${liveFilePath} in the editor` : hasLiveThinking ? (reasoningOpen ? "Hide reasoning" : "Show reasoning") : undefined}
              style={{
                display: "inline-flex", alignItems: "center", gap: 7,
                background: "none", border: "none", outline: "none", padding: 0,
                cursor: clickable ? "pointer" : "default",
                fontFamily: "inherit", textAlign: "left",
              }}
            >
              {/* PERSISTENT — same node for the whole stream, no key. */}
              <LogoMark size={13} glow style={{ flexShrink: 0, color: "var(--c-high)" }} />
              <span
                key={liveLabel}
                className="thinking-shimmer-text live-label-swap live-label"
                data-label={liveText}
              >
                {liveText}
              </span>
              {hasLiveThinking && (
                <ChevronRight size={11} strokeWidth={2} style={{
                  color: "var(--c-ghost)", flexShrink: 0,
                  transform: reasoningOpen ? "rotate(90deg)" : "none",
                  transition: "transform 0.15s",
                }} />
              )}
              {/* One quiet tail: how many steps so far (when they are folded
                  away) and for how long, counted by the second. */}
              {((foldSteps && stepCount > 0) || elapsed >= 1000) && (
                <span className="live-meta">
                  {foldSteps && stepCount > 0 && <span>{stepCount} {stepCount === 1 ? "step" : "steps"}</span>}
                  {elapsed >= 1000 && <span>{fmtDuration(Math.floor(elapsed / 1000) * 1000)}</span>}
                </span>
              )}
            </button>

            {/* Live reasoning text — collapsed by default, eased open when the
                user clicks the mark. */}
            {hasLiveThinking && (
              <div style={{
                display: "grid",
                gridTemplateRows: reasoningOpen ? "1fr" : "0fr",
                transition: "grid-template-rows 0.25s ease",
              }}>
                <div style={{ overflow: "hidden" }}>
                  <p style={{
                    marginTop: 7, marginLeft: 2, paddingLeft: 11,
                    borderLeft: "2px solid var(--c-brd)",
                    fontSize: 12.5, color: "var(--c-dim)", lineHeight: 1.65,
                    whiteSpace: "pre-wrap", fontStyle: "italic",
                    maxHeight: 200, overflowY: "auto",
                  }}>
                    {thinking}
                  </p>
                </div>
              </div>
            )}
          </div>
          );
        })()}
        {/* The standalone elapsed/token stats row was removed: it rendered
            a SECOND timer ("3s") right under the ThoughtsChip's own
            "thinking · 0s", so two separate time readouts stacked during a
            turn. The reasoning chip (live) and the final committed message
            stats now carry timing — one element, not two. */}
      </div>
    </div>
    </ChatSessionProvider>
  );
}
