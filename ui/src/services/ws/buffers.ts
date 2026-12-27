/**
 * Stream buffers: text, thinking, auxiliary and citation deltas are batched
 * per session and flushed to the chat store on a short timer, so a fast
 * stream doesn't re-render on every token. Methods of `WSManager`, moved
 * here as functions taking the manager.
 */
import { markAuthSignedIn, useChatStore } from "@/stores/chat-store";
import type { WSManager } from "../ws-manager";

/** `WSManager.flushDelta`. */
export function flushDelta(mgr: WSManager, sessionId: string): void {
  const timer = mgr.deltaTimers.get(sessionId);
  if (timer !== undefined) {
    cancelAnimationFrame(timer);
    mgr.deltaTimers.delete(sessionId);
  }
  const text = mgr.deltaBuffers.get(sessionId);
  if (text) {
    mgr.deltaBuffers.delete(sessionId);
    // Single combined action — was two separate set() calls back-to-
    // back, which produced two patches of the giant `sessions` record
    // per vsync tick. Every store subscriber rendered twice per delta;
    // halving that is a measurable win during a long stream.
    useChatStore.getState().appendStreamAndContent(sessionId, text);
    // A reply landing confirms any in-progress sign-in succeeded —
    // flip its card to the "Signed in" state (no-op when there's none).
    markAuthSignedIn(sessionId);
  }
}

/** `WSManager.flushThinkingBuffer`. */
export function flushThinkingBuffer(mgr: WSManager, sessionId: string): void {
  const timer = mgr.thinkingTimers.get(sessionId);
  if (timer !== undefined) {
    cancelAnimationFrame(timer);
    mgr.thinkingTimers.delete(sessionId);
  }
  const text = mgr.thinkingBuffers.get(sessionId);
  if (text) {
    mgr.thinkingBuffers.delete(sessionId);
    useChatStore.getState().setStreamingThinking(sessionId, text);
  }
}

/** `WSManager.flushAux`. */
export function flushAux(mgr: WSManager, key: string): void {
  const timer = mgr.auxTimers.get(key);
  if (timer !== undefined) {
    cancelAnimationFrame(timer);
    mgr.auxTimers.delete(key);
  }
  const text = mgr.auxBuffers.get(key);
  if (!text) return;
  mgr.auxBuffers.delete(key);
  const store = useChatStore.getState();
  const [sid, targetId, kind] = key.split("::");
  if (!sid || !targetId || !kind) return;
  switch (kind) {
    case "subtext":
      store.appendSubagentStreamingText(sid, targetId, text);
      break;
    case "subthink":
      store.appendSubagentStreamingThinking(sid, targetId, text);
      break;
    case "preview-text":
      store.appendDispatchPreview(targetId, { text });
      break;
    case "preview-think":
      store.appendDispatchPreview(targetId, { thinking: text });
      break;
  }
}

/** `WSManager.flushAuxPrefix`. */
export function flushAuxPrefix(mgr: WSManager, prefix: string): void {
  for (const key of Array.from(mgr.auxBuffers.keys())) {
    if (key.startsWith(prefix)) mgr.flushAux(key);
  }
  // Cancel any orphan timers whose buffer was already drained.
  for (const [key, timer] of Array.from(mgr.auxTimers.entries())) {
    if (key.startsWith(prefix) && !mgr.auxBuffers.has(key)) {
      cancelAnimationFrame(timer);
      mgr.auxTimers.delete(key);
    }
  }
}

/** `WSManager.bufferAndScheduleFlush`. */
export function bufferAndScheduleFlush(_mgr: WSManager, key: string, text: string, buffers: Map<string, string>, timers: Map<string, number>, flush: (k: string) => void): void {
  const next = (buffers.get(key) ?? "") + text;
  buffers.set(key, next);
  if (next.length >= 32 * 1024) {
    flush(key);
  } else if (!timers.has(key)) {
    timers.set(key, requestAnimationFrame(() => flush(key)));
  }
}

/** `WSManager.flushThinking`. */
export function flushThinking(mgr: WSManager, sessionId: string): void {
  // Drain any buffered tokens into the store BEFORE we read
  // streamingThinking — otherwise the trailing 16ms-worth of tokens
  // would land in the next reasoning block instead of this one.
  mgr.flushThinkingBuffer(sessionId);
  const store = useChatStore.getState();
  const current = store.sessions[sessionId];
  const pending = (current?.streamingThinking ?? "").trim();
  if (!pending) {
    mgr.thinkingStarts.delete(sessionId);
    return;
  }
  const startedAt = mgr.thinkingStarts.get(sessionId);
  const duration_ms = startedAt ? Date.now() - startedAt : undefined;
  mgr.thinkingStarts.delete(sessionId);
  store.pushContentBlock(sessionId, { type: "thinking", text: pending, duration_ms });
  store.clearStreamingThinking(sessionId);
}

/** `WSManager.flushCitations`. */
export function flushCitations(mgr: WSManager, sessionId: string): void {
  const items = mgr.citationBuffers.get(sessionId);
  if (!items || items.length === 0) {
    mgr.citationBuffers.delete(sessionId);
    return;
  }
  useChatStore.getState().pushContentBlock(sessionId, {
    type: "citations",
    items,
  });
  mgr.citationBuffers.delete(sessionId);
}

/** `WSManager.dropTurnLeftovers`. */
export function dropTurnLeftovers(mgr: WSManager, sid: string) {
  const tt = mgr.thinkingTimers.get(sid);
  if (tt !== undefined) cancelAnimationFrame(tt);
  mgr.thinkingTimers.delete(sid);
  mgr.thinkingBuffers.delete(sid);
  mgr.thinkingStarts.delete(sid);
  mgr.citationBuffers.delete(sid);
}

/** `WSManager.dropStreamBuffers`. */
export function dropStreamBuffers(mgr: WSManager, sid: string) {
  const dt = mgr.deltaTimers.get(sid);
  if (dt !== undefined) cancelAnimationFrame(dt);
  mgr.deltaTimers.delete(sid);
  mgr.deltaBuffers.delete(sid);
  mgr.dropTurnLeftovers(sid);
  const auxPrefix = `${sid}::`;
  for (const [key, timer] of Array.from(mgr.auxTimers.entries())) {
    if (key.startsWith(auxPrefix)) {
      cancelAnimationFrame(timer);
      mgr.auxTimers.delete(key);
    }
  }
  for (const key of Array.from(mgr.auxBuffers.keys())) {
    if (key.startsWith(auxPrefix)) mgr.auxBuffers.delete(key);
  }
}
