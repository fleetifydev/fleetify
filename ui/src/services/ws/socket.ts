/**
 * The one shared socket: opening it, subscribing sessions, queueing frames
 * while it is down, reconnecting, and reaping idle sessions.
 * Methods of `WSManager`, moved here as functions taking the manager.
 */
import { type CommandFrame, RECONNECT_GRACE_MS } from "@/services/ws-resume";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";
import { createSessionsWebSocket } from "@/lib/api";
import { noteLinkLost } from "@/lib/session-backends";
import type { WSManager } from "../ws-manager";

/** `WSManager.ensureConnected`. */
export async function ensureConnected(mgr: WSManager, sessionId: string): Promise<WebSocket> {
  mgr.lastActivity.set(sessionId, Date.now());
  mgr.startIdleReaper();
  const sock = await mgr.ensureSocket();
  if (!mgr.subscribed.has(sessionId)) {
    mgr.subscribed.add(sessionId);
    mgr._sendOrQueue(mgr.subscribeFrame([sessionId]));
  }
  return sock;
}

/** `WSManager.subscribeFrame`. */
export function subscribeFrame(mgr: WSManager, sessionIds: string[]): Record<string, unknown> {
  const resume = mgr.tracker.resumeMap(sessionIds);
  return Object.keys(resume).length > 0
    ? { type: "subscribe", session_ids: sessionIds, resume }
    : { type: "subscribe", session_ids: sessionIds };
}

/** `WSManager.ensureSocket`. */
export async function ensureSocket(mgr: WSManager): Promise<WebSocket> {
  const existing = mgr.socket;
  if (existing && existing.readyState === WebSocket.OPEN) return existing;
  if (existing && existing.readyState === WebSocket.CONNECTING && mgr.connectPromise) {
    return mgr.connectPromise;
  }
  if (!mgr.connectPromise) {
    const opening = mgr.openSharedSocket();
    mgr.connectPromise = opening;
    // No socket could be made at all (no access token yet): no `onclose`
    // follows to clear the attempt and retry, so this does. A socket that
    // errors clears it itself, and its `onclose` retries.
    opening.catch(() => {
      if (mgr.connectPromise !== opening) return;
      mgr.connectPromise = null;
      mgr.scheduleReconnect();
    });
  }
  return mgr.connectPromise;
}

/** `WSManager._sendOrQueue`. */
export function _sendOrQueue(mgr: WSManager, payload: object) {
  const sock = mgr.socket;
  if (sock && sock.readyState === WebSocket.OPEN) {
    try {
      sock.send(JSON.stringify(payload));
      return;
    } catch { /* the socket is going; the next one makes it good */ }
  }
  // Kick the socket awake if nothing else is doing it.
  if (mgr.subscribed.size > 0) mgr.ensureSocket().catch(() => {});
}

/** `WSManager.command`. */
export function command(mgr: WSManager, frame: { type: string; session_id: string } & Record<string, unknown>, ttlMs: number): CommandFrame {
  const cmd = mgr.pending.add(frame, ttlMs, Date.now());
  mgr._sendOrQueue(cmd);
  return cmd;
}

/** `WSManager.touch`. */
export function touch(mgr: WSManager, sessionId: string) {
  mgr.lastActivity.set(sessionId, Date.now());
}

/** `WSManager.startIdleReaper`. */
export function startIdleReaper(mgr: WSManager) {
  if (mgr.idleReaperHandle) return;
  const IDLE_UNSUBSCRIBE_MS = 5 * 60 * 1000;
  mgr.idleReaperHandle = setInterval(() => {
    const now = Date.now();
    const app = useAppStore.getState();
    const chat = useChatStore.getState();
    const activeId = app.activeSessionId;
    for (const sid of Array.from(mgr.subscribed)) {
      if (sid === activeId) continue;
      // Fleet's own session stays followed while the window is open: its
      // turns start without the user (the reports of a request's agents come
      // back to it), and a question it asks there must reach the hub, on the
      // map too. Reaped, it went quiet after five minutes and its question
      // never showed.
      if (sid === app.staffSessionId) continue;
      if (chat.sessions[sid]?.isStreaming) continue;
      // Keep the subscription alive while this session is the target
      // of an in-flight Fleet dispatch. dispatchPreviews entries are
      // cleared by `dispatch_result` (or by clearDispatchPreview on
      // abort), so this exits the moment the dispatch resolves. The
      // earlier `isStreaming` check alone wasn't enough because a
      // dispatched agent that goes quiet for >5 min while running
      // long tools (Bash, MCP calls, long Reads) would otherwise be
      // reaped and miss the eventual status/cost/result events.
      if (chat.dispatchPreviews[sid] !== undefined) continue;
      const last = mgr.lastActivity.get(sid) ?? 0;
      if (now - last < IDLE_UNSUBSCRIBE_MS) continue;
      // Unsubscribe but keep the shared socket alive. The session's
      // turn, if one starts later, carries on in the backend. Its
      // position goes too: what the session does while nobody follows it
      // isn't replayed into a chat that may not show it, so following it
      // again starts afresh.
      mgr.subscribed.delete(sid);
      mgr.lastActivity.delete(sid);
      mgr.tracker.forget(sid);
      mgr._sendOrQueue({ type: "unsubscribe", session_ids: [sid] });
    }
    if (mgr.subscribed.size === 0 && mgr.idleReaperHandle) {
      clearInterval(mgr.idleReaperHandle);
      mgr.idleReaperHandle = null;
    }
  }, 60_000);
}

