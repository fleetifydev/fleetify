/**
 * The composer of another backend's session (`lib/session-backends.ts`),
 * shown when its capabilities allow `compose`: plain text, sent through the
 * same socket and frames as a local session's message (`wsManager.send`),
 * while a turn runs, a button that interrupts it (`wsManager.abort`), and,
 * when its capabilities allow `model`, a pick among its agent's models
 * (`BackendModelPicker`).
 *
 * Nothing local comes with it: no attachments, mode switch, slash commands,
 * mentions, Fleet or file features. The draft lives in this component's state
 * only: it is never written to web storage, and it goes with the view. A
 * message, once sent, goes to the session's backend and nowhere else.
 */
import { useLayoutEffect, useRef, useState } from "react";

import { ArrowUp, Square } from "lucide-react";

import { wsManager } from "@/services/ws-manager";
import { addNotice, SEND_NOT_CONNECTED } from "@/services/ws/support";
import { BackendModelPicker } from "./backend-model-picker";

/** The tallest the field grows before it scrolls, in pixels. */
const MAX_FIELD_HEIGHT = 200;

export function BackendComposer({ sessionId, streaming, locked }: {
  sessionId: string;
  /** A turn runs: the interrupt button shows. */
  streaming: boolean;
  /** A prompt waits for an answer: nothing is sent until it has one. */
  locked: boolean;
}) {
  const [draft, setDraft] = useState("");
  const fieldRef = useRef<HTMLTextAreaElement>(null);

  // The field grows with what is typed, up to its cap.
  useLayoutEffect(() => {
    const el = fieldRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_FIELD_HEIGHT)}px`;
  }, [draft]);

  const text = draft.trim();
  const canSend = text.length > 0 && !locked;

  const send = () => {
    if (!canSend) return;
    setDraft("");
    // A send whose socket never opened leaves its bubble: the chat says it
    // wasn't sent, and the message goes back in the field, unless something
    // else was typed there meanwhile.
    wsManager.send(sessionId, text).catch(() => {
      addNotice(sessionId, SEND_NOT_CONNECTED);
      setDraft((now) => (now === "" ? text : now));
    });
  };

  return (
    <div data-composer-surface="" style={{
      display: "flex", alignItems: "flex-end", gap: 8,
      padding: "8px 8px 8px 12px", borderRadius: 10,
      border: "1px solid rgba(var(--fg-rgb),0.10)",
      background: "var(--chat-input-bg)",
      boxShadow: "inset 0 1px 0 rgba(var(--fg-rgb),0.04)",
    }}>
      <textarea
        ref={fieldRef}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
            e.preventDefault();
            send();
          }
        }}
        rows={1}
        placeholder={locked ? "Answer the prompt first" : "Write a message"}
        aria-label="Message"
        style={{
          flex: 1, minWidth: 0, resize: "none",
          maxHeight: MAX_FIELD_HEIGHT, padding: "5px 0",
          background: "transparent", border: "none", outline: "none",
          color: "var(--c-high)", fontSize: 13.5, lineHeight: "20px",
          fontFamily: "inherit",
        }}
      />
      <BackendModelPicker sessionId={sessionId} />
      {streaming && (
        <button
          type="button"
          onClick={() => { void wsManager.abort(sessionId); }}
          title="Interrupt"
          aria-label="Interrupt"
          style={iconButton(false)}
        >
          <Square size={11} fill="currentColor" />
        </button>
      )}
      <button
        type="button"
        onClick={send}
        disabled={!canSend}
        title="Send"
        aria-label="Send"
        style={iconButton(canSend, !canSend)}
      >
        <ArrowUp size={15} />
      </button>
    </div>
  );
}

function iconButton(primary: boolean, disabled = false): React.CSSProperties {
  return {
    width: 30, height: 30, flexShrink: 0, borderRadius: 8,
    display: "flex", alignItems: "center", justifyContent: "center",
    border: "1px solid rgba(var(--fg-rgb),0.12)",
    background: primary ? "var(--c-high)" : "rgba(var(--fg-rgb),0.06)",
    color: primary ? "var(--card)" : "var(--c-med)",
    cursor: disabled ? "default" : "pointer", opacity: disabled ? 0.6 : 1,
    fontFamily: "inherit",
  };
}
