/**
 * What comes back from Fleet's dispatches: incoming work, injected agent
 * history and results, the dispatch result, agents stopped or restarted,
 * and agent reports. Called from `WSManager.handleEvent`.
 */
import type { WSManager } from "../../ws-manager";
import type { WSServerMessage } from "@/types/chat";
import { useChatStore } from "@/stores/chat-store";
import { agentHistoryStub, agentResultsStub } from "@/lib/agent-history";
import { useAppStore } from "@/stores/app-store";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** `dispatch_incoming` */
export function onDispatchIncoming(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "dispatch_incoming" }>, store: ChatStore): void {
  // Staff dispatched a task to this agent — render the task as a
  // regular user message so the agent's chat page looks like a normal
  // conversation, and mark streaming so the thinking indicator shows
  // until the reply starts flowing in.
  store.addMessage(sessionId, {
    id: crypto.randomUUID(),
    role: "user",
    content: [{ type: "text", text: data.text }],
    timestamp: data.timestamp ?? new Date().toISOString(),
  });
  store.resetContent(sessionId);
  store.setIsStreaming(sessionId, true);
}

/** `agent_context_injected` */
export function onAgentContextInjected(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "agent_context_injected" }>, store: ChatStore): void {
  // Fleet's follow-up turn with the agent histories it asked for
  // starts. The turn before it said so on its last events; this
  // covers one whose `cost` came before the request was in its text.
  mgr.touch(sessionId);
  if (!data.continues) return;
  mgr.flushDelta(sessionId);
  mgr.flushThinking(sessionId);
  mgr.flushCitations(sessionId);
  const current = useChatStore.getState().sessions[sessionId];
  if (current && current.contentSoFar.length > 0) {
    store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), current.contentSoFar);
  }
  store.continueStreaming(sessionId);
  // The chat notes the read in one line, as it shows the stored
  // message once it is fetched (`AgentHistoryNote`).
  store.addMessage(sessionId, {
    id: `agent-history-${crypto.randomUUID()}`,
    role: "user",
    content: [{ type: "text", text: agentHistoryStub(data.session_ids ?? []) }],
    timestamp: new Date().toISOString(),
  });
}

/** `agent_results_injected` */
export function onAgentResultsInjected(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "agent_results_injected" }>, store: ChatStore): void {
  // Every agent the session gave work to for one request is done, and
  // the backend starts the session's turn with their reports itself:
  // nobody typed it. The chat notes it in one line, as it shows the
  // stored message once it is fetched (`AgentResultsNote`), and the
  // turn streams like any other. It may come right after a turn of the
  // user's, or start from idle.
  mgr.touch(sessionId);
  mgr.flushDelta(sessionId);
  mgr.flushThinking(sessionId);
  mgr.flushCitations(sessionId);
  const before = useChatStore.getState().sessions[sessionId];
  if (before && before.contentSoFar.length > 0) {
    store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), before.contentSoFar);
  }
  store.addMessage(sessionId, {
    id: `agent-results-${crypto.randomUUID()}`,
    role: "user",
    content: [{
      type: "text",
      text: agentResultsStub(data.count ?? 0, data.request ?? null),
    }],
    timestamp: new Date().toISOString(),
  });
  if (before?.isStreaming) {
    store.continueStreaming(sessionId);
  } else {
    store.resetContent(sessionId);
    store.setIsStreaming(sessionId, true);
  }
}

/** `agent_message_injected` */
export function onAgentMessageInjected(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "agent_message_injected" }>, store: ChatStore): void {
  // Another agent wrote to this session with its `send_message` tool, and
  // the backend starts the session's turn with the message: nobody typed
  // it here. The chat shows it as that agent's message (`AgentMessageCard`),
  // as it shows the stored one once it is fetched, and the turn streams
  // like any other. It may come right after another turn, or start from
  // idle.
  mgr.touch(sessionId);
  mgr.flushDelta(sessionId);
  mgr.flushThinking(sessionId);
  mgr.flushCitations(sessionId);
  const before = useChatStore.getState().sessions[sessionId];
  if (before && before.contentSoFar.length > 0) {
    store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), before.contentSoFar);
  }
  // A window that attached mid-turn may show the card already (the reload
  // keeps it, `reloadTranscript`): the replayed frame doesn't add another.
  const shown = !!data.message_id
    && (before?.messages ?? []).some((m) => m.id === data.message_id);
  if (!shown) {
    store.addMessage(sessionId, {
      id: data.message_id || `agent-message-${crypto.randomUUID()}`,
      role: "user",
      content: [{ type: "text", text: data.text }],
      timestamp: new Date().toISOString(),
    });
  }
  if (before?.isStreaming) {
    store.continueStreaming(sessionId);
  } else {
    store.resetContent(sessionId);
    store.setIsStreaming(sessionId, true);
  }
}

