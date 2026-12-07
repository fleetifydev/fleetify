import { useEffect, useRef, type ReactNode } from "react";
import { claimEscape } from "@/hooks/use-escape-to-stop";

/* In-app confirm modal — replaces the OS-native window.confirm so the
   dialog matches the rest of the theme (dark surface, app font, app
   button shapes). Scrim-click and Escape both cancel; Enter confirms,
   unless a control inside the dialog takes it (a button, a choice, a
   list); the primary action focuses on open, or Cancel while it can't
   be pressed yet.

   Extracted from WorkflowsPage so any destructive surface (sidebar
   session delete, routine delete, …) shares one polished confirmation. */
export function ConfirmDialog({
  title,
  message,
  confirmLabel,
  cancelLabel = "Cancel",
  hideCancel,
  destructive,
  confirmDisabled,
  children,
  onConfirm,
  onCancel,
}: {
  title: string;
  message?: string;
  confirmLabel: string;
  cancelLabel?: string;
  /** A notice: only the confirm button. Escape and the scrim still close it. */
  hideCancel?: boolean;
  destructive?: boolean;
  /** The confirm button can't be pressed (nor Enter confirm) yet. */
  confirmDisabled?: boolean;
  /** What the dialog asks for, between its message and its buttons. */
  children?: ReactNode;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const dialogRef = useRef<HTMLDivElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const confirmRef = useRef<HTMLButtonElement>(null);
  // Focus goes into the dialog as it opens: to its primary action, or, while
  // that can't be pressed yet, to Cancel, or else to the dialog itself.
  useEffect(() => {
    const target = confirmDisabled
      ? cancelRef.current ?? dialogRef.current
      : confirmRef.current;
    target?.focus();
    // On open only: a primary action enabled later doesn't take focus from
    // where the person is.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => {
    const h = (e: KeyboardEvent) => {
      // A key that an input method is using (an Enter that commits its
      // candidate, an Escape that dismisses it) is neither a confirm nor a
      // cancel.
      if (e.isComposing || e.keyCode === 229) return;
      // Claim it: cancelling must not also stop a stream or deny a card.
      if (e.key === "Escape") { claimEscape(e); onCancel(); }
      if (e.key === "Enter") {
        // A control inside the dialog other than its primary action handles
        // its own Enter: Cancel cancels, a choice's button picks it. A
        // one-line text field doesn't, so Enter there confirms.
        if (takesOwnEnter(e.target, dialogRef.current, confirmRef.current)) return;
        e.preventDefault();
        if (!confirmDisabled) onConfirm();
      }
    };
    document.addEventListener("keydown", h);
    return () => document.removeEventListener("keydown", h);
  }, [onCancel, onConfirm, confirmDisabled]);

  return (
    <div
      onClick={onCancel}
      style={{
        position: "fixed", inset: 0, zIndex: 200,
        background: "rgba(0,0,0,0.55)",
        display: "flex", alignItems: "center", justifyContent: "center",
        padding: 20,
        animation: "rt-confirm-fade 0.16s ease-out both",
      }}
    >
      <style>{`
        @keyframes rt-confirm-fade { from { opacity: 0; } to { opacity: 1; } }
        @keyframes rt-confirm-pop {
          from { opacity: 0; transform: translateY(8px) scale(0.98); }
          to   { opacity: 1; transform: translateY(0) scale(1); }
        }
      `}</style>
      <div
        ref={dialogRef}
        tabIndex={-1}
        onClick={e => e.stopPropagation()}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="rt-confirm-title"
        style={{
          width: "100%", maxWidth: 380,
          background: "var(--sidebar)",
          border: "1px solid var(--sidebar-border)",
          borderRadius: 12,
          padding: 18,
          boxShadow: "0 20px 50px rgba(0,0,0,0.45), 0 4px 12px rgba(0,0,0,0.25)",
          animation: "rt-confirm-pop 0.22s cubic-bezier(0.22, 1, 0.36, 1) both",
          color: "var(--c-high)",
          outline: "none",
        }}
      >
        <h2
          id="rt-confirm-title"
          style={{
            margin: 0,
            fontSize: 14, fontWeight: 600,
            color: "var(--c-high)",
            letterSpacing: "-0.005em",
            lineHeight: 1.3,
          }}
        >{title}</h2>
        {message && (
          <p style={{
            margin: "6px 0 0",
            fontSize: 12, color: "var(--c-dim)",
            lineHeight: 1.5,
          }}>{message}</p>
        )}
        {children}
        <div style={{
          display: "flex", justifyContent: "flex-end", gap: 6,
          marginTop: 18,
        }}>
          {!hideCancel && <button ref={cancelRef} onClick={onCancel} style={secondaryBtnStyle}>{cancelLabel}</button>}
          <button
            ref={confirmRef}
            onClick={onConfirm}
            disabled={confirmDisabled}
            style={confirmDisabled ? {
              ...pillBtnStyle, opacity: 0.45, cursor: "default",
            } : destructive ? {
              ...pillBtnStyle,
              background: "rgba(248,113,113,0.16)",
              borderColor: "rgba(248,113,113,0.35)",
              color: "#fca5a5",
            } : pillBtnStyle}
            onMouseEnter={e => {
              if (destructive) e.currentTarget.style.background = "rgba(248,113,113,0.22)";
            }}
            onMouseLeave={e => {
              if (destructive) e.currentTarget.style.background = "rgba(248,113,113,0.16)";
            }}
          >{confirmLabel}</button>
        </div>
      </div>
    </div>
  );
}

/** The controls that act on Enter themselves. */
const OWN_ENTER = [
  "button", "a[href]", "select", "textarea", "summary", "[contenteditable='true']",
  "input[type='radio']", "input[type='checkbox']", "input[type='button']",
  "input[type='submit']", "input[type='reset']",
  "[role='button']", "[role='radio']", "[role='checkbox']", "[role='switch']",
  "[role='option']", "[role='menuitem']", "[role='tab']", "[role='combobox']",
].join(", ");

/** Whether `target`, inside `dialog` and not its primary action `confirm`,
 *  is a control that handles Enter itself. */
function takesOwnEnter(target: EventTarget | null, dialog: HTMLElement | null, confirm: HTMLElement | null): boolean {
  if (!(target instanceof Element) || !dialog || !dialog.contains(target) || target === dialog) return false;
  const control = target.closest(OWN_ENTER);
  return control !== null && control !== confirm && dialog.contains(control);
}

const pillBtnStyle: React.CSSProperties = {
  display: "inline-flex", alignItems: "center", gap: 5,
  padding: "5px 10px",
  background: "var(--c-srf2)",
  border: "1px solid var(--sidebar-border)",
  borderRadius: 7,
  color: "var(--c-high)",
  fontSize: 11.5, fontWeight: 500,
  fontFamily: "inherit",
  cursor: "pointer",
  transition: "background 0.08s, border-color 0.08s",
  lineHeight: 1,
  height: 26,
};

const secondaryBtnStyle: React.CSSProperties = {
  display: "inline-flex", alignItems: "center", gap: 5,
  padding: "5px 10px",
  background: "transparent",
  border: "1px solid var(--sidebar-border)",
  borderRadius: 7,
  color: "var(--c-med)",
  fontSize: 11.5, fontWeight: 500,
  fontFamily: "inherit",
  cursor: "pointer",
  transition: "background 0.08s, color 0.08s",
  lineHeight: 1,
  height: 26,
};
