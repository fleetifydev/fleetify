import { useChatStore } from "@/stores/chat-store";
import { PendingCommands, SeqTracker, type CommandFrame } from "@/services/ws-resume";
import type { WSServerMessage, WSAttachFields } from "@/types/chat";
import type { Attachment } from "@/components/chat/chat-input";
import { refusalText, type FleetTurn, type SendOrigin } from "./ws/support";
import { onInit, onAvailableModelsUpdate, onSlashCommandsUpdate, onMessageDelta, onThinking, onCitation, onSearchResult, onStatus } from "./ws/events/stream";
import { onSubagentStart, onSubagentProgress, onSubagentEnd, onToolStart, onToolUpdate, onToolEnd } from "./ws/events/tools";
import { onEnv, onTurnStats, onLive, onRouted, onContext, onUsage, onCost } from "./ws/events/usage";
import { onDispatchAck, onSpawnForm, onDispatchProgress, onDispatchStream } from "./ws/events/fleet-dispatch";
import { onDispatchIncoming, onAgentContextInjected, onAgentResultsInjected, onAgentMessageInjected, onDispatchResult, onAgentStopped, onAgentRestarted, onAgentReport } from "./ws/events/fleet-results";
import { onToolPermissionRequest, onAskUserQuestion, onPermissionRequest, onDispatchPermissionRequest, onDispatchPermissionResolved, offerPermissionPrompt, showNextPrompt, dropQueuedPrompt, type PermissionFrame } from "./ws/events/prompts";
import { onContainerSetup, onContainerSetupDone, onCompactionProgress, onCompactionStatus, onCompactionDone } from "./ws/events/compaction";
import { onAuthRequired, onLoginRequired, onRemoteRefusal, onExternalOpen, onTranscriptImported, onError } from "./ws/events/session-auth";
import { flushDelta, flushThinkingBuffer, flushAux, flushAuxPrefix, bufferAndScheduleFlush, flushThinking, flushCitations, dropTurnLeftovers, dropStreamBuffers } from "./ws/buffers";
import { ensureConnected, subscribeFrame, ensureSocket, _sendOrQueue, command, touch, startIdleReaper, openSharedSocket, scheduleReconnect } from "./ws/socket";
import { handleSharedEvent, onAttach, reattach, subscriptionEnded, forgetPosition, retryAuth, resetView, clearPromptCards, reloadTranscript, endStreamingViews } from "./ws/attach";
import { commandExpired, sendOnItsWay, confirmed, sendNotRun, handleRuntimeFrame, noteDigest, takeDigest, takeAnswerFields } from "./ws/commands";
import { refreshMirror, waitForStreamingClear, watchSignIns, resumeSignedIn, resumeAfterLogin } from "./ws/resume";
import { send, sendInternal } from "./ws/send";
import { isDisplayOnlySession } from "@/lib/session-backends";
import { isEnhancing, enhanceIsQueued, appendEnhanceDelta, finalizeEnhance, enhance } from "./ws/enhance";
import { sendPermissionResponse, sendAskQuestionResponse, switchModel, switchConfig, sendAuthCode, abort, stopsOf, endTurnView, clearTurnView, waitsForTurn, disconnect, isStreaming } from "./ws/controls";
export { COMPACTION_MARKER, compactionOptimisticId } from "./ws/support";
export type { FleetTurn, SendOrigin } from "./ws/support";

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
/** The frames a display-only session's view leaves out: they act on other
 *  sessions, on Fleet's orchestration, on this machine's sign-ins and
 *  terminal mirrors, or on its accounts (`usage` writes an account's plan
 *  and windows). */
const SHOWN_ONLY_SKIPS: ReadonlySet<string> = new Set([
  "dispatch_ack", "spawn_form", "dispatch_progress", "dispatch_stream", "dispatch_incoming",
  "agent_context_injected", "agent_results_injected", "dispatch_result",
  "agent_stopped", "agent_restarted", "agent_report",
  "dispatch_permission_request", "dispatch_permission_resolved",
  "auth_required", "login_required", "external_open", "transcript_imported",
  "usage",
]);

