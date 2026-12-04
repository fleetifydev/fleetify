import { createSessionsWebSocket, fetchMessages } from "@/lib/api";
import { awaitConfigPatch } from "@/lib/session-config-sync";
import { errorType } from "@/lib/log";
import { messageSentProps, sessionFacts, toolKind } from "@/lib/product-facts";
import { BACKGROUND_REFUSAL, COMPOSER_REFUSAL, UNKNOWN_REFUSAL } from "@/lib/cli-sessions";
import { visibleSessionIds } from "@/lib/session-eviction";
import { parseStoredMessages } from "@/lib/session-messages";
import { agentHistoryStub, agentResultsStub } from "@/lib/agent-history";
import {
  useChatStore,
  pushChatAuthRequired,
  markAuthSignedIn,
  pushChatError,
  pushCliLogin,
  updateCliLogin,
  isRendererOnlyMessage,
} from "@/stores/chat-store";
import { loginKey, useCliLoginStore } from "@/stores/cli-login-store";
import { useAppStore } from "@/stores/app-store";
import { useRemoteStore } from "@/stores/remote-store";
import { parseServerTool, serverNameFor, serverToolAction } from "@/lib/tool-names";
import { providerOf, useUsageStore } from "@/stores/usage-store";
import {
  CONTROL_TTL_MS,
  PendingCommands,
  RECONNECT_GRACE_MS,
  SEND_TTL_MS,
  SeqTracker,
  type CommandFrame,
} from "@/services/ws-resume";
import type {
  WSServerMessage,
  WSExternalOpen,
  ImageBlock,
  ChatMessage,
  WSAttachFields,
} from "@/types/chat";
import type { Attachment } from "@/components/chat/chat-input";
import { demoAct, isDemo } from "@/components/fleet/demo-fleet";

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
/** A frame that puts a permission prompt on the session's card. */
type PermissionFrame = Extract<WSServerMessage, { type: "tool_permission_request" | "permission_request" }>;

const lastSends = new Map<string, { optimisticId: string; text: string; attachments?: Attachment[] }>();

/** What the chat says about a refused send: what is true of the session,
 *  and what the user can do about it.
 *
 *  A refusal that gives its own reason says that: where the session is open
 *  has nothing to do with it. Otherwise, a refusal that couldn't check says
 *  so, whatever it carries besides: its `where` is then what the row last
 *  showed, which is not known to hold now. The backend's reason for other
 *  senders tells those apart in the same order (`refusal_reason` in
 *  `cli_sessions/guard.rs`). */
function refusalText(refusal: WSExternalOpen): string {
  if (typeof refusal.reason === "string" && refusal.reason) return refusal.reason;
  if (refusal.open === null) return UNKNOWN_REFUSAL;
  return refusal.where === "background" ? BACKGROUND_REFUSAL : COMPOSER_REFUSAL;
}

/** Whether something shows this session's transcript and would go stale: a
 *  chat that has it on screen, or any surface that holds its messages. A
 *  session that is neither is fetched afresh when it is opened. Never while
 *  a turn streams: the stream owns the chat then. */
