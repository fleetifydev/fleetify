/**
 * Fleet dispatch frames on the dispatching session: the acknowledgement, the
 * spawn form, progress and the dispatched agent's stream.
 * Called from `WSManager.handleEvent`.
 */
import type { WSManager } from "../../ws-manager";
import type { WSServerMessage } from "@/types/chat";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** `dispatch_ack` */
export function onDispatchAck(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "dispatch_ack" }>, store: ChatStore): void {
  // Resolve agent name from the app store
  const app = useAppStore.getState();
  const dispatchTarget = app.sessions.find(s => s.id === data.target_id);
  const dispatchName = dispatchTarget?.title ?? data.target_id?.slice(0, 8) ?? "agent";
  const pendingId = `pending-${data.target_id}`;

  // ── Parallel-dispatch tolerance ──
  // Two dispatches to the SAME agent in flight at once: the second
  // ack used to overwrite the first's pending message AND clear
  // its preview buffer (mid-stream, so the user lost the live
  // preview they were watching). The orphan timer also got
  // overwritten — first dispatch's lost-track guard cancelled.
  // Pragmatic fix: if a pending card already exists for this
  // target, DON'T duplicate the message or reset the preview;
  // just refresh the orphan timer so the most recent ack
  // re-arms the 10-minute window. The two parallel dispatches
  // collapse into one visible card — accepted degradation for a
  // rare case (sequential is the common path; the SDK serializes
  // sends to a single bridge anyway).
  // `tool_card`: the MCP `dispatch_to_agent` path (a non-staff agent
  // dispatching a sub-agent) already renders a "Dispatched: …" tool
  // row in the chat, so we MUST NOT add a duplicate "Dispatching…"
  // pending bubble — but we STILL want the Tasks/Agent pane card. The
  // Fleet's own dispatch paths have no tool row, so they get the
  // pending bubble too.
  const silent = !!data.tool_card;
  const sess = useChatStore.getState().sessions[sessionId];
  const alreadyPending = !!sess?.messages.some(m => m.id === pendingId);
  const alreadyTask = !!sess?.subagentTasks?.[String(data.target_id)];

  // Chat pending bubble + preview buffer — staff dispatches only.
  if (!silent && !alreadyPending) {
    store.addMessage(sessionId, {
      id: pendingId,
      role: "system",
      content: [{
        type: "dispatch_pending",
        agent_id: data.target_id,
        agent_name: dispatchName,
        task: data.task || "",
      }],
      timestamp: new Date().toISOString(),
    });
    // Initialise empty preview buffer so the streaming card can
    // render immediately (even before any deltas arrive).
    store.clearDispatchPreview(data.target_id);
    store.appendDispatchPreview(data.target_id, {});
  }

  // ── Mirror into the unified sub-agent pipeline ── (EVERY path)
  // Fleet dispatch is semantically a sub-agent run (parent → worker →
  // result back). Surface it through the same Tasks pane / Agent pane
  // that Claude's Task tool and Codex's spawnAgent feed. task_id = the
  // target agent's session id; dedup on the task already existing so
  // parallel dispatches to one target collapse into a single card.
  if (data.target_id && !alreadyTask) {
    const desc = (data.task || dispatchName).split("\n")[0] || dispatchName;
    store.startSubagent(sessionId, {
      id: String(data.target_id),
      toolUseId: null,  // Fleet dispatch isn't triggered by a tool_use block
      description: desc.length > 80 ? desc.slice(0, 80) + "…" : desc,
      taskType: dispatchName,  // worker agent name → shown as task type
    });
    // Auto-open Tasks + Agent panes for the active session, same
    // trigger as Claude/Codex sub-agents.
    if (sessionId === useAppStore.getState().activeSessionId) {
      try {
        useAppStore.getState().addWorkspaceView("tasks");
        useAppStore.getState().addWorkspaceView("process");
      } catch { /* hydrating */ }
    }
  }
  // Proactively subscribe the target session to the shared
  // socket. Without this, the WS multiplex stays unsubscribed
  // for any target that the user hasn't opened recently — and
  // the backend's `dispatch_incoming` event (sent on the
  // target's channel the moment the bridge picks up the task)
  // gets dropped. dispatch_incoming is the ONLY signal that
  // sets `isStreaming = true` for the target session, so when
  // the user navigates into that agent's chat afterwards the
  // "Thinking…" indicator never appears even though the agent
  // is working. Subscribing here means the target's channel is
  // live the moment the ack lands; subsequent dispatch_incoming
  // / message_delta / status events flow into the target's
  // chat-store as if the user had been watching all along.
  if (data.target_id) {
    mgr.ensureConnected(String(data.target_id)).catch(() => {});
  }
  // Orphan-card guard. If `dispatch_result` never arrives (agent
  // crash before result emit, staff WS reconnect mid-dispatch,
  // backend died, etc.), the pending card would otherwise stay
  // visible forever and look like a hung dispatch. After 10
  // minutes we replace it with a clear "lost track" result card.
  // Always re-arm — even on duplicate acks for collapsed parallel
  // dispatches, the freshest ack defines the deadline.
  const orphanKey = `${sessionId}:${pendingId}`;
  const existing = mgr._orphanTimers.get(orphanKey);
  if (existing) clearTimeout(existing);
  mgr._orphanTimers.set(orphanKey, setTimeout(() => {
    const cur = useChatStore.getState().sessions[sessionId]?.messages ?? [];
    if (cur.some(m => m.id === pendingId)) {
      store.removeMessage(sessionId, pendingId);
      store.clearDispatchPreview(data.target_id);
      store.addMessage(sessionId, {
        id: `lost-${data.target_id}-${Date.now()}`,
        role: "system",
        content: [{
          type: "dispatch_result",
          agent_id: data.target_id,
          agent_name: dispatchName,
          task: data.task || "",
          success: false,
          summary: "Lost track of this dispatch — no result returned within 10 minutes. The agent may still be working in the background, or the connection dropped. Open the agent to check.",
        }],
        timestamp: new Date().toISOString(),
      });
    }
    mgr._orphanTimers.delete(orphanKey);
  }, 10 * 60 * 1000));
}

