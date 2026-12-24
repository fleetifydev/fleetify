/**
 * Frames about the session itself rather than a turn: a provider needing
 * sign-in, a CLI login, a turn on a server refused before it started, a
 * send refused because the session is open outside Fleetify, an imported
 * transcript, and errors. Called from `WSManager.handleEvent`.
 */
import type { WSManager } from "../../ws-manager";
import type { WSServerMessage } from "@/types/chat";
import { pushChatAuthRequired, pushChatError, pushCliLogin, pushRemoteRefusal } from "@/stores/chat-store";
import { COMPACTION_MARKER, lastSends, refusalText } from "../support";
import { useChatStore } from "@/stores/chat-store";

/** The chat store's state, as `handleEvent` reads it once per frame. */
type ChatStore = ReturnType<typeof useChatStore.getState>;

/** `auth_required` */
export function onAuthRequired(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "auth_required" }>, _store: ChatStore): void {
  mgr.flushDelta(sessionId); // commit any buffered text first
  pushChatAuthRequired(sessionId, {
    provider: String(data.provider ?? ""),
    url: String(data.url ?? ""),
    openedInBrowser: Boolean(data.opened_in_browser),
  });
}

/** `login_required` */
export function onLoginRequired(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "login_required" }>, store: ChatStore): void {
  // The session's CLI agent isn't signed in. Show the in-chat sign-in
  // card, which signs it in and resumes the stashed prompt. The backend
  // sends `status:done` right after, which clears streaming — do it
  // here too defensively so the composer never stays locked behind a
  // card.
  mgr.flushDelta(sessionId);
  store.clearStreaming(sessionId);
  const provider = String(data.provider ?? "");
  // One-shot guard: a 2nd login_required for this same turn means the
  // sign-in + resume didn't fix it — surface a normal error, don't loop.
  if (mgr.loginRetried.has(sessionId)) {
    mgr.loginRetried.delete(sessionId);
    const detail = typeof data.detail === "string" && data.detail ? ` (${data.detail})` : "";
    pushChatError(
      sessionId,
      `Signing in didn't fix it: the agent still reports it isn't signed in${detail}. ` +
        "Check the account in Settings → Providers, then send your message again.",
    );
    return;
  }
  const kind = data.login_kind;
  mgr.watchSignIns();
  pushCliLogin(sessionId, {
    provider,
    detail: typeof data.detail === "string" ? data.detail : undefined,
    accountId: typeof data.account_id === "string" ? data.account_id : undefined,
    loginKind:
      kind === "browser" || kind === "api_key" || kind === "provider_key" || kind === "command"
        ? kind
        : undefined,
  });
}

/** `remote_refusal` */
export function onRemoteRefusal(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "remote_refusal" }>, store: ChatStore): void {
  // The turn on the server didn't start: show the fix-it card. No
  // `status:done` follows, so the composer is unlocked here.
  mgr.flushDelta(sessionId);
  store.clearStreaming(sessionId);
  pushRemoteRefusal(sessionId, {
    type: "remote_refusal",
    reason: String(data.reason ?? ""),
    message: String(data.message ?? ""),
    actions: Array.isArray(data.actions) ? data.actions.filter((a): a is string => typeof a === "string") : [],
    connection_id: String(data.connection_id ?? ""),
    server: String(data.server ?? ""),
    provider_id: typeof data.provider_id === "string" ? data.provider_id : null,
    // The session whose transcript holds the card: the socket's.
    session_id: sessionId,
  });
}

/** `external_open` */
export function onExternalOpen(_mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "external_open" }>, store: ChatStore): void {
  // The backend refused the send: the session is open outside
  // Fleetify, or that couldn't be checked. No turn started and
  // nothing was stored, so the message goes back to the composer
  // and its bubble comes off the chat.
  const refused = lastSends.get(sessionId);
  if (refused) {
    store.removeMessage(sessionId, refused.optimisticId);
    store.setRestoreDraft(sessionId, {
      // A /compact travels behind a routing marker the user never typed.
      text: refused.text.startsWith(COMPACTION_MARKER)
        ? refused.text.slice(COMPACTION_MARKER.length)
        : refused.text,
      attachments: refused.attachments,
    });
    lastSends.delete(sessionId);
  }
  // Not `setIsStreaming(false)`, which keeps the start time of the
  // wait: the dashboard would go on counting the session as at work.
  store.clearStreaming(sessionId);
  pushChatError(sessionId, refusalText(data));
}

