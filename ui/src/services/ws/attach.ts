/**
 * Routing inbound frames to their session and attaching to a session's log:
 * resume from the last position, reset or reload the view, clear prompt
 * cards, end streaming views. Methods of `WSManager`, moved here as
 * functions taking the manager.
 */
import { isRendererOnlyMessage, useChatStore } from "@/stores/chat-store";
import type { ChatMessage, WSAttachFields } from "@/types/chat";
import { isAgentMessage } from "@/lib/agent-history";
import { _sendOrQueue} from "./socket";
import { keepOlderPages, keepRendererOnly, lastSends } from "./support";
import { fetchMessages } from "@/lib/api";
import { parseStoredMessages } from "@/lib/session-messages";
import { isDisplayOnlySession, noteLinkLive, noteLinkLost } from "@/lib/session-backends";
import type { WSManager } from "../ws-manager";

/** `WSManager.handleSharedEvent`. */
export function handleSharedEvent(mgr: WSManager, evt: MessageEvent) {
  let data: { session_id?: string; [k: string]: unknown };
  try {
    data = JSON.parse(evt.data);
  } catch {
    return;
  }
  const sid = typeof data.session_id === "string" ? data.session_id : undefined;
  if (!sid) {
    // The backend refuses the connection's token with an error that names
    // no session, then closes the socket: the reconnect gets a fresh one.
    if (data.type === "error" && typeof data.error === "string"
      && data.error.startsWith("Unauthorized")) {
      mgr.retryAuth();
    }
    // Other connection-level events (pong) — ignored.
    return;
  }
  // A frame from the session's log carries its `seq`. The `init` or
  // `resync` a subscription starts with carries one too, as the position
  // the frames after it continue from: `handleEvent` begins there.
  // Another backend's session whose stream had dropped: its log flows
  // again. Only a frame of the log, or the start of a subscription, says
  // so; a reply to a command (no `seq`) comes outside the stream.
  const fromLog = typeof data.seq === "number" || data.type === "init" || data.type === "resync";
  if (isDisplayOnlySession(sid) && fromLog) {
    noteLinkLive(sid);
  }
  const attach = data.type === "resync" || (data.type === "init" && typeof data.epoch === "number");
  if (!attach && typeof data.seq === "number") {
    const verdict = mgr.tracker.accept(sid, data.seq);
    // Already applied: a replay that overlaps what the window has, or a
    // frame written again by a subscription that restarted.
    if (verdict === "duplicate") return;
    if (verdict === "gap") {
      // Applied all the same. The log numbers records that show no frame
      // (an automatic answer to a prompt), so a frame can come more than
      // one past the last: nothing was lost. A subscription that falls
      // behind is never skipped ahead: the backend starts it again with
      // a `resync`.
      const pos = mgr.tracker.get(sid);
      if (pos) mgr.tracker.begin(sid, pos.epoch, data.seq);
    }
  }
  // Hand off to the existing per-session handler with the same
  // event shape it used to consume off /ws/chat/{sid}.
  mgr.handleEvent(sid, evt);
}

/** `WSManager.onAttach`. */
export function onAttach(mgr: WSManager, sid: string, at: WSAttachFields) {
  const stale = mgr.staleViews.has(sid);
  const had = mgr.tracker.get(sid) !== undefined || stale;
  mgr.staleViews.delete(sid);
  mgr.tracker.begin(sid, at.epoch, at.seq);
  if (at.resumed) {
    // Stale with a position kept: the last reload failed. It is tried
    // again once no turn runs, so a reload can't cut into one.
    if (stale && at.turn) mgr.staleViews.add(sid);
    else if (stale) void mgr.reloadTranscript(sid);
    return;
  }
  mgr.queuedSends.delete(sid); // the attach says what runs now
  const streaming = useChatStore.getState().sessions[sid]?.isStreaming ?? false;
  // No turn runs: a mark of another agent's turn that ended while the socket
  // was away is stale, and would send the next Enhance's frames to the chat.
  if (!at.turn) mgr.foreignTurns.delete(sid);
  if (at.turn) {
    mgr.resetView(sid);
    const meta = at.turn.meta;
    void mgr.reloadTranscript(sid, [
      ...(meta?.assistant_message_id ? [meta.assistant_message_id] : []),
      ...(meta?.exchange_message_ids ?? []),
    ]);
    useChatStore.getState().setIsStreaming(sid, true);
  } else if (mgr.unconfirmedSends.has(sid)) {
    if (had) {
      mgr.clearPromptCards(sid);
      void mgr.reloadTranscript(sid);
    }
  } else if (had || streaming) {
    mgr.resetView(sid);
    void mgr.reloadTranscript(sid);
  }
}

/** `WSManager.reattach`. */
export function reattach(mgr: WSManager, sid: string) {
  if (!mgr.subscribed.has(sid)) return;
  mgr.forgetPosition(sid);
  mgr._sendOrQueue(mgr.subscribeFrame([sid]));
}

/** How long the window waits to subscribe again after a subscription ended,
 *  the first time; doubled for each one that ends within a minute of the
 *  last, up to `RESUBSCRIBE_MAX_MS`. */
const RESUBSCRIBE_FIRST_MS = 1_000;
const RESUBSCRIBE_MAX_MS = 30_000;
const RESUBSCRIBE_QUICK_END_MS = 60_000;