/** `spawn_form` */
export function onSpawnForm(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "spawn_form" }>, store: ChatStore): void {
  // Inline "create agent" card in the staff transcript. Mirrors the
  // dispatch_pending pattern: append a system message carrying the
  // block; the SpawnFormCard renders/edits it and posts Create itself.
  store.addMessage(sessionId, {
    id: `spawn-${data.request_id}`,
    role: "system",
    content: [{
      type: "spawn_form",
      request_id: data.request_id,
      draft: data.draft,
      gaps: data.gaps,
      status: data.status,
      created_session_id: data.created_session_id,
      error: data.error,
      clamp_refused: data.clamp_refused,
    }],
    timestamp: new Date().toISOString(),
  });
}

/** `dispatch_progress` */
export function onDispatchProgress(_mgr: WSManager, _sessionId: string, data: Extract<WSServerMessage, { type: "dispatch_progress" }>, store: ChatStore): void {
  // Lifecycle status from the backend dispatch handler. Drives the
  // status badge on the pending card so the user can tell which
  // phase the dispatch is in (received → starting → running). The
  // backend sends "starting" the moment _run_agent_task picks up
  // the task (and had to auto-wake a stopped/error agent), then
  // "running" the instant the bridge yields its first stream
  // event. Without these events the staff stares at a silent
  // pending card for the 2-5 seconds it takes the bridge to boot.
  if (!data.target_id) return;
  const phase = data.phase as "received" | "starting" | "running" | undefined;
  const autoWoken = !!data.auto_woken;
  store.appendDispatchPreview(data.target_id, {
    ...(phase ? { phase } : {}),
    ...(autoWoken ? { autoWoken: true } : {}),
  });
}

