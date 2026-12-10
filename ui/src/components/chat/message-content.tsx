/**
 * One chat message as the transcript shows it: `MessageContent` picks the
 * user bubble, assistant turn, system notice or card for a message. The
 * pieces live in ./message/; this module stays the entry point and
 * re-exports what other modules (and tests) import from here.
 */
import React from "react";
import "katex/dist/katex.min.css";
import type { ChatMessage, ArtifactBlock } from "@/types/chat";
import { AuthRequiredCard } from "./auth-required-card";
import { CliLoginCard } from "./cli-login-card";
import { RemoteRefusalCard } from "@/components/remote/remote-refusal-card";
import { SpawnFormCard } from "./spawn-form-card";
import { ChatError } from "./chat-error";
import { ArrowRightLeft, CheckCircle2, BookOpen, Inbox, MessagesSquare } from "lucide-react";
import { agentHistoryCount, agentHistoryNote, agentResultsCount, agentResultsNote, agentResultsRequest, parseAgentMessage, type AgentMessage } from "@/lib/agent-history";
import { useAppStore } from "@/stores/app-store";
import { folderName } from "@/lib/utils";
import { MarkdownBody } from "./message/markdown-body";
import { CompactSummaryCard, UserMessage } from "./message/user-message";
import { AgentReportCard, DispatchPendingCard, DispatchPermissionCard } from "./message/dispatch-cards";
import { DispatchResultCard } from "./message/dispatch-result-card";
import { ArtifactCard } from "./message/artifact-cards";
import { AssistantMessage } from "./message/assistant-message";
export { shortenFleetPath, rowSummary } from "./message/tool-format";
export { imageOfOutput } from "./message/tool-views";
export { MarkdownBody } from "./message/markdown-body";
export { StreamingMessage } from "./message/streaming-message";

/* ── System message ── */
/** Inline marker the backend stamps onto the persisted compact-summary
 *  message body. We detect it here (vs. inventing a new role) so the
 *  summary survives a fresh fetch with no schema migration — the marker
 *  IS the type tag. */
const COMPACT_SUMMARY_MARKER = "[fleet:compact-summary]";

/** The agent histories Fleet read, as the chat shows them: one quiet line.
 *  The message itself is the agent's input (`@/lib/agent-history`). */
function AgentHistoryNote({ count }: { count: number }) {
  return (
    <div className="fade-in" style={{
      margin: "-6px 0 14px",
      display: "flex", alignItems: "center", gap: 6,
      fontSize: 11.5, color: "var(--c-ghost)",
    }}>
      <BookOpen size={11} strokeWidth={2} />
      <span>{agentHistoryNote(count)}</span>
    </div>
  );
}

/** The reports of the agents a session gave work to, which the backend
 *  handed it in a turn of its own, as the chat shows them: one quiet line.
 *  The reports themselves are on their result cards above. */
function AgentResultsNote({ count, request }: { count: number; request: string | null }) {
  return (
    <div className="fade-in" style={{
      margin: "-6px 0 14px",
      display: "flex", alignItems: "center", gap: 6,
      fontSize: 11.5, color: "var(--c-ghost)",
    }}>
      <Inbox size={11} strokeWidth={2} />
      <span>{agentResultsNote(count, request)}</span>
    </div>
  );
}

/** A message another agent sent this session with its `send_message` tool,
 *  as the chat shows it: the sender, then what it wrote. The sender's name
 *  is its title now, else the one it had when it wrote. */