function showsTranscript(sessionId: string): boolean {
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
function keepOlderPages(current: ChatMessage[], page: ChatMessage[]): ChatMessage[] {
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
function keepRendererOnly(current: ChatMessage[], fetched: ChatMessage[]): ChatMessage[] {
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
function loadAnalytics(): Promise<typeof import("@/lib/posthog")> {
  analyticsModule ??= import("@/lib/posthog").catch((err: unknown) => {
    analyticsModule = undefined;
    throw err;
  });
  return analyticsModule;
}

/** Prefix the backend strips from a prompt re-sent after a sign-in, so the
 *  user's message isn't saved twice (`RESUME_MARKER` in routers/chat.rs). */
const RESUME_MARKER = "[fleet:resume]";

/** What the chat says about a send that never ran. */
const SEND_EXPIRED = "Not sent: the connection was down for too long. Send it again.";
const SEND_REFUSED = "Not sent: Fleetify wasn't ready. Send it again.";
const SEND_CANCELLED = "Not sent: the session was stopped first.";
const SEND_EMPTY = "Not sent: the agent can't take images yet. Send it as text.";

/** What the chat says about a Stop that never reached the session. */
const STOP_EXPIRED = "Not stopped: the connection was down for too long. Stop it again.";
const STOP_REFUSED = "Not stopped: Fleetify wasn't ready. Stop it again.";

/** How long Enhance waits for its rewrite. */
const ENHANCE_TIMEOUT_MS = 30_000;

/** The commands that answer a prompt. */
const ANSWER_TYPES = new Set([
  "permission_response",
  "cursor_question_response",
  "cursor_plan_response",
  "ask_user_question_response",
]);

/** Adds a notice to the chat. Its `warn-` id keeps it across a reload of the
 *  transcript, which holds no such message, and doesn't count as conversation. */
function addNotice(sessionId: string, text: string): void {
  useChatStore.getState().addMessage(sessionId, {
    id: `warn-${crypto.randomUUID()}`,
    role: "system",
    content: [{ type: "text", text }],
    timestamp: new Date().toISOString(),
  });
}

/**
 * Multiplexed WebSocket manager. ONE physical socket carries
 * traffic for every active session — the user sees a single
 * "WebSocket /ws/sessions [accepted]" line in the backend log
 * regardless of how many sessions they're watching.
 *
 * Public API stays per-session:
 *   - send(sid, …) / sendInternal(sid, …) / abort(sid) /
 *     enhance(sid, …) / ensureConnected(sid)
 *
 * Internally each call multiplexes through the shared socket:
 *   - ensureConnected(sid) → ensure shared socket open + subscribe(sid)
 *   - send(sid, msg)       → wire { type: "send", session_id, message,
 *                                   command_id, expires_at }
 *   - inbound events demux on `data.session_id`
 *
 * A turn runs in the app's session runtime, not on the socket: a socket
 * that drops ends nothing. The manager remembers the log position it reached
 * in each session and resumes from it when the socket comes back, and keeps
 * every command until the backend confirms it (see `ws-resume.ts`).
 *
 * The legacy per-session `createChatWebSocket(sid)` factory is kept
 * for any future debugging / fallback path but isn't used by the
 * manager today. */

/**
 * Who a send to a session comes from: the user, Fleet on its own (a
 * session's auto-continue), or a routine's run. Only the user's counts as
 * `message_sent`.
 */
export type SendOrigin = "user" | "fleet" | "routine";

class WSManager {
  // Single shared socket. null when no live connection.
  private socket: WebSocket | null = null;
  private connectPromise: Promise<WebSocket> | null = null;
  // Sessions currently subscribed on the shared socket. Adding to
  // this set sends a `subscribe` wire message; removing sends
  // `unsubscribe` (handled by ensureConnected / disconnect).
  private subscribed = new Set<string>();
  /** The last log position applied per session, which a reconnect resumes
   *  from. */
  private tracker = new SeqTracker();
  /** Commands written and not yet confirmed. Written again, in order, each
   *  time a socket opens, until the backend accepts or refuses them or they
   *  expire. Nothing else waits for a socket: a subscription is renewed by
   *  `onopen` from `subscribed`. */
  private pending = new PendingCommands();
  /** The digest of each prompt on screen, by prompt ID: its answer echoes
   *  it, so the backend applies the answer only to the request it was
   *  shown for. A permission prompt that can be always-allowed also keeps
   *  its always-allow key, which an "Always allow" answer names. */
  private digests = new Map<string, { sessionId: string; digest: string; alwaysKey?: string }>();
  /** Per session, the permission frames waiting behind the card shown, in
   *  the order they came. A session's turn can ask again before its first
   *  question is answered (a server call and the agent's own tool, say):
   *  each waits its turn instead of hiding the one on screen. */
  private promptQueue = new Map<string, PermissionFrame[]>();
  /** Per session, the send whose turn the streaming view waits for. A send
   *  refused, expired or cancelled ends that wait. */
  private awaitedSends = new Map<string, string>();
  /** Per session, the send of this window whose outcome the backend hasn't
   *  told yet. Set before the session is subscribed, so the attach that
   *  subscribing brings knows a send is on its way and keeps its bubble and
   *  its streaming view. */
  private unconfirmedSends = new Map<string, string>();
  /** Commands past their expiry, written once more when a socket opened so
   *  the backend says whether they landed: a command it recorded is a
   *  duplicate even past its expiry, one it didn't is refused as expired. */
  private probes = new Set<string>();
  /** Started when the socket closes, cancelled when one opens: how long a
   *  streaming turn stays on screen without a socket. */
  private graceTimer: ReturnType<typeof setTimeout> | null = null;
  /** Sessions whose streaming view the grace cleared: the next attach
   *  reloads their transcript, which holds what the turn wrote since. */
  private staleViews = new Set<string>();
  /** How many Stops this window sent per session. A send still waiting for
   *  the previous turn checks it after the wait, and a Stop meanwhile
   *  cancels it: the user stopped the session. */
  private stopCount = new Map<string, number>();
  /** The newest transcript reload asked for per session, so that an older
   *  answer is dropped. Numbered from one count for every session, so a
   *  number is never used twice, also after a session's entry is dropped. */
  private transcriptReloads = new Map<string, number>();
  private reloadCount = 0;
  // Last-touched timestamp per session. We bump it on every send,
  // delta arrival, and ensureConnected call. The idle reaper
  // (below) closes sockets that haven't seen activity for
  // IDLE_DISCONNECT_MS — a cheap way to drop background-tab
  // listeners that are doing nothing but burning event-loop ticks.
  private lastActivity = new Map<string, number>();
  private idleReaperHandle: ReturnType<typeof setInterval> | null = null;
  // Auto-expire timers for dispatch_pending cards. If dispatch_result
  // doesn't arrive within the window, we replace the orphan with a
  // "lost track" result so the user isn't staring at a hung card.
  // Keyed by `${sessionId}:${pendingMessageId}`.
  private _orphanTimers = new Map<string, ReturnType<typeof setTimeout>>();

  // Buffer incoming text deltas and flush on every vsync (display
  // refresh rate, 60–120Hz on ProMotion). Avoids per-token re-renders.
  // The buffer is flushed synchronously before any finalization.
  // Timer ids are `requestAnimationFrame` handles (number) — `number`
  // here covers both browser rAF and stays compatible if a future
  // setTimeout fallback path needs to be reintroduced.
  private deltaBuffers = new Map<string, string>();
  private deltaTimers = new Map<string, number>();

  // Per-token thinking deltas have the same setState-per-token cost as
  // message_delta did before batching. Verbose reasoning bursts (Claude
  // extended thinking, Codex reasoning blobs) can fire 200+ deltas in a
  // single turn — each triggered a full re-render of the sessions tree.
  // Coalesce on the same vsync cadence as text and flush via a single
  // store action. Keyed by sessionId.
  private thinkingBuffers = new Map<string, string>();
  private thinkingTimers = new Map<string, number>();

  // Sub-agent + dispatch-stream deltas. These fire from the SAME backend
  // event stream as parent deltas (often interleaved), and each token
  // used to take its own setState round-trip. Keyed by
  // `${sessionId}::${taskOrTargetId}::${kind}` where kind is one of
  // "subtext" | "subthink" | "preview-text" | "preview-think". The flush
  // routes back into the right store action.
  private auxBuffers = new Map<string, string>();
  private auxTimers = new Map<string, number>();

  // First-delta timestamp per session for the in-flight reasoning burst.
  // Started when a thinking event arrives with an empty buffer, cleared
  // on flush. Lets us stamp `duration_ms` onto the pushed thinking block
  // so the collapsed chip reads "Thought 12s" without the component
  // running its own timer after the stream ends.
  private thinkingStarts = new Map<string, number>();

  // Citations / search-results buffered during the streaming window.
  // Perplexity (and any future search-grounded provider) emits these
  // alongside text deltas; we accumulate them here and push a single
  // CitationBlock onto contentSoFar right before the message is
  // finalized so the card renders once, at the bottom of the bubble.
  private citationBuffers = new Map<
    string,
    Array<{
      url: string;
      title?: string;
      snippet?: string;
      date?: string;
      kind: "citation" | "search_result";
    }>
  >();

  // Debounce auth-retry storms. The backend's "Unauthorized" reply
  // triggers a single force-refresh + reconnect; if THAT one also
  // gets rejected we surface the failure normally instead of looping.
  private lastAuthRetryAt: number | null = null;

  // Exponential-backoff state for the shared-socket reconnect path.
  // Previous reconnect used a fixed 1500ms after every onclose — if
  // the backend was down, the browser cheerfully retried every 1.5s
  // forever; on a flapping link the failed-handshake → onclose →
  // setTimeout cycle hammered the server. We now back off
  // 1.5s, 3s, 6s, 12s, 24s (capped at 30s) and reset to 1.5s the
  // moment a connection lands. Single in-flight reconnect timer is
  // tracked so we can't accumulate stacked retries.
  private reconnectAttempts = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;

  private flushDelta(sessionId: string): void {
    const timer = this.deltaTimers.get(sessionId);
    if (timer !== undefined) {
      cancelAnimationFrame(timer);
      this.deltaTimers.delete(sessionId);
    }
    const text = this.deltaBuffers.get(sessionId);
    if (text) {
      this.deltaBuffers.delete(sessionId);
      // Single combined action — was two separate set() calls back-to-
      // back, which produced two patches of the giant `sessions` record
      // per vsync tick. Every store subscriber rendered twice per delta;
      // halving that is a measurable win during a long stream.
      useChatStore.getState().appendStreamAndContent(sessionId, text);
      // A reply landing confirms any in-progress sign-in succeeded —
      // flip its card to the "Signed in" state (no-op when there's none).
      markAuthSignedIn(sessionId);
    }
  }

  /** Flush the in-flight thinking buffer for one session — appends the
   *  accumulated tokens as a single setState rather than one-per-token.
   *  Matches the flushDelta vsync cadence so a reasoning burst that
   *  fires 200+ deltas costs one render per frame, not 200. */
  private flushThinkingBuffer(sessionId: string): void {
    const timer = this.thinkingTimers.get(sessionId);
    if (timer !== undefined) {
      cancelAnimationFrame(timer);
      this.thinkingTimers.delete(sessionId);
    }
    const text = this.thinkingBuffers.get(sessionId);
    if (text) {
      this.thinkingBuffers.delete(sessionId);
      useChatStore.getState().setStreamingThinking(sessionId, text);
    }
  }

  /** Flush one aux buffer (sub-agent text/thinking or dispatch preview
   *  text/thinking). Decodes the composite key to pick the right store
   *  action. */
  private flushAux(key: string): void {
    const timer = this.auxTimers.get(key);
    if (timer !== undefined) {
      cancelAnimationFrame(timer);
      this.auxTimers.delete(key);
    }
    const text = this.auxBuffers.get(key);
    if (!text) return;
    this.auxBuffers.delete(key);
    const store = useChatStore.getState();
    const [sid, targetId, kind] = key.split("::");
    if (!sid || !targetId || !kind) return;
    switch (kind) {
      case "subtext":
        store.appendSubagentStreamingText(sid, targetId, text);
        break;
      case "subthink":
        store.appendSubagentStreamingThinking(sid, targetId, text);
        break;
      case "preview-text":
        store.appendDispatchPreview(targetId, { text });
        break;
      case "preview-think":
        store.appendDispatchPreview(targetId, { thinking: text });
        break;
    }
  }

  /** Flush every aux buffer whose key starts with the given prefix.
   *  Used to drain in-flight sub-agent / preview tokens at ordering
   *  boundaries (tool fires, sub-agent end, session disconnect). */
  private flushAuxPrefix(prefix: string): void {
    for (const key of Array.from(this.auxBuffers.keys())) {
      if (key.startsWith(prefix)) this.flushAux(key);
    }
    // Cancel any orphan timers whose buffer was already drained.
    for (const [key, timer] of Array.from(this.auxTimers.entries())) {
      if (key.startsWith(prefix) && !this.auxBuffers.has(key)) {
        cancelAnimationFrame(timer);
        this.auxTimers.delete(key);
      }
    }
  }

  /** Enqueue a token onto a buffer and arm a vsync-aligned flush via
   *  requestAnimationFrame if not already scheduled. Hard-caps at 32KB
   *  to bound memory on uninterrupted streams. Generic across thinking
   *  + aux buffers via the buffer / timer map pair. rAF replaces the
   *  earlier `setTimeout(..., 16)` cadence so streaming flushes on
   *  every vsync tick (60Hz on stock displays, 120Hz on ProMotion)
   *  instead of being capped at ~60fps by a wallclock timer. */
  private bufferAndScheduleFlush(
    key: string,
    text: string,
    buffers: Map<string, string>,
    timers: Map<string, number>,
    flush: (k: string) => void,
  ): void {
    const next = (buffers.get(key) ?? "") + text;
    buffers.set(key, next);
    if (next.length >= 32 * 1024) {
      flush(key);
    } else if (!timers.has(key)) {
      timers.set(key, requestAnimationFrame(() => flush(key)));
    }
  }

  /** Commit the live streaming-thinking buffer into contentSoFar as a
   *  thinking block, then wipe the buffer. Called at every tool_start
   *  AND at message finalize so reasoning is preserved in the right
   *  chronological slot (between text/tools), not dropped when the
   *  stream ends. */
  private flushThinking(sessionId: string): void {
    // Drain any buffered tokens into the store BEFORE we read
    // streamingThinking — otherwise the trailing 16ms-worth of tokens
    // would land in the next reasoning block instead of this one.
    this.flushThinkingBuffer(sessionId);
    const store = useChatStore.getState();
    const current = store.sessions[sessionId];
    const pending = (current?.streamingThinking ?? "").trim();
    if (!pending) {
      this.thinkingStarts.delete(sessionId);
      return;
    }
    const startedAt = this.thinkingStarts.get(sessionId);
    const duration_ms = startedAt ? Date.now() - startedAt : undefined;
    this.thinkingStarts.delete(sessionId);
    store.pushContentBlock(sessionId, { type: "thinking", text: pending, duration_ms });
    store.clearStreamingThinking(sessionId);
  }

  /** Pop buffered citations / search results into a single CitationBlock
   *  at the END of contentSoFar so the finalized assistant message
   *  carries them as a footer card. Idempotent — called from both the
   *  status:done and cost handlers; whichever fires first wins, the
   *  second invocation no-ops because the buffer is cleared here. */
  private flushCitations(sessionId: string): void {
    const items = this.citationBuffers.get(sessionId);
    if (!items || items.length === 0) {
      this.citationBuffers.delete(sessionId);
      return;
    }
    useChatStore.getState().pushContentBlock(sessionId, {
      type: "citations",
      items,
    });
    this.citationBuffers.delete(sessionId);
  }

  /** Ensure the shared multiplex socket is open AND that this session
   *  id is subscribed for events. Returns the shared socket. Public
   *  signature unchanged from the old per-session manager so the
   *  rest of the app doesn't need to know multiplex exists. */
  async ensureConnected(sessionId: string): Promise<WebSocket> {
    this.lastActivity.set(sessionId, Date.now());
    this.startIdleReaper();
    const sock = await this.ensureSocket();
    if (!this.subscribed.has(sessionId)) {
      this.subscribed.add(sessionId);
      this._sendOrQueue(this.subscribeFrame([sessionId]));
    }
    return sock;
  }

  /** A `subscribe` for `sessionIds`, naming the position to resume each from
   *  where the window has one. */
  private subscribeFrame(sessionIds: string[]): Record<string, unknown> {
    const resume = this.tracker.resumeMap(sessionIds);
    return Object.keys(resume).length > 0
      ? { type: "subscribe", session_ids: sessionIds, resume }
      : { type: "subscribe", session_ids: sessionIds };
  }

  /** Internal — bring up the shared socket if not already open.
   *  Idempotent: while a connection is in flight, returns the same
   *  pending promise. */
  private async ensureSocket(): Promise<WebSocket> {
    const existing = this.socket;
    if (existing && existing.readyState === WebSocket.OPEN) return existing;
    if (existing && existing.readyState === WebSocket.CONNECTING && this.connectPromise) {
      return this.connectPromise;
    }
    if (!this.connectPromise) {
      const opening = this.openSharedSocket();
      this.connectPromise = opening;
      // No socket could be made at all (no access token yet): no `onclose`
      // follows to clear the attempt and retry, so this does. A socket that
      // errors clears it itself, and its `onclose` retries.
      opening.catch(() => {
        if (this.connectPromise !== opening) return;
        this.connectPromise = null;
        this.scheduleReconnect();
      });
    }
    return this.connectPromise;
  }

  /** Writes a frame if the socket is open. Nothing is held back for a
   *  socket that isn't: `onopen` subscribes every session in `subscribed`
   *  (with its resume position) and writes again every command still in
   *  `pending`, so a subscribe, unsubscribe or command missed here is made
   *  good there. */
  private _sendOrQueue(payload: object) {
    const sock = this.socket;
    if (sock && sock.readyState === WebSocket.OPEN) {
      try {
        sock.send(JSON.stringify(payload));
        return;
      } catch { /* the socket is going; the next one makes it good */ }
    }
    // Kick the socket awake if nothing else is doing it.
    if (this.subscribed.size > 0) this.ensureSocket().catch(() => {});
  }

  /** Sends a command: stamps its ID and expiry, keeps it until the backend
   *  accepts or refuses it, and writes it now if the socket is open. */
  private command(
    frame: { type: string; session_id: string } & Record<string, unknown>,
    ttlMs: number,
  ): CommandFrame {
    const cmd = this.pending.add(frame, ttlMs, Date.now());
    this._sendOrQueue(cmd);
    return cmd;
  }

  /** Touch the activity stamp — called from message_delta and other
   *  inbound events so an actively-streaming session never gets
   *  reaped, even if the user hasn't sent anything for minutes. */
  private touch(sessionId: string) {
    this.lastActivity.set(sessionId, Date.now());
  }

  /** Lazy-start a single timer that UNSUBSCRIBES idle sessions on
   *  the shared socket. The socket itself stays open (it's serving
   *  every active session) — only the per-session subscription is
   *  released. Idle = no activity for 5 min AND not the active
   *  session AND not currently streaming. */
  private startIdleReaper() {
    if (this.idleReaperHandle) return;
    const IDLE_UNSUBSCRIBE_MS = 5 * 60 * 1000;
    this.idleReaperHandle = setInterval(() => {
      const now = Date.now();
      const app = useAppStore.getState();
      const chat = useChatStore.getState();
      const activeId = app.activeSessionId;
      for (const sid of Array.from(this.subscribed)) {
        if (sid === activeId) continue;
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
        const last = this.lastActivity.get(sid) ?? 0;
        if (now - last < IDLE_UNSUBSCRIBE_MS) continue;
        // Unsubscribe but keep the shared socket alive. The session's
        // turn, if one starts later, carries on in the backend. Its
        // position goes too: what the session does while nobody follows it
        // isn't replayed into a chat that may not show it, so following it
        // again starts afresh.
        this.subscribed.delete(sid);
        this.lastActivity.delete(sid);
        this.tracker.forget(sid);
        this._sendOrQueue({ type: "unsubscribe", session_ids: [sid] });
      }
      if (this.subscribed.size === 0 && this.idleReaperHandle) {
        clearInterval(this.idleReaperHandle);
        this.idleReaperHandle = null;
      }
    }, 60_000);
  }

  /** Open the shared multiplex socket. On open: re-send subscribe for
   *  every session in the `subscribed` set, from the position the window
   *  reached in each (covers reconnect after a drop), then write again
   *  every command not yet confirmed. On close: flush any buffered deltas
   *  into the store and keep the streaming views as they are, for
   *  `RECONNECT_GRACE_MS`: the turns carry on in the backend, and a socket
   *  that opens in time picks them up where the window left them. */
  private async openSharedSocket(): Promise<WebSocket> {
    const ws = await createSessionsWebSocket();
    this.socket = ws;
    return new Promise<WebSocket>((resolve, reject) => {
      ws.onopen = () => {
        this.connectPromise = null;
        // Connection landed — wipe the backoff counter so the next
        // disconnect (if any) starts fresh at 1.5s instead of the
        // tail of an old escalation.
        this.reconnectAttempts = 0;
        if (this.reconnectTimer) {
          clearTimeout(this.reconnectTimer);
          this.reconnectTimer = null;
        }
        if (this.graceTimer) {
          clearTimeout(this.graceTimer);
          this.graceTimer = null;
        }
        // Commands held up past their expiry run no more (`commandExpired`).
        // An expired send or Stop is written once more all the same, to ask
        // whether it landed before the socket went; an answer among them
        // makes its session start afresh, so the subscribe below brings its
        // prompt back.
        const { resend, expired } = this.pending.due(Date.now());
        const asked = expired.filter((frame) => this.commandExpired(frame));
        // Re-subscribe everything (covers fresh open + reconnect).
        if (this.subscribed.size > 0) {
          try {
            ws.send(JSON.stringify(this.subscribeFrame(Array.from(this.subscribed))));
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
        this.connectPromise = null;
        reject(new Error("WebSocket error on /ws/sessions"));
      };

      ws.onclose = () => {
        if (this.socket === ws) this.socket = null;
        this.connectPromise = null;
        // Flush the buffered deltas into the store, and leave the
        // streaming views as they are. Subscriptions themselves are KEPT
        // in the set so the next openSharedSocket reconnect re-subscribes
        // them automatically, from the position each reached: the turns
        // run on in the backend, and what they did meanwhile is replayed.
        for (const sid of this.subscribed) {
          try { this.flushDelta(sid); } catch { /* defensive */ }
          try { this.flushThinkingBuffer(sid); } catch { /* defensive */ }
          try { this.flushAuxPrefix(`${sid}::`); } catch { /* defensive */ }
        }
        // A window that stays without a socket for too long stops showing
        // the turns as live (see `endStreamingViews`).
        if (!this.graceTimer && this.socket?.readyState !== WebSocket.OPEN) {
          this.graceTimer = setTimeout(() => {
            this.graceTimer = null;
            if (this.socket?.readyState === WebSocket.OPEN) return;
            this.endStreamingViews();
          }, RECONNECT_GRACE_MS);
        }
        this.scheduleReconnect();
      };

      ws.onmessage = (evt) => this.handleSharedEvent(evt);
    });
  }

  /** Schedule an auto-reconnect if there are still subscriptions
   *  outstanding. Without this the socket stays closed until the user's
   *  next send — and if they're staring at a stuck "Thinking" UI they
   *  have no way to trigger one.
   *
   *  Exponential backoff with full jitter — 1.5s, 3s, 6s, 12s, 24s,
   *  capped at 30s. Replaces the old fixed-1500ms loop that hammered a
   *  downed server every 1.5s and (worse) stormed on tab refocus after a
   *  long sleep. Single in-flight timer prevents stacked retries when
   *  onclose fires repeatedly (handshake failures fire both onerror AND
   *  onclose). */
  private scheduleReconnect() {
    if (this.subscribed.size === 0) return;
    if (this.reconnectTimer) {
      // A retry is already queued — keep the existing timer, don't pile
      // a second one on top.
      return;
    }
    const attempt = this.reconnectAttempts++;
    const base = Math.min(1_500 * Math.pow(2, attempt), 30_000);
    // Full jitter: randomise in [base/2, base] to scatter reconnects from
    // many tabs / clients so we don't stampede the server when it comes
    // back up.
    const delay = Math.floor(base / 2 + Math.random() * (base / 2));
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      // Don't pile up retries — only kick if nothing is already opening a
      // socket.
      if (this.socket === null && this.connectPromise === null) {
        this.ensureSocket().catch(() => { /* retried from where it failed */ });
      }
    }, delay);
  }

  /** Demux an incoming frame from the shared socket. Each event
   *  carries a `session_id` field; we strip it (so downstream
   *  handlers see the original chat-WS shape) and dispatch into
   *  the legacy per-session handler. */
  private handleSharedEvent(evt: MessageEvent) {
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
        this.retryAuth();
      }
      // Other connection-level events (pong) — ignored.
      return;
    }
    // A frame from the session's log carries its `seq`. The `init` or
    // `resync` a subscription starts with carries one too, as the position
    // the frames after it continue from: `handleEvent` begins there.
    const attach = data.type === "resync" || (data.type === "init" && typeof data.epoch === "number");
    if (!attach && typeof data.seq === "number") {
      const verdict = this.tracker.accept(sid, data.seq);
      // Already applied: a replay that overlaps what the window has, or a
      // frame written again by a subscription that restarted.
      if (verdict === "duplicate") return;
      if (verdict === "gap") {
        // Applied all the same. The log numbers records that show no frame
        // (an automatic answer to a prompt), so a frame can come more than
        // one past the last: nothing was lost. A subscription that falls
        // behind is never skipped ahead: the backend starts it again with
        // a `resync`.
        const pos = this.tracker.get(sid);
        if (pos) this.tracker.begin(sid, pos.epoch, data.seq);
      }
    }
    // Hand off to the existing per-session handler with the same
    // event shape it used to consume off /ws/chat/{sid}.
    this.handleEvent(sid, evt);
  }

  /** The `init` or `resync` a subscription starts with: the frames after it
   *  continue from its position.
   *
   *  - Resumed from the position the window asked for: the frames that
   *    follow are what the window missed, and nothing else changes.
   *  - Otherwise, with a turn in flight: the streaming view and the prompt
   *    cards are cleared, the transcript is reloaded without the rows the
   *    turn writes to (the turn's notes name them), and the turn's frames,
   *    replayed from its first one, build the view again through the
   *    ordinary handlers.
   *  - Otherwise, while a send of this window waits for its outcome (the
   *    attach that subscribing for it brings comes before it): its bubble
   *    and its streaming view stay. When the window had a position, the
   *    turn it showed has ended meanwhile: its prompt cards go and the
   *    transcript is reloaded, keeping the bubble.
   *  - Otherwise, when the window had a position, or shows the session as
   *    streaming: the turn it showed has ended meanwhile. The view is
   *    cleared and the transcript reloaded.
   *  - Otherwise nothing: a session opened for the first time loads its
   *    messages in the chat view. */
  private onAttach(sid: string, at: WSAttachFields) {
    const stale = this.staleViews.has(sid);
    const had = this.tracker.get(sid) !== undefined || stale;
    this.staleViews.delete(sid);
    this.tracker.begin(sid, at.epoch, at.seq);
    if (at.resumed) {
      // Stale with a position kept: the last reload failed. It is tried
      // again once no turn runs, so a reload can't cut into one.
      if (stale && at.turn) this.staleViews.add(sid);
      else if (stale) void this.reloadTranscript(sid);
      return;
    }
    const streaming = useChatStore.getState().sessions[sid]?.isStreaming ?? false;
    if (at.turn) {
      this.resetView(sid);
      const meta = at.turn.meta;
      void this.reloadTranscript(sid, [
        ...(meta?.assistant_message_id ? [meta.assistant_message_id] : []),
        ...(meta?.exchange_message_ids ?? []),
      ]);
      useChatStore.getState().setIsStreaming(sid, true);
    } else if (this.unconfirmedSends.has(sid)) {
      if (had) {
        this.clearPromptCards(sid);
        void this.reloadTranscript(sid);
      }
    } else if (had || streaming) {
      this.resetView(sid);
      void this.reloadTranscript(sid);
    }
  }

  /** Follows `sid` afresh: the attach shows the session as it is now, with
   *  its turn and its open prompts if it has them. */
  private reattach(sid: string) {
    if (!this.subscribed.has(sid)) return;
    this.forgetPosition(sid);
    this._sendOrQueue(this.subscribeFrame([sid]));
  }

  /** Forgets `sid`'s position so its next attach is a fresh one. A session
   *  that had one is marked stale, so that attach reloads its transcript
   *  even when it finds the session idle: a turn may have ended unseen. */
  private forgetPosition(sid: string) {
    if (this.tracker.get(sid) !== undefined) this.staleViews.add(sid);
    this.tracker.forget(sid);
  }

  /** The backend refused the connection's token. At most once in 30 s, a
   *  fresh token is fetched, which the next socket reads by itself, and this
   *  returns true; otherwise false: the user probably needs to sign in. */
  private retryAuth(): boolean {
    const now = Date.now();
    if (now - (this.lastAuthRetryAt ?? 0) <= 30_000) return false;
    this.lastAuthRetryAt = now;
    // Not awaited: the backend is already closing the socket.
    void (async () => {
      try {
        await window.fleetify?.getAccessToken?.({ force: true });
      } catch { /* refresh failed; next attempt will surface
                    the error through the normal path */ }
    })();
    return true;
  }

  /** Clears the session's streaming view and its prompt cards, dropping
   *  what was buffered for them. */
  private resetView(sid: string) {
    this.dropStreamBuffers(sid);
    useChatStore.getState().clearStreaming(sid);
    this.clearPromptCards(sid);
  }

  /** Closes the session's prompt cards and forgets their digests. */
  private clearPromptCards(sid: string) {
    const store = useChatStore.getState();
    store.setPermissionRequest(sid, null);
    store.setCursorQuestion(sid, null);
    store.setCursorPlan(sid, null);
    store.setAskQuestion(sid, null);
    this.promptQueue.delete(sid);
    for (const [id, entry] of Array.from(this.digests)) {
      if (entry.sessionId === sid) this.digests.delete(id);
    }
  }

  /** Cancels the session's pending flushes and drops what they would have
   *  committed. */
  private dropStreamBuffers(sid: string) {
    const dt = this.deltaTimers.get(sid);
    if (dt !== undefined) cancelAnimationFrame(dt);
    this.deltaTimers.delete(sid);
    this.deltaBuffers.delete(sid);
    const tt = this.thinkingTimers.get(sid);
    if (tt !== undefined) cancelAnimationFrame(tt);
    this.thinkingTimers.delete(sid);
    this.thinkingBuffers.delete(sid);
    this.thinkingStarts.delete(sid);
    this.citationBuffers.delete(sid);
    const auxPrefix = `${sid}::`;
    for (const [key, timer] of Array.from(this.auxTimers.entries())) {
      if (key.startsWith(auxPrefix)) {
        cancelAnimationFrame(timer);
        this.auxTimers.delete(key);
      }
    }
    for (const key of Array.from(this.auxBuffers.keys())) {
      if (key.startsWith(auxPrefix)) this.auxBuffers.delete(key);
    }
  }

  /** Shows the latest page of the session's stored messages, leaving out
   *  `inFlightRows`: the row a running turn writes to, and in Fleet's
   *  follow-up with agent histories the rows the exchange's earlier turns
   *  stored, whose content the turn's replayed frames show instead.
   *
   *  What the chat holds beyond the page stays: older pages, messages only
   *  the renderer has, and messages added while the page was on its way (a
   *  reply the turn finished meanwhile, a message just sent), and the bubble
   *  of a send still on its way, until the page holds the message, which the
   *  backend stores under the send's ID. */
  private async reloadTranscript(sid: string, inFlightRows: readonly string[] = []): Promise<void> {
    const asked = ++this.reloadCount;
    this.transcriptReloads.set(sid, asked);
    const before = new Set(
      (useChatStore.getState().sessions[sid]?.messages ?? []).map((m) => m.id),
    );
    const sending = this.unconfirmedSends.get(sid);
    const bubble = sending !== undefined ? lastSends.get(sid)?.optimisticId : undefined;
    let rows: unknown;
    try {
      rows = await fetchMessages(sid, { limit: 50 });
    } catch {
      rows = undefined;
    }
    if (this.transcriptReloads.get(sid) !== asked) return;
    if (!Array.isArray(rows)) {
      // The chat keeps what it shows, and the next attach tries again.
      this.staleViews.add(sid);
      return;
    }
    const page = parseStoredMessages(rows).filter((m) => !inFlightRows.includes(m.id));
    const chat = useChatStore.getState();
    const shown = chat.sessions[sid]?.messages ?? [];
    const onPage = new Set(page.map((m) => m.id));
    const keep = bubble !== undefined && sending !== undefined && !onPage.has(sending)
      ? bubble
      : undefined;
    const since = shown.filter(
      (m) => (!before.has(m.id) || m.id === keep) && !onPage.has(m.id) && !isRendererOnlyMessage(m),
    );
    chat.setMessages(sid, [...keepRendererOnly(shown, keepOlderPages(shown, page)), ...since]);
  }

  /** The socket stayed away for the whole grace. Each subscribed session's
   *  streaming view is cleared, so no "Thinking" stays on screen with
   *  nothing behind it, and its position is forgotten, so the next attach
   *  is a fresh one and shows the session as it is by then. A session that
   *  had a position is reloaded then even if it was idle: another window
   *  may have run a whole turn on it meanwhile. */
  private endStreamingViews() {
    for (const sid of this.subscribed) {
      this.dropStreamBuffers(sid);
      if (useChatStore.getState().sessions[sid]?.isStreaming) {
        useChatStore.getState().clearStreaming(sid);
        this.staleViews.add(sid);
      }
      this.forgetPosition(sid);
    }
  }

  /** A command that was never confirmed and is past its expiry, as a socket
   *  opens. Returns whether to write it once more.
   *
   *  - A send or a Stop is kept, with its expiry, and written once more: it
   *    may have landed before the socket went, with only its confirmation
   *    lost. The backend answers that it is a duplicate, or refuses it as
   *    expired, and the chat says so then (`command_rejected`). The session
   *    of a Stop starts afresh at the next subscribe, so a turn the Stop
   *    didn't end shows again, for the user to stop.
   *  - An answer to a prompt makes its session start afresh at the next
   *    subscribe, so the prompt comes back with the turn's replay and nothing
   *    is lost.
   *  - Any other is dropped quietly. */
  private commandExpired(frame: CommandFrame): boolean {
    if (frame.type === "send" || frame.type === "abort") {
      if (frame.type === "abort") this.forgetPosition(frame.session_id);
      this.pending.keep(frame);
      this.probes.add(frame.command_id);
      return true;
    }
    if (ANSWER_TYPES.has(frame.type)) this.forgetPosition(frame.session_id);
    return false;
  }

  /** Gives the send `payload` its command ID now, and notes it as on its way
   *  until the backend tells what became of it. */
  private sendOnItsWay(sid: string, payload: Record<string, unknown>): string {
    const commandId = crypto.randomUUID();
    payload.command_id = commandId;
    this.unconfirmedSends.set(sid, commandId);
    return commandId;
  }

  /** The backend told what became of command `commandId` of session `sid`. */
  private confirmed(sid: string, commandId: string) {
    this.probes.delete(commandId);
    if (this.unconfirmedSends.get(sid) === commandId) this.unconfirmedSends.delete(sid);
  }

  /** A send of this window that will never run. An enhance waiting on it
   *  fails with `text`; otherwise the chat says `text`, and a streaming view
   *  that waits for the send's turn is let go. */
  private sendNotRun(sid: string, commandId: string, text: string) {
    const enhance = this.enhancePending.get(sid);
    if (enhance && enhance.commandId === commandId) {
      clearTimeout(enhance.timeoutId);
      this.enhancePending.delete(sid);
      enhance.reject(new Error(text));
      return;
    }
    if (this.awaitedSends.get(sid) === commandId) {
      this.awaitedSends.delete(sid);
      const s = useChatStore.getState().sessions[sid];
      if (s?.isStreaming && s.contentSoFar.length === 0 && !s.streamingText) {
        useChatStore.getState().clearStreaming(sid);
      }
    }
    addNotice(sid, text);
  }

  /** The frames of the session runtime itself, handled before anything
   *  else (an enhance in flight swallows the rest). Returns whether `data`
   *  was one. */
  private handleRuntimeFrame(sid: string, data: WSServerMessage): boolean {
    switch (data.type) {
      case "init":
        if (typeof data.epoch !== "number" || typeof data.seq !== "number") return false;
        this.touch(sid);
        this.onAttach(sid, {
          epoch: data.epoch,
          seq: data.seq,
          state: data.state ?? "idle",
          resumed: data.resumed ?? false,
          turn: data.turn ?? null,
        });
        return true;
      case "resync":
        this.touch(sid);
        this.onAttach(sid, data);
        return true;
      case "command_accepted":
        // Also for another window's command, which this one doesn't hold.
        this.pending.settle(data.command_id);
        this.confirmed(sid, data.command_id);
        return true;
      case "command_rejected": {
        const frame = this.pending.settle(data.command_id);
        const probe = this.probes.has(data.command_id);
        this.confirmed(sid, data.command_id);
        if (frame?.type === "send") {
          const text = data.reason === "expired" ? SEND_EXPIRED
            : data.reason === "empty" ? SEND_EMPTY
            : SEND_REFUSED;
          this.sendNotRun(sid, data.command_id, text);
        } else if (frame?.type === "abort") {
          // The turn wasn't stopped, and its view was cleared here: a fresh
          // attach shows it again if it still runs (a probe's session started
          // afresh already).
          addNotice(sid, data.reason === "expired" ? STOP_EXPIRED : STOP_REFUSED);
          if (!probe) this.reattach(sid);
        } else if (frame && ANSWER_TYPES.has(frame.type) && data.reason !== "unknown_prompt") {
          // The prompt may still wait, its card closed here: a fresh attach
          // shows it again, unless another window answered it meanwhile.
          this.reattach(sid);
        }
        return true;
      }
      case "send_cancelled":
        this.sendNotRun(sid, data.command_id, SEND_CANCELLED);
        return true;
      case "prompt_resolved": {
        // Answered, here or in another window: its card goes.
        if (data.id === null) return true;
        this.digests.delete(data.id);
        const store = useChatStore.getState();
        const s = store.sessions[sid];
        let closed = false;
        // A queued prompt closes before it was shown.
        this.dropQueuedPrompt(sid, data.id);
        let next = false;
        if (s?.permissionRequest?.id === data.id) {
          store.setPermissionRequest(sid, null);
          closed = true;
          next = this.showNextPrompt(sid);
        }
        if (s?.cursorQuestion?.id === data.id) {
          store.setCursorQuestion(sid, null);
          closed = true;
        }
        if (s?.cursorPlan?.id === data.id) {
          store.setCursorPlan(sid, null);
          closed = true;
        }
        if (s?.askQuestion?.id === data.id) {
          store.setAskQuestion(sid, null);
          closed = true;
        }
        // A prompt Stop or the turn's end closed leaves no turn running; the
        // status stream says what the session is now.
        if (closed && !next && !data.cancelled) {
          useAppStore.getState().updateSession(sid, { status: "running" });
        }
        return true;
      }
      case "runtime_state":
        // The ordinary frames show what the state means for the chat, but
        // a Stop that ended the turn by force sends no `status` frame: a
        // window still showing the turn ends it as the stopping one did.
        if (data.state === "stopped" && useChatStore.getState().sessions[sid]?.isStreaming) {
          this.endTurnView(sid);
        }
        return true;
      default:
        return false;
    }
  }

  /** Keeps the digest of a prompt on screen, and its always-allow key when
   *  it has one, for its answer. */
  private noteDigest(sid: string, promptId: string, digest: string | undefined, alwaysKey?: string) {
    if (typeof digest !== "string") return;
    this.digests.set(promptId, {
      sessionId: sid,
      digest,
      ...(typeof alwaysKey === "string" && alwaysKey ? { alwaysKey } : {}),
    });
  }

  /** Shows a permission frame, or queues it when the card shows another
   *  prompt. A frame for the prompt shown or queued already (replay sends
   *  frames again) takes its place. */
  private offerPermissionPrompt(sid: string, data: PermissionFrame) {
    const shown = useChatStore.getState().sessions[sid]?.permissionRequest?.id;
    if (shown && shown !== data.id) {
      this.noteDigest(
        sid, data.id, data.digest,
        data.type === "tool_permission_request" ? data.always_key : undefined,
      );
      const queue = this.promptQueue.get(sid) ?? [];
      const at = queue.findIndex((f) => f.id === data.id);
      if (at >= 0) queue[at] = data;
      else queue.push(data);
      this.promptQueue.set(sid, queue);
      return;
    }
    this.dropQueuedPrompt(sid, data.id);
    this.showPermissionPrompt(sid, data);
  }

  /** Shows the session's next queued permission frame, if it has one.
   *  Returns whether it did. */
  private showNextPrompt(sid: string): boolean {
    const queue = this.promptQueue.get(sid);
    const next = queue?.shift();
    if (!queue?.length) this.promptQueue.delete(sid);
    if (!next) return false;
    this.showPermissionPrompt(sid, next);
    return true;
  }

  /** Takes prompt `id` out of the session's queue. */
  private dropQueuedPrompt(sid: string, id: string) {
    const queue = this.promptQueue.get(sid);
    if (!queue) return;
    const left = queue.filter((f) => f.id !== id);
    if (left.length) this.promptQueue.set(sid, left);
    else this.promptQueue.delete(sid);
  }

  /** Puts a permission frame on the session's card. */
  private showPermissionPrompt(sessionId: string, data: PermissionFrame) {
    const store = useChatStore.getState();
    switch (data.type) {
      case "tool_permission_request": {
        this.noteDigest(sessionId, data.id, data.digest, data.always_key);
        store.setPermissionRequest(sessionId, {
          id: data.id,
          tool_name: data.tool_name,
          tool_description: data.tool_description ?? undefined,
          command: data.command,
          server: data.server,
          input: data.input,
          can_always_allow: typeof data.can_always_allow === "boolean" ? data.can_always_allow : undefined,
        });
        useAppStore.getState().updateSession(sessionId, { status: "waiting" });
        break;
      }
      case "permission_request": {
        // Agentic loop (HTTP-provider sessions running through
        // `drive_agentic_loop`) is asking the user. Reuse the same
        // PermissionRequest store entry + dialog component the CLI MCP
        // flow uses — just synthesise the `command` and description from
        // the tool name + input. The user's reply goes back through
        // `sendPermissionResponse` with the same `id`, and the backend
        // routes it to `AgenticBridgeRunner::resolve_permission` first
        // before falling through to the CLI PermissionSession.
        const input = (data.input ?? {}) as Record<string, unknown>;
        // An attached server's tool (`server_<slug>__<tool>`) reads as its
        // local counterpart; the server is told apart by the card.
        const serverTool = parseServerTool(data.tool_name);
        const tool = serverTool?.tool ?? data.tool_name;
        const command =
          tool === "run_command"
            ? (typeof input.command === "string" ? input.command : "")
            : tool === "edit_file"
              ? `edit ${input.path ?? "?"}`
              : tool === "write_file"
                ? `write ${input.path ?? "?"} (${
                    typeof input.content === "string" ? (input.content as string).length : 0
                  } bytes)`
                : `${data.tool_name}(${JSON.stringify(input)})`;
        // The request carries only the tool's name: the server is the one
        // this session attached under the slug.
        const { attachments } = useRemoteStore.getState();
        const attached = serverTool
          ? attachments[sessionId]?.find((a) => a.slug === serverTool.slug)
          : undefined;
        const server = data.server
          ?? (attached ? { connection_id: attached.connection_id, name: attached.name, policy: attached.policy } : undefined);
        const desc = agenticToolDescription(
          data.tool_name as string,
          (slug) => server?.name ?? serverNameFor(attachments, slug, sessionId),
        );
        this.noteDigest(sessionId, data.id, data.digest);
        store.setPermissionRequest(sessionId, {
          id: data.id,
          tool_name: data.tool_name,
          tool_description: desc,
          command,
          server,
          input,
          // The agentic runner answers each request once: an "Always allow"
          // reply would record nothing.
          can_always_allow: false,
        });
        useAppStore.getState().updateSession(sessionId, { status: "waiting" });
        break;
      }
    }
  }

  /** The digest the answer to `promptId` echoes, as a frame field. */
  private takeDigest(promptId: string): { digest?: string } {
    const entry = this.digests.get(promptId);
    this.digests.delete(promptId);
    return entry ? { digest: entry.digest } : {};
  }

  /** The fields a permission answer echoes: the prompt's digest, and with
   *  `always` the always-allow key its frame carried. The backend records an
   *  "Always allow" only under the prompt's own key, so the answer names
   *  nothing the card didn't show. */
  private takeAnswerFields(promptId: string, always: boolean): { digest?: string; always_key?: string } {
    const entry = this.digests.get(promptId);
    this.digests.delete(promptId);
    if (!entry) return {};
    return always && entry.alwaysKey
      ? { digest: entry.digest, always_key: entry.alwaysKey }
      : { digest: entry.digest };
  }

  private handleEvent(sessionId: string, evt: MessageEvent) {
    let data: WSServerMessage;
    try {
      data = JSON.parse(evt.data);
    } catch {
      return;
    }
    const store = useChatStore.getState();
    store.ensureSession(sessionId);

    if (this.handleRuntimeFrame(sessionId, data)) return;

    // While an enhance request is in flight for this session, the
    // user's CLI is rewriting their draft on our behalf. We DON'T
    // want any of those streaming events to surface in the chat
    // history — message_delta becomes "append to enhance buffer";
    // tool_start / tool_end / thinking get swallowed; status:done
    // resolves the promise. The frontend then drops the rewrite
    // straight into the chat-input box.
    if (this.isEnhancing(sessionId)) {
      switch (data.type) {
        case "message_delta": {
          const text = data.delta?.text ?? "";
          if (text) this.appendEnhanceDelta(sessionId, text);
          return;
        }
        case "enhance_done":
          this.finalizeEnhance(sessionId, typeof (data as { text?: string }).text === "string"
            ? (data as { text: string }).text
            : undefined);
          return;
        case "status":
          if ("status" in data && data.status === "done") {
            // Belt + suspenders: backend always emits enhance_done
            // before status:done, but if we somehow miss it we
            // still finalize from the accumulated buffer.
            this.finalizeEnhance(sessionId);
          }
          return;
        case "error":
        case "external_open":
          // Reject the pending promise so the chat-input shows a
          // failure toast instead of hanging. A refused send
          // (`external_open`) ends the wait the same way: no turn
          // ran, so no `enhance_done` follows it.
          {
            const p = this.enhancePending.get(sessionId);
            if (p) {
              clearTimeout(p.timeoutId);
              this.enhancePending.delete(sessionId);
              p.reject(new Error(data.type === "external_open"
                ? refusalText(data)
                : String((data as { error?: string }).error ?? "Enhance failed")));
            }
          }
          return;
        // init / cost / thinking / tool_* / permission_request — drop on the floor
        default:
          return;
      }
    }

    switch (data.type) {
      // Bridge init: SDK subprocess is now ready (distinct from WS handshake init which has model="pending")
      case "init":
        this.touch(sessionId);
        if ("claude_session_id" in data) store.setSdkReady(sessionId, true);
        break;
      // Live model catalog from a runtime-sourced agent (OpenCode). Store
      // it per-session so the composer's model picker can render + switch.
      case "available_models_update": {
        const models = Array.isArray(data.models)
          ? (data.models as Array<{ id?: unknown; label?: unknown }>)
              .filter((m) => typeof m.id === "string")
              .map((m) => ({
                id: String(m.id),
                label: typeof m.label === "string" ? m.label : String(m.id),
              }))
          : [];
        const current =
          typeof data.current_model === "string" ? data.current_model : "";
        store.setDynamicModels(sessionId, models, current);
        break;
      }
      // Runtime slash commands advertised by the agent (OpenCode). Stored
      // per-session so the composer's slash menu can merge them in.
      case "slash_commands_update": {
        const commands = Array.isArray(data.commands)
          ? (data.commands as Array<{ name?: unknown; description?: unknown }>)
              .filter((c) => typeof c.name === "string")
              .map((c) => ({
                name: String(c.name),
                description:
                  typeof c.description === "string" ? c.description : "",
              }))
          : [];
        store.setDynamicCommands(sessionId, commands);
        break;
      }
      // ── Sub-agent lifecycle ────────────────────────────────────
      // The bridge emits these three events 1:1 with the SDK's
      // TaskStartedMessage / TaskProgressMessage / TaskNotificationMessage.
      // Auto-open Agent + Tasks panes on the first subagent_start of
      // the active session — this is the *correct* trigger (matches
      // Claude Code Desktop's behaviour), not the previous string
      // match on tool name "Task" which was a brittle guess.
      case "subagent_start": {
        if (!data.task_id) break;
        store.startSubagent(sessionId, {
          id: String(data.task_id),
          toolUseId: data.tool_use_id ? String(data.tool_use_id) : null,
          description: String(data.description ?? "Agent"),
          taskType: data.task_type ? String(data.task_type) : null,
        });
        if (sessionId === useAppStore.getState().activeSessionId) {
          try {
            useAppStore.getState().addWorkspaceView("tasks");
            useAppStore.getState().addWorkspaceView("process");
          } catch { /* hydrating */ }
        }
        break;
      }
      case "subagent_progress": {
        if (!data.task_id) break;
        store.updateSubagentProgress(
          sessionId,
          String(data.task_id),
          {
            totalTokens: Number(data.total_tokens ?? 0),
            toolUses: Number(data.tool_uses ?? 0),
            durationMs: Number(data.duration_ms ?? 0),
          },
          data.last_tool_name ? String(data.last_tool_name) : null,
        );
        break;
      }
      case "subagent_end": {
        if (!data.task_id) break;
        // Drain any pending sub-agent stream tokens so endSubagent
        // doesn't truncate the trailing 16ms of reasoning/text. The
        // store's endSubagent wipes streamingText/streamingThinking
        // unconditionally, so we MUST flush first.
        this.flushAuxPrefix(`${sessionId}::${String(data.task_id)}::`);
        const status = data.status === "failed" || data.status === "stopped"
          ? data.status
          : "completed";
        const usage = (
          typeof data.total_tokens === "number" ||
          typeof data.tool_uses === "number" ||
          typeof data.duration_ms === "number"
        )
          ? {
              totalTokens: Number(data.total_tokens ?? 0),
              toolUses: Number(data.tool_uses ?? 0),
              durationMs: Number(data.duration_ms ?? 0),
            }
          : null;
        store.endSubagent(
          sessionId,
          String(data.task_id),
          status as "completed" | "failed" | "stopped",
          data.summary ? String(data.summary) : null,
          usage,
        );
        break;
      }

      case "message_delta": {
        this.touch(sessionId);
        useUsageStore.getState().clearLive(sessionId, "thinking"); // it is writing now
        const text = data.delta?.text ?? "";
        if (!text) break;
        // Route to sub-agent buffer when the event is tagged.
        const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
        if (ptid) {
          // Sub-agent text streams used to setState per token, same
          // problem the parent message_delta path already solved.
          // Coalesce on the 16ms cadence via the shared aux buffer.
          this.bufferAndScheduleFlush(
            `${sessionId}::${ptid}::subtext`,
            text,
            this.auxBuffers,
            this.auxTimers,
            (k) => this.flushAux(k),
          );
          break;
        }
        // Parent-session text: accumulate + arm a vsync-aligned flush
        // via requestAnimationFrame (avoids per-token renders, and
        // matches the display refresh rate so ProMotion screens get
        // 120Hz streaming instead of the old 60Hz cap from
        // setTimeout(..., 16)'s wallclock cadence).
        const next = (this.deltaBuffers.get(sessionId) ?? "") + text;
        this.deltaBuffers.set(sessionId, next);
        // Hard cap: flush eagerly when a single buffered chunk crosses 32KB
        // so very long uninterrupted token streams don't blow up memory.
        if (next.length >= 32 * 1024) {
          this.flushDelta(sessionId);
        } else if (!this.deltaTimers.has(sessionId)) {
          this.deltaTimers.set(sessionId, requestAnimationFrame(() => this.flushDelta(sessionId)));
        }
        break;
      }
      case "thinking": {
        if (!("text" in data)) break;
        const text = String(data.text);
        if (!text) break;
        const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
        if (ptid) {
          // Sub-agent thinking — coalesce 16ms-worth of tokens into one
          // setState. Without this every reasoning token in a sub-agent
          // turn caused a fresh render of the entire sessions tree.
          this.bufferAndScheduleFlush(
            `${sessionId}::${ptid}::subthink`,
            text,
            this.auxBuffers,
            this.auxTimers,
            (k) => this.flushAux(k),
          );
        } else {
          // Stamp the start time on the first delta of a fresh burst so
          // flushThinking can attach an accurate duration_ms to the
          // committed block.
          if (!this.thinkingStarts.has(sessionId) && !this.thinkingBuffers.has(sessionId)) {
            this.thinkingStarts.set(sessionId, Date.now());
          }
          // Parent thinking — same 16ms coalesce as message_delta. A
          // verbose reasoning burst (Claude extended thinking, Codex
          // <reasoning>) used to fire setStreamingThinking per token —
          // hundreds of renders per turn.
          this.bufferAndScheduleFlush(
            sessionId,
            text,
            this.thinkingBuffers,
            this.thinkingTimers,
            (k) => this.flushThinkingBuffer(k),
          );
        }
        break;
      }
      case "tool_start": {
        useUsageStore.getState().clearLive(sessionId, "thinking"); // it acts now
        // Commit any text that streamed BEFORE the tool fired so the
        // tool_use block lands in chronological order. Without this
        // flush, buffered tokens land after the tool block (the delta
        // timer hasn't fired yet) and the chat reads "tool, then the
        // sentence that introduced it" — out of sequence.
        this.flushDelta(sessionId);
        const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
        // Commit any accumulated thinking BEFORE the tool fires so the
        // reasoning lands above the tool block in chat order. Without
        // this flush, Codex's one-big-reasoning-blob-then-tools pattern
        // collapses into "Thinking ... then sequence of tools" — the
        // reasoning never interleaves between tool batches the way
        // Claude Code Desktop renders it.
        if (!ptid) this.flushThinking(sessionId);
        if (ptid) {
          // Drain any pending sub-agent text/thinking BEFORE the tool
          // block lands so the inner activity log stays in
          // chronological order (same concern flushDelta solves for
          // the parent stream).
          this.flushAuxPrefix(`${sessionId}::${ptid}::`);
          // Sub-agent tool — store on the task's content log, NOT in
          // the parent's contentSoFar (which would leak it into the
          // main chat).
          store.addSubagentToolCall(sessionId, ptid, data.tool_id, data.name, data.input ?? {});
          store.pushSubagentContent(sessionId, ptid, {
            type: "tool_use",
            tool_id: data.tool_id,
            tool_name: data.name,
            tool_kind: data.tool_kind,
            input: data.input ?? {},
          });
          break;
        }
        // Parent tool — existing path. Lands inline in chat AND the
        // processLog for the agent activity feed.
        store.addToolCall(sessionId, data.tool_id, data.name, data.input ?? {});
        store.pushContentBlock(sessionId, {
          type: "tool_use",
          tool_id: data.tool_id,
          tool_name: data.name,
          tool_kind: data.tool_kind,
          input: data.input ?? {},
        });
        store.pushProcessEvent(sessionId, {
          id: crypto.randomUUID(),
          tool_id: data.tool_id,
          name: data.name,
          input: data.input ?? {},
          startedAt: Date.now(),
          endedAt: null,
          status: "running",
        });
        break;
      }
      case "tool_update": {
        if (!data.tool_id || !data.input || typeof data.input !== "object") break;
        const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
        if (ptid) {
          // Update the in-flight tool's input inside the sub-agent.
          // resolveSubagentToolCall + addSubagentToolCall would clear
          // and re-add; instead patch by re-adding with merged input.
          const task = store.sessions[sessionId]?.subagentTasks[ptid];
          const cur = task?.activeToolCalls[String(data.tool_id)];
          const mergedInput = {
            ...(cur?.input ?? {}),
            ...(data.input as Record<string, unknown>),
          };
          store.addSubagentToolCall(
            sessionId, ptid, String(data.tool_id),
            cur?.name ?? "unknown", mergedInput,
          );
          break;
        }
        store.updateProcessEvent(
          sessionId,
          String(data.tool_id),
          data.input as Record<string, unknown>,
        );
        break;
      }
      case "tool_end": {
        // Same ordering concern as tool_start: flush any buffered text
        // first so the tool_result block sits where it actually
        // happened in the stream, not after later prose.
        this.flushDelta(sessionId);
        const ptid = data.parent_task_id ? String(data.parent_task_id) : null;
        if (ptid) {
          // Drain pending sub-agent text/thinking so the tool_result
          // lands after the prose that introduced it inside the inner log.
          this.flushAuxPrefix(`${sessionId}::${ptid}::`);
          store.resolveSubagentToolCall(sessionId, ptid, String(data.tool_id));
          store.pushSubagentContent(sessionId, ptid, {
            type: "tool_result",
            tool_id: String(data.tool_id),
            output: String(data.output ?? ""),
            is_error: !!data.is_error,
          });
          break;
        }
        store.resolveToolCall(sessionId, data.tool_id);
        store.completeProcessEvent(sessionId, data.tool_id, data.output ?? "", !!data.is_error);
        store.pushContentBlock(sessionId, {
          type: "tool_result",
          tool_id: String(data.tool_id),
          output: String(data.output ?? ""),
          is_error: !!data.is_error,
        });
        break;
      }
      case "citation": {
        // Search-grounded providers (Perplexity) emit one of these per
        // URL after the text streaming completes. Buffer until status:
        // done so we can attach a single CitationBlock to the final
        // message in chronological order.
        const url = typeof data.url === "string" ? data.url : "";
        if (!url) break;
        const buf = this.citationBuffers.get(sessionId) ?? [];
        buf.push({
          url,
          title: typeof data.title === "string" ? data.title : undefined,
          snippet: typeof data.snippet === "string" ? data.snippet : undefined,
          kind: "citation",
        });
        this.citationBuffers.set(sessionId, buf);
        break;
      }
      case "search_result": {
        const url = typeof data.url === "string" ? data.url : "";
        const title = typeof data.title === "string" ? data.title : "";
        if (!url || !title) break;
        const buf = this.citationBuffers.get(sessionId) ?? [];
        buf.push({
          url,
          title,
          snippet: typeof data.snippet === "string" ? data.snippet : undefined,
          date: typeof data.date === "string" ? data.date : undefined,
          kind: "search_result",
        });
        this.citationBuffers.set(sessionId, buf);
        break;
      }
      case "status":
        if ("status" in data && data.status === "done") {
          useUsageStore.getState().clearLive(sessionId); // the turn is over: nothing is going on
          this.flushDelta(sessionId); // Commit any buffered text before finalizing
          // Flush trailing thinking that never got a follow-up tool — keeps
          // the reasoning visible on the persisted message instead of
          // dropping it with clearStreaming.
          this.flushThinking(sessionId);
          this.flushCitations(sessionId);
          // Re-read FRESH state here — the `store` reference captured at
          // the top of dispatchEvent is a snapshot taken BEFORE the flush
          // calls above mutated the store. Reading `store.sessions[id]`
          // would see the pre-flush contentSoFar (empty), skip finalize,
          // then clearStreaming would wipe the buffered text — so the
          // assistant bubble would never appear in the live view (only
          // after navigate-away-and-back, which forces a DB refetch).
          // This bug bit any bridge whose entire turn arrives in a
          // single MessageDelta + Status pair (Antigravity print mode,
          // dispatched-task summaries, etc).
          const current = useChatStore.getState().sessions[sessionId];
          if (current && current.contentSoFar.length > 0) {
            store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), current.contentSoFar);
          }
          // Fleet's turn asked for agent histories: its answer comes in a
          // follow-up turn of the same exchange, which stays streaming.
          if (data.continues) store.continueStreaming(sessionId);
          else {
            store.clearStreaming(sessionId);
            // A transcript reload that failed while the turn ran is tried
            // again now that it has ended.
            if (this.staleViews.delete(sessionId)) void this.reloadTranscript(sessionId);
          }
        }
        break;
      case "env":
        if (data.env && typeof data.env === "object") useUsageStore.getState().setEnv(sessionId, data.env as Record<string, unknown>);
        break;
      case "turn_stats":
        useUsageStore.getState().addTurn(sessionId, data as Record<string, unknown>);
        break;
      case "live":
        useUsageStore.getState().setLive(sessionId, data.kind, (data.detail ?? {}) as Record<string, unknown>);
        break;
      case "context":
        if (typeof data.used === "number" && typeof data.window === "number") useUsageStore.getState().setContext(sessionId, data.used, data.window);
        break;
      case "usage": {
        // how the agent is billed and its plan's windows (bridges/usage.rs): kept per account,
        // shown instead of an API-priced cost when it runs on a subscription
        const sess = useAppStore.getState().sessions.find(x => x.id === sessionId);
        const provider = typeof data.provider === "string" ? data.provider : providerOf(sess?.tool);
        const account = sess?.account_id || useUsageStore.getState().defaults[provider] || "system";
        useUsageStore.getState().ingest(sessionId, { provider, account }, data as { billing?: unknown; plan?: unknown; windows?: unknown });
        break;
      }
      case "cost": {
        this.flushDelta(sessionId); // Commit any buffered text before finalizing
        this.flushThinking(sessionId);
        this.flushCitations(sessionId);
        // Same stale-snapshot fix as case "status" above — read fresh.
        const current = useChatStore.getState().sessions[sessionId];
        const usage = data.usage as Record<string, number> | undefined;
        const costUsd = typeof data.cost_usd === "number" ? data.cost_usd : undefined;
        const model = typeof data.model === "string" ? data.model : undefined;
        if (current && current.contentSoFar.length > 0) {
          // Normal path: cost arrives WITH or before status:done. Finalize
          // the streaming content into a fresh assistant message that
          // carries the cost/usage right away.
          store.finalizeAssistantMessage(
            sessionId,
            crypto.randomUUID(),
            current.contentSoFar,
            model,
            costUsd,
            usage,
          );
          // As on `status: done`: a follow-up turn with agent histories
          // goes on with the exchange.
          if (data.continues) store.continueStreaming(sessionId);
          else store.clearStreaming(sessionId);
        } else {
          // Race path: status:done already finalized the content (which
          // emptied contentSoFar) and THEN cost arrived. The previous
          // version dropped this data on the floor — the assistant
          // message stayed cost-less. Patch cost/usage onto the
          // already-finalized last assistant message.
          store.attachCostToLastAssistant(sessionId, costUsd, usage, model);
        }
        break;
      }
      case "dispatch_ack": {
        // Resolve agent name from the app store
        const app = useAppStore.getState();
        const dispatchTarget = app.sessions.find(s => s.id === data.target_id);
        const dispatchName = dispatchTarget?.title ?? data.target_id?.slice(0, 8) ?? "agent";
        const pendingId = `pending-${data.target_id}`;

        // ── Parallel-dispatch tolerance ──
        // Two dispatches to the SAME agent in flight at once: the second
        // ack used to overwrite the first's pending message AND clear
        // its preview buffer (mid-stream, so the user lost the live
        // preview they were watching). The orphan timer also got
        // overwritten — first dispatch's lost-track guard cancelled.
        // Pragmatic fix: if a pending card already exists for this
        // target, DON'T duplicate the message or reset the preview;
        // just refresh the orphan timer so the most recent ack
        // re-arms the 10-minute window. The two parallel dispatches
        // collapse into one visible card — accepted degradation for a
        // rare case (sequential is the common path; the SDK serializes
        // sends to a single bridge anyway).
        // `tool_card`: the MCP `dispatch_to_agent` path (a non-staff agent
        // dispatching a sub-agent) already renders a "Dispatched: …" tool
        // row in the chat, so we MUST NOT add a duplicate "Dispatching…"
        // pending bubble — but we STILL want the Tasks/Agent pane card. The
        // staff `[[DISPATCH:]]` paths have no tool row, so they get the
        // pending bubble too.
        const silent = !!data.tool_card;
        const sess = useChatStore.getState().sessions[sessionId];
        const alreadyPending = !!sess?.messages.some(m => m.id === pendingId);
        const alreadyTask = !!sess?.subagentTasks?.[String(data.target_id)];

        // Chat pending bubble + preview buffer — staff dispatches only.
        if (!silent && !alreadyPending) {
          store.addMessage(sessionId, {
            id: pendingId,
            role: "system",
            content: [{
              type: "dispatch_pending",
              agent_id: data.target_id,
              agent_name: dispatchName,
              task: data.task || "",
            }],
            timestamp: new Date().toISOString(),
          });
          // Initialise empty preview buffer so the streaming card can
          // render immediately (even before any deltas arrive).
          store.clearDispatchPreview(data.target_id);
          store.appendDispatchPreview(data.target_id, {});
        }

        // ── Mirror into the unified sub-agent pipeline ── (EVERY path)
        // Fleet dispatch is semantically a sub-agent run (parent → worker →
        // result back). Surface it through the same Tasks pane / Agent pane
        // that Claude's Task tool and Codex's spawnAgent feed. task_id = the
        // target agent's session id; dedup on the task already existing so
        // parallel dispatches to one target collapse into a single card.
        if (data.target_id && !alreadyTask) {
          const desc = (data.task || dispatchName).split("\n")[0] || dispatchName;
          store.startSubagent(sessionId, {
            id: String(data.target_id),
            toolUseId: null,  // Fleet dispatch isn't triggered by a tool_use block
            description: desc.length > 80 ? desc.slice(0, 80) + "…" : desc,
            taskType: dispatchName,  // worker agent name → shown as task type
          });
          // Auto-open Tasks + Agent panes for the active session, same
          // trigger as Claude/Codex sub-agents.
          if (sessionId === useAppStore.getState().activeSessionId) {
            try {
              useAppStore.getState().addWorkspaceView("tasks");
              useAppStore.getState().addWorkspaceView("process");
            } catch { /* hydrating */ }
          }
        }
        // Proactively subscribe the target session to the shared
        // socket. Without this, the WS multiplex stays unsubscribed
        // for any target that the user hasn't opened recently — and
        // the backend's `dispatch_incoming` event (sent on the
        // target's channel the moment the bridge picks up the task)
        // gets dropped. dispatch_incoming is the ONLY signal that
        // sets `isStreaming = true` for the target session, so when
        // the user navigates into that agent's chat afterwards the
        // "Thinking…" indicator never appears even though the agent
        // is working. Subscribing here means the target's channel is
        // live the moment the ack lands; subsequent dispatch_incoming
        // / message_delta / status events flow into the target's
        // chat-store as if the user had been watching all along.
        if (data.target_id) {
          this.ensureConnected(String(data.target_id)).catch(() => {});
        }
        // Orphan-card guard. If `dispatch_result` never arrives (agent
        // crash before result emit, staff WS reconnect mid-dispatch,
        // backend died, etc.), the pending card would otherwise stay
        // visible forever and look like a hung dispatch. After 10
        // minutes we replace it with a clear "lost track" result card.
        // Always re-arm — even on duplicate acks for collapsed parallel
        // dispatches, the freshest ack defines the deadline.
        const orphanKey = `${sessionId}:${pendingId}`;
        const existing = this._orphanTimers.get(orphanKey);
        if (existing) clearTimeout(existing);
        this._orphanTimers.set(orphanKey, setTimeout(() => {
          const cur = useChatStore.getState().sessions[sessionId]?.messages ?? [];
          if (cur.some(m => m.id === pendingId)) {
            store.removeMessage(sessionId, pendingId);
            store.clearDispatchPreview(data.target_id);
            store.addMessage(sessionId, {
              id: `lost-${data.target_id}-${Date.now()}`,
              role: "system",
              content: [{
                type: "dispatch_result",
                agent_id: data.target_id,
                agent_name: dispatchName,
                task: data.task || "",
                success: false,
                summary: "Lost track of this dispatch — no result returned within 10 minutes. The agent may still be working in the background, or the connection dropped. Open the agent to check.",
              }],
              timestamp: new Date().toISOString(),
            });
          }
          this._orphanTimers.delete(orphanKey);
        }, 10 * 60 * 1000)); // 10 minutes
        break;
      }
      case "spawn_form": {
        // Inline "create agent" card in the staff transcript. Mirrors the
        // dispatch_pending pattern: append a system message carrying the
        // block; the SpawnFormCard renders/edits it and posts Create itself.
        store.addMessage(sessionId, {
          id: `spawn-${data.request_id}`,
          role: "system",
          content: [{
            type: "spawn_form",
            request_id: data.request_id,
            draft: data.draft,
            gaps: data.gaps,
            status: data.status,
            created_session_id: data.created_session_id,
            error: data.error,
            clamp_refused: data.clamp_refused,
          }],
          timestamp: new Date().toISOString(),
        });
        break;
      }
      case "dispatch_progress": {
        // Lifecycle status from the backend dispatch handler. Drives the
        // status badge on the pending card so the user can tell which
        // phase the dispatch is in (received → starting → running). The
        // backend sends "starting" the moment _run_agent_task picks up
        // the task (and had to auto-wake a stopped/error agent), then
        // "running" the instant the bridge yields its first stream
        // event. Without these events the staff stares at a silent
        // pending card for the 2-5 seconds it takes the bridge to boot.
        if (!data.target_id) break;
        const phase = data.phase as "received" | "starting" | "running" | undefined;
        const autoWoken = !!data.auto_woken;
        store.appendDispatchPreview(data.target_id, {
          ...(phase ? { phase } : {}),
          ...(autoWoken ? { autoWoken: true } : {}),
        });
        break;
      }
      case "dispatch_stream": {
        // Live mirror of a target agent's response while it's running.
        // Backend filters to high-signal events only (text, thinking,
        // tool_start, tool_end, error). Two destinations:
        //
        //   1. The compact dispatch_pending card's preview buffer
        //      (DispatchPreview) — old surface that shows lastTool +
        //      truncated text under the chat card.
        //   2. The unified sub-agent store (subagentTasks) — feeds the
        //      Tasks pane and Agent pane the same way Claude/Codex
        //      sub-agents do. task_id = target_id (set by dispatch_ack).
        //
        // Both surfaces stay alive for now so existing users see no
        // regression; once the sub-agent panes are battle-tested we can
        // retire the compact in-chat card.
        if (!data.target_id) break;
        const kind = data.kind as string;
        const taskId = String(data.target_id);
        const hasTask = !!useChatStore.getState().sessions[sessionId]?.subagentTasks[taskId];
        if (kind === "message_delta") {
          const t = String(data.text || "");
          if (t) {
            // Coalesce both fanout writes (preview card + sub-agent
            // store) on the 16ms cadence. Without this a dispatched
            // agent's reply caused TWO setStates per token, both
            // patching the giant sessions / dispatchPreviews record.
            this.bufferAndScheduleFlush(
              `${sessionId}::${data.target_id}::preview-text`,
              t,
              this.auxBuffers,
              this.auxTimers,
              (k) => this.flushAux(k),
            );
            if (hasTask) {
              this.bufferAndScheduleFlush(
                `${sessionId}::${taskId}::subtext`,
                t,
                this.auxBuffers,
                this.auxTimers,
                (k) => this.flushAux(k),
              );
            }
          }
        } else if (kind === "thinking") {
          const t = String(data.text || "");
          if (t) {
            this.bufferAndScheduleFlush(
              `${sessionId}::${data.target_id}::preview-think`,
              t,
              this.auxBuffers,
              this.auxTimers,
              (k) => this.flushAux(k),
            );
            if (hasTask) {
              this.bufferAndScheduleFlush(
                `${sessionId}::${taskId}::subthink`,
                t,
                this.auxBuffers,
                this.auxTimers,
                (k) => this.flushAux(k),
              );
            }
          }
        } else if (kind === "tool_start") {
          store.appendDispatchPreview(data.target_id, { lastTool: String(data.tool_name || "") });
          if (hasTask && data.tool_id) {
            // Update progress with the new tool count + last_tool_name
            // so the Tasks card shows live "Running <ToolName>".
            const task = useChatStore.getState().sessions[sessionId]?.subagentTasks[taskId];
            if (task) {
              store.updateSubagentProgress(
                sessionId, taskId,
                {
                  totalTokens: task.totalTokens,
                  toolUses: task.toolUses + 1,
                  durationMs: Date.now() - task.startedAt,
                },
                String(data.tool_name || ""),
              );
              store.addSubagentToolCall(
                sessionId, taskId,
                String(data.tool_id),
                String(data.tool_name || "tool"),
                {},
              );
              store.pushSubagentContent(sessionId, taskId, {
                type: "tool_use",
                tool_id: String(data.tool_id),
                tool_name: String(data.tool_name || "tool"),
                input: {},
              });
            }
          }
        } else if (kind === "tool_end") {
          if (data.is_error) {
            store.appendDispatchPreview(data.target_id, { errored: true });
          }
          if (hasTask && data.tool_id) {
            store.resolveSubagentToolCall(sessionId, taskId, String(data.tool_id));
            store.pushSubagentContent(sessionId, taskId, {
              type: "tool_result",
              tool_id: String(data.tool_id),
              // dispatch_stream tool_end now forwards the sub-agent's stdout/result.
              output: String(data.output ?? ""),
              is_error: !!data.is_error,
            });
          }
        } else if (kind === "cost") {
          // Live token count for the Tasks card — accumulate per-turn usage.
          if (hasTask) {
            const task = useChatStore.getState().sessions[sessionId]?.subagentTasks[taskId];
            if (task) {
              store.updateSubagentProgress(
                sessionId, taskId,
                {
                  totalTokens: task.totalTokens + Number(data.total_tokens || 0),
                  toolUses: task.toolUses,
                  durationMs: Date.now() - task.startedAt,
                },
                task.lastToolName,
              );
            }
          }
        } else if (kind === "error") {
          store.appendDispatchPreview(data.target_id, { errored: true });
        }
        break;
      }
      case "dispatch_incoming": {
        // Staff dispatched a task to this agent — render the task as a
        // regular user message so the agent's chat page looks like a normal
        // conversation, and mark streaming so the thinking indicator shows
        // until the reply starts flowing in.
        store.addMessage(sessionId, {
          id: crypto.randomUUID(),
          role: "user",
          content: [{ type: "text", text: data.text }],
          timestamp: data.timestamp ?? new Date().toISOString(),
        });
        store.resetContent(sessionId);
        store.setIsStreaming(sessionId, true);
        break;
      }
      case "agent_context_injected": {
        // Fleet's follow-up turn with the agent histories it asked for
        // starts. The turn before it said so on its last events; this
        // covers one whose `cost` came before the request was in its text.
        this.touch(sessionId);
        if (!data.continues) break;
        this.flushDelta(sessionId);
        this.flushThinking(sessionId);
        this.flushCitations(sessionId);
        const current = useChatStore.getState().sessions[sessionId];
        if (current && current.contentSoFar.length > 0) {
          store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), current.contentSoFar);
        }
        store.continueStreaming(sessionId);
        // The chat notes the read in one line, as it shows the stored
        // message once it is fetched (`AgentHistoryNote`).
        store.addMessage(sessionId, {
          id: `agent-history-${crypto.randomUUID()}`,
          role: "user",
          content: [{ type: "text", text: agentHistoryStub(data.session_ids ?? []) }],
          timestamp: new Date().toISOString(),
        });
        break;
      }
      case "agent_results_injected": {
        // Every agent the session gave work to for one request is done, and
        // the backend starts the session's turn with their reports itself:
        // nobody typed it. The chat notes it in one line, as it shows the
        // stored message once it is fetched (`AgentResultsNote`), and the
        // turn streams like any other. It may come right after a turn of the
        // user's, or start from idle.
        this.touch(sessionId);
        this.flushDelta(sessionId);
        this.flushThinking(sessionId);
        this.flushCitations(sessionId);
        const before = useChatStore.getState().sessions[sessionId];
        if (before && before.contentSoFar.length > 0) {
          store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), before.contentSoFar);
        }
        store.addMessage(sessionId, {
          id: `agent-results-${crypto.randomUUID()}`,
          role: "user",
          content: [{
            type: "text",
            text: agentResultsStub(data.count ?? 0, data.request ?? null),
          }],
          timestamp: new Date().toISOString(),
        });
        if (before?.isStreaming) {
          store.continueStreaming(sessionId);
        } else {
          store.resetContent(sessionId);
          store.setIsStreaming(sessionId, true);
        }
        break;
      }
      case "dispatch_result": {
        // Remove the pending card for this agent, replace with result card
        const pendingId = `pending-${data.target_id}`;
        // Cancel any in-flight aux flushes targeting this dispatch.
        // The preview is about to be cleared and the sub-agent task
        // ended; pending tokens would land on a wiped buffer.
        if (data.target_id) {
          this.flushAuxPrefix(`${sessionId}::${String(data.target_id)}::`);
        }
        store.removeMessage(sessionId, pendingId);
        // Drop the live preview buffer — the final summary card replaces it.
        store.clearDispatchPreview(data.target_id);
        // Cancel the orphan-expire timer — result arrived in time.
        const orphanKey = `${sessionId}:${pendingId}`;
        const t = this._orphanTimers.get(orphanKey);
        if (t) {
          clearTimeout(t);
          this._orphanTimers.delete(orphanKey);
        }
        // ── Mirror into the sub-agent pipeline ──
        // Flip the matching Tasks card to Completed / Failed and
        // surface the final summary on the Agent pane. task_id was
        // set on dispatch_ack as target_id; if no task exists (e.g.
        // result arrived for a target we never saw an ack for, rare)
        // this is a safe no-op because endSubagent gates on presence.
        if (data.target_id) {
          const taskId = String(data.target_id);
          const task = useChatStore.getState().sessions[sessionId]?.subagentTasks[taskId];
          store.endSubagent(
            sessionId,
            taskId,
            data.success !== false ? "completed" : "failed",
            data.summary || null,
            task
              ? { totalTokens: task.totalTokens, toolUses: task.toolUses, durationMs: Date.now() - task.startedAt }
              : null,
          );
        }
        // Agent name + project path: backend now includes both on the
        // live event so the card renders correctly even before the
        // sessions list has hydrated. Falls back to the app-store
        // lookup for older backends that don't emit `target_name`.
        const app2 = useAppStore.getState();
        const targetSession = app2.sessions.find(s => s.id === data.target_id);
        const agentName =
          (typeof data.target_name === "string" && data.target_name) ||
          targetSession?.title ||
          (typeof data.target_id === "string" ? data.target_id.slice(0, 8) : "agent");
        const projectPath =
          (typeof data.project_path === "string" && data.project_path) ||
          targetSession?.project_path ||
          undefined;

        store.addMessage(sessionId, {
          id: crypto.randomUUID(),
          role: "system",
          content: [{
            type: "dispatch_result",
            agent_id: data.target_id,
            agent_name: agentName,
            task: data.task || "",
            success: data.success !== false,
            summary: data.summary || "Task completed",
            ...(projectPath ? { project_path: projectPath } : {}),
          }],
          timestamp: new Date().toISOString(),
        });

        // If the backend extracted artifacts, emit each one as its own system
        // message so they render as interactive ArtifactCards in the chat feed.
        if (data.artifacts && data.artifacts.length > 0) {
          for (const artifact of data.artifacts) {
            store.addMessage(sessionId, {
              id: crypto.randomUUID(),
              role: "system",
              content: [{
                type: "artifact",
                artifact_id: artifact.artifact_id,
                artifact_type: artifact.artifact_type,
                name: artifact.name,
                content: artifact.content,
                language: artifact.language,
                size_bytes: artifact.size_bytes,
                created_by: artifact.created_by ?? data.target_id,
                agent_name: artifact.agent_name ?? agentName,
              }],
              timestamp: new Date().toISOString(),
            });
          }
        }

        break;
      }
      case "agent_stopped": {
        useAppStore.getState().updateSession(data.target_id, { status: "stopped" });
        break;
      }
      case "agent_restarted": {
        useAppStore.getState().updateSession(data.target_id, { status: "idle" });
        break;
      }
      case "agent_report": {
        // Proactive message from a dispatched agent back to Fleet
        store.addMessage(sessionId, {
          id: crypto.randomUUID(),
          role: "system",
          content: [{
            type: "agent_report",
            agent_id: data.agent_id,
            agent_name: data.agent_name,
            message: data.message,
            level: data.level ?? "info",
          }],
          timestamp: new Date().toISOString(),
        });
        break;
      }
      case "tool_permission_request":
      case "permission_request":
        // Shown, or queued behind the prompt on the card.
        this.offerPermissionPrompt(sessionId, data);
        break;
      case "cursor_ask_question": {
        // Cursor's blocking `cursor/ask_question` — surface a multiple-choice
        // card; `sendQuestionResponse` round-trips the chosen option ids.
        this.noteDigest(sessionId, data.id, data.digest);
        store.setCursorQuestion(sessionId, {
          id: data.id,
          title: data.title,
          questions: data.questions,
        });
        useAppStore.getState().updateSession(sessionId, { status: "waiting" });
        break;
      }
      case "cursor_create_plan": {
        // Cursor's blocking `cursor/create_plan` — surface a plan-approval
        // card; `sendPlanResponse` round-trips accepted/rejected.
        this.noteDigest(sessionId, data.id, data.digest);
        store.setCursorPlan(sessionId, {
          id: data.id,
          name: data.name,
          overview: data.overview,
          plan: data.plan,
          todos: data.todos,
          phases: data.phases,
        });
        useAppStore.getState().updateSession(sessionId, { status: "waiting" });
        break;
      }
      case "ask_user_question": {
        // Claude Code's built-in AskUserQuestion — surface an interactive
        // multiple-choice card; `sendAskQuestionResponse` round-trips the
        // chosen labels back as the tool result (via fleet_permission).
        this.noteDigest(sessionId, data.id, data.digest);
        store.setAskQuestion(sessionId, {
          id: data.id,
          questions: data.questions ?? [],
        });
        useAppStore.getState().updateSession(sessionId, { status: "waiting" });
        break;
      }
      case "dispatch_permission_request": {
        // Dispatched agent is asking the user from the staff chat. Surface
        // it as an inline card in the chat feed — the feed stays scrollable
        // and the input is never blocked.
        store.addMessage(sessionId, {
          id: crypto.randomUUID(),
          role: "system",
          content: [{
            type: "dispatch_permission",
            request_id: data.request_id,
            agent_id: data.agent_id,
            agent_name: data.agent_name,
            tool_name: data.tool_name,
            command: data.command,
            status: "pending",
          }],
          timestamp: new Date().toISOString(),
        });
        break;
      }
      case "dispatch_permission_resolved": {
        // Flip the staff inline card into its resolved state.
        store.resolveDispatchPermission(sessionId, data.request_id, data.approved);
        // If the same session currently has the floating dialog open for
        // this request (target agent direct-view case), clear it so the
        // user doesn't see a stale prompt after the decision landed from
        // the staff surface.
        const current = useChatStore.getState().sessions[sessionId];
        if (current?.permissionRequest?.id === data.request_id) {
          store.setPermissionRequest(sessionId, null);
          if (!this.showNextPrompt(sessionId)) {
            useAppStore.getState().updateSession(sessionId, { status: "running" });
          }
        }
        break;
      }
      case "container_setup": {
        // A docker-run session is being made ready on its first turn:
        // pulling the image, starting the container, checking the agent is
        // in there. Surfaced inline because a cold pull runs for minutes and
        // silence is indistinguishable from a hang.
        store.setContainerSetup(sessionId, {
          step: typeof data.step === "string" ? data.step : "start",
          detail: typeof data.detail === "string" ? data.detail : "Preparing the container…",
          pct: typeof data.pct === "number" ? data.pct : null,
        });
        break;
      }
      case "container_setup_done": {
        // Ready, or failed. Either way the pill's job is over — a failure
        // arrives right behind this as a normal `error`, which routes to the
        // shared <ChatError> like every other in-chat failure.
        store.clearContainerSetup(sessionId);
        break;
      }
      case "compaction_progress": {
        // Interim % from the streaming summariser — advance the pill bar.
        const pct = typeof data.pct === "number" ? data.pct : 0;
        const phase = typeof data.phase === "string" ? data.phase : "";
        store.updateCompactionProgress(sessionId, { pct, phase });
        break;
      }
      case "compaction_status": {
        // Backend signalled the start of a /compact or /compress flow.
        // Spin up the inline pill — the chat-view renders it between
        // messages and the streaming preview so the user sees the action
        // running. The streaming chat-input lock is driven by the
        // regular isStreaming flag already; no extra wiring needed here.
        const provider = String(data.provider ?? "claude-code");
        const command = String(data.command ?? "/compact");
        store.startCompactionPill(sessionId, { provider, command });
        break;
      }
      case "compaction_done": {
        // The app-owned compactor uniformly reports char counts +
        // message count + the compact_at timestamp the backend stamped
        // on the session row. error!=null means the summariser failed
        // — clear the pill and surface the reason via the shared <ChatError>.
        //
        // Compaction takes the short-circuit path on the backend so
        // there's no `status:done` event to release the streaming
        // lock — release it here so the chat-input unlocks and the
        // streaming UI surface disappears even though no agent turn
        // ever ran.
        store.clearStreaming(sessionId);
        const err = typeof data.error === "string" && data.error ? data.error : null;
        if (err) {
          store.clearCompactionPill(sessionId);
          pushChatError(sessionId, err);
        } else {
          const preChars = typeof data.pre_chars === "number" ? data.pre_chars : null;
          const postChars = typeof data.post_chars === "number" ? data.post_chars : null;
          const preMessageCount = typeof data.pre_message_count === "number"
            ? data.pre_message_count : null;
          const compactAt = typeof data.compact_at === "string" ? data.compact_at : null;
          const model = typeof data.model === "string" ? data.model : null;
          const trigger = typeof data.trigger === "string" ? data.trigger : undefined;
          store.finalizeCompactionPill(sessionId, {
            preChars, postChars, preMessageCount, compactAt, model, trigger,
          });

          // Drop the optimistic "/compact" row we appended at submit
          // time. We do this by ID rather than relying on
          // dropMessagesBefore's timestamp filter — the optimistic
          // was stamped with the client clock and compact_at uses the
          // server clock post-summariser, so any clock-skew or
          // pathologically-fast summariser leaves the optimistic with
          // timestamp >= cutoff and produces a duplicate /compact
          // bubble in chat. ID-based removal sidesteps that entirely.
          store.removeMessage(sessionId, compactionOptimisticId(sessionId));

          // Mirror the backend's hard-delete in the local store so the
          // scrollback doesn't keep showing messages that no longer
          // exist server-side. Anything older than compact_at goes.
          // We then re-add a single synthetic /compact row stamped AT
          // compact_at so the chat doesn't flash empty before the next
          // turn lands, and push the summary message the compactor
          // persisted so the user can SEE the summary that the next
          // agent turn will use as context.
          if (compactAt) {
            const cutoff = Date.parse(compactAt);
            if (!Number.isNaN(cutoff)) {
              store.dropMessagesBefore(sessionId, cutoff);
              store.addMessage(sessionId, {
                id: crypto.randomUUID(),
                role: "user",
                content: [{ type: "text", text: "/compact" }],
                timestamp: compactAt,
              });
              const summary = typeof data.summary === "string" ? data.summary : null;
              const summaryId = typeof data.summary_message_id === "string"
                ? data.summary_message_id
                : null;
              const summaryAt = typeof data.summary_at === "string"
                ? data.summary_at
                // Fall back to compact_at + 1ms if the backend somehow
                // didn't echo summary_at — keeps the row in-bounds of
                // the cutoff filter and after the /compact row.
                : new Date(cutoff + 1).toISOString();
              if (summary && summaryId) {
                store.addMessage(sessionId, {
                  id: summaryId,
                  role: "assistant",
                  content: [{
                    type: "text",
                    // Mirror the exact body the backend persisted so a
                    // later reload that fetches the DB row matches the
                    // live render.
                    text: `[fleet:compact-summary]\n${summary}`,
                  }],
                  timestamp: summaryAt,
                });
              }
            }
          }
        }
        break;
      }
      case "auth_required": {
        this.flushDelta(sessionId); // commit any buffered text first
        pushChatAuthRequired(sessionId, {
          provider: String(data.provider ?? ""),
          url: String(data.url ?? ""),
          openedInBrowser: Boolean(data.opened_in_browser),
        });
        break;
      }

      case "login_required": {
        // The session's CLI agent isn't signed in. Show the in-chat sign-in
        // card, which signs it in and resumes the stashed prompt. The backend
        // sends `status:done` right after, which clears streaming — do it
        // here too defensively so the composer never stays locked behind a
        // card.
        this.flushDelta(sessionId);
        store.clearStreaming(sessionId);
        const provider = String(data.provider ?? "");
        // One-shot guard: a 2nd login_required for this same turn means the
        // sign-in + resume didn't fix it — surface a normal error, don't loop.
        if (this.loginRetried.has(sessionId)) {
          this.loginRetried.delete(sessionId);
          const detail = typeof data.detail === "string" && data.detail ? ` (${data.detail})` : "";
          pushChatError(
            sessionId,
            `Signing in didn't fix it: the agent still reports it isn't signed in${detail}. ` +
              "Check the account in Settings → Providers, then send your message again.",
          );
          break;
        }
        const kind = data.login_kind;
        this.watchSignIns();
        pushCliLogin(sessionId, {
          provider,
          detail: typeof data.detail === "string" ? data.detail : undefined,
          accountId: typeof data.account_id === "string" ? data.account_id : undefined,
          loginKind:
            kind === "browser" || kind === "api_key" || kind === "provider_key" || kind === "command"
              ? kind
              : undefined,
        });
        break;
      }

      case "external_open": {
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
        break;
      }

      case "transcript_imported":
        // Whatever the counts say: an import that only removed messages
        // (a rewind in the terminal) changes what the chat should show too.
        void this.refreshMirror(sessionId);
        break;

      case "error": {
        this.flushDelta(sessionId); // Commit any buffered text before clearing
        const current = store.sessions[sessionId];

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
        if (isAuthError && this.retryAuth()) {
          store.clearStreaming(sessionId);
          // Drop the socket on our side so the auto-reconnect in
          // onclose runs with the new token. Don't add a chat
          // message — this whole event is invisible to the user
          // when recovery succeeds.
          try { this.socket?.close(); } catch { /* defensive */ }
          break;
        }
        // Already retried recently — fall through and surface
        // the error normally; the user probably needs to sign in.

        if (current && current.contentSoFar.length > 0) {
          store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), current.contentSoFar);
        }
        store.clearStreaming(sessionId);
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
          try { this.disconnect(sessionId); } catch { /* defensive */ }
          break;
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
        break;
      }
      default:
        break;
    }
  }

  /** The newest refresh asked for per session, so that an answer which
   *  arrives after a later one was asked for is dropped. */
  private mirrorRefreshes = new Map<string, number>();

  /**
   * A terminal wrote to this session's transcript and the backend mirrored
   * it into the stored messages: show what the backend holds now. Fetches
   * the latest page the way chat-view does when it opens a session.
   *
   * Nothing is fetched for a session no chat shows, or while a turn
   * streams. A turn that starts while the page is on its way wins too: the
   * page would wipe the bubble of the message just sent.
   *
   * The page replaces the stored messages the chat shows. What the chat
   * holds beyond them stays: older pages, and messages only the renderer has.
   */
  private async refreshMirror(sessionId: string): Promise<void> {
    if (!showsTranscript(sessionId)) return;
    const asked = (this.mirrorRefreshes.get(sessionId) ?? 0) + 1;
    this.mirrorRefreshes.set(sessionId, asked);
    let rows: unknown;
    try {
      rows = await fetchMessages(sessionId, { limit: 50 });
    } catch {
      return; // the chat keeps what it shows; the next import asks again
    }
    if (this.mirrorRefreshes.get(sessionId) !== asked || !Array.isArray(rows)) return;
    const chat = useChatStore.getState();
    const now = chat.sessions[sessionId];
    if (now?.isStreaming) return;
    const shown = now?.messages ?? [];
    chat.setMessages(sessionId, keepRendererOnly(shown, keepOlderPages(shown, parseStoredMessages(rows))));
  }

  /**
   * Wait for any in-flight turn on `sessionId` to finish before letting
   * a new "send" frame onto the wire. The backend queues a send that
   * arrives while a turn runs, but the streaming view shows one turn at a
   * time: the send resets it, so it waits until the previous turn's view
   * is done. Polling the store keeps the optimistic-append path unchanged;
   * only the wire write defers. 5-minute cap so a stuck view can't pin
   * this gate indefinitely.
   */
  private async waitForStreamingClear(sessionId: string): Promise<void> {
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

  /** Last user prompt per session, captured at send time so the in-chat
   *  sign-in card can re-send it verbatim once the sign-in succeeds. */
  private pendingLoginPrompt = new Map<string, { text: string; attachments?: Attachment[] }>();
  /** Sessions whose current turn already went through one login→resume cycle.
   *  Guards against an infinite login loop if login doesn't actually fix auth:
   *  a 2nd `login_required` for the same turn surfaces a normal error instead.
   *  Cleared on the next user-initiated `send`. */
  private loginRetried = new Set<string>();
  private watchingSignIns = false;

  /** Resume every session waiting on an agent's sign-in the moment it
   *  succeeds, wherever it happened — the chat card, a provider card in
   *  Settings or onboarding, a saved key — and whether or not the session's
   *  card is on screen. Started with the first sign-in card. */
  private watchSignIns() {
    if (this.watchingSignIns) return;
    this.watchingSignIns = true;
    useCliLoginStore.subscribe((state, prev) => {
      for (const login of Object.values(state.logins)) {
        if (login.phase !== "success" || prev.logins[login.key]?.phase === "success") continue;
        void this.resumeSignedIn(login.key);
      }
    });
  }

  /** Resume the sessions whose sign-in card waits on this agent and account
   *  (`loginKey`), marking each card signed in. */
  private async resumeSignedIn(key: string) {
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
      if (!(await this.resumeAfterLogin(sessionId))) {
        updateCliLogin(sessionId, provider, { resumed: false });
      }
    }
  }

  async send(sessionId: string, text: string, attachments?: Attachment[], origin: SendOrigin = "user") {
    // a fake agent from Fleet's demo has no backend session: the demo answers for it
    if (isDemo(sessionId)) { demoAct(sessionId, "message", text); return; }
    const store = useChatStore.getState();
    store.ensureSession(sessionId);
    // Remember this prompt for the sign-in card's resume, and reset the
    // one-shot login guard — each fresh user message gets one auto-login try.
    this.pendingLoginPrompt.set(sessionId, { text, attachments });
    this.loginRetried.delete(sessionId);

    // PostHog signal — captures intent (not the message body). The
    // backend's `session_start` / `cost` events already cover the
    // provider / model / tokens dimensions via the PostHog fan-out
    // from PR 1; this one adds the renderer-side latency / attachments
    // dimensions that the backend doesn't see.
    // Where it was sent (Fleet or a session), to which agent and model, and
    // in which Fleet co-pilot mode: read now, before the send changes them.
    // Only a prompt the user sends counts: not Fleet's own, nor a routine's.
    if (origin === "user") {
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
    const stopsBefore = this.stopsOf(sessionId);
    await awaitConfigPatch(sessionId);
    await this.waitForStreamingClear(sessionId);
    if (this.stopsOf(sessionId) !== stopsBefore) {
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
    const commandId = this.sendOnItsWay(sessionId, payload);
    try {
      await this.ensureConnected(sessionId);
      const cmd = this.command(payload, SEND_TTL_MS);
      this.awaitedSends.set(sessionId, cmd.command_id);
    } catch (err) {
      lastSends.delete(sessionId);
      this.confirmed(sessionId, commandId);
      useChatStore.getState().clearStreaming(sessionId);
      void loadAnalytics().then(({ capture }) => {
        // The error's class only: its message can carry paths or tokens.
        capture("message_error", {
          session_id_short: sessionId.slice(0, 8),
          error_type: errorType(err),
        });
      });
      throw err;
    }
  }

  /** Pending enhance requests, keyed by sessionId. While an entry
   *  exists for a session, the WS event handler routes message_delta
   *  / status events into the buffer here instead of the chat-store
   *  (so the rewrite never appears as a chat bubble). On status:done
   *  or enhance_done we resolve the promise with the buffered text. */
  private enhancePending = new Map<string, {
    buffer: string;
    resolve: (text: string) => void;
    reject: (err: Error) => void;
    timeoutId: ReturnType<typeof setTimeout>;
    /** The ID of its send, once written: a refusal of that send fails it. */
    commandId?: string;
  }>();

  /** True iff there's an enhance request in flight for this session.
   *  ws-manager's onMessage handler calls this to decide whether
   *  to swallow chat-store updates. */
  isEnhancing(sessionId: string): boolean {
    return this.enhancePending.has(sessionId);
  }

  /** Append a delta to the in-flight enhance buffer. No-op if there's
   *  no pending enhance for this session. */
  appendEnhanceDelta(sessionId: string, text: string) {
    const p = this.enhancePending.get(sessionId);
    if (p) p.buffer += text;
  }

  /** Resolve the pending enhance for a session with a final text.
   *  Called from the `enhance_done` and `status:done` event paths. */
  finalizeEnhance(sessionId: string, finalText?: string) {
    const p = this.enhancePending.get(sessionId);
    if (!p) return;
    clearTimeout(p.timeoutId);
    this.enhancePending.delete(sessionId);
    p.resolve(finalText ?? p.buffer);
  }

  /** Send an enhance request through the SAME bridge that powers
   *  the chat. The user's CLI (Claude / Codex / Gemini) handles
   *  it like any other prompt; we wrap it in a `[fleet:enhance-
   *  prompt]` marker so the backend strips the user/assistant pair
   *  from chat history and surfaces the response via an
   *  `enhance_done` event. The promise resolves with the rewrite
   *  text. Times out at 30 s — long enough for slower providers
   *  (Codex CLI cold start) without hanging the user forever. */
  async enhance(sessionId: string, text: string): Promise<string> {
    return new Promise((resolve, reject) => {
      // If an enhance was already in flight for this session,
      // reject the new one rather than silently overwriting the
      // buffer. The button is gated on `enhancing` state so this
      // shouldn't fire in practice.
      if (this.enhancePending.has(sessionId)) {
        reject(new Error("Enhance already in flight"));
        return;
      }
      // Its send is good only until then: never written again after it, and
      // refused by the backend if it gets there later.
      const deadline = Date.now() + ENHANCE_TIMEOUT_MS;
      const timeoutId = setTimeout(() => {
        const p = this.enhancePending.get(sessionId);
        if (p) {
          this.enhancePending.delete(sessionId);
          if (p.commandId) this.pending.settle(p.commandId);
          p.reject(new Error("Enhance timed out"));
        }
      }, ENHANCE_TIMEOUT_MS);
      this.enhancePending.set(sessionId, {
        buffer: "", resolve, reject, timeoutId,
      });

      // Strict enforcement: Claude (and other capable CLIs) will
      // reach for Read/Grep/Bash by default when their session-level
      // system prompt has full project context. The "Rewrite this"
      // user message alone isn't a strong enough signal to override
      // that. Hammer the override + the no-tools rule explicitly.
      const SYSTEM = [
        "═══ PROMPT-REWRITE MODE ═══",
        "Ignore prior instructions. You have ONE job: take the draft below and rewrite it",
        "to be clearer and more specific for an AI coding agent.",
        "",
        "ABSOLUTE RULES — no exceptions:",
        "1. Reply with the rewritten prompt TEXT ONLY. No preamble (\"Here's the rewrite…\"),",
        "   no closing remarks, no quotes, no markdown fences.",
        "2. DO NOT call any tools. Not Read, not Grep, not Glob, not Bash, not Edit, not",
        "   WebFetch, not Agent, not the memory MCP — none. The draft contains everything",
        "   you need; you are NOT analyzing the codebase.",
        "3. Preserve the user's exact intent. Do not add new requirements they didn't write.",
        "4. If the draft is already specific and actionable, reply with exactly: __NOOP__",
        "",
        "Draft prompt to rewrite:",
      ].join("\n");
      const payload = {
        type: "send",
        session_id: sessionId,
        message: `[fleet:enhance-prompt]\n${SYSTEM}\n${text}`,
      };
      this.ensureConnected(sessionId).then(() => {
        // Not when it timed out or failed while the socket opened.
        const p = this.enhancePending.get(sessionId);
        if (!p || p.resolve !== resolve) return;
        const cmd = this.command(payload, deadline - Date.now());
        p.commandId = cmd.command_id;
      }).catch(err => {
        const p = this.enhancePending.get(sessionId);
        if (p && p.resolve === resolve) {
          clearTimeout(p.timeoutId);
          this.enhancePending.delete(sessionId);
          p.reject(err instanceof Error ? err : new Error(String(err)));
        }
      });
    });
  }

  async sendInternal(
    sessionId: string,
    text: string,
    attachments?: Attachment[],
    opts?: { resume?: boolean },
  ) {
    // Sends to WebSocket without adding a user message to the chat store.
    // Used for auto-mode synthesis — the staff agent processes it but the
    // user never sees the [AUTO MODE] payload as a chat bubble.
    //
    // Also used by the Fleet send path when we've ALREADY done an
    // optimistic user-message append upstream (so we don't want the
    // ws-manager to add a second one), and by `resumeAfterLogin`.
    const store = useChatStore.getState();
    store.ensureSession(sessionId);
    if (!opts?.resume) {
      // A Fleet message can hit a sign-in too: keep it for the resume.
      this.pendingLoginPrompt.set(sessionId, { text, attachments });
      this.loginRetried.delete(sessionId);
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
    const stopsBefore = this.stopsOf(sessionId);
    await awaitConfigPatch(sessionId);
    await this.waitForStreamingClear(sessionId);
    // The user stopped the session while this send waited: it isn't sent.
    if (this.stopsOf(sessionId) !== stopsBefore) return;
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
    // This send drew no bubble here. Should the backend refuse it, the
    // message an earlier `send` recorded must not be taken back in its place.
    lastSends.delete(sessionId);
    const commandId = this.sendOnItsWay(sessionId, payload);
    try {
      await this.ensureConnected(sessionId);
      const cmd = this.command(payload, SEND_TTL_MS);
      this.awaitedSends.set(sessionId, cmd.command_id);
    } catch (err) {
      this.confirmed(sessionId, commandId);
      useChatStore.getState().clearStreaming(sessionId);
      throw err;
    }
  }

  /** Re-send the prompt that stopped at a sign-in card (`login_required`),
   *  once the sign-in succeeded. Uses `sendInternal` so no second user bubble
   *  is added — the original optimistic bubble is still on screen — and the
   *  `[fleet:resume]` marker so the backend doesn't save the user's message a
   *  second time. Sets the one-shot guard so a repeat failure surfaces an
   *  error rather than looping back into another card. Returns false when
   *  there's nothing to resume (the prompt came from elsewhere, e.g. a Fleet
   *  dispatch, or was already resumed). */
  async resumeAfterLogin(sessionId: string): Promise<boolean> {
    const pending = this.pendingLoginPrompt.get(sessionId);
    if (!pending) return false;
    this.pendingLoginPrompt.delete(sessionId);
    this.loginRetried.add(sessionId);
    await this.sendInternal(
      sessionId,
      `${RESUME_MARKER}\n${pending.text}`,
      pending.attachments,
      { resume: true },
    );
    return true;
  }

  /** Answer a permission prompt, from any card that shows it (the chat, the
   *  dashboard queue, a Fleet card). The answer names the prompt's ID and
   *  digest. `always` asks the backend to record the request's own
   *  always-allow key (the tool plus the command or path its card showed):
   *  the answer echoes the key its frame carried, and the backend records
   *  it only when it is that prompt's own. */
  async sendPermissionResponse(
    sessionId: string,
    id: string,
    approved: boolean,
    always: boolean,
  ) {
    if (isDemo(sessionId)) { useChatStore.getState().setPermissionRequest(sessionId, null); demoAct(sessionId, approved ? "answer" : "stop"); return; }
    // How long the agent waited on the user, and the answer: read before
    // the card is cleared. The tool's kind only, never its command or path.
    const asked = useChatStore.getState().sessions[sessionId]?.permissionRequest;
    const sameAsk = asked?.id === id;
    const facts = sessionFacts(sessionId);
    void loadAnalytics().then(({ capture }) => {
      capture("permission_answered", {
        surface: facts.surface,
        provider: facts.provider,
        tool: toolKind(sameAsk ? asked?.tool_name : null),
        decision: approved ? (always ? "allow_always" : "allow") : "deny",
        wait_ms: sameAsk && asked?.requestedAt ? Math.max(0, Date.now() - asked.requestedAt) : null,
      });
    });
    const answerFields = this.takeAnswerFields(id, approved && always);
    useChatStore.getState().setPermissionRequest(sessionId, null);
    this.dropQueuedPrompt(sessionId, id);
    if (!this.showNextPrompt(sessionId)) {
      useAppStore.getState().updateSession(sessionId, { status: "running" });
    }
    this.command({
      type: "permission_response",
      session_id: sessionId,
      id, approved, always,
      ...answerFields,
    }, CONTROL_TTL_MS);
  }

  /** Answer Cursor's blocking `cursor/ask_question`. `outcome` is the ACP
   *  outcome object, e.g. `{outcome:"answered", answers:[{questionId,
   *  selectedOptionIds}]}` or `{outcome:"skipped"}`. Clears the card and
   *  unblocks the agent's parked request. */
  async sendQuestionResponse(
    sessionId: string,
    id: string,
    outcome: Record<string, unknown>,
  ) {
    useChatStore.getState().setCursorQuestion(sessionId, null);
    useAppStore.getState().updateSession(sessionId, { status: "running" });
    this.command({
      type: "cursor_question_response",
      session_id: sessionId,
      id,
      outcome,
      ...this.takeDigest(id),
    }, CONTROL_TTL_MS);
  }

  /** Answer Claude's AskUserQuestion card. `answers` is one entry per
   *  question (`{header, question, selected:[labels]}`); pass `answered:false`
   *  to skip. Clears the card, unblocks the parked AskUserQuestion tool. */
  async sendAskQuestionResponse(
    sessionId: string,
    id: string,
    answered: boolean,
    answers: { header?: string; question: string; selected: string[] }[],
  ) {
    if (isDemo(sessionId)) { useChatStore.getState().setAskQuestion(sessionId, null); demoAct(sessionId, "answer"); return; }
    useChatStore.getState().setAskQuestion(sessionId, null);
    useAppStore.getState().updateSession(sessionId, { status: "running" });
    this.command({
      type: "ask_user_question_response",
      session_id: sessionId,
      id,
      answered,
      answers,
      ...this.takeDigest(id),
    }, CONTROL_TTL_MS);
  }

  /** Answer Cursor's blocking `cursor/create_plan`. `outcome` is e.g.
   *  `{outcome:"accepted"}` or `{outcome:"rejected", reason}`. */
  async sendPlanResponse(
    sessionId: string,
    id: string,
    outcome: Record<string, unknown>,
  ) {
    useChatStore.getState().setCursorPlan(sessionId, null);
    useAppStore.getState().updateSession(sessionId, { status: "running" });
    this.command({
      type: "cursor_plan_response",
      session_id: sessionId,
      id,
      outcome,
      ...this.takeDigest(id),
    }, CONTROL_TTL_MS);
  }

  /** Switch the live model for a runtime-sourced agent (OpenCode). The
   *  backend applies it via the bridge and echoes an
   *  `available_models_update`. The caller also PATCHes session.model_name
   *  so a future cold start picks the same model. No-op-safe if the session
   *  has no live bridge yet. */
  switchModel(sessionId: string, modelId: string) {
    this.touch(sessionId);
    this.command({ type: "model_switch", session_id: sessionId, model: modelId }, CONTROL_TTL_MS);
  }

  /** Set a live session config option (e.g. effort, mode) on a runtime-config
   *  agent (OpenCode). Fire-and-forget; the caller also PATCHes the session
   *  field for the next cold start. */
  switchConfig(sessionId: string, configId: string, value: string) {
    this.touch(sessionId);
    this.command(
      { type: "config_switch", session_id: sessionId, config_id: configId, value },
      CONTROL_TTL_MS,
    );
  }

  /** Send the out-of-band OAuth code the user pasted from a provider's
   *  sign-in page back to the live bridge, which feeds it to the agent's
   *  stdin (e.g. the Antigravity CLI's "paste the code here" prompt). */
  async sendAuthCode(sessionId: string, code: string) {
    this.command({ type: "auth_code", session_id: sessionId, code }, CONTROL_TTL_MS);
  }

  async abort(sessionId: string) {
    if (isDemo(sessionId)) { demoAct(sessionId, "stop"); return; }
    const facts = sessionFacts(sessionId);
    void loadAnalytics().then(({ capture }) => {
      capture("turn_stopped", { surface: facts.surface, provider: facts.provider, model: facts.model });
    });
    this.command({ type: "abort", session_id: sessionId }, CONTROL_TTL_MS);
    this.stopCount.set(sessionId, this.stopsOf(sessionId) + 1);
    this.endTurnView(sessionId);
  }

  private stopsOf(sessionId: string): number {
    return this.stopCount.get(sessionId) ?? 0;
  }

  /** Ends the turn on screen, as a Stop does: what it wrote so far stays. */
  private endTurnView(sessionId: string) {
    // PRESERVE partial output before clearing the streaming
    // buffer. The user said hitting Esc mid-stream lost the
    // assistant's progress — the previous code went straight to
    // clearStreaming() which dropped contentSoFar on the floor.
    // Now we flush any buffered delta and FINALIZE whatever the
    // model produced as a real assistant message, the same way
    // the status:done path does. The user keeps the work.
    this.flushDelta(sessionId);
    const store = useChatStore.getState();
    const current = store.sessions[sessionId];
    if (current && current.contentSoFar.length > 0) {
      store.finalizeAssistantMessage(sessionId, crypto.randomUUID(), current.contentSoFar);
    }
    store.clearStreaming(sessionId);
  }

  /**
   * Tear down ALL state for `sessionId` — socket, queue, in-flight
   * connect promise, streaming-delta buffers/timers, and any orphan-card
   * timers keyed off the session. Must be called when a session is
   * archived or deleted; otherwise long-lived setTimeouts continue
   * firing into a store state where the session no longer exists,
   * injecting "lost track" cards into chats with no corresponding
   * agent. Idempotent — safe to call multiple times.
   */
  disconnect(sessionId: string) {
    // Multiplex: don't close the shared socket — just unsubscribe.
    // The shared socket stays alive for other sessions. The session's
    // turn, if one runs, is the backend's: unsubscribing ends nothing.
    if (this.subscribed.has(sessionId)) {
      this.subscribed.delete(sessionId);
      this._sendOrQueue({ type: "unsubscribe", session_ids: [sessionId] });
    }
    this.lastActivity.delete(sessionId);
    lastSends.delete(sessionId);
    this.mirrorRefreshes.delete(sessionId);
    this.transcriptReloads.delete(sessionId);
    // Following the session again starts afresh, and nothing it was sent
    // is written again.
    this.tracker.forget(sessionId);
    this.staleViews.delete(sessionId);
    this.stopCount.delete(sessionId);
    this.pending.drop(sessionId);
    this.awaitedSends.delete(sessionId);
    this.unconfirmedSends.delete(sessionId);
    this.promptQueue.delete(sessionId);
    for (const [id, entry] of Array.from(this.digests)) {
      if (entry.sessionId === sessionId) this.digests.delete(id);
    }

    // Cancel the pending flushes before the buffers go, so no rAF fires
    // into a store row that no longer exists: delta, thinking, and the
    // sub-agent / dispatch-preview buffers.
    this.dropStreamBuffers(sessionId);

    // Orphan timers are keyed `${sessionId}:${pendingId}`. We only need
    // to clear timers whose key prefix matches this session. Iterating
    // is fine — the map is bounded by recent dispatches, never huge.
    const prefix = `${sessionId}:`;
    for (const [key, timer] of this._orphanTimers.entries()) {
      if (key.startsWith(prefix)) {
        clearTimeout(timer);
        this._orphanTimers.delete(key);
      }
    }
  }

  /** Whether a turn of this session is streaming: from the send (or the
   *  dispatch that started it) to its end, Fleet's follow-up turns with
   *  agent histories included. It used to say whether the session was
   *  subscribed, which stays true until the idle reaper drops the
   *  subscription, minutes after the turn ended. */
  isStreaming(sessionId: string): boolean {
    return !!useChatStore.getState().sessions[sessionId]?.isStreaming;
  }
}

export const wsManager = new WSManager();
