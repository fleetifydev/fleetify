/**
 * Catching up after something happened outside the turn: a terminal wrote
 * to the transcript (mirror refresh), or the user signed in to a provider
 * and the waiting message goes out again. Methods of `WSManager`, moved
 * here as functions taking the manager.
 */
import { keepOlderPages, keepRendererOnly, RESUME_MARKER, showsTranscript } from "./support";
import { fetchMessages } from "@/lib/api";
import { updateCliLogin, useChatStore } from "@/stores/chat-store";
import { parseStoredMessages } from "@/lib/session-messages";
import { loginKey, useCliLoginStore } from "@/stores/cli-login-store";
import type { WSManager } from "../ws-manager";

/** `WSManager.refreshMirror`. */
export async function refreshMirror(mgr: WSManager, sessionId: string): Promise<void> {
  if (!showsTranscript(sessionId)) return;
  const asked = (mgr.mirrorRefreshes.get(sessionId) ?? 0) + 1;
  mgr.mirrorRefreshes.set(sessionId, asked);
  let rows: unknown;
  try {
    rows = await fetchMessages(sessionId, { limit: 50 });
  } catch {
    return; // the chat keeps what it shows; the next import asks again
  }
  if (mgr.mirrorRefreshes.get(sessionId) !== asked || !Array.isArray(rows)) return;
  const chat = useChatStore.getState();
  const now = chat.sessions[sessionId];
  if (now?.isStreaming) return;
  const shown = now?.messages ?? [];
  chat.setMessages(sessionId, keepRendererOnly(shown, keepOlderPages(shown, parseStoredMessages(rows))));
}

/** `WSManager.waitForStreamingClear`. */
export async function waitForStreamingClear(_mgr: WSManager, sessionId: string): Promise<void> {
  const start = Date.now();
  const cap = 5 * 60_000;
  while (useChatStore.getState().sessions[sessionId]?.isStreaming) {
    if (Date.now() - start > cap) {
      // Best-effort: give up after 5 min so a wedged session can
      // still receive a fresh send. The backend queues it behind
      // whatever turn still runs.
      return;
    }
    await new Promise((r) => setTimeout(r, 100));
  }
}

/** `WSManager.watchSignIns`. */
export function watchSignIns(mgr: WSManager) {
  if (mgr.watchingSignIns) return;
  mgr.watchingSignIns = true;
  useCliLoginStore.subscribe((state, prev) => {
    for (const login of Object.values(state.logins)) {
      if (login.phase !== "success" || prev.logins[login.key]?.phase === "success") continue;
      void mgr.resumeSignedIn(login.key);
    }
  });
}

/** `WSManager.resumeSignedIn`. */
export async function resumeSignedIn(mgr: WSManager, key: string) {
  const sessions = useChatStore.getState().sessions;
  for (const [sessionId, session] of Object.entries(sessions)) {
    let provider: string | null = null;
    for (const m of session.messages) {
      for (const c of m.content) {
        if (c.type === "cli_login" && !c.signed_in && loginKey(c.provider, c.account_id) === key) {
          provider = c.provider;
        }
      }
    }
    if (!provider) continue;
    updateCliLogin(sessionId, provider, { signed_in: true });
    if (!(await mgr.resumeAfterLogin(sessionId))) {
      updateCliLogin(sessionId, provider, { resumed: false });
    }
  }
}

/** `WSManager.resumeAfterLogin`. */
export async function resumeAfterLogin(mgr: WSManager, sessionId: string): Promise<boolean> {
  const pending = mgr.pendingLoginPrompt.get(sessionId);
  if (!pending) return false;
  mgr.pendingLoginPrompt.delete(sessionId);
  mgr.loginRetried.add(sessionId);
  await mgr.sendInternal(
    sessionId,
    `${RESUME_MARKER}\n${pending.text}`,
    pending.attachments,
    { resume: true, fleetTurn: pending.fleetTurn },
  );
  return true;
}