export class WSManager {
  // Single shared socket. null when no live connection.
  socket: WebSocket | null = null;
  connectPromise: Promise<WebSocket> | null = null;
  // Sessions currently subscribed on the shared socket. Adding to
  // this set sends a `subscribe` wire message; removing sends
  // `unsubscribe` (handled by ensureConnected / disconnect).
  subscribed = new Set<string>();
  /** The last log position applied per session, which a reconnect resumes
   *  from. */
  tracker = new SeqTracker();
  /** Commands written and not yet confirmed. Written again, in order, each
   *  time a socket opens, until the backend accepts or refuses them or they
   *  expire. Nothing else waits for a socket: a subscription is renewed by
   *  `onopen` from `subscribed`. */
  pending = new PendingCommands();
  /** The digest of each prompt on screen, by prompt ID: its answer echoes
   *  it, so the backend applies the answer only to the request it was
   *  shown for. A permission prompt that can be always-allowed also keeps
   *  its always-allow key, which an "Always allow" answer names. */
  digests = new Map<string, { sessionId: string; digest: string; alwaysKey?: string }>();
  /** Per session, the permission frames waiting behind the card shown, in
   *  the order they came. A session's turn can ask again before its first
   *  question is answered (a server call and the agent's own tool, say):
   *  each waits its turn instead of hiding the one on screen. */
  promptQueue = new Map<string, PermissionFrame[]>();
  /** Per session, the send whose turn the streaming view waits for. A send
   *  refused, expired or cancelled ends that wait. */
  awaitedSends = new Map<string, string>();
  /** Per session, the send of this window whose outcome the backend hasn't
   *  told yet. Set before the session is subscribed, so the attach that
   *  subscribing brings knows a send is on its way and keeps its bubble and
   *  its streaming view. */
  unconfirmedSends = new Map<string, string>();
  /** Per session, the sends of this window that the backend took behind a
   *  turn, in their order: one that is still ending, as after a Stop, or an
   *  enhance. Until a `runtime_state` says that a send's own turn starts,
   *  what ends is a turn before it. That frame doesn't name its send, so
   *  another window's turn that starts first counts for this window's. */
  queuedSends = new Map<string, string[]>();
  /** Commands past their expiry, written once more when a socket opened so
   *  the backend says whether they landed: a command it recorded is a
   *  duplicate even past its expiry, one it didn't is refused as expired. */
  probes = new Set<string>();
  /** Started when the socket closes, cancelled when one opens: how long a
   *  streaming turn stays on screen without a socket. */
  graceTimer: ReturnType<typeof setTimeout> | null = null;
  /** Sessions whose streaming view the grace cleared: the next attach
   *  reloads their transcript, which holds what the turn wrote since. */
  staleViews = new Set<string>();
  /** How many Stops this window sent per session. A send still waiting for
   *  the previous turn checks it after the wait, and a Stop meanwhile
   *  cancels it: the user stopped the session. */
  stopCount = new Map<string, number>();
  /** The newest transcript reload asked for per session, so that an older
   *  answer is dropped. Numbered from one count for every session, so a
   *  number is never used twice, also after a session's entry is dropped. */
  transcriptReloads = new Map<string, number>();
  reloadCount = 0;
  /** Per session whose subscription the backend ended: the timer that
   *  subscribes it again, how many ended in a row soon after the last, and
   *  when that subscribe was due. */
  resubscribes = new Map<string, { timer: ReturnType<typeof setTimeout>; tries: number; at: number }>();
  // Last-touched timestamp per session. We bump it on every send,
  // delta arrival, and ensureConnected call. The idle reaper
  // (below) closes sockets that haven't seen activity for
  // IDLE_DISCONNECT_MS — a cheap way to drop background-tab
  // listeners that are doing nothing but burning event-loop ticks.
  lastActivity = new Map<string, number>();
  idleReaperHandle: ReturnType<typeof setInterval> | null = null;
  // Auto-expire timers for dispatch_pending cards. If dispatch_result
  // doesn't arrive within the window, we replace the orphan with a
  // "lost track" result so the user isn't staring at a hung card.
  // Keyed by `${sessionId}:${pendingMessageId}`.
  _orphanTimers = new Map<string, ReturnType<typeof setTimeout>>();

  // Buffer incoming text deltas and flush on every vsync (display
  // refresh rate, 60–120Hz on ProMotion). Avoids per-token re-renders.
  // The buffer is flushed synchronously before any finalization.
  // Timer ids are `requestAnimationFrame` handles (number) — `number`
  // here covers both browser rAF and stays compatible if a future
  // setTimeout fallback path needs to be reintroduced.
  deltaBuffers = new Map<string, string>();
  deltaTimers = new Map<string, number>();

  // Per-token thinking deltas have the same setState-per-token cost as
  // message_delta did before batching. Verbose reasoning bursts (Claude
  // extended thinking, Codex reasoning blobs) can fire 200+ deltas in a
  // single turn — each triggered a full re-render of the sessions tree.
  // Coalesce on the same vsync cadence as text and flush via a single
  // store action. Keyed by sessionId.
  thinkingBuffers = new Map<string, string>();
  thinkingTimers = new Map<string, number>();

