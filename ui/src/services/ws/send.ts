/**
 * Sending a message: the user's own send (optimistic bubble, analytics,
 * waiting out a turn still running) and the internal send Fleet and
 * routines use. Methods of `WSManager`, moved here as functions taking the
 * manager.
 */
import { demoAct, isDemo } from "@/components/fleet/demo-fleet";
import { useChatStore } from "@/stores/chat-store";
import { messageSentProps } from "@/lib/product-facts";
import { COMPACTION_MARKER, compactionOptimisticId, lastSends, loadAnalytics, type FleetTurn, type SendOrigin } from "./support";
import { isDisplayOnlySession } from "@/lib/session-backends";
import type { ImageBlock } from "@/types/chat";
import { awaitConfigPatch } from "@/lib/session-config-sync";
import { SEND_TTL_MS } from "@/services/ws-resume";
import { errorType } from "@/lib/log";
import type { Attachment } from "@/components/chat/chat-input";
import type { WSManager } from "../ws-manager";

/** `WSManager.send`. */
export async function send(mgr: WSManager, sessionId: string, text: string, attachments?: Attachment[], origin: SendOrigin = "user") {
  // a fake agent from Fleet's demo has no backend session: the demo answers for it
  if (isDemo(sessionId)) { demoAct(sessionId, "message", text); return; }
  const store = useChatStore.getState();
  store.ensureSession(sessionId);
  // Remember this prompt for the sign-in card's resume, and reset the
  // one-shot login guard — each fresh user message gets one auto-login try.
  // Not for a display-only session (another backend's): it has no sign-in
  // card here, and its message is kept nowhere but its backend.
  if (!isDisplayOnlySession(sessionId)) {
    mgr.pendingLoginPrompt.set(sessionId, { text, attachments });
    mgr.loginRetried.delete(sessionId);
  }

  // PostHog signal — captures intent (not the message body). The
  // backend's `session_start` / `cost` events already cover the
  // provider / model / tokens dimensions via the PostHog fan-out
  // from PR 1; this one adds the renderer-side latency / attachments
  // dimensions that the backend doesn't see.
  // Where it was sent (Fleet or a session), to which agent and model, and
  // in which Fleet co-pilot mode: read now, before the send changes them.
  // Only a prompt the user sends counts: not Fleet's own, nor a routine's.
  // Nothing at all for a display-only session (another backend's).
  if (origin === "user" && !isDisplayOnlySession(sessionId)) {
    const sentProps = messageSentProps(sessionId, text, attachments?.length ?? 0);
    void loadAnalytics().then(({ capture }) => {
      capture("message_sent", sentProps);
    });
  }

  // Build content blocks — images first, then text
  const imageBlocks: ImageBlock[] = (attachments ?? []).map(a => ({
    type: "image" as const,
    media_type: a.mimeType,
    data: a.data,
    preview: a.preview,
    name: a.name,
  }));
  const content = [
    ...imageBlocks,
    ...(text ? [{ type: "text" as const, text }] : []),
  ];

  // Compaction submits get a STABLE optimistic ID so the
  // compaction_done handler can target-remove this exact row when
  // the canonical synthetic /compact lands. dropMessagesBefore alone
  // isn't enough — the optimistic is stamped with the client clock
  // at submit time and the backend's compact_at uses the server
  // clock post-summariser, so any sub-millisecond clock skew (or a
  // pathologically fast summariser) can leave the optimistic with a
  // timestamp >= cutoff, producing a duplicate /compact bubble.
  const isCompactionSubmit = text.startsWith(COMPACTION_MARKER);
  const optimisticId = isCompactionSubmit
    ? compactionOptimisticId(sessionId)
    : crypto.randomUUID();
  if (isCompactionSubmit) {
    // Idempotent: if a stale optimistic from a prior compaction that
    // never received compaction_done is still in state, drop it
    // before we add this submission's row.
    store.removeMessage(sessionId, optimisticId);
  }
  store.addMessage(sessionId, {
    id: optimisticId,
    role: "user",
    content,
    timestamp: new Date().toISOString(),
  });
  // If a prior turn is still streaming, hold the wire write until
  // the bridge clears the session. The optimistic bubble is
  // already on screen above; we just defer the actual send so the
  // backend's `streaming.contains(sid)` guard doesn't silently
  // drop this one. resetContent + setIsStreaming move INSIDE the
  // gate so streaming bookkeeping flips only when we're actually
  // about to dispatch.
  //
  // Also hold the wire write until any in-flight model/tool PATCH commits:
  // the PATCH rides HTTP while this send rides WS, and the backend reads the
  // session's model at send time — without this, a just-picked model can
  // dispatch as the previous one. The optimistic bubble already rendered, so
  // there's no perceived delay. See session-config-sync.
  const stopsBefore = mgr.stopsOf(sessionId);
  await awaitConfigPatch(sessionId);
  await mgr.waitForStreamingClear(sessionId);
  if (mgr.stopsOf(sessionId) !== stopsBefore) {
    // The user stopped the session while this send waited: it isn't sent.
    store.removeMessage(sessionId, optimisticId);
    return;
  }
  store.resetContent(sessionId);
  store.setIsStreaming(sessionId, true);

  // Include image data in payload so the backend can pass them to Claude
  const images = imageBlocks.map(b => ({
    media_type: b.media_type,
    data: b.data,
  }));
  // Multiplex wire format: every outbound frame carries
  // session_id so the backend's /ws/sessions handler routes to
  // the right session.
  const payload: { type: string; session_id: string } & Record<string, unknown> = {
    type: "send",
    session_id: sessionId,
    message: text,
  };
  if (images.length > 0) payload.images = images;

  // Recorded here, not when the bubble was drawn: this is the point from
  // which the backend's next answer for the session is about this message.
  lastSends.set(sessionId, { optimisticId, text, attachments });
  // Known as on its way before the session is subscribed: the attach that
  // subscribing brings then keeps the bubble and the streaming view.
  const commandId = mgr.sendOnItsWay(sessionId, payload);
  try {
    await mgr.ensureConnected(sessionId);
    const cmd = mgr.command(payload, SEND_TTL_MS);
    mgr.awaitedSends.set(sessionId, cmd.command_id);
  } catch (err) {
    lastSends.delete(sessionId);
    mgr.confirmed(sessionId, commandId);
    useChatStore.getState().clearStreaming(sessionId);
    if (!isDisplayOnlySession(sessionId)) {
      void loadAnalytics().then(({ capture }) => {
        // The error's class only: its message can carry paths or tokens.
        capture("message_error", {
          session_id_short: sessionId.slice(0, 8),
          error_type: errorType(err),
        });
      });
    }
    throw err;
  }
}

