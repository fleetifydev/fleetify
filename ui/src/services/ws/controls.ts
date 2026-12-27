/**
 * Everything else the UI tells a session: answers to permission, question
 * and plan cards, model and config switches, auth codes, stop, disconnect,
 * and whether it is streaming. Methods of `WSManager`, moved here as
 * functions taking the manager.
 */
import { demoAct, isDemo } from "@/components/fleet/demo-fleet";
import { useChatStore } from "@/stores/chat-store";
import { sessionFacts, toolKind } from "@/lib/product-facts";
import { lastSends, loadAnalytics } from "./support";
import { isDisplayOnlySession } from "@/lib/session-backends";
import { useAppStore } from "@/stores/app-store";
import { _sendOrQueue } from "./socket";
import { CONTROL_TTL_MS } from "@/services/ws-resume";
import type { WSManager } from "../ws-manager";

/** `WSManager.sendPermissionResponse`. */
export async function sendPermissionResponse(mgr: WSManager, sessionId: string, id: string, approved: boolean, always: boolean, message?: string) {
  if (isDemo(sessionId)) { useChatStore.getState().setPermissionRequest(sessionId, null); demoAct(sessionId, approved ? "answer" : "stop"); return; }
  // How long the agent waited on the user, and the answer: read before
  // the card is cleared. The tool's kind only, never its command or path.
  const asked = useChatStore.getState().sessions[sessionId]?.permissionRequest;
  const sameAsk = asked?.id === id;
  const facts = sessionFacts(sessionId);
  // Nothing at all for a display-only session (another backend's).
  if (!isDisplayOnlySession(sessionId)) {
    void loadAnalytics().then(({ capture }) => {
      capture("permission_answered", {
        surface: facts.surface,
        provider: facts.provider,
        tool: toolKind(sameAsk ? asked?.tool_name : null),
        decision: approved ? (always ? "allow_always" : "allow") : "deny",
        wait_ms: sameAsk && asked?.requestedAt ? Math.max(0, Date.now() - asked.requestedAt) : null,
      });
    });
  }
  const answerFields = mgr.takeAnswerFields(id, approved && always);
  useChatStore.getState().setPermissionRequest(sessionId, null);
  mgr.dropQueuedPrompt(sessionId, id);
  if (!mgr.showNextPrompt(sessionId)) {
    useAppStore.getState().updateSession(sessionId, { status: "running" });
  }
  mgr.command({
    type: "permission_response",
    session_id: sessionId,
    id, approved, always,
    ...answerFields,
    // A denial's reason, which only another backend's session takes.
    ...(!approved && message?.trim() && isDisplayOnlySession(sessionId) ? { message: message.trim() } : {}),
  }, CONTROL_TTL_MS);
}

/** `WSManager.sendAskQuestionResponse`. */
export async function sendAskQuestionResponse(mgr: WSManager, sessionId: string, id: string, answered: boolean, answers: { header?: string; question: string; selected: string[] }[]) {
  if (isDemo(sessionId)) { useChatStore.getState().setAskQuestion(sessionId, null); demoAct(sessionId, "answer"); return; }
  useChatStore.getState().setAskQuestion(sessionId, null);
  useAppStore.getState().updateSession(sessionId, { status: "running" });
  mgr.command({
    type: "ask_user_question_response",
    session_id: sessionId,
    id,
    answered,
    answers,
    ...mgr.takeDigest(id),
  }, CONTROL_TTL_MS);
}

/** `WSManager.switchModel`. */
export function switchModel(mgr: WSManager, sessionId: string, modelId: string) {
  mgr.touch(sessionId);
  mgr.command({ type: "model_switch", session_id: sessionId, model: modelId }, CONTROL_TTL_MS);
}

/** `WSManager.switchConfig`. */
export function switchConfig(mgr: WSManager, sessionId: string, configId: string, value: string) {
  mgr.touch(sessionId);
  mgr.command(
    { type: "config_switch", session_id: sessionId, config_id: configId, value },
    CONTROL_TTL_MS,
  );
}

/** `WSManager.sendAuthCode`. */
export async function sendAuthCode(mgr: WSManager, sessionId: string, code: string) {
  mgr.command({ type: "auth_code", session_id: sessionId, code }, CONTROL_TTL_MS);
}