/** `WSManager.openSharedSocket`. */
export async function openSharedSocket(mgr: WSManager): Promise<WebSocket> {
  const ws = await createSessionsWebSocket();
  mgr.socket = ws;
  return new Promise<WebSocket>((resolve, reject) => {
    ws.onopen = () => {
      mgr.connectPromise = null;
      // Connection landed — wipe the backoff counter so the next
      // disconnect (if any) starts fresh at 1.5s instead of the
      // tail of an old escalation.
      mgr.reconnectAttempts = 0;
      if (mgr.reconnectTimer) {
        clearTimeout(mgr.reconnectTimer);
        mgr.reconnectTimer = null;
      }
      if (mgr.graceTimer) {
        clearTimeout(mgr.graceTimer);
        mgr.graceTimer = null;
      }
      // Commands held up past their expiry run no more (`commandExpired`).
      // An expired send or Stop is written once more all the same, to ask
      // whether it landed before the socket went; an answer among them
      // makes its session start afresh, so the subscribe below brings its
      // prompt back.
      const { resend, expired } = mgr.pending.due(Date.now());
      const asked = expired.filter((frame) => mgr.commandExpired(frame));
      // Re-subscribe everything (covers fresh open + reconnect).
      if (mgr.subscribed.size > 0) {
        try {
          ws.send(JSON.stringify(mgr.subscribeFrame(Array.from(mgr.subscribed))));
        } catch { /* ignored — onerror will fire if truly broken */ }
      }
      // The commands not yet confirmed, in the order they were sent, after
      // the expired ones, which run nothing wherever they go. One the
      // backend already has is reported as a duplicate, not run again.
      for (const frame of [...asked, ...resend]) {
        try { ws.send(JSON.stringify(frame)); } catch { break; }
      }
      resolve(ws);
    };

    ws.onerror = () => {
      mgr.connectPromise = null;
      reject(new Error("WebSocket error on /ws/sessions"));
    };

    ws.onclose = () => {
      if (mgr.socket === ws) mgr.socket = null;
      // A socket already replaced by a newer one: the sessions' streams go
      // on over that one, and are not lost.
      const replaced = mgr.socket !== null;
      mgr.connectPromise = null;
      // Flush the buffered deltas into the store, and leave the
      // streaming views as they are. Subscriptions themselves are KEPT
      // in the set so the next openSharedSocket reconnect re-subscribes
      // them automatically, from the position each reached: the turns
      // run on in the backend, and what they did meanwhile is replayed.
      for (const sid of mgr.subscribed) {
        try { mgr.flushDelta(sid); } catch { /* defensive */ }
        try { mgr.flushThinkingBuffer(sid); } catch { /* defensive */ }
        try { mgr.flushAuxPrefix(`${sid}::`); } catch { /* defensive */ }
        // Another backend's session says so, while it runs, until its log
        // is back.
        if (!replaced) noteLinkLost(sid);
      }
      // A window that stays without a socket for too long stops showing
      // the turns as live (see `endStreamingViews`).
      if (!mgr.graceTimer && mgr.socket?.readyState !== WebSocket.OPEN) {
        mgr.graceTimer = setTimeout(() => {
          mgr.graceTimer = null;
          if (mgr.socket?.readyState === WebSocket.OPEN) return;
          mgr.endStreamingViews();
        }, RECONNECT_GRACE_MS);
      }
      mgr.scheduleReconnect();
    };

    ws.onmessage = (evt) => mgr.handleSharedEvent(evt);
  });
}

/** `WSManager.scheduleReconnect`. */
export function scheduleReconnect(mgr: WSManager) {
  if (mgr.subscribed.size === 0) return;
  if (mgr.reconnectTimer) {
    // A retry is already queued — keep the existing timer, don't pile
    // a second one on top.
    return;
  }
  const attempt = mgr.reconnectAttempts++;
  const base = Math.min(1_500 * Math.pow(2, attempt), 30_000);
  // Full jitter: randomise in [base/2, base] to scatter reconnects from
  // many tabs / clients so we don't stampede the server when it comes
  // back up.
  const delay = Math.floor(base / 2 + Math.random() * (base / 2));
  mgr.reconnectTimer = setTimeout(() => {
    mgr.reconnectTimer = null;
    // Don't pile up retries — only kick if nothing is already opening a
    // socket.
    if (mgr.socket === null && mgr.connectPromise === null) {
      mgr.ensureSocket().catch(() => { /* retried from where it failed */ });
    }
  }, delay);
}
