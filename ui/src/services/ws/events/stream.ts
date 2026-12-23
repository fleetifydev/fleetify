/**
 * Frames of a streaming turn: the bridge's init, the live model and slash
 * command catalogs, text and thinking deltas, citations and search results,
 * and the turn's status. Called from `WSManager.handleEvent`, one function
 * per frame type.
 */
import type { WSManager } from "../../ws-manager";
import type { WSServerMessage } from "@/types/chat";
import { useUsageStore } from "@/stores/usage-store";
import { useChatStore } from "@/stores/chat-store";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** `init` */
export function onInit(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "init" }>, store: ChatStore): void {
  mgr.touch(sessionId);
  if ("claude_session_id" in data) store.setSdkReady(sessionId, true);
}

/** `available_models_update` */
export function onAvailableModelsUpdate(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "available_models_update" }>, store: ChatStore): void {
  const models = Array.isArray(data.models)
    ? (data.models as Array<{ id?: unknown; label?: unknown }>)
        .filter((m) => typeof m.id === "string")
        .map((m) => ({
          id: String(m.id),
          label: typeof m.label === "string" ? m.label : String(m.id),
        }))
    : [];
  const current =
    typeof data.current_model === "string" ? data.current_model : "";
  store.setDynamicModels(sessionId, models, current);
}

/** `slash_commands_update` */
export function onSlashCommandsUpdate(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "slash_commands_update" }>, store: ChatStore): void {
  const commands = Array.isArray(data.commands)
    ? (data.commands as Array<{ name?: unknown; description?: unknown }>)
        .filter((c) => typeof c.name === "string")
        .map((c) => ({
          name: String(c.name),
          description:
            typeof c.description === "string" ? c.description : "",
        }))
    : [];
  store.setDynamicCommands(sessionId, commands);
}

/** `message_delta` */
export function onMessageDelta(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "message_delta" }>, _store: ChatStore): void {
  mgr.touch(sessionId);
  useUsageStore.getState().clearLive(sessionId, "thinking"); // it is writing now
  const text = data.delta?.text ?? "";
  if (!text) return;
  // Route to sub-agent buffer when the event is tagged.
  const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
  if (ptid) {
    // Sub-agent text streams used to setState per token, same
    // problem the parent message_delta path already solved.
    // Coalesce on the 16ms cadence via the shared aux buffer.
    mgr.bufferAndScheduleFlush(
      `${sessionId}::${ptid}::subtext`,
      text,
      mgr.auxBuffers,
      mgr.auxTimers,
      (k) => mgr.flushAux(k),
    );
    return;
  }
  // Parent-session text: accumulate + arm a vsync-aligned flush
  // via requestAnimationFrame (avoids per-token renders, and
  // matches the display refresh rate so ProMotion screens get
  // 120Hz streaming instead of the old 60Hz cap from
  // setTimeout(..., 16)'s wallclock cadence).
  const next = (mgr.deltaBuffers.get(sessionId) ?? "") + text;
  mgr.deltaBuffers.set(sessionId, next);
  // Hard cap: flush eagerly when a single buffered chunk crosses 32KB
  // so very long uninterrupted token streams don't blow up memory.
  if (next.length >= 32 * 1024) {
    mgr.flushDelta(sessionId);
  } else if (!mgr.deltaTimers.has(sessionId)) {
    mgr.deltaTimers.set(sessionId, requestAnimationFrame(() => mgr.flushDelta(sessionId)));
  }
}

