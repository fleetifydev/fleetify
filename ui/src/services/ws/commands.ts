/**
 * Commands the backend confirms or refuses: expiry, the runtime's
 * acknowledgement frames, and the digests that tie an answer to the prompt
 * it was shown for. Methods of `WSManager`, moved here as functions taking
 * the manager.
 */
import { addNotice, ANSWER_TYPES, MODEL_EXPIRED, MODEL_REFUSED, MODEL_UNCONFIRMED, SEND_CANCELLED, SEND_EMPTY, SEND_EXPIRED, SEND_REFUSED, SEND_UNSUPPORTED, STOP_EXPIRED, STOP_REFUSED, STOP_UNSUPPORTED } from "./support";
import type { CommandFrame } from "@/services/ws-resume";
import { isDisplayOnlySession, noteBackendModel, noteBackendState } from "@/lib/session-backends";
import { useChatStore } from "@/stores/chat-store";
import { useAppStore } from "@/stores/app-store";
import type { WSServerMessage } from "@/types/chat";
import type { WSManager } from "../ws-manager";

/** `WSManager.commandExpired`. */
export function commandExpired(mgr: WSManager, frame: CommandFrame): boolean {
  if (frame.type === "send" || frame.type === "abort") {
    if (frame.type === "abort") mgr.forgetPosition(frame.session_id);
    mgr.pending.keep(frame);
    mgr.probes.add(frame.command_id);
    return true;
  }
  if (ANSWER_TYPES.has(frame.type)) mgr.forgetPosition(frame.session_id);
  if (isBackendModelSwitch(frame)) addNotice(frame.session_id, MODEL_EXPIRED);
  return false;
}

/** Whether `frame` switches the model of another backend's session, which has
 *  nothing but the chat to say that it didn't. */
function isBackendModelSwitch(frame: CommandFrame | undefined): boolean {
  return frame?.type === "model_switch" && isDisplayOnlySession(frame.session_id);
}

/** `WSManager.sendOnItsWay`. */
export function sendOnItsWay(mgr: WSManager, sid: string, payload: Record<string, unknown>): string {
  const commandId = crypto.randomUUID();
  payload.command_id = commandId;
  mgr.unconfirmedSends.set(sid, commandId);
  return commandId;
}

/** `WSManager.confirmed`. */
export function confirmed(mgr: WSManager, sid: string, commandId: string) {
  mgr.probes.delete(commandId);
  if (mgr.unconfirmedSends.get(sid) === commandId) mgr.unconfirmedSends.delete(sid);
}

/** `WSManager.sendNotRun`. */
export function sendNotRun(mgr: WSManager, sid: string, commandId: string, text: string) {
  const queued = mgr.queuedSends.get(sid);
  if (queued) mgr.queuedSends.set(sid, queued.filter((id) => id !== commandId));
  const enhance = mgr.enhancePending.get(sid);
  if (enhance && enhance.commandId === commandId) {
    clearTimeout(enhance.timeoutId);
    mgr.enhancePending.delete(sid);
    enhance.reject(new Error(text));
    return;
  }
  if (mgr.awaitedSends.get(sid) === commandId) {
    mgr.awaitedSends.delete(sid);
    const s = useChatStore.getState().sessions[sid];
    if (s?.isStreaming && s.contentSoFar.length === 0 && !s.streamingText) {
      useChatStore.getState().clearStreaming(sid);
    }
  }
  addNotice(sid, text);
}

