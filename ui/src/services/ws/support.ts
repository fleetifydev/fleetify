/**
 * Constants and small helpers shared by the WebSocket manager and its event
 * handlers: the compaction and resume markers, the notices a refused send or
 * stop leaves in the chat, how a refusal reads, and the paging helpers that
 * merge a reloaded transcript with what the chat already shows.
 */
import { BACKGROUND_REFUSAL, COMPOSER_REFUSAL, UNKNOWN_REFUSAL, type SessionElsewhere } from "@/lib/cli-sessions";
import { visibleSessionIds } from "@/lib/session-eviction";
import { useChatStore, isRendererOnlyMessage } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import { parseServerTool, serverToolAction } from "@/lib/tool-names";
import type { WSExternalOpen, ChatMessage } from "@/types/chat";
import type { Attachment } from "@/components/chat/chat-input";

// Inline routing marker the chat-input prepends to /compact submits.
// Mirrored here so the send path and the staff-chat optimistic-add path
// (chat-view.tsx) agree on what counts as a compaction turn — keeping
// the literal in one module-level constant means the two surfaces can't
// drift apart on a future rename.
export const COMPACTION_MARKER = "[fleet:compaction]";

/** Stable ID for the optimistic "/compact" row a submit appends. Used
 *  by both wsManager.send and the staff-chat optimistic-add path so
 *  the compaction_done handler can target-remove this exact row when
 *  the canonical synthetic /compact lands. One per session is enough —
 *  the chat input is locked while a compaction is in flight, so two
 *  optimistics can never coexist for the same sid. */
export const compactionOptimisticId = (sessionId: string) =>
  `optimistic-compact-${sessionId}`;

/** The message `send` last put on the wire for each session, with the id of
 *  the bubble it drew for it. The backend refuses a send to a session that
 *  is open outside Fleetify (`external_open`); the bubble is then taken off
 *  the chat and the message handed back to the composer.
 *
 *  Only `send` draws a bubble of its own, so only it records here. Any later
 *  send for the session replaces or drops the record: a refusal always
 *  answers the newest one. */
export const lastSends = new Map<string, { optimisticId: string; text: string; attachments?: Attachment[] }>();

/** What the chat says about a refused send: what is true of the session,
 *  and what the user can do about it.
 *
 *  A refusal that gives its own reason says that: where the session is open
 *  has nothing to do with it. Otherwise, a refusal that couldn't check says
 *  so, whatever it carries besides: its `where` is then what the row last
 *  showed, which is not known to hold now. The backend's reason for other
 *  senders tells those apart in the same order (`refusal_reason` in
 *  `cli_sessions/guard.rs`). */
export function refusalText(refusal: WSExternalOpen): string {
  if (typeof refusal.reason === "string" && refusal.reason) return refusal.reason;
  if (refusal.open === null) return UNKNOWN_REFUSAL;
  return refusal.where === "background" ? BACKGROUND_REFUSAL : COMPOSER_REFUSAL;
}

/** Whether something shows this session's transcript and would go stale: a
 *  chat that has it on screen, or any surface that holds its messages. A
 *  session that is neither is fetched afresh when it is opened. Never while
 *  a turn streams: the stream owns the chat then. */
export function showsTranscript(sessionId: string): boolean {
  const chat = useChatStore.getState().sessions[sessionId];
  if (chat?.isStreaming) return false;
  return (chat?.messages.length ?? 0) > 0
    || visibleSessionIds(useAppStore.getState()).includes(sessionId);
}

/** A chat's messages once its latest page was fetched again.
 *
 *  `page` is the newest messages the backend holds. A chat the user scrolled
 *  back in holds older ones above them, and those stay: what was loaded above
 *  the page's first message is kept above it. From that message on the page
 *  is taken as it is, so what a rewind removed is gone. A page that doesn't
 *  start at a message the chat has replaces all of it. */
export function keepOlderPages(current: ChatMessage[], page: ChatMessage[]): ChatMessage[] {
  const first = page[0];
  if (!first) return page;
  const at = current.findIndex((m) => m.id === first.id);
  return at > 0 ? [...current.slice(0, at), ...page] : page;
}

/** `fetched` with the chat's renderer-only messages put back.
 *
 *  The backend stores no error bubble, welcome or warning, so no fetched
 *  page holds one, and taking the page as it is would wipe them: the reason
 *  a send was refused would be gone the next time the terminal writes. Each
 *  one that `fetched` lacks goes back in by its time, after the last message
 *  that isn't later than it. The fetched messages keep the order they came
 *  in. */
export function keepRendererOnly(current: ChatMessage[], fetched: ChatMessage[]): ChatMessage[] {
  const have = new Set(fetched.map((m) => m.id));
  const mine = current.filter((m) => isRendererOnlyMessage(m) && !have.has(m.id));
  if (mine.length === 0) return fetched;
  const merged = [...fetched];
  for (const m of mine) {
    const time = Date.parse(m.timestamp);
    let at = merged.length;
    while (at > 0 && Date.parse(merged[at - 1]!.timestamp) > time) at--;
    merged.splice(at, 0, m);
  }
  return merged;
}

