/**
 * Container setup and context compaction frames: progress, status and the
 * compacted transcript. Called from `WSManager.handleEvent`.
 */
import type { WSManager } from "../../ws-manager";
import type { WSServerMessage } from "@/types/chat";
import { pushChatError } from "@/stores/chat-store";
import { useUsageStore } from "@/stores/usage-store";
import { compactionOptimisticId } from "../support";
import { useChatStore } from "@/stores/chat-store";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** `container_setup` */
export function onContainerSetup(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "container_setup" }>, store: ChatStore): void {
  // A docker-run session is being made ready on its first turn:
  // pulling the image, starting the container, checking the agent is
  // in there. Surfaced inline because a cold pull runs for minutes and
  // silence is indistinguishable from a hang.
  store.setContainerSetup(sessionId, {
    step: typeof data.step === "string" ? data.step : "start",
    detail: typeof data.detail === "string" ? data.detail : "Preparing the container…",
    pct: typeof data.pct === "number" ? data.pct : null,
  });
}

/** `container_setup_done` */
export function onContainerSetupDone(_mgr: WSManager, sessionId: string, _data: Extract<WSServerMessage, { type: "container_setup_done" }>, store: ChatStore): void {
  // Ready, or failed. Either way the pill's job is over — a failure
  // arrives right behind this as a normal `error`, which routes to the
  // shared <ChatError> like every other in-chat failure.
  store.clearContainerSetup(sessionId);
}

/** `compaction_progress` */
export function onCompactionProgress(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "compaction_progress" }>, store: ChatStore): void {
  // Interim % from the streaming summariser — advance the pill bar.
  const pct = typeof data.pct === "number" ? data.pct : 0;
  const phase = typeof data.phase === "string" ? data.phase : "";
  store.updateCompactionProgress(sessionId, { pct, phase });
}

/** `compaction_status` */
export function onCompactionStatus(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "compaction_status" }>, store: ChatStore): void {
  // Backend signalled the start of a /compact or /compress flow.
  // Spin up the inline pill — the chat-view renders it between
  // messages and the streaming preview so the user sees the action
  // running. The streaming chat-input lock is driven by the
  // regular isStreaming flag already; no extra wiring needed here.
  const provider = String(data.provider ?? "claude-code");
  const command = String(data.command ?? "/compact");
  store.startCompactionPill(sessionId, { provider, command });
}

/** `compaction_done` */
export function onCompactionDone(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "compaction_done" }>, store: ChatStore): void {
  // The app-owned compactor uniformly reports char counts +
  // message count + the compact_at timestamp the backend stamped
  // on the session row. error!=null means the summariser failed
  // — clear the pill and surface the reason via the shared <ChatError>.
  //
  // Compaction takes the short-circuit path on the backend so
  // there's no `status:done` event to release the streaming
  // lock — release it here so the chat-input unlocks and the
  // streaming UI surface disappears even though no agent turn
  // ever ran.
  store.clearStreaming(sessionId);
  const err = typeof data.error === "string" && data.error ? data.error : null;
  if (err) {
    store.clearCompactionPill(sessionId);
    pushChatError(sessionId, err);
  } else {
    const preChars = typeof data.pre_chars === "number" ? data.pre_chars : null;
    const postChars = typeof data.post_chars === "number" ? data.post_chars : null;
    const preMessageCount = typeof data.pre_message_count === "number"
      ? data.pre_message_count : null;
    const compactAt = typeof data.compact_at === "string" ? data.compact_at : null;
    const model = typeof data.model === "string" ? data.model : null;
    const trigger = typeof data.trigger === "string" ? data.trigger : undefined;
    store.finalizeCompactionPill(sessionId, {
      preChars, postChars, preMessageCount, compactAt, model, trigger,
    });
    // The bridge's context reading describes the context before the
    // compaction: drop it, and the next one replaces it.
    useUsageStore.getState().clearContext(sessionId);

    // Drop the optimistic "/compact" row we appended at submit
    // time. We do this by ID rather than relying on
    // dropMessagesBefore's timestamp filter — the optimistic
    // was stamped with the client clock and compact_at uses the
    // server clock post-summariser, so any clock-skew or
    // pathologically-fast summariser leaves the optimistic with
    // timestamp >= cutoff and produces a duplicate /compact
    // bubble in chat. ID-based removal sidesteps that entirely.
    store.removeMessage(sessionId, compactionOptimisticId(sessionId));

    // Mirror the backend's hard-delete in the local store so the
    // scrollback doesn't keep showing messages that no longer
    // exist server-side. Anything older than compact_at goes.
    // We then re-add a single synthetic /compact row stamped AT
    // compact_at so the chat doesn't flash empty before the next
    // turn lands, and push the summary message the compactor
    // persisted so the user can SEE the summary that the next
    // agent turn will use as context.
    if (compactAt) {
      const cutoff = Date.parse(compactAt);
      if (!Number.isNaN(cutoff)) {
        store.dropMessagesBefore(sessionId, cutoff);
        store.addMessage(sessionId, {
          id: crypto.randomUUID(),
          role: "user",
          content: [{ type: "text", text: "/compact" }],
          timestamp: compactAt,
        });
        const summary = typeof data.summary === "string" ? data.summary : null;
        const summaryId = typeof data.summary_message_id === "string"
          ? data.summary_message_id
          : null;
        const summaryAt = typeof data.summary_at === "string"
          ? data.summary_at
          // Fall back to compact_at + 1ms if the backend somehow
          // didn't echo summary_at — keeps the row in-bounds of
          // the cutoff filter and after the /compact row.
          : new Date(cutoff + 1).toISOString();
        if (summary && summaryId) {
          store.addMessage(sessionId, {
            id: summaryId,
            role: "assistant",
            content: [{
              type: "text",
              // Mirror the exact body the backend persisted so a
              // later reload that fetches the DB row matches the
              // live render.
              text: `[fleet:compact-summary]\n${summary}`,
            }],
            timestamp: summaryAt,
          });
        }
      }
    }
  }
}