/** `transcript_imported` */
export function onTranscriptImported(mgr: WSManager, sessionId: string, _data: Extract<WSServerMessage, { type: "transcript_imported" }>, _store: ChatStore): void {
  // Whatever the counts say: an import that only removed messages
  // (a rewind in the terminal) changes what the chat should show too.
  void mgr.refreshMirror(sessionId);
}

/** `error` */
export function onError(mgr: WSManager, sessionId: string, data: Extract<WSServerMessage, { type: "error" }>, store: ChatStore): void {
  mgr.flushDelta(sessionId); // Commit any buffered text before clearing
  // Read fresh: `store` is from before the flush, without that text.
  const current = useChatStore.getState().sessions[sessionId];

  // ── Transient auth failure: try one silent recovery ──
  // Backend sends this when the JWT in the WS query string was
  // missing or expired. Cause is usually a token that expired
  // while the app was idle, or a refresh that failed silently
  // earlier. Force one fresh token + let onclose's auto-reconnect
  // re-open the socket — the user never sees a chat error for
  // what is really a routine token rotation. We debounce so a
  // genuinely revoked refresh-token doesn't loop forever.
  const isAuthError = typeof data.error === "string"
    && data.error.startsWith("Unauthorized");
  if (isAuthError && mgr.retryAuth()) {
    store.clearStreaming(sessionId);
    // Drop the socket on our side so the auto-reconnect in
    // onclose runs with the new token. Don't add a chat
    // message — this whole event is invisible to the user
    // when recovery succeeds.
    try { mgr.socket?.close(); } catch { /* defensive */ }
    return;
  }
  // Already retried recently — fall through and surface
  // the error normally; the user probably needs to sign in.

  if (current && current.contentSoFar.length > 0) {
    store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), current.contentSoFar);
  }
  mgr.dropTurnLeftovers(sessionId);
  mgr.clearTurnView(sessionId);
  // If the failure interrupted a compaction, clear the running pill
  // so there's no dangling "Compacting…" spinner — the shared
  // <ChatError> the generic handler pushes below is the single
  // visible error.
  if (current?.compactionPill?.state === "running") {
    store.clearCompactionPill(sessionId);
  }
  // "Forbidden or not found" is a transient sync error — the
  // backend's WS subscribe fired for a session that wasn't (yet
  // or any longer) in the DB. Most common cause is a phantom
  // session in `sessions[]` that the visibility-change /
  // sessions-sweep handler tried to re-subscribe to after the
  // backend row was gone (DB reset, account switch, …).
  //
  // Surfacing it as a chat message confused users on fresh
  // drafts (the strip flipped to "Create PR" because the error
  // counted as a real assistant turn). Drop the message AND
  // unsubscribe so we stop pinging the dead session every focus
  // change — leaves the renderer's `sessions[]` entry alone for
  // a higher layer (sidebar reconcile) to prune at its own pace.
  const isStaleSessionError = typeof data.error === "string"
    && /forbidden or not found/i.test(data.error);
  if (isStaleSessionError) {
    if (typeof console !== "undefined") {
      console.warn("[ws] dropped stale-session error for", sessionId, data.error);
    }
    try { mgr.disconnect(sessionId); } catch { /* defensive */ }
    return;
  }
  // Prefix the synthetic ID with `error-` so the chat-view's
  // `hasRealMessage` gate (which keys off `welcome-`/`warn-`/
  // `attempt-` prefixes) doesn't treat a bare error toast as
  // proof that the session has produced real conversation —
  // otherwise the BranchStrip / Create PR surface unhid itself
  // on draft sessions that never actually ran an agent.
  store.addMessage(sessionId, {
    id: `error-${crypto.randomUUID()}`,
    role: "system",
    content: [{ type: "text", text: `Task failed: ${data.error ?? "unknown error"}` }],
    timestamp: new Date().toISOString(),
  });
}