/** `dispatch_result` */
export function onDispatchResult(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "dispatch_result" }>, store: ChatStore): void {
  // Remove the pending card for this agent, replace with result card
  const pendingId = `pending-${data.target_id}`;
  // Cancel any in-flight aux flushes targeting this dispatch.
  // The preview is about to be cleared and the sub-agent task
  // ended; pending tokens would land on a wiped buffer.
  if (data.target_id) {
    mgr.flushAuxPrefix(`${sessionId}::${String(data.target_id)}::`);
  }
  store.removeMessage(sessionId, pendingId);
  // Drop the live preview buffer — the final summary card replaces it.
  store.clearDispatchPreview(data.target_id);
  // Cancel the orphan-expire timer — result arrived in time.
  const orphanKey = `${sessionId}:${pendingId}`;
  const t = mgr._orphanTimers.get(orphanKey);
  if (t) {
    clearTimeout(t);
    mgr._orphanTimers.delete(orphanKey);
  }
  // ── Mirror into the sub-agent pipeline ──
  // Flip the matching Tasks card to Completed / Failed and
  // surface the final summary on the Agent pane. task_id was
  // set on dispatch_ack as target_id; if no task exists (e.g.
  // result arrived for a target we never saw an ack for, rare)
  // this is a safe no-op because endSubagent gates on presence.
  if (data.target_id) {
    const taskId = String(data.target_id);
    const task = useChatStore.getState().sessions[sessionId]?.subagentTasks[taskId];
    store.endSubagent(
      sessionId,
      taskId,
      data.success !== false ? "completed" : "failed",
      data.summary || null,
      task
        ? { totalTokens: task.totalTokens, toolUses: task.toolUses, durationMs: Date.now() - task.startedAt }
        : null,
    );
  }
  // Agent name + project path: backend now includes both on the
  // live event so the card renders correctly even before the
  // sessions list has hydrated. Falls back to the app-store
  // lookup for older backends that don't emit `target_name`.
  const app2 = useAppStore.getState();
  const targetSession = app2.sessions.find(s => s.id === data.target_id);
  const agentName =
    (typeof data.target_name === "string" && data.target_name) ||
    targetSession?.title ||
    (typeof data.target_id === "string" ? data.target_id.slice(0, 8) : "agent");
  const projectPath =
    (typeof data.project_path === "string" && data.project_path) ||
    targetSession?.project_path ||
    undefined;

  store.addMessage(sessionId, {
    id: crypto.randomUUID(),
    role: "system",
    content: [{
      type: "dispatch_result",
      agent_id: data.target_id,
      agent_name: agentName,
      task: data.task || "",
      success: data.success !== false,
      summary: data.summary || "Task completed",
      ...(projectPath ? { project_path: projectPath } : {}),
    }],
    timestamp: new Date().toISOString(),
  });

  // If the backend extracted artifacts, emit each one as its own system
  // message so they render as interactive ArtifactCards in the chat feed.
  if (data.artifacts && data.artifacts.length > 0) {
    for (const artifact of data.artifacts) {
      store.addMessage(sessionId, {
        id: crypto.randomUUID(),
        role: "system",
        content: [{
          type: "artifact",
          artifact_id: artifact.artifact_id,
          artifact_type: artifact.artifact_type,
          name: artifact.name,
          content: artifact.content,
          language: artifact.language,
          size_bytes: artifact.size_bytes,
          created_by: artifact.created_by ?? data.target_id,
          agent_name: artifact.agent_name ?? agentName,
        }],
        timestamp: new Date().toISOString(),
      });
    }
  }
}

/** `agent_stopped` */
export function onAgentStopped(_mgr: WSManager, _sessionId: string, data: Extract<WSServerMessage, { type: "agent_stopped" }>, _store: ChatStore): void {
  useAppStore.getState().updateSession(data.target_id, { status: "stopped" });
}

/** `agent_restarted` */
export function onAgentRestarted(_mgr: WSManager, _sessionId: string, data: Extract<WSServerMessage, { type: "agent_restarted" }>, _store: ChatStore): void {
  useAppStore.getState().updateSession(data.target_id, { status: "idle" });
}

/** `agent_report` */
export function onAgentReport(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "agent_report" }>, store: ChatStore): void {
  // Proactive message from a dispatched agent back to Fleet
  store.addMessage(sessionId, {
    id: crypto.randomUUID(),
    role: "system",
    content: [{
      type: "agent_report",
      agent_id: data.agent_id,
      agent_name: data.agent_name,
      message: data.message,
      level: data.level ?? "info",
    }],
    timestamp: new Date().toISOString(),
  });
}