/** `WSManager.subscriptionEnded`. */
export function subscriptionEnded(mgr: WSManager, sid: string) {
  // Another backend's session says so, while it runs, until its log is back.
  noteLinkLost(sid);
  // The view and its position stay together, a turn's partial output
  // included: the subscribe below resumes from that position, and its
  // attach, resumed, leaves the view as it is (`onAttach`). Only an attach
  // that can't resume (`resumed: false`, or a `resync`) clears them.
  const last = mgr.resubscribes.get(sid);
  if (last) clearTimeout(last.timer);
  const now = Date.now();
  const tries = last && now - last.at < RESUBSCRIBE_QUICK_END_MS ? last.tries + 1 : 0;
  const delay = Math.min(RESUBSCRIBE_FIRST_MS * 2 ** tries, RESUBSCRIBE_MAX_MS);
  const timer = setTimeout(() => {
    // Still followed: subscribed again, from the position the window has.
    if (mgr.subscribed.has(sid)) mgr._sendOrQueue(mgr.subscribeFrame([sid]));
  }, delay);
  mgr.resubscribes.set(sid, { timer, tries, at: now + delay });
}

/** `WSManager.forgetPosition`. */
export function forgetPosition(mgr: WSManager, sid: string) {
  if (mgr.tracker.get(sid) !== undefined) mgr.staleViews.add(sid);
  mgr.tracker.forget(sid);
}

/** `WSManager.retryAuth`. */
export function retryAuth(mgr: WSManager): boolean {
  const now = Date.now();
  if (now - (mgr.lastAuthRetryAt ?? 0) <= 30_000) return false;
  mgr.lastAuthRetryAt = now;
  // Not awaited: the backend is already closing the socket.
  void (async () => {
    try {
      await window.fleetify?.getAccessToken?.({ force: true });
    } catch { /* refresh failed; next attempt will surface
                  the error through the normal path */ }
  })();
  return true;
}

/** `WSManager.resetView`. */
export function resetView(mgr: WSManager, sid: string) {
  mgr.dropStreamBuffers(sid);
  useChatStore.getState().clearStreaming(sid);
  mgr.clearPromptCards(sid);
}

/** `WSManager.clearPromptCards`. */
export function clearPromptCards(mgr: WSManager, sid: string) {
  const store = useChatStore.getState();
  store.setPermissionRequest(sid, null);
  store.setAskQuestion(sid, null);
  mgr.promptQueue.delete(sid);
  for (const [id, entry] of Array.from(mgr.digests)) {
    if (entry.sessionId === sid) mgr.digests.delete(id);
  }
}

/** `WSManager.reloadTranscript`. */
export async function reloadTranscript(mgr: WSManager, sid: string, inFlightRows: readonly string[] = []): Promise<void> {
  const asked = ++mgr.reloadCount;
  mgr.transcriptReloads.set(sid, asked);
  const before = new Set(
    (useChatStore.getState().sessions[sid]?.messages ?? []).map((m) => m.id),
  );
  const sending = mgr.unconfirmedSends.get(sid);
  const bubble = sending !== undefined ? lastSends.get(sid)?.optimisticId : undefined;
  let rows: unknown;
  try {
    rows = await fetchMessages(sid, { limit: 50 });
  } catch {
    rows = undefined;
  }
  if (mgr.transcriptReloads.get(sid) !== asked) return;
  if (!Array.isArray(rows)) {
    // The chat keeps what it shows, and the next attach tries again.
    mgr.staleViews.add(sid);
    return;
  }
  const page = parseStoredMessages(rows).filter((m) => !inFlightRows.includes(m.id));
  const chat = useChatStore.getState();
  const shown = chat.sessions[sid]?.messages ?? [];
  const onPage = new Set(page.map((m) => m.id));
  const keep = bubble !== undefined && sending !== undefined && !onPage.has(sending)
    ? bubble
    : undefined;
  // Another agent's message that starts the turn in flight is left off the
  // page, as the turn's rows are; the card already on screen stays, and its
  // replayed frame doesn't add a second one (`onAgentMessageInjected`).
  const inFlightCard = (m: ChatMessage) => inFlightRows.includes(m.id) && isAgentMessage(m);
  // What the reload keeps of the shown transcript (older pages, renderer-only
  // notices) isn't appended again after it.
  const retained = keepRendererOnly(shown, keepOlderPages(shown, page));
  const inRetained = new Set(retained.map((m) => m.id));
  const since = shown.filter(
    (m) =>
      (!before.has(m.id) || m.id === keep || inFlightCard(m)) &&
      !onPage.has(m.id) &&
      !inRetained.has(m.id) &&
      !isRendererOnlyMessage(m),
  );
  chat.setMessages(sid, [...retained, ...since]);
}

/** `WSManager.endStreamingViews`. */
export function endStreamingViews(mgr: WSManager) {
  for (const sid of mgr.subscribed) {
    mgr.dropStreamBuffers(sid);
    if (useChatStore.getState().sessions[sid]?.isStreaming) {
      useChatStore.getState().clearStreaming(sid);
      mgr.staleViews.add(sid);
    }
    mgr.forgetPosition(sid);
  }
}
