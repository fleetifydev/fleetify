/**
 * What a session's menu does, from any surface that shows one (a sidebar
 * row, the chat header's title menu). Each reads and writes the app store
 * itself, so a caller needs only the session.
 */
import { useAppStore } from "@/stores/app-store";
import { forkSession, stopSession, restartSession, resetSession, archiveSession, apiFetch } from "@/lib/api";
import { isTerminalLinked } from "@/lib/cli-sessions";
import { pushChatError, useChatStore } from "@/stores/chat-store";
import { wsManager } from "@/services/ws-manager";
import type { Session } from "@/types/session";

/** Where the user is: the session on screen, the main view, whether a
 *  composer for a new session or generation is open, and the split panes
 *  with the one in focus. */
function placeOf(st: ReturnType<typeof useAppStore.getState>): string {
  return [
    st.activeSessionId, st.mainView, st.composer.open, st.studioComposerOpen,
    st.splitPaneIds.join(","), st.focusedPaneIdx,
  ].join(" ");
}

/** Archive: out of the list, kept on the server (the backend's archive).
 *  Out of the list at once; when the archive fails, the session comes back
 *  (its tombstone would hide it from every refresh) and its chat says why. */
export function archiveSessionNow(session: Session): void {
  const wasActive = useAppStore.getState().activeSessionId === session.id;
  // What its chat shows, older pages read included: removing it clears them.
  const shown = useChatStore.getState().sessions[session.id]?.messages ?? [];
  useAppStore.getState().removeSession(session.id);
  // A failure reopens the session only if the user is still where archiving
  // it left them. One who has since opened another session, a view or the
  // "New session" composer has moved on, and switching them back would close
  // that composer and throw out what they had typed and attached.
  const left = placeOf(useAppStore.getState());
  archiveSession(session.id).catch((e: unknown) => {
    console.error(e);
    useAppStore.setState((st) => {
      const removed = new Set(st._removedIds);
      removed.delete(session.id);
      return { _removedIds: removed };
    });
    const st = useAppStore.getState();
    st.addSession(session);
    if (wasActive && placeOf(st) === left) {
      // Still in a pane of the split: it is made active where it is, and the
      // focused pane keeps its own session. `setActiveSession` would put it
      // in the focused pane as well.
      if (st.splitPaneIds.length > 1 && st.splitPaneIds.includes(session.id)) {
        useAppStore.setState({ activeSessionId: session.id });
      } else {
        st.setActiveSession(session.id);
      }
    }
    // A split pane kept the session on screen throughout, so its view never
    // loads it again: removing it emptied its chat and closed its stream.
    // Its chat comes back as it was, so a pane that had read back to the
    // first message (and asks for no older page) still has it all; the
    // reload brings the latest page up to date after it, the reason below
    // staying in place, and the stream comes back.
    const inPane = useAppStore.getState().splitPaneIds.includes(session.id);
    if (inPane && shown.length > 0) useChatStore.getState().setMessages(session.id, shown);
    pushChatError(session.id, `"${session.title}" wasn't archived${e instanceof Error && e.message ? ` (${e.message})` : ""}. Try again.`);
    if (inPane) {
      void wsManager.reloadTranscript(session.id);
      wsManager.ensureConnected(session.id).catch(() => {});
    }
  });
}

export async function togglePin(session: Session): Promise<void> {
  const pinned = !session.pinned;
  await apiFetch(`/api/sessions/${session.id}`, { method: "PATCH", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ pinned }) });
  useAppStore.getState().updateSession(session.id, { pinned });
}

/** A copy of the session, opened. */
export async function forkAndOpen(session: Session): Promise<void> {
  try {
    const f = await forkSession(session.id);
    const st = useAppStore.getState();
    st.addSession(f);
    st.setActiveSession(f.id);
  } catch (e) { console.error(e); }
}

export async function stopAgent(session: Session): Promise<void> {
  try {
    await stopSession(session.id);
    useAppStore.getState().updateSession(session.id, { status: "idle" });
  } catch (e) { console.error(e); }
}

export async function restartAgent(session: Session): Promise<void> {
  try {
    await restartSession(session.id);
    useAppStore.getState().updateSession(session.id, { status: "idle" });
  } catch (e) { console.error(e); }
}

/** Confirm, then drop the upstream resume id: the next message starts a new
 *  agent conversation, and the chat here stays. */
export async function resetAgent(session: Session): Promise<void> {
  const ok = typeof window === "undefined" ? true : window.confirm(
    `Reset "${session.title}"?\n\n` +
    "This wipes the Claude conversation cursor and starts the next " +
    "message in a brand-new Claude session. Your chat history here " +
    "is preserved — only the upstream resume id is dropped. " +
    "Use this if the agent is stuck on \"No conversation found\"."
  );
  if (!ok) return;
  try {
    await resetSession(session.id);
    // Not on a terminal-linked row: that one stays on its CLI conversation,
    // and the backend keeps its id.
    useAppStore.getState().updateSession(session.id, isTerminalLinked(session)
      ? { status: "idle" }
      : { status: "idle", claude_session_id: null });
  } catch (e) { console.error(e); }
}