/** Short human description for the agentic catalog's snake_case tool
 *  names — surfaced in the permission dialog so the user sees "Run a
 *  shell command" rather than the bare identifier. An attached server's
 *  tool (`server_<slug>__<tool>`) says which server, by `serverName` (else
 *  its slug). Names that aren't in this map fall back to a generic
 *  placeholder. */
export function agenticToolDescription(toolName: string, serverName?: (slug: string) => string): string {
  const server = parseServerTool(toolName);
  if (server) {
    const action = serverToolAction(server.tool, serverName ? serverName(server.slug) : server.slug);
    return `${action.charAt(0).toUpperCase()}${action.slice(1)}.`;
  }
  switch (toolName) {
    case "edit_file":   return "Replace text inside a file in your workspace.";
    case "write_file":  return "Create or overwrite a file in your workspace.";
    case "run_command": return "Run a shell command in your workspace.";
    case "read_file":   return "Read a file from your workspace.";
    case "list_dir":    return "List the contents of a directory.";
    case "grep":        return "Search workspace files for a pattern.";
    case "glob":        return "Find workspace files matching a glob.";
    default:            return `Run the ${toolName} tool.`;
  }
}

/**
 * The product analytics module, imported on first use and then shared: every
 * capture in this file goes through the one import, so they all reach the
 * same module instance however close together they come. An import that
 * failed is forgotten, so the next capture tries again.
 */
let analyticsModule: Promise<typeof import("@/lib/posthog")> | undefined;
export function loadAnalytics(): Promise<typeof import("@/lib/posthog")> {
  analyticsModule ??= import("@/lib/posthog").catch((err: unknown) => {
    analyticsModule = undefined;
    throw err;
  });
  return analyticsModule;
}

/** Prefix the backend strips from a prompt re-sent after a sign-in, so the
 *  user's message isn't saved twice (`RESUME_MARKER` in routers/chat.rs). */
export const RESUME_MARKER = "[fleet:resume]";

/** What a message to Fleet carries beside its text: whether the user has
 *  Fleet act on its own, the sessions Fleet may give work to, and the
 *  sessions open in another app right now. The backend writes them into the
 *  text Fleet gets. `project` is the session's folder name (`none` without
 *  one), `status` its status (`idle` without one); titles and folders go as
 *  they are. Mirrors `FleetTurn` in
 *  `crates/fleetify-backend/src/intelligence/types.rs`. */
export interface FleetTurn {
  auto_mode: boolean;
  roster: Array<{ title: string; id: string; project: string; status: string }>;
  /** For Fleet to know about, read-only: never in `roster`, and nothing
   *  gives one work, reads it or messages it. Left out when there is none. */
  elsewhere?: SessionElsewhere[];
}

/** What the chat says about a send that never ran. */
export const SEND_EXPIRED = "Not sent: the connection was down for too long. Send it again.";
export const SEND_REFUSED = "Not sent: Fleetify wasn't ready. Send it again.";
export const SEND_CANCELLED = "Not sent: the session was stopped first.";
export const SEND_EMPTY = "Not sent: the agent can't take images yet. Send it as text.";
/** A send whose socket never opened. */
export const SEND_NOT_CONNECTED = "Not sent: Fleetify couldn't connect. Send it again.";
/** Another backend's session that doesn't take messages from here (now). */
export const SEND_UNSUPPORTED = "Not sent: the session doesn't take messages right now.";

/** What the chat says about a Stop that never reached the session. */
export const STOP_EXPIRED = "Not stopped: the connection was down for too long. Stop it again.";
export const STOP_REFUSED = "Not stopped: Fleetify wasn't ready. Stop it again.";
/** Another backend's session that can't be stopped from here (now). */
export const STOP_UNSUPPORTED = "Not stopped: the session can't be stopped from here right now.";

/** What the chat says about a model switch another backend's session didn't
 *  make. */
export const MODEL_EXPIRED = "Model not switched: the connection was down for too long. Pick it again.";
export const MODEL_REFUSED = "Model not switched: the session doesn't take that model right now.";
/** The backend couldn't be reached in time. It may still get the switch. */
export const MODEL_UNCONFIRMED = "Model switch not confirmed: the connection is down. It may still go through once the connection is back.";

/** How long Enhance waits for its rewrite. */
export const ENHANCE_TIMEOUT_MS = 30_000;

/** The commands that answer a prompt. */
export const ANSWER_TYPES = new Set([
  "permission_response",
  "ask_user_question_response",
]);

/** Adds a notice to the chat. Its `warn-` id keeps it across a reload of the
 *  transcript, which holds no such message, and doesn't count as conversation. */
export function addNotice(sessionId: string, text: string): void {
  useChatStore.getState().addMessage(sessionId, {
    id: `warn-${crypto.randomUUID()}`,
    role: "system",
    content: [{ type: "text", text }],
    timestamp: new Date().toISOString(),
  });
}

/**
 * Who a send to a session comes from: the user, Fleet on its own (a
 * session's auto-continue), or a routine's run. Only the user's counts as
 * `message_sent`.
 */
export type SendOrigin = "user" | "fleet" | "routine";
