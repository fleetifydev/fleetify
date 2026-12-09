/**
 * Picks how the chat reads (`chatStyle` in the app store): Reading, Clean or
 * Focused. Settings → Appearance shows it as cards with a small preview; the
 * composer's ⋯ menu shows the same choice as rows.
 */
import { Check } from "lucide-react";
import { useAppStore, CHAT_STYLES, type ChatStyle } from "@/stores/app-store";

export const CHAT_STYLE_INFO: Record<ChatStyle, { label: string; hint: string }> = {
  reading: { label: "Reading", hint: "Serif text in a narrow column, each turn's steps in one line" },
  clean: { label: "Clean", hint: "Sans text with every step shown inline" },
  focused: { label: "Focused", hint: "Each turn's work in one \"Worked for…\" card" },
};

/** Rows for a popover menu. */
export function ChatStyleMenuRows({ onPicked }: { onPicked?: () => void }) {
  const style = useAppStore((s) => s.chatStyle);
  const setStyle = useAppStore((s) => s.setChatStyle);
  return (
    <>
      {CHAT_STYLES.map((id) => {
        const active = style === id;
        return (
          <button
            key={id}
            type="button"
            className={`csp-row${active ? " is-active" : ""}`}
            onClick={() => { setStyle(id); onPicked?.(); }}
            onMouseDown={(e) => e.preventDefault()}
            title={CHAT_STYLE_INFO[id].hint}
          >
            <span>{CHAT_STYLE_INFO[id].label}</span>
            {active && <Check size={10} />}
          </button>
        );
      })}
    </>
  );
}

/** A tiny drawing of each style: the user bubble, the answer's lines, and
 *  how the steps show. */
function Preview({ id }: { id: ChatStyle }) {
  return (
    <div className={`csp-prev csp-prev--${id}`} aria-hidden>
      <div className="csp-prev__bubble" />
      {id === "clean" && (
        <div className="csp-prev__steps">
          <i /><i /><i />
        </div>
      )}
      {id === "reading" && <div className="csp-prev__line" />}
      {id === "focused" && <div className="csp-prev__card"><i /><b /></div>}
      <div className="csp-prev__text">
        <i /><i /><i style={{ width: "62%" }} />
      </div>
    </div>
  );
}

/** Cards for the Settings page. */
export function ChatStyleCards() {
  const style = useAppStore((s) => s.chatStyle);
  const setStyle = useAppStore((s) => s.setChatStyle);
  return (
    <div className="csp-cards" role="radiogroup" aria-label="Chat style">
      {CHAT_STYLES.map((id) => {
        const active = style === id;
        return (
          <button
            key={id}
            type="button"
            role="radio"
            aria-checked={active}
            className={`csp-card${active ? " is-active" : ""}`}
            onClick={() => setStyle(id)}
          >
            <Preview id={id} />
            <span className="csp-card__label">{CHAT_STYLE_INFO[id].label}</span>
            <span className="csp-card__hint">{CHAT_STYLE_INFO[id].hint}</span>
          </button>
        );
      })}
    </div>
  );
}