/** `WSManager.abort`. */
export async function abort(mgr: WSManager, sessionId: string) {
  if (isDemo(sessionId)) { demoAct(sessionId, "stop"); return; }
  const facts = sessionFacts(sessionId);
  if (!isDisplayOnlySession(sessionId)) {
    void loadAnalytics().then(({ capture }) => {
      capture("turn_stopped", { surface: facts.surface, provider: facts.provider, model: facts.model });
    });
  }
  mgr.command({ type: "abort", session_id: sessionId }, CONTROL_TTL_MS);
  mgr.stopCount.set(sessionId, mgr.stopsOf(sessionId) + 1);
  mgr.queuedSends.delete(sessionId); // a message still waiting is cancelled too
  mgr.endTurnView(sessionId);
}

/** `WSManager.stopsOf`. */
export function stopsOf(mgr: WSManager, sessionId: string): number {
  return mgr.stopCount.get(sessionId) ?? 0;
}

/** `WSManager.endTurnView`. */
export function endTurnView(mgr: WSManager, sessionId: string) {
  // PRESERVE partial output before clearing the streaming
  // buffer. The user said hitting Esc mid-stream lost the
  // assistant's progress — the previous code went straight to
  // clearStreaming() which dropped contentSoFar on the floor.
  // Now we flush any buffered delta and FINALIZE whatever the
  // model produced as a real assistant message, the same way
  // the status:done path does. The user keeps the work.
  mgr.flushDelta(sessionId);
  const store = useChatStore.getState();
  const current = store.sessions[sessionId];
  if (current && current.contentSoFar.length > 0) {
    store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), current.contentSoFar);
  }
  mgr.dropTurnLeftovers(sessionId);
  mgr.clearTurnView(sessionId);
}

/** `WSManager.clearTurnView`. */
export function clearTurnView(mgr: WSManager, sessionId: string) {
  const store = useChatStore.getState();
  if (mgr.waitsForTurn(sessionId)) store.continueStreaming(sessionId);
  else store.clearStreaming(sessionId);
}

/** `WSManager.waitsForTurn`. */
export function waitsForTurn(mgr: WSManager, sessionId: string): boolean {
  // An enhance waits behind a turn too, but has no streaming view.
  const awaited = mgr.awaitedSends.get(sessionId);
  const isQueued = awaited !== undefined && !!mgr.queuedSends.get(sessionId)?.includes(awaited);
  return isQueued && mgr.isStreaming(sessionId);
}

/** `WSManager.disconnect`. */
export function disconnect(mgr: WSManager, sessionId: string) {
  // Multiplex: don't close the shared socket — just unsubscribe.
  // The shared socket stays alive for other sessions. The session's
  // turn, if one runs, is the backend's: unsubscribing ends nothing.
  if (mgr.subscribed.has(sessionId)) {
    mgr.subscribed.delete(sessionId);
    mgr._sendOrQueue({ type: "unsubscribe", session_ids: [sessionId] });
  }
  mgr.lastActivity.delete(sessionId);
  lastSends.delete(sessionId);
  mgr.mirrorRefreshes.delete(sessionId);
  mgr.transcriptReloads.delete(sessionId);
  const resubscribe = mgr.resubscribes.get(sessionId);
  if (resubscribe) clearTimeout(resubscribe.timer);
  mgr.resubscribes.delete(sessionId);
  // Following the session again starts afresh, and nothing it was sent
  // is written again.
  mgr.tracker.forget(sessionId);
  mgr.staleViews.delete(sessionId);
  mgr.stopCount.delete(sessionId);
  mgr.pending.drop(sessionId);
  mgr.awaitedSends.delete(sessionId);
  mgr.unconfirmedSends.delete(sessionId);
  mgr.queuedSends.delete(sessionId);
  mgr.promptQueue.delete(sessionId);
  for (const [id, entry] of Array.from(mgr.digests)) {
    if (entry.sessionId === sessionId) mgr.digests.delete(id);
  }

  // Cancel the pending flushes before the buffers go, so no rAF fires
  // into a store row that no longer exists: delta, thinking, and the
  // sub-agent / dispatch-preview buffers.
  mgr.dropStreamBuffers(sessionId);

  // Orphan timers are keyed `${sessionId}:${pendingId}`. We only need
  // to clear timers whose key prefix matches this session. Iterating
  // is fine — the map is bounded by recent dispatches, never huge.
  const prefix = `${sessionId}:`;
  for (const [key, timer] of mgr._orphanTimers.entries()) {
    if (key.startsWith(prefix)) {
      clearTimeout(timer);
      mgr._orphanTimers.delete(key);
    }
  }
}

/** `WSManager.isStreaming`. */
export function isStreaming(_mgr: WSManager, sessionId: string): boolean {
  return !!useChatStore.getState().sessions[sessionId]?.isStreaming;
}