  // Sub-agent + dispatch-stream deltas. These fire from the SAME backend
  // event stream as parent deltas (often interleaved), and each token
  // used to take its own setState round-trip. Keyed by
  // `${sessionId}::${taskOrTargetId}::${kind}` where kind is one of
  // "subtext" | "subthink" | "preview-text" | "preview-think". The flush
  // routes back into the right store action.
  auxBuffers = new Map<string, string>();
  auxTimers = new Map<string, number>();

  // First-delta timestamp per session for the in-flight reasoning burst.
  // Started when a thinking event arrives with an empty buffer, cleared
  // on flush. Lets us stamp `duration_ms` onto the pushed thinking block
  // so the collapsed chip reads "Thought 12s" without the component
  // running its own timer after the stream ends.
  thinkingStarts = new Map<string, number>();

  // Citations / search-results buffered during the streaming window.
  // Perplexity (and any future search-grounded provider) emits these
  // alongside text deltas; we accumulate them here and push a single
  // CitationBlock onto contentSoFar right before the message is
  // finalized so the card renders once, at the bottom of the bubble.
  citationBuffers = new Map<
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
  lastAuthRetryAt: number | null = null;

  // Exponential-backoff state for the shared-socket reconnect path.
  // Previous reconnect used a fixed 1500ms after every onclose — if
  // the backend was down, the browser cheerfully retried every 1.5s
  // forever; on a flapping link the failed-handshake → onclose →
  // setTimeout cycle hammered the server. We now back off
  // 1.5s, 3s, 6s, 12s, 24s (capped at 30s) and reset to 1.5s the
  // moment a connection lands. Single in-flight reconnect timer is
  // tracked so we can't accumulate stacked retries.
  reconnectAttempts = 0;
  reconnectTimer: ReturnType<typeof setTimeout> | null = null;

  flushDelta(sessionId: string): void {
    return flushDelta(this, sessionId);
  }

  /** Flush the in-flight thinking buffer for one session — appends the
   *  accumulated tokens as a single setState rather than one-per-token.
   *  Matches the flushDelta vsync cadence so a reasoning burst that
   *  fires 200+ deltas costs one render per frame, not 200. */
  flushThinkingBuffer(sessionId: string): void {
    return flushThinkingBuffer(this, sessionId);
  }

  /** Flush one aux buffer (sub-agent text/thinking or dispatch preview
   *  text/thinking). Decodes the composite key to pick the right store
   *  action. */
  flushAux(key: string): void {
    return flushAux(this, key);
  }

  /** Flush every aux buffer whose key starts with the given prefix.
   *  Used to drain in-flight sub-agent / preview tokens at ordering
   *  boundaries (tool fires, sub-agent end, session disconnect). */
  flushAuxPrefix(prefix: string): void {
    return flushAuxPrefix(this, prefix);
  }

  /** Enqueue a token onto a buffer and arm a vsync-aligned flush via
   *  requestAnimationFrame if not already scheduled. Hard-caps at 32KB
   *  to bound memory on uninterrupted streams. Generic across thinking
   *  + aux buffers via the buffer / timer map pair. rAF replaces the
   *  earlier `setTimeout(..., 16)` cadence so streaming flushes on
   *  every vsync tick (60Hz on stock displays, 120Hz on ProMotion)
   *  instead of being capped at ~60fps by a wallclock timer. */
  bufferAndScheduleFlush(
    key: string,
    text: string,
    buffers: Map<string, string>,
    timers: Map<string, number>,
    flush: (k: string) => void,
  ): void {
    return bufferAndScheduleFlush(this, key, text, buffers, timers, flush);
  }

  /** Commit the live streaming-thinking buffer into contentSoFar as a
   *  thinking block, then wipe the buffer. Called at every tool_start
   *  AND at message finalize so reasoning is preserved in the right
   *  chronological slot (between text/tools), not dropped when the
   *  stream ends. */
  flushThinking(sessionId: string): void {
    return flushThinking(this, sessionId);
  }

  /** Pop buffered citations / search results into a single CitationBlock
   *  at the END of contentSoFar so the finalized assistant message
   *  carries them as a footer card. Idempotent — called from both the
   *  status:done and cost handlers; whichever fires first wins, the
   *  second invocation no-ops because the buffer is cleared here. */
  flushCitations(sessionId: string): void {
    return flushCitations(this, sessionId);
  }