/** `WSManager.handleRuntimeFrame`. */
export function handleRuntimeFrame(mgr: WSManager, sid: string, data: WSServerMessage): boolean {
  switch (data.type) {
    case "init":
      if (typeof data.epoch !== "number" || typeof data.seq !== "number") return false;
      mgr.touch(sid);
      mgr.onAttach(sid, {
        epoch: data.epoch,
        seq: data.seq,
        state: data.state ?? "idle",
        resumed: data.resumed ?? false,
        turn: data.turn ?? null,
      });
      return true;
    case "resync":
      mgr.touch(sid);
      mgr.onAttach(sid, data);
      return true;
    case "command_accepted":
      // Also for another window's command, which this one doesn't hold.
      mgr.pending.settle(data.command_id);
      mgr.confirmed(sid, data.command_id);
      // A send of this window that waits for a turn before it to end. Not
      // for another backend's session: only the app's own runtime is known
      // to say when the next turn starts.
      if (data.queued && !isDisplayOnlySession(sid)
        && (mgr.awaitedSends.get(sid) === data.command_id
          || mgr.enhancePending.get(sid)?.commandId === data.command_id)) {
        mgr.queuedSends.set(sid, [...(mgr.queuedSends.get(sid) ?? []), data.command_id]);
      }
      return true;
    case "command_rejected": {
      const frame = mgr.pending.settle(data.command_id);
      const probe = mgr.probes.has(data.command_id);
      mgr.confirmed(sid, data.command_id);
      if (frame?.type === "send") {
        const text = data.reason === "expired" ? SEND_EXPIRED
          : data.reason === "empty" ? SEND_EMPTY
          : data.reason === "unsupported" ? SEND_UNSUPPORTED
          : SEND_REFUSED;
        mgr.sendNotRun(sid, data.command_id, text);
      } else if (frame?.type === "abort") {
        // The turn wasn't stopped, and its view was cleared here: a fresh
        // attach shows it again if it still runs (a probe's session started
        // afresh already).
        addNotice(sid, data.reason === "expired" ? STOP_EXPIRED
          : data.reason === "unsupported" ? STOP_UNSUPPORTED
          : STOP_REFUSED);
        if (!probe) mgr.reattach(sid);
      } else if (frame && ANSWER_TYPES.has(frame.type) && data.reason !== "unknown_prompt") {
        // The prompt may still wait, its card closed here: a fresh attach
        // shows it again, unless another window answered it meanwhile.
        mgr.reattach(sid);
      } else if (isBackendModelSwitch(frame)) {
        addNotice(sid, data.reason === "expired" ? MODEL_EXPIRED : MODEL_REFUSED);
      }
      return true;
    }
    case "send_cancelled":
      mgr.sendNotRun(sid, data.command_id, SEND_CANCELLED);
      return true;
    case "prompt_resolved": {
      // Answered, here or in another window: its card goes.
      if (data.id === null) return true;
      mgr.digests.delete(data.id);
      const store = useChatStore.getState();
      const s = store.sessions[sid];
      let closed = false;
      // A queued prompt closes before it was shown.
      mgr.dropQueuedPrompt(sid, data.id);
      let next = false;
      if (s?.permissionRequest?.id === data.id) {
        store.setPermissionRequest(sid, null);
        closed = true;
        next = mgr.showNextPrompt(sid);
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
      // Every turn starts so: the first of the sends that waited runs.
      if (data.state === "preparing") mgr.queuedSends.get(sid)?.shift();
      // The ordinary frames show what the state means for the chat, but
      // a Stop that ended the turn by force sends no `status` frame: a
      // window still showing the turn ends it as the stopping one did.
      if (data.state === "stopped" && useChatStore.getState().sessions[sid]?.isStreaming) {
        mgr.endTurnView(sid);
      }
      // Another backend's session: its view shows the state as soon as the
      // stream says it, not at the listing's next poll.
      if (isDisplayOnlySession(sid) && typeof data.state === "string") noteBackendState(sid, data.state);
      return true;
    case "model_changed":
      if (isDisplayOnlySession(sid) && data.model) noteBackendModel(sid, data.model);
      return true;
    case "subscription_ended":
      mgr.subscriptionEnded(sid);
      return true;
    case "error":
      // A command another backend's session couldn't carry out: settled
      // here, so it isn't written again, and a send's streaming view is let
      // go. An answer's prompt may still wait, its card closed here: a fresh
      // attach shows it again, as for a rejected answer. The error itself
      // shows as any other (`onError`), except a model switch's: the turn
      // that runs goes on, so the chat only says what came of the switch.
      if (typeof data.command_id === "string") {
        const frame = mgr.pending.settle(data.command_id);
        mgr.confirmed(sid, data.command_id);
        if (mgr.awaitedSends.get(sid) === data.command_id) mgr.awaitedSends.delete(sid);
        if (frame && ANSWER_TYPES.has(frame.type)) mgr.reattach(sid);
        if (isBackendModelSwitch(frame)) {
          addNotice(sid, data.unreachable ? MODEL_UNCONFIRMED : `Couldn't switch the model: ${data.error}`);
          return true;
        }
      }
      return false;
    default:
      return false;
  }
}

/** `WSManager.noteDigest`. */
export function noteDigest(mgr: WSManager, sid: string, promptId: string, digest: string | undefined, alwaysKey?: string) {
  if (typeof digest !== "string") return;
  mgr.digests.set(promptId, {
    sessionId: sid,
    digest,
    ...(typeof alwaysKey === "string" && alwaysKey ? { alwaysKey } : {}),
  });
}

/** `WSManager.takeDigest`. */
export function takeDigest(mgr: WSManager, promptId: string): { digest?: string } {
  const entry = mgr.digests.get(promptId);
  mgr.digests.delete(promptId);
  return entry ? { digest: entry.digest } : {};
}

/** `WSManager.takeAnswerFields`. */
export function takeAnswerFields(mgr: WSManager, promptId: string, always: boolean): { digest?: string; always_key?: string } {
  const entry = mgr.digests.get(promptId);
  mgr.digests.delete(promptId);
  if (!entry) return {};
  return always && entry.alwaysKey
    ? { digest: entry.digest, always_key: entry.alwaysKey }
    : { digest: entry.digest };
}
