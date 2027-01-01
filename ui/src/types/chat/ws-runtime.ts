/** WebSocket frames from the session runtime itself: attach and resync, command acknowledgements, runtime state. */

// WebSocket message types
//
// Every frame the session runtime logs for a session also carries that
// record's `seq`: its position in the session's event log. The connection
// (`ws-manager`) reads it off the raw frame to drop a repeat, so the types
// below leave it out.

/** The turn in flight, as a window attaching mid-turn sees it. */
export interface WSTurnView {
  /** The ID of the send that started it; `null` for a turn Fleet dispatched. */
  command_id: string | null;
  /** What the turn set about itself; `null` until it does. In Fleet's
   *  follow-up with agent histories, `exchange_message_ids` names the rows
   *  the exchange's earlier turns stored, which the turn's frames show again. */
  meta: { assistant_message_id?: string; exchange_message_ids?: string[] } | null;
}

/** Fields of the `init` or `resync` a subscription starts with. */
export interface WSAttachFields {
  /** With `seq`: the position the frames after this continue from. */
  epoch: number;
  seq: number;
  /** The session's state in the runtime: `running`, `waiting_approval`, `idle`, … */
  state: string;
  /** Whether the frames continue from the position the window asked for. */
  resumed: boolean;
  /** The turn in flight, whose frames follow from its first one. */
  turn: WSTurnView | null;
}

/** Two frames share this type: the one a subscription starts with (with
 *  `model: "pending"` and the attach fields), and the agent's own once it is
 *  ready (with `claude_session_id`). */
export interface WSInitMessage extends Partial<WSAttachFields> {
  type: "init";
  session_id: string;
  model?: string;
}

/** A subscription that fell behind, or whose log started a new epoch, starts
 *  again here: what the window showed of the session can't be continued. */
export interface WSResync extends WSAttachFields {
  type: "resync";
  session_id: string;
}

/** A command was accepted: from the session's log (with `kind`, `queued`, and
 *  `text` for a send), or, with `duplicate`, one already carried out. */
export interface WSCommandAccepted {
  type: "command_accepted";
  session_id: string;
  command_id: string;
  kind?: string;
  queued?: boolean;
  text?: string;
  duplicate?: boolean;
}

/** A command was refused: `expired`, `stale_owner`, `unknown_prompt`,
 *  `digest_mismatch` or `not_ready`; for another backend's session also
 *  `unsupported`, when the session doesn't take that command, and `invalid`,
 *  for a switch to what can't be a model. */
export interface WSCommandRejected {
  type: "command_rejected";
  session_id: string;
  command_id: string;
  reason: string;
}

/** A queued send that a Stop cancelled before it ran. */
export interface WSSendCancelled {
  type: "send_cancelled";
  session_id: string;
  command_id: string;
}

/** A prompt was answered, from this window or another. `null` for an answer
 *  to a prompt that had no ID. */
export interface WSPromptResolved {
  type: "prompt_resolved";
  session_id: string;
  id: string | null;
  /** Set when Stop, Interrupt or the turn's end closed the prompt
   *  unanswered: the turn is over, not running on. */
  cancelled?: boolean;
}

/** The subscription to a session ended: nothing more of it comes until the
 *  window subscribes again. Sent when another backend's frames end. */
export interface WSSubscriptionEnded {
  type: "subscription_ended";
  session_id: string;
}

/** The model the session's next turn runs on changed. Sent for another
 *  backend's session. */
export interface WSModelChanged {
  type: "model_changed";
  session_id: string;
  model: string;
}

/** The session's state in the runtime changed. */
export interface WSRuntimeState {
  type: "runtime_state";
  session_id: string;
  state: string;
  /** For `failed`: `preparing`, `environment`, `container`, `agent` or `push`. */
  stage: string | null;
  reason: string | null;
}