/** `WSManager.sendInternal`. */
export async function sendInternal(mgr: WSManager, sessionId: string, text: string, attachments?: Attachment[], opts?: { resume?: boolean; fleetTurn?: FleetTurn }) {
  // Sends to WebSocket without adding a user message to the chat store.
  // Used for auto-mode synthesis — the staff agent processes it but the
  // user never sees the payload as a chat bubble.
  //
  // Also used by the Fleet send path when we've ALREADY done an
  // optimistic user-message append upstream (so we don't want the
  // ws-manager to add a second one), and by `resumeAfterLogin`.
  const store = useChatStore.getState();
  store.ensureSession(sessionId);
  if (!opts?.resume) {
    // A Fleet message can hit a sign-in too: keep it for the resume, with
    // what it carries beside its text.
    mgr.pendingLoginPrompt.set(sessionId, { text, attachments, fleetTurn: opts?.fleetTurn });
    mgr.loginRetried.delete(sessionId);
  }
  // Same back-to-back guard as `send()` — the backend silently
  // drops a "send" frame when the session is already in its
  // `streaming` set, so handleStaffSend / auto-mode would orphan
  // the optimistic user bubble. Defer the wire write until the
  // previous turn's bridge releases the session.
  //
  // Also wait for any in-flight model/tool PATCH (HTTP) to commit before
  // this WS dispatch, so the staff/fleet send uses the model the user just
  // picked. See session-config-sync.
  const stopsBefore = mgr.stopsOf(sessionId);
  await awaitConfigPatch(sessionId);
  await mgr.waitForStreamingClear(sessionId);
  // The user stopped the session while this send waited: it isn't sent.
  if (mgr.stopsOf(sessionId) !== stopsBefore) return;
  store.resetContent(sessionId);
  store.setIsStreaming(sessionId, true);

  const images = (attachments ?? []).map(a => ({
    media_type: a.mimeType,
    data: a.data,
  }));
  const payload: { type: string; session_id: string } & Record<string, unknown> = {
    type: "send",
    session_id: sessionId,
    message: text,
  };
  if (images.length > 0) payload.images = images;
  // A message to Fleet: the backend composes the text Fleet gets from it.
  // A resume says so, for the backend to keep the resume prefix in front.
  if (opts?.fleetTurn) {
    payload.fleet_turn = opts.fleetTurn;
    if (opts.resume) payload.resumed = true;
  }
  // This send drew no bubble here. Should the backend refuse it, the
  // message an earlier `send` recorded must not be taken back in its place.
  lastSends.delete(sessionId);
  const commandId = mgr.sendOnItsWay(sessionId, payload);
  try {
    await mgr.ensureConnected(sessionId);
    const cmd = mgr.command(payload, SEND_TTL_MS);
    mgr.awaitedSends.set(sessionId, cmd.command_id);
  } catch (err) {
    mgr.confirmed(sessionId, commandId);
    useChatStore.getState().clearStreaming(sessionId);
    throw err;
  }
}
