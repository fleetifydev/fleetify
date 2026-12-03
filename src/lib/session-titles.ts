import { updateSession as apiUpdateSession } from "@/lib/api";
import { neutralizeDirectives } from "@/lib/directives";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";

/** The name an agent gives itself in its intro (`**Name**`), neutralised.
 *  Fleetify saves it as the session's title, titles go into Fleet's prompts,
 *  and the backend refuses a title with double brackets, so a name Fleetify
 *  makes never carries them (`neutralizeDirectives`). */
export function introNameFrom(text: string): string | null {
  const name = text.match(/\*\*([^*\n]{1,60})\*\*/)?.[1]?.trim();
  return name ? neutralizeDirectives(name) : null;
}

/** Rename a session from the user's own edit: shown at once, saved, and
 *  undone if the backend refuses it, with the reason in the session's chat
 *  (the backend refuses a title with `[[` or `]]`). Resolves whether the
 *  rename stuck. */
export async function renameSession(sessionId: string, previous: string, next: string): Promise<boolean> {
  const { updateSession } = useAppStore.getState();
  updateSession(sessionId, { title: next });
  try {
    await apiUpdateSession(sessionId, { title: next });
    return true;
  } catch (e) {
    updateSession(sessionId, { title: previous });
    useChatStore.getState().addMessage(sessionId, {
      id: `error-rename-${Date.now()}`,
      role: "system",
      content: [{
        type: "text",
        text: `Couldn't rename the session: ${e instanceof Error ? e.message : String(e)}`,
      }],
      timestamp: new Date().toISOString(),
    });
    return false;
  }
}