/** `thinking` */
export function onThinking(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "thinking" }>, _store: ChatStore): void {
  if (!("text" in data)) return;
  const text = String(data.text);
  if (!text) return;
  const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
  if (ptid) {
    // Sub-agent thinking — coalesce 16ms-worth of tokens into one
    // setState. Without this every reasoning token in a sub-agent
    // turn caused a fresh render of the entire sessions tree.
    mgr.bufferAndScheduleFlush(
      `${sessionId}::${ptid}::subthink`,
      text,
      mgr.auxBuffers,
      mgr.auxTimers,
      (k) => mgr.flushAux(k),
    );
  } else {
    // Stamp the start time on the first delta of a fresh burst so
    // flushThinking can attach an accurate duration_ms to the
    // committed block.
    if (!mgr.thinkingStarts.has(sessionId) && !mgr.thinkingBuffers.has(sessionId)) {
      mgr.thinkingStarts.set(sessionId, Date.now());
    }
    // Parent thinking — same 16ms coalesce as message_delta. A
    // verbose reasoning burst (Claude extended thinking, Codex
    // <reasoning>) used to fire setStreamingThinking per token —
    // hundreds of renders per turn.
    mgr.bufferAndScheduleFlush(
      sessionId,
      text,
      mgr.thinkingBuffers,
      mgr.thinkingTimers,
      (k) => mgr.flushThinkingBuffer(k),
    );
  }
}

/** `citation` */
export function onCitation(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "citation" }>, _store: ChatStore): void {
  // Search-grounded providers (Perplexity) emit one of these per
  // URL after the text streaming completes. Buffer until status:
  // done so we can attach a single CitationBlock to the final
  // message in chronological order.
  const url = typeof data.url === "string" ? data.url : "";
  if (!url) return;
  const buf = mgr.citationBuffers.get(sessionId) ?? [];
  buf.push({
    url,
    title: typeof data.title === "string" ? data.title : undefined,
    snippet: typeof data.snippet === "string" ? data.snippet : undefined,
    kind: "citation",
  });
  mgr.citationBuffers.set(sessionId, buf);
}

/** `search_result` */
export function onSearchResult(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "search_result" }>, _store: ChatStore): void {
  const url = typeof data.url === "string" ? data.url : "";
  const title = typeof data.title === "string" ? data.title : "";
  if (!url || !title) return;
  const buf = mgr.citationBuffers.get(sessionId) ?? [];
  buf.push({
    url,
    title,
    snippet: typeof data.snippet === "string" ? data.snippet : undefined,
    date: typeof data.date === "string" ? data.date : undefined,
    kind: "search_result",
  });
  mgr.citationBuffers.set(sessionId, buf);
}

/** `status` */
export function onStatus(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "status" }>, store: ChatStore): void {
  if ("status" in data && data.status === "done") {
    useUsageStore.getState().clearLive(sessionId); // the turn is over: nothing is going on
    mgr.flushDelta(sessionId); // Commit any buffered text before finalizing
    // Flush trailing thinking that never got a follow-up tool — keeps
    // the reasoning visible on the persisted message instead of
    // dropping it with clearStreaming.
    mgr.flushThinking(sessionId);
    mgr.flushCitations(sessionId);
    // Re-read FRESH state here — the `store` reference captured at
    // the top of dispatchEvent is a snapshot taken BEFORE the flush
    // calls above mutated the store. Reading `store.sessions[id]`
    // would see the pre-flush contentSoFar (empty), skip finalize,
    // then clearStreaming would wipe the buffered text — so the
    // assistant bubble would never appear in the live view (only
    // after navigate-away-and-back, which forces a DB refetch).
    // This bug bit any bridge whose entire turn arrives in a
    // single MessageDelta + Status pair (Antigravity print mode,
    // dispatched-task summaries, etc).
    const current = useChatStore.getState().sessions[sessionId];
    if (current && current.contentSoFar.length > 0) {
      store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), current.contentSoFar);
    }
    // Fleet's turn asked for agent histories: its answer comes in a
    // follow-up turn of the same exchange, which stays streaming.
    if (data.continues) store.continueStreaming(sessionId);
    else {
      mgr.clearTurnView(sessionId);
      // what the agent left running ended with its turn
      useChatStore.getState().settleSubagents(sessionId);
      // A transcript reload that failed while the turn ran is tried
      // again now that it has ended, unless the next one is about to start.
      if (!mgr.waitsForTurn(sessionId) && mgr.staleViews.delete(sessionId)) void mgr.reloadTranscript(sessionId);
    }
  }
}
