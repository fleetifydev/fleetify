/**
 * What the chat's connection keeps so that a window can pick a session up
 * where it left it: the position it reached in each session's event log, and
 * the commands it sent that the backend hasn't confirmed yet.
 *
 * A turn belongs to the app's session runtime, not to the socket. Every frame
 * the runtime logs for a session carries that record's `seq`, and the `init`
 * (or `resync`) a subscription starts with carries the `(epoch, seq)` the
 * frames after it continue from. A window that reconnects names the last
 * position it has, and gets what came after it; a frame it already has is
 * dropped. Every command carries an ID and an expiry, so one written again
 * after a reconnect is carried out once, and one held up for too long is
 * refused rather than run late.
 */

/** How long a `send` is good for. */
export const SEND_TTL_MS = 600_000;
/** How long any other command is good for. Not more than
 *  `RECONNECT_GRACE_MS`: an answer to a prompt that expires unsent is made
 *  good by a fresh attach, which shows the prompt again. */
export const CONTROL_TTL_MS = 30_000;
/** How long a window keeps a streaming turn on screen without a socket. */
export const RECONNECT_GRACE_MS = 30_000;

/** A position in a session's event log. */
export type LogPos = { epoch: number; seq: number };

/** What to do with a frame: apply it, drop it as one already applied, or
 *  notice that frames before it never came. */
export type SeqVerdict = "apply" | "duplicate" | "gap";

/** The last position applied, per session. */
export class SeqTracker {
  private positions = new Map<string, LogPos>();

  get(sessionId: string): LogPos | undefined {
    return this.positions.get(sessionId);
  }

  /** An `init` or `resync` frame: frames continue after this position. */
  begin(sessionId: string, epoch: number, seq: number): void {
    this.positions.set(sessionId, { epoch, seq });
  }

  /** A frame with no `seq` is always "apply". A session never begun applies
   *  everything. The position moves only on "apply". */
  accept(sessionId: string, seq: number | undefined): SeqVerdict {
    if (seq === undefined) return "apply";
    const pos = this.positions.get(sessionId);
    if (!pos) return "apply";
    if (seq <= pos.seq) return "duplicate";
    if (seq > pos.seq + 1) return "gap";
    this.positions.set(sessionId, { epoch: pos.epoch, seq });
    return "apply";
  }

  forget(sessionId: string): void {
    this.positions.delete(sessionId);
  }

  /** The position of each of `sessionIds` that has one, as a `subscribe`
   *  frame's `resume` names them. */
  resumeMap(sessionIds: Iterable<string>): Record<string, LogPos> {
    const map: Record<string, LogPos> = {};
    for (const id of sessionIds) {
      const pos = this.positions.get(id);
      if (pos) map[id] = { ...pos };
    }
    return map;
  }
}

/** A command as it goes on the wire. */
export type CommandFrame = {
  type: string;
  session_id: string;
  command_id: string;
  /** Unix milliseconds. */
  expires_at: number;
} & Record<string, unknown>;

/** The commands sent and not yet confirmed, in the order they were sent. */
export class PendingCommands {
  private frames = new Map<string, CommandFrame>();
  private readonly mintId: () => string;

  constructor(mintId?: () => string) {
    this.mintId = mintId ?? (() => crypto.randomUUID());
  }

  /** Stamps `command_id` (unless the frame has one) and `expires_at`, and
   *  remembers the frame. */
  add(
    frame: { type: string; session_id: string } & Record<string, unknown>,
    ttlMs: number,
    now: number,
  ): CommandFrame {
    const own = frame.command_id;
    const commandId = typeof own === "string" && own !== "" ? own : this.mintId();
    const stamped: CommandFrame = { ...frame, command_id: commandId, expires_at: now + ttlMs };
    this.frames.set(commandId, stamped);
    return stamped;
  }

  /** Keeps `frame` as it is, with its own ID and expiry: one past its expiry
   *  that is written again runs no more, and the backend's answer says
   *  whether it landed before. */
  keep(frame: CommandFrame): void {
    this.frames.set(frame.command_id, frame);
  }

  /** The frame is done: accepted, a duplicate, or rejected. */
  settle(commandId: string): CommandFrame | undefined {
    const frame = this.frames.get(commandId);
    this.frames.delete(commandId);
    return frame;
  }

  /** Frames still waiting: those to write again, and those past their
   *  expiry, which are dropped. */
  due(now: number): { resend: CommandFrame[]; expired: CommandFrame[] } {
    const resend: CommandFrame[] = [];
    const expired: CommandFrame[] = [];
    for (const [id, frame] of this.frames) {
      if (now >= frame.expires_at) {
        expired.push(frame);
        this.frames.delete(id);
      } else {
        resend.push(frame);
      }
    }
    return { resend, expired };
  }

  /** Forgets the commands of a session the window no longer follows. */
  drop(sessionId: string): void {
    for (const [id, frame] of this.frames) {
      if (frame.session_id === sessionId) this.frames.delete(id);
    }
  }
}
