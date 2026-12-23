/**
 * Prompt enhancement over the socket: the request, the buffered rewrite and
 * its completion. Methods of `WSManager`, moved here as functions taking the
 * manager.
 */
import { ENHANCE_TIMEOUT_MS } from "./support";
import type { WSManager } from "../ws-manager";

/** `WSManager.isEnhancing`. */
export function isEnhancing(mgr: WSManager, sessionId: string): boolean {
  return mgr.enhancePending.has(sessionId);
}

/** `WSManager.enhanceIsQueued`. */
export function enhanceIsQueued(mgr: WSManager, sessionId: string): boolean {
  const commandId = mgr.enhancePending.get(sessionId)?.commandId;
  return commandId !== undefined && !!mgr.queuedSends.get(sessionId)?.includes(commandId);
}

/** `WSManager.appendEnhanceDelta`. */
export function appendEnhanceDelta(mgr: WSManager, sessionId: string, text: string) {
  const p = mgr.enhancePending.get(sessionId);
  if (p) p.buffer += text;
}

/** `WSManager.finalizeEnhance`. */
export function finalizeEnhance(mgr: WSManager, sessionId: string, finalText?: string) {
  const p = mgr.enhancePending.get(sessionId);
  if (!p) return;
  clearTimeout(p.timeoutId);
  mgr.enhancePending.delete(sessionId);
  p.resolve(finalText ?? p.buffer);
}

/** `WSManager.enhance`. */
export async function enhance(mgr: WSManager, sessionId: string, text: string): Promise<string> {
  return new Promise((resolve, reject) => {
    // If an enhance was already in flight for this session,
    // reject the new one rather than silently overwriting the
    // buffer. The button is gated on `enhancing` state so this
    // shouldn't fire in practice.
    if (mgr.enhancePending.has(sessionId)) {
      reject(new Error("Enhance already in flight"));
      return;
    }
    // Its send is good only until then: never written again after it, and
    // refused by the backend if it gets there later.
    const deadline = Date.now() + ENHANCE_TIMEOUT_MS;
    const timeoutId = setTimeout(() => {
      const p = mgr.enhancePending.get(sessionId);
      if (p) {
        mgr.enhancePending.delete(sessionId);
        if (p.commandId) mgr.pending.settle(p.commandId);
        p.reject(new Error("Enhance timed out"));
      }
    }, ENHANCE_TIMEOUT_MS);
    mgr.enhancePending.set(sessionId, {
      buffer: "", resolve, reject, timeoutId,
    });

    // Only the draft goes out, behind the marker: the backend gives the
    // session's agent the rewrite instructions in front of it.
    const payload = {
      type: "send",
      session_id: sessionId,
      message: `[fleet:enhance-prompt]\n${text}`,
    };
    mgr.ensureConnected(sessionId).then(() => {
      // Not when it timed out or failed while the socket opened.
      const p = mgr.enhancePending.get(sessionId);
      if (!p || p.resolve !== resolve) return;
      const cmd = mgr.command(payload, deadline - Date.now());
      p.commandId = cmd.command_id;
    }).catch(err => {
      const p = mgr.enhancePending.get(sessionId);
      if (p && p.resolve === resolve) {
        clearTimeout(p.timeoutId);
        mgr.enhancePending.delete(sessionId);
        p.reject(err instanceof Error ? err : new Error(String(err)));
      }
    });
  });
}