/** `dispatch_stream` */
export function onDispatchStream(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "dispatch_stream" }>, store: ChatStore): void {
  // Live mirror of a target agent's response while it's running.
  // Backend filters to high-signal events only (text, thinking,
  // tool_start, tool_end, error). Two destinations:
  //
  //   1. The compact dispatch_pending card's preview buffer
  //      (DispatchPreview) — old surface that shows lastTool +
  //      truncated text under the chat card.
  //   2. The unified sub-agent store (subagentTasks) — feeds the
  //      Tasks pane and Agent pane the same way Claude/Codex
  //      sub-agents do. task_id = target_id (set by dispatch_ack).
  //
  // Both surfaces stay alive for now so existing users see no
  // regression; once the sub-agent panes are battle-tested we can
  // retire the compact in-chat card.
  if (!data.target_id) return;
  const kind = data.kind as string;
  const taskId = String(data.target_id);
  const hasTask = !!useChatStore.getState().sessions[sessionId]?.subagentTasks[taskId];
  if (kind === "message_delta") {
    const t = String(data.text || "");
    if (t) {
      // Coalesce both fanout writes (preview card + sub-agent
      // store) on the 16ms cadence. Without this a dispatched
      // agent's reply caused TWO setStates per token, both
      // patching the giant sessions / dispatchPreviews record.
      mgr.bufferAndScheduleFlush(
        `${sessionId}::${data.target_id}::preview-text`,
        t,
        mgr.auxBuffers,
        mgr.auxTimers,
        (k) => mgr.flushAux(k),
      );
      if (hasTask) {
        mgr.bufferAndScheduleFlush(
          `${sessionId}::${taskId}::subtext`,
          t,
          mgr.auxBuffers,
          mgr.auxTimers,
          (k) => mgr.flushAux(k),
        );
      }
    }
  } else if (kind === "thinking") {
    const t = String(data.text || "");
    if (t) {
      mgr.bufferAndScheduleFlush(
        `${sessionId}::${data.target_id}::preview-think`,
        t,
        mgr.auxBuffers,
        mgr.auxTimers,
        (k) => mgr.flushAux(k),
      );
      if (hasTask) {
        mgr.bufferAndScheduleFlush(
          `${sessionId}::${taskId}::subthink`,
          t,
          mgr.auxBuffers,
          mgr.auxTimers,
          (k) => mgr.flushAux(k),
        );
      }
    }
  } else if (kind === "tool_start") {
    store.appendDispatchPreview(data.target_id, { lastTool: String(data.tool_name || "") });
    if (hasTask && data.tool_id) {
      // Update progress with the new tool count + last_tool_name
      // so the Tasks card shows live "Running <ToolName>".
      const task = useChatStore.getState().sessions[sessionId]?.subagentTasks[taskId];
      if (task) {
        store.updateSubagentProgress(
          sessionId, taskId,
          {
            totalTokens: task.totalTokens,
            toolUses: task.toolUses + 1,
            durationMs: Date.now() - task.startedAt,
          },
          String(data.tool_name || ""),
        );
        store.addSubagentToolCall(
          sessionId, taskId,
          String(data.tool_id),
          String(data.tool_name || "tool"),
          {},
        );
        store.pushSubagentContent(sessionId, taskId, {
          type: "tool_use",
          tool_id: String(data.tool_id),
          tool_name: String(data.tool_name || "tool"),
          input: {},
        });
      }
    }
  } else if (kind === "tool_end") {
    if (data.is_error) {
      store.appendDispatchPreview(data.target_id, { errored: true });
    }
    if (hasTask && data.tool_id) {
      store.resolveSubagentToolCall(sessionId, taskId, String(data.tool_id));
      store.pushSubagentContent(sessionId, taskId, {
        type: "tool_result",
        tool_id: String(data.tool_id),
        // dispatch_stream tool_end now forwards the sub-agent's stdout/result.
        output: String(data.output ?? ""),
        is_error: !!data.is_error,
      });
    }
  } else if (kind === "cost") {
    // Live token count for the Tasks card — accumulate per-turn usage.
    if (hasTask) {
      const task = useChatStore.getState().sessions[sessionId]?.subagentTasks[taskId];
      if (task) {
        store.updateSubagentProgress(
          sessionId, taskId,
          {
            totalTokens: task.totalTokens + Number(data.total_tokens || 0),
            toolUses: task.toolUses,
            durationMs: Date.now() - task.startedAt,
          },
          task.lastToolName,
        );
      }
    }
  } else if (kind === "error") {
    store.appendDispatchPreview(data.target_id, { errored: true });
  }
}