  /** Ensure the shared multiplex socket is open AND that this session
   *  id is subscribed for events. Returns the shared socket. Public
   *  signature unchanged from the old per-session manager so the
   *  rest of the app doesn't need to know multiplex exists. */
  async ensureConnected(sessionId: string): Promise<WebSocket> {
    return ensureConnected(this, sessionId);
  }

  /** A `subscribe` for `sessionIds`, naming the position to resume each from
   *  where the window has one. */
  subscribeFrame(sessionIds: string[]): Record<string, unknown> {
    return subscribeFrame(this, sessionIds);
  }

  /** Internal — bring up the shared socket if not already open.
   *  Idempotent: while a connection is in flight, returns the same
   *  pending promise. */
  async ensureSocket(): Promise<WebSocket> {
    return ensureSocket(this);
  }

  /** Writes a frame if the socket is open. Nothing is held back for a
   *  socket that isn't: `onopen` subscribes every session in `subscribed`
   *  (with its resume position) and writes again every command still in
   *  `pending`, so a subscribe, unsubscribe or command missed here is made
   *  good there. */
  _sendOrQueue(payload: object) {
    return _sendOrQueue(this, payload);
  }

  /** Sends a command: stamps its ID and expiry, keeps it until the backend
   *  accepts or refuses it, and writes it now if the socket is open. */
  command(
    frame: { type: string; session_id: string } & Record<string, unknown>,
    ttlMs: number,
  ): CommandFrame {
    return command(this, frame, ttlMs);
  }

  /** Touch the activity stamp — called from message_delta and other
   *  inbound events so an actively-streaming session never gets
   *  reaped, even if the user hasn't sent anything for minutes. */
  touch(sessionId: string) {
    return touch(this, sessionId);
  }

  /** Lazy-start a single timer that UNSUBSCRIBES idle sessions on
   *  the shared socket. The socket itself stays open (it's serving
   *  every active session) — only the per-session subscription is
   *  released. Idle = no activity for 5 min AND not the active
   *  session AND not currently streaming. */
  startIdleReaper() {
    return startIdleReaper(this);
  }