function AgentMessageCard({ message }: { message: AgentMessage }) {
  const sender = useAppStore(s => (message.fromId ? s.sessions.find(x => x.id === message.fromId) : undefined));
  const name = sender?.title?.trim() || message.fromTitle;
  const folder = folderName(sender?.project_path) || null;
  return (
    <div className="fade-in" style={{
      margin: "4px 0 14px",
      borderRadius: 10,
      border: "1px solid var(--c-brd)",
      background: "var(--c-srf)",
      overflow: "hidden",
    }}>
      <div style={{
        display: "flex", alignItems: "center", gap: 7,
        padding: "8px 12px 7px",
        borderBottom: "1px solid var(--c-brd)",
        fontSize: 11.5, color: "var(--c-dim)",
      }}>
        <MessagesSquare size={12} strokeWidth={2} />
        <span>Message from</span>
        <span style={{ fontWeight: 600, color: "var(--c-high)" }}>{name}</span>
        {folder && (
          <span style={{ color: "var(--c-ghost)", fontFamily: "var(--font-mono)", fontSize: 11 }}>{folder}</span>
        )}
      </div>
      <div style={{ padding: "9px 12px 10px", fontSize: 13, color: "var(--c-high)", lineHeight: 1.6 }}>
        <MarkdownBody text={message.body} />
      </div>
    </div>
  );
}

function MessageContentInner({ message, msgRef, range, slim }: {
  message: ChatMessage;
  msgRef?: React.RefObject<HTMLDivElement | null>;
  /** Passed to AssistantMessage: the part of a turn folded into "Worked for…". */
  range?: { from?: number; to?: number };
  slim?: boolean;
}) {
  if (message.role === "user") {
    const firstText = message.content.find(b => b.type === "text") as { text?: string } | undefined;
    const text = firstText?.text ?? "";
    const count = agentHistoryCount(text);
    if (count !== null) return <AgentHistoryNote count={count} />;
    const reports = agentResultsCount(text);
    if (reports !== null) return <AgentResultsNote count={reports} request={agentResultsRequest(text)} />;
    const fromAgent = parseAgentMessage(text);
    if (fromAgent) return <AgentMessageCard message={fromAgent} />;
  }
  // Compact-summary card short-circuit. The backend persists the
  // summary as a normal assistant row, but the body opens with the
  // marker — pull the body text out, strip the marker, hand it to
  // CompactSummaryCard so the user gets the dedicated card UI instead
  // of a wall-of-prose assistant turn.
  if (message.role === "assistant") {
    const firstText = message.content.find(b => b.type === "text") as
      | { type: "text"; text: string }
      | undefined;
    const raw = firstText?.text ?? "";
    if (raw.trimStart().startsWith(COMPACT_SUMMARY_MARKER)) {
      const body = raw
        .trimStart()
        .slice(COMPACT_SUMMARY_MARKER.length)
        .replace(/^\s*\n?/, "");
      return <CompactSummaryCard summary={body} timestamp={message.timestamp} />;
    }
  }

  if (message.role === "system") {
    // Inline dispatch-permission card (non-blocking, lives in chat feed).
    const permBlock = message.content.find(b => b.type === "dispatch_permission") as import("@/types/chat").DispatchPermissionBlock | undefined;
    if (permBlock) {
      return <DispatchPermissionCard block={permBlock} />;
    }

    // Inline spawn-agent card (editable form on a gap, result card otherwise).
    const spawnBlock = message.content.find(b => b.type === "spawn_form") as import("@/types/chat").SpawnFormBlock | undefined;
    if (spawnBlock) return <SpawnFormCard block={spawnBlock} />;

    // Dispatch inline cards — show in Fleet chat AND right panel
    const pendingBlock = message.content.find(b => b.type === "dispatch_pending") as import("@/types/chat").DispatchPendingBlock | undefined;
    if (pendingBlock) return <DispatchPendingCard block={pendingBlock} />;

    const resultBlock = message.content.find(b => b.type === "dispatch_result") as import("@/types/chat").DispatchResultBlock | undefined;
    if (resultBlock) return <DispatchResultCard block={resultBlock} />;

    // Proactive agent report — show as attributed card in Fleet chat
    const reportBlock = message.content.find(b => b.type === "agent_report") as import("@/types/chat").AgentReportBlock | undefined;
    if (reportBlock) return <AgentReportCard block={reportBlock} />;

    // Artifact produced by a dispatched agent
    const artifactBlock = message.content.find(b => b.type === "artifact") as ArtifactBlock | undefined;
    if (artifactBlock) return <ArtifactCard block={artifactBlock} />;

    // OAuth / bridge auth-required info card — amber, non-blocking.
    const authBlock = message.content.find(b => b.type === "auth_required") as import("@/types/chat").AuthRequiredBlock | undefined;
    if (authBlock) return <AuthRequiredCard block={authBlock} />;

    // Sign-in card: the session's CLI agent isn't signed in. Signs it in and
    // resumes the prompt on success.
    const cliLoginBlock = message.content.find(b => b.type === "cli_login") as import("@/types/chat").CliLoginBlock | undefined;
    if (cliLoginBlock) return <CliLoginCard block={cliLoginBlock} messageId={message.id} />;

    // Fix-it card: the session's turn on a server didn't start, and how to
    // fix why.
    const refusalBlock = message.content.find(b => b.type === "remote_refusal") as import("@/types/chat").RemoteRefusalBlock | undefined;
    if (refusalBlock) return <RemoteRefusalCard block={refusalBlock} messageId={message.id} />;

    // Legacy text-based system messages. Errors get a more prominent
    // card so failures in Create PR / branch ops / WS / agent runs
    // can't be missed mid-conversation — the previous styling was so
    // muted the user mistook failed PR attempts for silent no-ops.
    const text = message.content.find(b => b.type === "text")?.text ?? "";
    // Errors route through the one shared in-chat error surface, so every
    // failure (WS / provider, git ops, a rejected slash command) looks the
    // same and adapts to light/dark via the --c-err* tokens.
    if (text.startsWith("Task failed:")) {
      return <ChatError message={text.replace(/^Task failed:\s*/, "")} />;
    }
    // Non-error system notices (Task complete / branch ops) keep the muted
    // neutral card.
    const isResult = text.startsWith("Task complete:");
    const icon = isResult ? <CheckCircle2 size={12} /> : <ArrowRightLeft size={12} />;
    return (
      <div className="fade-in" style={{
        margin: "4px 0 14px",
        padding: "7px 12px",
        borderRadius: 8, background: "var(--c-srf)", border: "1px solid var(--c-brd)",
        display: "flex", alignItems: "flex-start", gap: 9,
        overflow: "hidden",
      }}>
        <span style={{ color: "var(--c-dim)", flexShrink: 0, marginTop: 1 }}>{icon}</span>
        <div style={{ flex: 1, minWidth: 0, display: "flex", flexDirection: "column", gap: 2 }}>
          <span style={{
            fontSize: 12.5,
            color: "var(--c-dim)",
            lineHeight: 1.5,
            wordBreak: "break-word", overflowWrap: "anywhere",
          }}>
            {text}
          </span>
        </div>
      </div>
    );
  }
  return message.role === "user"
    ? <UserMessage content={message.content} msgRef={msgRef} />
    : <AssistantMessage message={message} range={range} slim={slim} />;
}

