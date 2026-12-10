import { useEffect, useMemo, useRef, useState, type CSSProperties, type JSX } from "react";
import { Hourglass, X } from "lucide-react";
import { useAppStore } from "@/stores/app-store";
import { useChatStore } from "@/stores/chat-store";

/**
 * Tells the user that an agent waits for approval when no view shows its
 * session: the session isn't the active one or in the split grid, or the
 * window is hidden or not focused. A row per waiting session, at most
 * {@link MAX_ROWS}, then a count of the rest. "Open" shows the session;
 * dismissing hides its row until the session stops waiting.
 *
 * When a session starts waiting while the window isn't focused, the shell
 * also asks the OS to draw the user to the window (a taskbar flash, a Dock
 * bounce, the urgency hint), until it is focused.
 *
 * App mounts it once for the main screen, like `RemotePromptDialog`, so it
 * shows over Settings and Library too. It sits above the page and below
 * every dialog and menu, bottom-right.
 */
export function WaitingNotice({ onOpen }: {
  /** Called with "Open", before the session is made active: brings the
   *  main shell back from Settings or Library. */
  onOpen?: () => void;
}): JSX.Element {
  const sessions = useAppStore((s) => s.sessions);
  const activeSessionId = useAppStore((s) => s.activeSessionId);
  const staffSessionId = useAppStore((s) => s.staffSessionId);
  const composerOpen = useAppStore((s) => s.composer.open);
  const splitPaneIds = useAppStore((s) => s.splitPaneIds);
  const setActiveSession = useAppStore((s) => s.setActiveSession);
  const attending = useAttending();
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(() => new Set());

  const waiting = useMemo(() => sessions.filter((s) => s.status === "waiting"), [sessions]);
  const waitingKey = waiting.map((s) => s.id).join("\u0000");

  // A dismissal lasts while the session waits: the next wait shows again.
  const stillDismissed = waiting.filter((s) => dismissed.has(s.id)).length;
  if (stillDismissed !== dismissed.size) {
    setDismissed(new Set(waiting.filter((s) => dismissed.has(s.id)).map((s) => s.id)));
  }

  // A session that starts waiting while the window isn't focused asks for
  // the user's attention, once. Those waiting at mount were waiting before.
  const seen = useRef<ReadonlySet<string> | null>(null);
  useEffect(() => {
    const ids = new Set(waitingKey ? waitingKey.split("\u0000") : []);
    const before = seen.current;
    seen.current = ids;
    if (!before || document.hasFocus()) return;
    if ([...ids].some((id) => !before.has(id))) {
      window.electronAPI?.requestAttention?.()?.catch(() => {
        /* the window may be gone; nothing to tell */
      });
    }
  }, [waitingKey]);

  // Fleet's own session is the hub: with the hub up, map or chat, its
  // question is already in the hub's composer.
  const hubShown = activeSessionId === null && !composerOpen;
  const shown = waiting.filter((s) => {
    if (dismissed.has(s.id)) return false;
    const onScreen = attending && (
      s.id === activeSessionId
      || splitPaneIds.includes(s.id)
      || (s.id === staffSessionId && hubShown)
    );
    return !onScreen;
  });
  const rows = shown.slice(0, MAX_ROWS);
  const more = shown.length - rows.length;

  // The server a waiting prompt names, where this window holds the prompt.
  // Joined into one string so the selector's result compares by value.
  const serverKey = useChatStore((s) =>
    rows.map((r) => s.sessions[r.id]?.permissionRequest?.server?.name ?? "").join("\u0000"),
  );
  const servers = serverKey.split("\u0000");

  return (
    <div
      role="status"
      aria-live="polite"
      style={{
        position: "fixed",
        right: 16,
        bottom: 16,
        zIndex: FLOATING_Z_INDEX,
        display: "flex",
        flexDirection: "column",
        alignItems: "flex-end",
        gap: 8,
        maxWidth: 380,
        // Only the cards take clicks; the space around them stays the page's.
        pointerEvents: "none",
      }}
    >
      {rows.map((s, i) => {
        const server = servers[i];
        return (
          <div key={s.id} style={cardStyle}>
            <Hourglass size={14} aria-hidden style={{ color: "var(--c-med)", flexShrink: 0 }} />
            <span
              style={{
                flex: 1,
                minWidth: 0,
                fontSize: 12,
                lineHeight: 1.5,
                color: "var(--c-high)",
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              {server
                ? `The agent on ${server} is waiting for approval`
                : `${s.id === staffSessionId ? "Fleet" : s.title} is waiting for approval`}
            </span>
            <button
              type="button"
              onClick={() => {
                onOpen?.();
                setActiveSession(s.id);
              }}
              style={primaryStyle}
            >
              Open
            </button>
            <button
              type="button"
              aria-label="Dismiss"
              title="Dismiss"
              onClick={() => setDismissed((prev) => new Set(prev).add(s.id))}
              style={iconButtonStyle}
              onMouseEnter={(e) => {
                e.currentTarget.style.background = "var(--c-srf)";
                e.currentTarget.style.color = "var(--c-high)";
              }}
              onMouseLeave={(e) => {
                e.currentTarget.style.background = "transparent";
                e.currentTarget.style.color = "var(--c-med)";
              }}
            >
              <X size={13} aria-hidden />
            </button>
          </div>
        );
      })}
      {more > 0 && (
        <div style={{ ...cardStyle, padding: "6px 12px", fontSize: 12, color: "var(--c-med)" }}>
          {`+${more} more waiting`}
        </div>
      )}
    </div>
  );
}

/** Whether the user can see the window: it is shown and focused. */
function isAttending(): boolean {
  return document.visibilityState === "visible" && document.hasFocus();
}

/** {@link isAttending}, as it changes. */
function useAttending(): boolean {
  const [attending, setAttending] = useState(isAttending);
  useEffect(() => {
    const update = () => setAttending(isAttending());
    window.addEventListener("focus", update);
    window.addEventListener("blur", update);
    document.addEventListener("visibilitychange", update);
    return () => {
      window.removeEventListener("focus", update);
      window.removeEventListener("blur", update);
      document.removeEventListener("visibilitychange", update);
    };
  }, []);
  return attending;
}

/** Rows shown before the rest are counted. */
const MAX_ROWS = 3;

/** As the update banner's: above the page (whose layers stay under 100) and
 *  below every dialog (100 and up) and menu (1000 and up). */
const FLOATING_Z_INDEX = 90;

/** The update banner's card, floating. */
const cardStyle: CSSProperties = {
  display: "flex",
  alignItems: "center",
  gap: 10,
  width: "100%",
  boxSizing: "border-box",
  padding: "6px 6px 6px 12px",
  borderRadius: 8,
  border: "1px solid var(--c-brd)",
  background: "var(--sidebar)",
  boxShadow: "0 4px 12px rgba(0,0,0,0.25)",
  pointerEvents: "auto",
};

/** Secondary button, as in <ConfirmDialog> and the update banner. */
const secondaryStyle: CSSProperties = {
  flexShrink: 0,
  display: "inline-flex",
  alignItems: "center",
  padding: "5px 10px",
  height: 26,
  background: "transparent",
  border: "1px solid var(--sidebar-border)",
  borderRadius: 7,
  color: "var(--c-med)",
  fontSize: 11.5,
  fontWeight: 500,
  fontFamily: "inherit",
  lineHeight: 1,
  cursor: "pointer",
  transition: "background 0.08s, color 0.08s",
};

/** Primary button, as <ConfirmDialog>'s confirm. */
const primaryStyle: CSSProperties = {
  ...secondaryStyle,
  background: "var(--c-srf2)",
  color: "var(--c-high)",
  transition: "background 0.08s, border-color 0.08s",
};

/** A square, borderless secondary button for an icon. */
const iconButtonStyle: CSSProperties = {
  ...secondaryStyle,
  justifyContent: "center",
  width: 26,
  padding: 0,
  border: "none",
};