  /** Open the shared multiplex socket. On open: re-send subscribe for
   *  every session in the `subscribed` set, from the position the window
   *  reached in each (covers reconnect after a drop), then write again
   *  every command not yet confirmed. On close: flush any buffered deltas
   *  into the store and keep the streaming views as they are, for
   *  `RECONNECT_GRACE_MS`: the turns carry on in the backend, and a socket
   *  that opens in time picks them up where the window left them. */
  async openSharedSocket(): Promise<WebSocket> {
    return openSharedSocket(this);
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
  scheduleReconnect() {
    return scheduleReconnect(this);
  }

  /** Demux an incoming frame from the shared socket. Each event
   *  carries a `session_id` field; we strip it (so downstream
   *  handlers see the original chat-WS shape) and dispatch into
   *  the legacy per-session handler. */
  handleSharedEvent(evt: MessageEvent) {
    return handleSharedEvent(this, evt);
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
  onAttach(sid: string, at: WSAttachFields) {
    return onAttach(this, sid, at);
  }

  /** Follows `sid` afresh: the attach shows the session as it is now, with
   *  its turn and its open prompts if it has them. */
  reattach(sid: string) {
    return reattach(this, sid);
  }

  /** The backend ended `sid`'s subscription (`subscription_ended`). The
   *  session is subscribed again after a wait, from the position the window
   *  has, and what it shows stays, a streaming turn's partial output
   *  included, unless the attach that follows can't resume. A subscription
   *  that keeps ending soon after it starts waits longer each time, up to
   *  30 s. */
  subscriptionEnded(sid: string) {
    return subscriptionEnded(this, sid);
  }

  /** Forgets `sid`'s position so its next attach is a fresh one. A session
   *  that had one is marked stale, so that attach reloads its transcript
   *  even when it finds the session idle: a turn may have ended unseen. */
  forgetPosition(sid: string) {
    return forgetPosition(this, sid);
  }

  /** The backend refused the connection's token. At most once in 30 s, a
   *  fresh token is fetched, which the next socket reads by itself, and this
   *  returns true; otherwise false: the user probably needs to sign in. */
  retryAuth(): boolean {
    return retryAuth(this);
  }

  /** Clears the session's streaming view and its prompt cards, dropping
   *  what was buffered for them. */
  resetView(sid: string) {
    return resetView(this, sid);
  }

  /** Closes the session's prompt cards and forgets their digests. */
  clearPromptCards(sid: string) {
    return clearPromptCards(this, sid);
  }

  /** Forgets what a turn that stopped or failed left behind, so none of it
   *  shows up in the next one. */
  dropTurnLeftovers(sid: string) {
    return dropTurnLeftovers(this, sid);
  }

  /** Cancels the session's pending flushes and drops what they would have
   *  committed. */
  dropStreamBuffers(sid: string) {
    return dropStreamBuffers(this, sid);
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
  async reloadTranscript(sid: string, inFlightRows: readonly string[] = []): Promise<void> {
    return reloadTranscript(this, sid, inFlightRows);
  }

  /** The socket stayed away for the whole grace. Each subscribed session's
   *  streaming view is cleared, so no "Thinking" stays on screen with
   *  nothing behind it, and its position is forgotten, so the next attach
   *  is a fresh one and shows the session as it is by then. A session that
   *  had a position is reloaded then even if it was idle: another window
   *  may have run a whole turn on it meanwhile. */
  endStreamingViews() {
    return endStreamingViews(this);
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
  commandExpired(frame: CommandFrame): boolean {
    return commandExpired(this, frame);
  }

  /** Gives the send `payload` its command ID now, and notes it as on its way
   *  until the backend tells what became of it. */
  sendOnItsWay(sid: string, payload: Record<string, unknown>): string {
    return sendOnItsWay(this, sid, payload);
  }

  /** The backend told what became of command `commandId` of session `sid`. */
  confirmed(sid: string, commandId: string) {
    return confirmed(this, sid, commandId);
  }

  /** A send of this window that will never run. An enhance waiting on it
   *  fails with `text`; otherwise the chat says `text`, and a streaming view
   *  that waits for the send's turn is let go. */
  sendNotRun(sid: string, commandId: string, text: string) {
    return sendNotRun(this, sid, commandId, text);
  }

  /** The frames of the session runtime itself, handled before anything
   *  else (an enhance in flight swallows the rest). Returns whether `data`
   *  was one. */
  handleRuntimeFrame(sid: string, data: WSServerMessage): boolean {
    return handleRuntimeFrame(this, sid, data);
  }

  /** Keeps the digest of a prompt on screen, and its always-allow key when
   *  it has one, for its answer. */
  noteDigest(sid: string, promptId: string, digest: string | undefined, alwaysKey?: string) {
    return noteDigest(this, sid, promptId, digest, alwaysKey);
  }

  /** Shows a permission frame, or queues it when the card shows another
   *  prompt. */
  offerPermissionPrompt(sid: string, data: PermissionFrame) {
    return offerPermissionPrompt(this, sid, data);
  }

  /** Shows the session's next queued permission frame, if it has one.
   *  Returns whether it did. */
  showNextPrompt(sid: string): boolean {
    return showNextPrompt(this, sid);
  }

  /** Takes prompt `id` out of the session's queue. */
  dropQueuedPrompt(sid: string, id: string) {
    return dropQueuedPrompt(this, sid, id);
  }

  /** The digest the answer to `promptId` echoes, as a frame field. */
  takeDigest(promptId: string): { digest?: string } {
    return takeDigest(this, promptId);
  }

  /** The fields a permission answer echoes: the prompt's digest, and with
   *  `always` the always-allow key its frame carried. The backend records an
   *  "Always allow" only under the prompt's own key, so the answer names
   *  nothing the card didn't show. */
  takeAnswerFields(promptId: string, always: boolean): { digest?: string; always_key?: string } {
    return takeAnswerFields(this, promptId, always);
  }

  handleEvent(sessionId: string, evt: MessageEvent) {
    let data: WSServerMessage;
    try {
      data = JSON.parse(evt.data);
    } catch {
      return;
    }
    const store = useChatStore.getState();
    store.ensureSession(sessionId);

    if (this.handleRuntimeFrame(sessionId, data)) return;

    // A turn another agent's message started (`agent_message_injected`) can
    // run while an enhance waits behind it. It is not the enhance's turn: its
    // frames stay on the chat path, and its end doesn't resolve the enhance.
    const foreign = this.foreignTurns.has(sessionId);
    if (foreign && (
      data.type === "error"
      || data.type === "external_open"
      || (data.type === "status" && "status" in data && data.status === "done"
        && !(data as { continues?: boolean }).continues)
    )) {
      this.foreignTurns.delete(sessionId);
    }
    if (!foreign && this.isEnhancing(sessionId) && data.type === "agent_message_injected") {
      this.foreignTurns.add(sessionId);
    }

    // While an enhance request is in flight for this session, the
    // user's CLI is rewriting their draft on our behalf. We DON'T
    // want any of those streaming events to surface in the chat
    // history — message_delta becomes "append to enhance buffer";
    // tool_start / tool_end / thinking get swallowed; status:done
    // resolves the promise. The frontend then drops the rewrite
    // straight into the chat-input box.
    // Nor is a turn that was still ending when the request came: its frames
    // are the chat's until the request's own turn starts.
    if (!foreign && !this.foreignTurns.has(sessionId) && !this.enhanceIsQueued(sessionId) && this.isEnhancing(sessionId)) {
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
        case "remote_refusal":
          // Reject the pending promise so the chat-input shows a
          // failure toast instead of hanging. A refused send
          // (`external_open`, or a server that isn't ready) ends the
          // wait the same way: no turn ran, so no `enhance_done`
          // follows it.
          {
            const p = this.enhancePending.get(sessionId);
            if (p) {
              clearTimeout(p.timeoutId);
              this.enhancePending.delete(sessionId);
              p.reject(new Error(data.type === "external_open"
                ? refusalText(data)
                : data.type === "remote_refusal"
                  ? data.message
                  : String((data as { error?: string }).error ?? "Enhance failed")));
            }
          }
          return;
        // init / cost / thinking / tool_* / permission_request — drop on the floor
        default:
          return;
      }
    }

    // A session of another backend is only shown (`lib/session-backends.ts`):
    // its frames build its own view, and none that would reach other
    // sessions, Fleet or this machine's sign-ins is followed.
    if (isDisplayOnlySession(sessionId) && SHOWN_ONLY_SKIPS.has(data.type)) return;

    switch (data.type) {
      // Bridge init: SDK subprocess is now ready (distinct from WS handshake init which has model="pending")
      case "init":
        onInit(this, sessionId, data, store);
        break;
      // Live model catalog from a runtime-sourced agent (OpenCode). Store
      // it per-session so the composer's model picker can render + switch.
      case "available_models_update":
        onAvailableModelsUpdate(this, sessionId, data, store);
        break;
      // Runtime slash commands advertised by the agent (OpenCode). Stored
      // per-session so the composer's slash menu can merge them in.
      case "slash_commands_update":
        onSlashCommandsUpdate(this, sessionId, data, store);
        break;
      // ── Sub-agent lifecycle ────────────────────────────────────
      // The bridge emits these three events 1:1 with the SDK's
      // TaskStartedMessage / TaskProgressMessage / TaskNotificationMessage.
      // Auto-open Agent + Tasks panes on the first subagent_start of
      // the active session — this is the *correct* trigger (matches
      // Claude Code Desktop's behaviour), not the previous string
      // match on tool name "Task" which was a brittle guess.
      case "subagent_start":
        onSubagentStart(this, sessionId, data, store);
        break;
      case "subagent_progress":
        onSubagentProgress(this, sessionId, data, store);
        break;
      case "subagent_end":
        onSubagentEnd(this, sessionId, data, store);
        break;

      case "message_delta":
        onMessageDelta(this, sessionId, data, store);
        break;
      case "thinking":
        onThinking(this, sessionId, data, store);
        break;
      case "tool_start":
        onToolStart(this, sessionId, data, store);
        break;
      case "tool_update":
        onToolUpdate(this, sessionId, data, store);
        break;
      case "tool_end":
        onToolEnd(this, sessionId, data, store);
        break;
      case "citation":
        onCitation(this, sessionId, data, store);
        break;
      case "search_result":
        onSearchResult(this, sessionId, data, store);
        break;
      case "status":
        onStatus(this, sessionId, data, store);
        break;
      case "env":
        onEnv(this, sessionId, data, store);
        break;
      case "turn_stats":
        onTurnStats(this, sessionId, data, store);
        break;
      case "live":
        onLive(this, sessionId, data, store);
        break;
      case "routed":
        onRouted(this, sessionId, data, store);
        break;
      case "context":
        onContext(this, sessionId, data, store);
        break;
      case "usage":
        onUsage(this, sessionId, data, store);
        break;
      case "cost":
        onCost(this, sessionId, data, store);
        break;
      case "dispatch_ack":
        onDispatchAck(this, sessionId, data, store);
        break;
      case "spawn_form":
        onSpawnForm(this, sessionId, data, store);
        break;
      case "dispatch_progress":
        onDispatchProgress(this, sessionId, data, store);
        break;
      case "dispatch_stream":
        onDispatchStream(this, sessionId, data, store);
        break;
      case "dispatch_incoming":
        onDispatchIncoming(this, sessionId, data, store);
        break;
      case "agent_context_injected":
        onAgentContextInjected(this, sessionId, data, store);
        break;
      case "agent_results_injected":
        onAgentResultsInjected(this, sessionId, data, store);
        break;
      case "agent_message_injected":
        onAgentMessageInjected(this, sessionId, data, store);
        break;
      case "dispatch_result":
        onDispatchResult(this, sessionId, data, store);
        break;
      case "agent_stopped":
        onAgentStopped(this, sessionId, data, store);
        break;
      case "agent_restarted":
        onAgentRestarted(this, sessionId, data, store);
        break;
      case "agent_report":
        onAgentReport(this, sessionId, data, store);
        break;
      case "tool_permission_request":
        onToolPermissionRequest(this, sessionId, data, store);
        break;
      case "ask_user_question":
        onAskUserQuestion(this, sessionId, data, store);
        break;
      case "permission_request":
        onPermissionRequest(this, sessionId, data, store);
        break;
      case "dispatch_permission_request":
        onDispatchPermissionRequest(this, sessionId, data, store);
        break;
      case "dispatch_permission_resolved":
        onDispatchPermissionResolved(this, sessionId, data, store);
        break;
      case "container_setup":
        onContainerSetup(this, sessionId, data, store);
        break;
      case "container_setup_done":
        onContainerSetupDone(this, sessionId, data, store);
        break;
      case "compaction_progress":
        onCompactionProgress(this, sessionId, data, store);
        break;
      case "compaction_status":
        onCompactionStatus(this, sessionId, data, store);
        break;
      case "compaction_done":
        onCompactionDone(this, sessionId, data, store);
        break;
      case "auth_required":
        onAuthRequired(this, sessionId, data, store);
        break;

      case "login_required":
        onLoginRequired(this, sessionId, data, store);
        break;

      case "remote_refusal":
        onRemoteRefusal(this, sessionId, data, store);
        break;

      case "external_open":
        onExternalOpen(this, sessionId, data, store);
        break;

      case "transcript_imported":
        onTranscriptImported(this, sessionId, data, store);
        break;

      case "error":
        onError(this, sessionId, data, store);
        break;
      default:
        break;
    }
  }

  /** The newest refresh asked for per session, so that an answer which
   *  arrives after a later one was asked for is dropped. */
  mirrorRefreshes = new Map<string, number>();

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
  async refreshMirror(sessionId: string): Promise<void> {
    return refreshMirror(this, sessionId);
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
  async waitForStreamingClear(sessionId: string): Promise<void> {
    return waitForStreamingClear(this, sessionId);
  }

  /** Last user prompt per session, captured at send time so the in-chat
   *  sign-in card can re-send it verbatim once the sign-in succeeds. */
  pendingLoginPrompt = new Map<string, { text: string; attachments?: Attachment[]; fleetTurn?: FleetTurn }>();
  /** Sessions whose current turn already went through one login→resume cycle.
   *  Guards against an infinite login loop if login doesn't actually fix auth:
   *  a 2nd `login_required` for the same turn surfaces a normal error instead.
   *  Cleared on the next user-initiated `send`. */
  loginRetried = new Set<string>();
  watchingSignIns = false;

  /** Resume every session waiting on an agent's sign-in the moment it
   *  succeeds, wherever it happened — the chat card, a provider card in
   *  Settings or onboarding, a saved key — and whether or not the session's
   *  card is on screen. Started with the first sign-in card. */
  watchSignIns() {
    return watchSignIns(this);
  }

  /** Resume the sessions whose sign-in card waits on this agent and account
   *  (`loginKey`), marking each card signed in. */
  async resumeSignedIn(key: string) {
    return resumeSignedIn(this, key);
  }

  async send(sessionId: string, text: string, attachments?: Attachment[], origin: SendOrigin = "user") {
    return send(this, sessionId, text, attachments, origin);
  }

  /** Pending enhance requests, keyed by sessionId. While an entry
   *  exists for a session, the WS event handler routes message_delta
   *  / status events into the buffer here instead of the chat-store
   *  (so the rewrite never appears as a chat bubble). On status:done
   *  or enhance_done we resolve the promise with the buffered text. */
  enhancePending = new Map<string, {
    buffer: string;
    resolve: (text: string) => void;
    reject: (err: Error) => void;
    timeoutId: ReturnType<typeof setTimeout>;
    /** The ID of its send, once written: a refusal of that send fails it. */
    commandId?: string;
  }>();

  /** Sessions running a turn another agent's message started while an
   *  enhance waits: that turn's frames go to the chat, not the enhance. */
  foreignTurns = new Set<string>();

  /** True iff there's an enhance request in flight for this session.
   *  ws-manager's onMessage handler calls this to decide whether
   *  to swallow chat-store updates. */
  isEnhancing(sessionId: string): boolean {
    return isEnhancing(this, sessionId);
  }

  /** Whether the session's enhance still waits for the turn before it. */
  enhanceIsQueued(sessionId: string): boolean {
    return enhanceIsQueued(this, sessionId);
  }

  /** Append a delta to the in-flight enhance buffer. No-op if there's
   *  no pending enhance for this session. */
  appendEnhanceDelta(sessionId: string, text: string) {
    return appendEnhanceDelta(this, sessionId, text);
  }

  /** Resolve the pending enhance for a session with a final text.
   *  Called from the `enhance_done` and `status:done` event paths. */
  finalizeEnhance(sessionId: string, finalText?: string) {
    return finalizeEnhance(this, sessionId, finalText);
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
    return enhance(this, sessionId, text);
  }

  async sendInternal(
    sessionId: string,
    text: string,
    attachments?: Attachment[],
    opts?: { resume?: boolean; fleetTurn?: FleetTurn },
  ) {
    return sendInternal(this, sessionId, text, attachments, opts);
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
    return resumeAfterLogin(this, sessionId);
  }

  /** Answer a permission prompt, from any card that shows it (the chat, the
   *  dashboard queue, a Fleet card). The answer names the prompt's ID and
   *  digest. `always` asks the backend to record the request's own
   *  always-allow key (the tool plus the command or path its card showed):
   *  the answer echoes the key its frame carried, and the backend records
   *  it only when it is that prompt's own. A denial of another backend's
   *  session's prompt may carry the person's `message`, for that backend. */
  async sendPermissionResponse(
    sessionId: string,
    id: string,
    approved: boolean,
    always: boolean,
    message?: string,
  ) {
    return sendPermissionResponse(this, sessionId, id, approved, always, message);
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
    return sendAskQuestionResponse(this, sessionId, id, answered, answers);
  }

  /** Switch the live model for a runtime-sourced agent (OpenCode). The
   *  backend applies it via the bridge and echoes an
   *  `available_models_update`. The caller also PATCHes session.model_name
   *  so a future cold start picks the same model. No-op-safe if the session
   *  has no live bridge yet. */
  switchModel(sessionId: string, modelId: string) {
    return switchModel(this, sessionId, modelId);
  }

  /** Set a live session config option (e.g. effort, mode) on a runtime-config
   *  agent (OpenCode). Fire-and-forget; the caller also PATCHes the session
   *  field for the next cold start. */
  switchConfig(sessionId: string, configId: string, value: string) {
    return switchConfig(this, sessionId, configId, value);
  }

  /** Send the out-of-band OAuth code the user pasted from a provider's
   *  sign-in page back to the live bridge, which feeds it to the agent's
   *  stdin (e.g. the Antigravity CLI's "paste the code here" prompt). */
  async sendAuthCode(sessionId: string, code: string) {
    return sendAuthCode(this, sessionId, code);
  }

  async abort(sessionId: string) {
    return abort(this, sessionId);
  }

  stopsOf(sessionId: string): number {
    return stopsOf(this, sessionId);
  }

  /** Ends the turn on screen, as a Stop does: what it wrote so far stays. */
  endTurnView(sessionId: string) {
    return endTurnView(this, sessionId);
  }

  /** Clears the streaming view of a turn that ended. It stays when it waits
   *  for the turn of a message sent meanwhile. */
  clearTurnView(sessionId: string) {
    return clearTurnView(this, sessionId);
  }

  /** Whether the streaming view waits for the turn of a message the backend
   *  took while the turn before it was still ending. */
  waitsForTurn(sessionId: string): boolean {
    return waitsForTurn(this, sessionId);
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
    return disconnect(this, sessionId);
  }

  /** Whether a turn of this session is streaming: from the send (or the
   *  dispatch that started it) to its end, Fleet's follow-up turns with
   *  agent histories included. It used to say whether the session was
   *  subscribed, which stays true until the idle reaper drops the
   *  subscription, minutes after the turn ended. */
  isStreaming(sessionId: string): boolean {
    return isStreaming(this, sessionId);
  }
}

export const wsManager = new WSManager();