/**
 * Memoised wrapper. ChatView re-renders on every store update (every
 * WS event ~30/sec during a stream). Without React.memo, ALL messages
 * in the conversation re-rendered on every tick — markdown re-parsing,
 * tool-call rendering, dispatch-card sub-components. With 50+ messages
 * and a 200-message conversation this was the single biggest perf
 * killer in the chat surface.
 *
 * Custom equality: a message is treated as unchanged if id + content
 * reference + cost_usd + duration_ms match. Streaming deltas mutate
 * `contentSoFar` (never an existing message), so finalised messages
 * never need to re-render. The msgRef callback is purposely excluded
 * from the comparison — it changes only for the "latest user message"
 * (used for scroll anchoring) and a stale ref one frame is invisible.
 */
export const MessageContent = React.memo(MessageContentInner, (prev, next) => {
  if (prev.message.id !== next.message.id) return false;
  if (prev.message.content !== next.message.content) return false;
  if (prev.message.cost_usd !== next.message.cost_usd) return false;
  if (prev.message.duration_ms !== next.message.duration_ms) return false;
  if (prev.message.usage !== next.message.usage) return false;
  if (prev.range?.from !== next.range?.from || prev.range?.to !== next.range?.to) return false;
  if (prev.slim !== next.slim) return false;
  return true;
});
