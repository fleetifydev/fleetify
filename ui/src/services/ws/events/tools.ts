/**
 * Tool and subagent frames of a turn: a tool starting, updating and ending,
 * and the subagents a turn runs. Called from `WSManager.handleEvent`.
 */
import type { WSManager } from "../../ws-manager";
import type { WSServerMessage } from "@/types/chat";
import { useAppStore } from "@/stores/app-store";
import { useUsageStore } from "@/stores/usage-store";
import { useChatStore } from "@/stores/chat-store";
import { sessionCapabilities } from "@/lib/session-backends";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** `subagent_start` */
export function onSubagentStart(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "subagent_start" }>, store: ChatStore): void {
  if (!data.task_id) return;
  store.startSubagent(sessionId, {
    id: String(data.task_id),
    toolUseId: data.tool_use_id ? String(data.tool_use_id) : null,
    description: String(data.description ?? "Agent"),
    taskType: data.task_type ? String(data.task_type) : null,
    kind: data.kind ? String(data.kind) : null,
  });
  // a command the agent left running shows in Tasks; it does not open panes.
  // Its panes open only for a session that has them.
  if (data.kind !== "local_bash" && sessionId === useAppStore.getState().activeSessionId && sessionCapabilities(sessionId).files) {
    try {
      useAppStore.getState().addWorkspaceView("tasks");
      useAppStore.getState().addWorkspaceView("process");
    } catch { /* hydrating */ }
  }
}

/** `subagent_progress` */
export function onSubagentProgress(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "subagent_progress" }>, store: ChatStore): void {
  if (!data.task_id) return;
  store.updateSubagentProgress(
    sessionId,
    String(data.task_id),
    {
      totalTokens: Number(data.total_tokens ?? 0),
      toolUses: Number(data.tool_uses ?? 0),
      durationMs: Number(data.duration_ms ?? 0),
    },
    data.last_tool_name ? String(data.last_tool_name) : null,
  );
}

/** `subagent_end` */
export function onSubagentEnd(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "subagent_end" }>, store: ChatStore): void {
  if (!data.task_id) return;
  // Drain any pending sub-agent stream tokens so endSubagent
  // doesn't truncate the trailing 16ms of reasoning/text. The
  // store's endSubagent wipes streamingText/streamingThinking
  // unconditionally, so we MUST flush first.
  mgr.flushAuxPrefix(`${sessionId}::${String(data.task_id)}::`);
  const status = data.status === "failed" || data.status === "stopped"
    ? data.status
    : "completed";
  const usage = (
    typeof data.total_tokens === "number" ||
    typeof data.tool_uses === "number" ||
    typeof data.duration_ms === "number"
  )
    ? {
        totalTokens: Number(data.total_tokens ?? 0),
        toolUses: Number(data.tool_uses ?? 0),
        durationMs: Number(data.duration_ms ?? 0),
      }
    : null;
  store.endSubagent(
    sessionId,
    String(data.task_id),
    status as "completed" | "failed" | "stopped",
    data.summary ? String(data.summary) : null,
    usage,
  );
}

/** `tool_start` */
export function onToolStart(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "tool_start" }>, store: ChatStore): void {
  useUsageStore.getState().clearLive(sessionId, "thinking"); // it acts now
  // Commit any text that streamed BEFORE the tool fired so the
  // tool_use block lands in chronological order. Without this
  // flush, buffered tokens land after the tool block (the delta
  // timer hasn't fired yet) and the chat reads "tool, then the
  // sentence that introduced it" — out of sequence.
  mgr.flushDelta(sessionId);
  const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
  // Commit any accumulated thinking BEFORE the tool fires so the
  // reasoning lands above the tool block in chat order. Without
  // this flush, Codex's one-big-reasoning-blob-then-tools pattern
  // collapses into "Thinking ... then sequence of tools" — the
  // reasoning never interleaves between tool batches the way
  // Claude Code Desktop renders it.
  if (!ptid) mgr.flushThinking(sessionId);
  if (ptid) {
    // Drain any pending sub-agent text/thinking BEFORE the tool
    // block lands so the inner activity log stays in
    // chronological order (same concern flushDelta solves for
    // the parent stream).
    mgr.flushAuxPrefix(`${sessionId}::${ptid}::`);
    // Sub-agent tool — store on the task's content log, NOT in
    // the parent's contentSoFar (which would leak it into the
    // main chat).
    store.addSubagentToolCall(sessionId, ptid, data.tool_id, data.name, data.input ?? {});
    store.pushSubagentContent(sessionId, ptid, {
      type: "tool_use",
      tool_id: data.tool_id,
      tool_name: data.name,
      tool_kind: data.tool_kind,
      input: data.input ?? {},
    });
    return;
  }
  // Parent tool — existing path. Lands inline in chat AND the
  // processLog for the agent activity feed.
  store.addToolCall(sessionId, data.tool_id, data.name, data.input ?? {});
  store.pushContentBlock(sessionId, {
    type: "tool_use",
    tool_id: data.tool_id,
    tool_name: data.name,
    tool_kind: data.tool_kind,
    input: data.input ?? {},
  });
  store.pushProcessEvent(sessionId, {
    id: crypto.randomUUID(),
    tool_id: data.tool_id,
    name: data.name,
    input: data.input ?? {},
    startedAt: Date.now(),
    endedAt: null,
    status: "running",
  });
}

/** `tool_update` */
export function onToolUpdate(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "tool_update" }>, store: ChatStore): void {
  if (!data.tool_id || !data.input || typeof data.input !== "object") return;
  const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
  if (ptid) {
    // Update the in-flight tool's input inside the sub-agent.
    // resolveSubagentToolCall + addSubagentToolCall would clear
    // and re-add; instead patch by re-adding with merged input.
    const task = store.sessions[sessionId]?.subagentTasks[ptid];
    const cur = task?.activeToolCalls[String(data.tool_id)];
    const mergedInput = {
      ...(cur?.input ?? {}),
      ...(data.input as Record<string, unknown>),
    };
    store.addSubagentToolCall(
      sessionId, ptid, String(data.tool_id),
      cur?.name ?? "unknown", mergedInput,
    );
    return;
  }
  store.updateProcessEvent(
    sessionId,
    String(data.tool_id),
    data.input as Record<string, unknown>,
  );
}

/** `tool_end` */
export function onToolEnd(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "tool_end" }>, store: ChatStore): void {
  // Same ordering concern as tool_start: flush any buffered text
  // first so the tool_result block sits where it actually
  // happened in the stream, not after later prose.
  mgr.flushDelta(sessionId);
  const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
  if (ptid) {
    // Drain pending sub-agent text/thinking so the tool_result
    // lands after the prose that introduced it inside the inner log.
    mgr.flushAuxPrefix(`${sessionId}::${ptid}::`);
    store.resolveSubagentToolCall(sessionId, ptid, String(data.tool_id));
    store.pushSubagentContent(sessionId, ptid, {
      type: "tool_result",
      tool_id: String(data.tool_id),
      output: String(data.output ?? ""),
      is_error: !!data.is_error,
    });
    return;
  }
  store.resolveToolCall(sessionId, data.tool_id);
  store.completeProcessEvent(sessionId, data.tool_id, data.output ?? "", !!data.is_error);
  store.pushContentBlock(sessionId, {
    type: "tool_result",
    tool_id: String(data.tool_id),
    output: String(data.output ?? ""),
    is_error: !!data.is_error,
  });
}
